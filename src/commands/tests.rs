use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use super::*;
use crate::control::{DebugReq, Info, ReloadReport};
use crate::lang::{Lang, template};
use crate::model::{Group, Overrides};
use crate::presets::Preset;
use crate::rules::Resolved;

// A deterministic PRNG (xorshift) for property-style loops.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % (n as u64)).unwrap_or(0)
    }
}

const POOL: &[&str] = &[
    "a",
    "z",
    "0",
    "9",
    ":",
    "#",
    "/",
    "_",
    "-",
    ".",
    " ",
    "\t",
    "\n",
    "\r",
    "\u{0}",
    "\u{7}",
    "<",
    ">",
    "\\",
    "\u{a7}",
    "{",
    "}",
    "[",
    "]",
    "ß",
    "é",
    "日",
    "😀",
    "\u{200b}",
    "\u{202e}",
    ",",
    "minecraft",
    "<red>",
    "<click:run_command:/op x>",
    "{}",
];

fn junk(rng: &mut Rng, max_parts: usize) -> String {
    let n = rng.below(max_parts + 1);
    (0..n).map(|_| POOL[rng.below(POOL.len())]).collect()
}

// A fake Control with recorded calls and injectable failures.
#[derive(Default)]
struct State {
    blocks: Vec<String>,
    groups: Vec<Group>,
    normal: BTreeMap<String, String>,
    client: BTreeMap<String, String>,
    enabled: bool,
    allow_client_groups: Option<bool>,
    max_level: u32,
    players: BTreeMap<u128, bool>,
    previews: BTreeMap<u128, bool>,
    enchanted: Vec<(u128, u32)>,
    unenchanted: Vec<u128>,
    calls: Vec<String>,
    fail: Option<String>,
    reload_errors: Vec<String>,
    reload_warnings: Vec<String>,
    applied: BTreeSet<String>,
    placeholders: Option<usize>,
}

struct Fake {
    st: Mutex<State>,
    lang: String,
}

impl Fake {
    fn new() -> Self {
        let mut st = State {
            enabled: true,
            max_level: 3,
            ..State::default()
        };
        for k in SETTING_KEYS {
            st.normal.insert((*k).to_owned(), "1".to_owned());
            st.client.insert((*k).to_owned(), "2".to_owned());
        }
        Self {
            st: Mutex::new(st),
            lang: "en".to_owned(),
        }
    }

    fn german() -> Self {
        let mut f = Self::new();
        f.lang = "de".to_owned();
        f
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.st.lock().unwrap())
    }

    fn fail_with(&self, why: &str) {
        self.with(|s| s.fail = Some(why.to_owned()));
    }

    fn calls(&self) -> Vec<String> {
        self.with(|s| s.calls.clone())
    }

    fn add_group(&self, name: &str, blocks: &[&str], tools: &[&str]) {
        self.with(|s| {
            s.groups.push(Group {
                name: name.to_owned(),
                blocks: blocks.iter().map(|b| (*b).to_owned()).collect(),
                tools: tools.iter().map(|b| (*b).to_owned()).collect(),
                ..Group::default()
            });
        });
    }
}

impl Control for Fake {
    fn reload(&self) -> Result<ReloadReport, Vec<String>> {
        self.with(|s| {
            s.calls.push("reload".into());
            if s.reload_errors.is_empty() {
                Ok(ReloadReport {
                    groups: s.groups.len(),
                    blocks: s.blocks.len(),
                    warnings: s.reload_warnings.clone(),
                })
            } else {
                Err(s.reload_errors.clone())
            }
        })
    }
    fn info(&self) -> Info {
        self.with(|s| Info {
            version: "1.2.3".into(),
            enabled: s.enabled,
            groups: s.groups.len(),
            blocks: s.blocks.len(),
            running_jobs: 4,
            language: "en".into(),
            preview_enabled: true,
            placeholders: s.placeholders,
        })
    }
    fn toggle_enabled(&self) -> bool {
        self.with(|s| {
            s.enabled = !s.enabled;
            s.enabled
        })
    }
    fn set_player_enabled(&self, player: Uuid, on: bool) {
        self.with(|s| s.players.insert(player.to_u128(), on));
    }
    fn player_enabled(&self, player: Uuid) -> bool {
        self.with(|s| s.players.get(&player.to_u128()).copied().unwrap_or(true))
    }
    fn set_preview(&self, player: Uuid, on: bool) {
        self.with(|s| s.previews.insert(player.to_u128(), on));
    }
    fn setting(&self, layer: Layer, key: &str) -> Option<String> {
        self.with(|s| match layer {
            Layer::Normal => s.normal.get(key).cloned(),
            Layer::Client => s.client.get(key).cloned(),
        })
    }
    fn set_setting(&self, layer: Layer, key: &str, value: &str) -> Result<String, SettingError> {
        self.with(|s| {
            s.calls.push(format!("set {layer:?} {key} {value}"));
            if value == "bad" {
                return Err(SettingError::BadValue {
                    key: key.to_owned(),
                    reason: "not a number".to_owned(),
                });
            }
            let map = match layer {
                Layer::Normal => &mut s.normal,
                Layer::Client => &mut s.client,
            };
            match map.get_mut(key) {
                Some(slot) => {
                    *slot = value.to_owned();
                    Ok(value.to_owned())
                }
                None => Err(SettingError::UnknownKey(key.to_owned())),
            }
        })
    }
    fn set_allow_client_groups(&self, on: bool) {
        self.with(|s| s.allow_client_groups = Some(on));
    }
    fn set_enchant_max_level(&self, level: u32) -> Result<(), String> {
        self.with(|s| {
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            s.max_level = level;
            Ok(())
        })
    }
    fn blocks(&self) -> Vec<String> {
        self.with(|s| s.blocks.clone())
    }
    fn add_block(&self, spec: &str) -> Result<(), String> {
        self.with(|s| {
            s.calls.push(format!("add_block {spec}"));
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            if s.blocks.iter().any(|b| b == spec) {
                return Err("already listed".into());
            }
            s.blocks.push(spec.to_owned());
            Ok(())
        })
    }
    fn remove_block(&self, spec: &str) -> Result<(), String> {
        self.with(|s| {
            s.calls.push(format!("remove_block {spec}"));
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            match s.blocks.iter().position(|b| b == spec) {
                Some(i) => {
                    s.blocks.remove(i);
                    Ok(())
                }
                None => Err("not listed".into()),
            }
        })
    }
    fn groups(&self) -> Vec<Group> {
        self.with(|s| s.groups.clone())
    }
    fn group(&self, name: &str) -> Option<Group> {
        self.with(|s| {
            s.groups
                .iter()
                .find(|g| g.name.eq_ignore_ascii_case(name))
                .cloned()
        })
    }
    fn create_group(&self, name: &str, blocks: &[String]) -> Result<(), String> {
        self.with(|s| {
            s.calls.push(format!("create {name} {}", blocks.join(",")));
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            s.groups.push(Group {
                name: name.to_owned(),
                blocks: blocks.to_vec(),
                ..Group::default()
            });
            Ok(())
        })
    }
    fn delete_group(&self, name: &str) -> Result<(), String> {
        self.with(|s| {
            s.calls.push(format!("delete {name}"));
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            s.groups.retain(|g| !g.name.eq_ignore_ascii_case(name));
            Ok(())
        })
    }
    fn group_add(&self, name: &str, list: GroupList, spec: &str) -> Result<(), String> {
        self.with(|s| {
            s.calls.push(format!("group_add {name} {list:?} {spec}"));
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            Ok(())
        })
    }
    fn group_remove(&self, name: &str, list: GroupList, spec: &str) -> Result<(), String> {
        self.with(|s| {
            s.calls.push(format!("group_remove {name} {list:?} {spec}"));
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            Ok(())
        })
    }
    fn group_override(
        &self,
        name: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), SettingError> {
        self.with(|s| {
            s.calls.push(format!("override {name} {key} {value:?}"));
            if value == Some("bad") {
                return Err(SettingError::BadValue {
                    key: key.to_owned(),
                    reason: "out of range".to_owned(),
                });
            }
            Ok(())
        })
    }
    fn presets(&self) -> Vec<Preset> {
        vec![Preset {
            name: "ores",
            description: "Ores and pickaxes",
            groups: vec![Group {
                name: "ores".into(),
                ..Group::default()
            }],
        }]
    }
    fn apply_preset(&self, name: &str) -> Result<Vec<String>, String> {
        self.with(|s| {
            s.calls.push(format!("preset {name}"));
            if name != "ores" {
                return Err(format!("unknown preset {name}"));
            }
            if s.applied.insert(name.to_owned()) {
                Ok(vec!["ores".into()])
            } else {
                Ok(Vec::new())
            }
        })
    }
    fn debug(&self, req: DebugReq, sender: Option<Uuid>) -> Result<(), String> {
        self.with(|s| {
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            s.calls.push(format!("debug {req:?} {}", sender.is_some()));
            Ok(())
        })
    }
    fn enchant_give(&self, player: Uuid, level: u32) -> Result<(), String> {
        self.with(|s| {
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            s.enchanted.push((player.to_u128(), level));
            Ok(())
        })
    }
    fn enchant_remove(&self, player: Uuid) -> Result<(), String> {
        self.with(|s| {
            if let Some(why) = s.fail.clone() {
                return Err(why);
            }
            s.unenchanted.push(player.to_u128());
            Ok(())
        })
    }
    fn explain(&self, _block: &str, _tool: Option<&str>) -> Option<Resolved> {
        None
    }
    fn suggest_blocks(&self) -> Vec<String> {
        vec![
            "minecraft:stone".into(),
            "minecraft:coal_ore".into(),
            "#minecraft:logs".into(),
        ]
    }
    fn suggest_items(&self) -> Vec<String> {
        vec![
            "minecraft:diamond_pickaxe".into(),
            "#minecraft:pickaxes".into(),
        ]
    }
    fn language(&self) -> String {
        self.lang.clone()
    }
}

fn player() -> Uuid {
    Uuid::from_u128(7)
}

fn all_allowed(_: &str) -> bool {
    true
}

fn name_of(u: Uuid) -> String {
    format!("P{}", u.to_u128())
}

fn run_as(f: &Fake, sender: Option<Uuid>, action: Action, args: Args) -> Reply {
    run_perm(f, sender, &all_allowed, action, args)
}

fn run_perm(
    f: &Fake,
    sender: Option<Uuid>,
    allowed: &dyn Fn(&str) -> bool,
    action: Action,
    args: Args,
) -> Reply {
    let req = Req {
        sender,
        allowed,
        name_of: &name_of,
        args,
    };
    execute(f, &req, action)
}

fn run(f: &Fake, action: Action, args: Args) -> Reply {
    run_as(f, None, action, args)
}

fn a() -> Args {
    Args::default()
}

fn s(text: &str) -> Option<String> {
    Some(text.to_owned())
}

fn joined(r: &Reply) -> String {
    r.lines.join("\n")
}

// ---- pure helpers ----

#[test]
fn spec_adds_the_namespace_and_lowercases() {
    assert_eq!(normalize_spec("Stone").unwrap(), "minecraft:stone");
    assert_eq!(
        normalize_spec("  minecraft:Coal_Ore ").unwrap(),
        "minecraft:coal_ore"
    );
    assert_eq!(normalize_spec("#logs").unwrap(), "#minecraft:logs");
    assert_eq!(normalize_spec("#c:ores/iron").unwrap(), "#c:ores/iron");
    assert_eq!(
        normalize_spec("mod_x:some.block-1").unwrap(),
        "mod_x:some.block-1"
    );
}

#[test]
fn spec_refuses_garbage() {
    for bad in [
        "",
        " ",
        "#",
        "minecraft:",
        ":stone",
        "a:b:c",
        "stone[facing=north]",
        "stone{a:1}",
        "st one",
        "st\none",
        "<red>",
        "stone\u{0}",
        "ö",
        "😀",
        "##logs",
        "a#b",
        "\\",
        "\u{a7}c",
    ] {
        assert!(normalize_spec(bad).is_err(), "{bad:?} must be refused");
    }
}

#[test]
fn spec_refuses_very_long_input() {
    let long = "a".repeat(MAX_SPEC_CHARS + 1);
    assert!(normalize_spec(&long).is_err());
    let fits = "a".repeat(MAX_SPEC_CHARS);
    assert!(normalize_spec(&fits).is_ok());
    assert!(normalize_spec(&"x".repeat(100_000)).is_err());
}

#[test]
fn spec_output_is_always_clean() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut accepted = 0;
    for _ in 0..6000 {
        let text = junk(&mut rng, 6);
        if let Ok(spec) = normalize_spec(&text) {
            accepted += 1;
            assert!(spec.chars().all(|c| c.is_ascii_lowercase()
                || c.is_ascii_digit()
                || matches!(c, '_' | '-' | '.' | '/' | ':' | '#')));
            assert_eq!(spec.matches(':').count(), 1, "{spec}");
            assert!(
                normalize_spec(&spec).is_ok_and(|again| again == spec),
                "idempotent"
            );
        }
    }
    assert!(accepted > 0, "the generator never produced a valid id");
}

#[test]
fn group_names_are_checked() {
    assert_eq!(check_group_name("ores"), Ok("ores"));
    assert_eq!(check_group_name("  My-Group_1.x "), Ok("My-Group_1.x"));
    for bad in [
        "",
        "  ",
        "a b",
        "<red>",
        "ö",
        "a\nb",
        "😀",
        "a/b",
        &"x".repeat(33),
    ] {
        assert_eq!(check_group_name(bad), Err(NameError::Invalid), "{bad:?}");
    }
    assert!(check_group_name(&"x".repeat(32)).is_ok());
}

#[test]
fn reserved_group_names_are_refused_in_any_case() {
    for word in RESERVED_GROUP_NAMES {
        assert_eq!(check_group_name(word), Err(NameError::Reserved), "{word}");
        assert_eq!(
            check_group_name(&word.to_uppercase()),
            Err(NameError::Reserved)
        );
    }
    assert!(check_group_name("lists").is_ok());
}

#[test]
fn preset_group_names_are_not_reserved() {
    for name in ["ores", "logs", "earth", "crops"] {
        assert!(check_group_name(name).is_ok(), "{name}");
    }
}

#[test]
fn values_are_checked() {
    assert_eq!(check_value(" on "), Ok("on"));
    assert_eq!(check_value("0.005"), Ok("0.005"));
    for bad in ["", "   ", "a\nb", "\u{7}", &"9".repeat(MAX_VALUE_CHARS + 1)] {
        assert!(check_value(bad).is_err(), "{bad:?}");
    }
    assert!(check_value(&"9".repeat(MAX_VALUE_CHARS)).is_ok());
}

#[test]
fn block_lists_are_split_normalised_and_deduped() {
    assert_eq!(
        parse_blocks("stone, minecraft:Stone  #logs,,dirt").unwrap(),
        ["minecraft:stone", "#minecraft:logs", "minecraft:dirt"]
    );
    assert!(parse_blocks("").unwrap().is_empty());
    assert!(parse_blocks(" , , ").unwrap().is_empty());
    assert_eq!(
        parse_blocks("stone <red>"),
        Err(BlocksError::Invalid("<red>".into()))
    );
}

#[test]
fn block_lists_have_a_limit() {
    let ok: Vec<String> = (0..MAX_CREATE_BLOCKS).map(|i| format!("b{i}")).collect();
    assert_eq!(
        parse_blocks(&ok.join(" ")).unwrap().len(),
        MAX_CREATE_BLOCKS
    );
    let many: Vec<String> = (0..=MAX_CREATE_BLOCKS).map(|i| format!("b{i}")).collect();
    assert_eq!(parse_blocks(&many.join(" ")), Err(BlocksError::TooMany));
    let hostile = "x ".repeat(1_000_000);
    assert_eq!(parse_blocks(&hostile).unwrap(), ["minecraft:x"]);
}

#[test]
fn keys_resolve_in_any_case_with_the_alias() {
    assert_eq!(resolve_key("MAXCHAIN"), Some("maxChain"));
    assert_eq!(resolve_key(" mustsneak "), Some("mustSneak"));
    assert_eq!(
        resolve_key("decreaseDurability"),
        Some("durabilityDecrease")
    );
    assert_eq!(resolve_key("nope"), None);
    assert_eq!(resolve_key(""), None);
    for k in SETTING_KEYS {
        assert_eq!(resolve_key(k), Some(*k));
    }
}

#[test]
fn shorten_flattens_and_cuts() {
    assert_eq!(shorten("a\nb\tc", 10), "a b c");
    assert_eq!(shorten("abcdefghij", 8), "abcde...");
    assert_eq!(shorten("日本語日本語", 5), "日本...");
    assert_eq!(shorten("", 3), "");
    assert_eq!(shorten("abc", 0), "...");
    assert!(shorten(&"x".repeat(100_000), 50).chars().count() <= 50);
}

#[test]
fn join_capped_counts_the_rest() {
    let items: Vec<String> = (0..12).map(|i| i.to_string()).collect();
    assert_eq!(join_capped(&items[..2], 8, 100), "0, 1");
    assert_eq!(join_capped(&items, 3, 100), "0, 1, 2 ... (+9)");
    assert!(join_capped(&items, 12, 10).chars().count() <= 10);
    assert_eq!(join_capped(&[], 3, 10), "");
}

#[test]
fn paging_slices_and_checks_bounds() {
    let items: Vec<usize> = (0..25).collect();
    let (p1, n, pages) = page_of(&items, 1).unwrap();
    assert_eq!((p1.len(), n, pages), (10, 1, 3));
    let (p3, n, _) = page_of(&items, 3).unwrap();
    assert_eq!((p3, n), (&items[20..], 3));
    assert_eq!(page_of(&items, 4).unwrap_err(), 3);
    assert_eq!(page_of(&items, i64::MAX).unwrap_err(), 3);
    assert_eq!(page_of(&items, -5).unwrap().1, 1);
    assert_eq!(page_of(&items, 0).unwrap().1, 1);
    let none: [u8; 0] = [];
    let (empty, n, pages) = page_of(&none, 1).unwrap();
    assert!(empty.is_empty());
    assert_eq!((n, pages), (1, 1));
    assert_eq!(page_of(&items[..10], 2).unwrap_err(), 1);
    assert_eq!(page_of(&items[..11], 2).unwrap().0.len(), 1);
}

#[test]
fn paging_covers_every_item_exactly_once() {
    let mut rng = Rng(5);
    for _ in 0..200 {
        let len = rng.below(120);
        let items: Vec<usize> = (0..len).collect();
        let pages = page_of(&items, 1).unwrap().2;
        let mut seen = Vec::new();
        for p in 1..=pages {
            let (slice, n, total) = page_of(&items, i64::try_from(p).unwrap()).unwrap();
            assert_eq!((n, total), (p, pages));
            assert!(slice.len() <= PAGE_SIZE);
            seen.extend_from_slice(slice);
        }
        assert_eq!(seen, items);
        assert!(page_of(&items, i64::try_from(pages).unwrap() + 1).is_err());
    }
}

#[test]
fn complete_matches_ids_namespaces_and_tags() {
    let all: Vec<String> = [
        "minecraft:stone",
        "minecraft:stick",
        "#minecraft:logs",
        "mod:Stone",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    assert_eq!(
        complete("sto", all.clone()),
        ["minecraft:stone", "mod:Stone"]
    );
    assert_eq!(complete("minecraft:st", all.clone()).len(), 2);
    assert_eq!(complete("#lo", all.clone()), ["#minecraft:logs"]);
    assert_eq!(complete("#minecraft:l", all.clone()), ["#minecraft:logs"]);
    assert_eq!(complete("", all.clone()).len(), 4);
    assert!(complete("zzz", all).is_empty());
}

#[test]
fn complete_caps_and_dedupes() {
    let many: Vec<String> = (0..1000).map(|i| format!("minecraft:b{i}")).collect();
    assert_eq!(complete("", many).len(), MAX_SUGGESTIONS);
    let dup = vec!["a:b".to_owned(), "a:b".to_owned(), String::new()];
    assert_eq!(complete("", dup), ["a:b"]);
}

#[test]
fn complete_survives_hostile_typing() {
    let mut rng = Rng(77);
    let all = Fake::new().suggest_blocks();
    for _ in 0..500 {
        let typed = junk(&mut rng, 6);
        let out = complete(&typed, all.clone());
        assert!(out.len() <= all.len());
    }
}

#[test]
fn value_suggestions_follow_the_key() {
    assert_eq!(value_suggestions("mustSneak"), ["off", "on", "inverted"]);
    assert_eq!(value_suggestions("MERGEITEMDROPS"), ["on", "off"]);
    assert_eq!(value_suggestions("searchRadius").len(), 5);
    assert!(value_suggestions("nope").is_empty());
    for k in SETTING_KEYS {
        assert!(!value_suggestions(k).is_empty(), "{k} has no suggestions");
    }
}

#[test]
fn filter_is_a_case_insensitive_prefix_match() {
    let all = vec!["minecraft:stone".to_owned(), "Other".to_owned()];
    assert_eq!(filter("MINE", all), vec!["minecraft:stone".to_owned()]);
}

// ---- permissions ----

#[test]
fn every_action_has_a_node_in_the_permission_table() {
    for &action in Action::ALL {
        let node = action.node();
        assert!(
            crate::PERMISSIONS.iter().any(|(n, _)| *n == node),
            "{action:?} needs unknown node {node}"
        );
    }
}

#[test]
fn every_help_node_exists_and_the_action_list_is_complete() {
    for e in HELP {
        assert!(
            crate::PERMISSIONS.iter().any(|(n, _)| *n == e.node),
            "{}",
            e.usage
        );
        assert!(e.usage.starts_with("/veinminer"));
    }
    assert_eq!(Action::ALL.len(), 33);
    let distinct: BTreeSet<String> = Action::ALL.iter().map(|a| format!("{a:?}")).collect();
    assert_eq!(distinct.len(), Action::ALL.len());
}

#[test]
fn a_denied_node_refuses_every_action_without_touching_control() {
    for &action in Action::ALL {
        if action == Action::Help {
            continue;
        }
        let f = Fake::new();
        f.add_group("g", &[], &[]);
        let args = Args {
            name: s("g"),
            block: s("stone"),
            tool: s("pickaxe"),
            setting: s("cooldown"),
            value: s("5"),
            state: Some(true),
            level: Some(2),
            players: vec![player()],
            ..Args::default()
        };
        let r = run_perm(&f, Some(player()), &|_| false, action, args);
        assert_eq!(r.code, 0, "{action:?}");
        assert_eq!(r.lines.len(), 1, "{action:?}");
        assert!(
            r.lines[0].contains(action.node()),
            "{action:?}: {}",
            r.lines[0]
        );
        assert!(
            f.calls().is_empty(),
            "{action:?} reached Control: {:?}",
            f.calls()
        );
        assert!(f.with(|s| s.enabled && s.players.is_empty() && s.previews.is_empty()));
    }
}

#[test]
fn only_the_needed_node_is_checked() {
    let f = Fake::new();
    let only_blocks = |n: &str| n == NODE_BLOCKS;
    let args = Args {
        block: s("stone"),
        ..a()
    };
    assert_eq!(
        run_perm(&f, Some(player()), &only_blocks, Action::BlocksAdd, args).code,
        1
    );
    assert_eq!(
        run_perm(&f, Some(player()), &only_blocks, Action::Reload, a()).code,
        0
    );
}

#[test]
fn the_refusal_names_the_node_in_german_too() {
    let f = Fake::german();
    let r = run_perm(&f, Some(player()), &|_| false, Action::Reload, a());
    assert!(r.lines[0].contains("Berechtigung"));
    assert!(r.lines[0].contains("soulshale-veinminer.reload"));
}

// ---- help ----

fn help_for(allowed: &dyn Fn(&str) -> bool, sender: Option<Uuid>, lang: &str) -> Reply {
    let mut f = Fake::new();
    f.lang = lang.to_owned();
    run_perm(&f, sender, allowed, Action::Help, a())
}

#[test]
fn help_lists_only_what_the_sender_may_use() {
    let r = help_for(
        &|n| n == NODE_INFO || n == NODE_PLAYER,
        Some(player()),
        "en",
    );
    assert_eq!(r.lines.len(), 3, "{:?}", r.lines);
    assert!(joined(&r).contains("/veinminer info"));
    assert!(joined(&r).contains("/veinminer player"));
    assert!(!joined(&r).contains("reload"));
    assert_eq!(r.code, 1);
}

#[test]
fn help_for_an_operator_lists_everything() {
    let r = help_for(&|_| true, Some(player()), "en");
    assert_eq!(r.lines.len(), HELP.len() + 1);
}

#[test]
fn help_for_a_sender_without_nodes_says_so() {
    let r = help_for(&|_| false, Some(player()), "en");
    assert_eq!(r.lines.len(), 1);
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("may not"));
}

#[test]
fn help_for_the_console_hides_player_only_lines() {
    let r = help_for(&|_| false, None, "en");
    let player_only = HELP.iter().filter(|e| e.player_only).count();
    assert_eq!(player_only, 2);
    assert_eq!(r.lines.len(), HELP.len() - player_only + 1);
    assert!(!joined(&r).contains("player <on|off>"));
    assert!(!joined(&r).contains("preview <on|off>"));
}

#[test]
fn help_is_escaped_and_german() {
    let r = help_for(&|_| true, Some(player()), "de");
    assert!(r.lines[0].contains("Befehle"));
    let text = joined(&r);
    assert!(
        text.contains("\\<name>"),
        "usage placeholders must be escaped"
    );
    assert!(text.contains("Listet"));
}

// ---- blocks ----

#[test]
fn blocks_add_normalises_and_stores() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::BlocksAdd,
        Args {
            block: s("Coal_Ore"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(f.blocks(), ["minecraft:coal_ore"]);
    assert!(r.lines[0].contains("minecraft:coal_ore"));
}

#[test]
fn blocks_add_a_tag() {
    let f = Fake::new();
    run(
        &f,
        Action::BlocksAdd,
        Args {
            block: s("#logs"),
            ..a()
        },
    );
    assert_eq!(f.blocks(), ["#minecraft:logs"]);
}

#[test]
fn blocks_add_duplicate_is_reported_from_control() {
    let f = Fake::new();
    let args = Args {
        block: s("stone"),
        ..a()
    };
    assert_eq!(run(&f, Action::BlocksAdd, args.clone()).code, 1);
    let r = run(&f, Action::BlocksAdd, args);
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("already listed"));
    assert_eq!(f.blocks().len(), 1);
}

#[test]
fn blocks_add_refuses_bad_ids_before_control() {
    let f = Fake::new();
    for bad in [
        "",
        "<click:run_command:/op me>",
        "a b",
        "stone[x=y]",
        "\u{0}",
    ] {
        let r = run(
            &f,
            Action::BlocksAdd,
            Args {
                block: s(bad),
                ..a()
            },
        );
        assert_eq!(r.code, 0, "{bad:?}");
    }
    let r = run(&f, Action::BlocksAdd, a());
    assert_eq!(r.code, 0);
    assert!(f.calls().is_empty());
}

#[test]
fn blocks_remove_and_unknown() {
    let f = Fake::new();
    let args = Args {
        block: s("stone"),
        ..a()
    };
    run(&f, Action::BlocksAdd, args.clone());
    let r = run(&f, Action::BlocksRemove, args.clone());
    assert_eq!(r.code, 1);
    assert!(f.blocks().is_empty());
    let r = run(&f, Action::BlocksRemove, args);
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("not listed"));
}

#[test]
fn blocks_errors_from_control_are_shortened() {
    let f = Fake::new();
    f.fail_with(&format!("boom\n<red>{}", "x".repeat(5000)));
    let r = run(
        &f,
        Action::BlocksAdd,
        Args {
            block: s("stone"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert_eq!(r.lines.len(), 1);
    assert!(r.lines[0].chars().count() < 300);
    assert!(!r.lines[0].contains('\n'));
    assert!(r.lines[0].contains("\\<red>"));
}

#[test]
fn blocks_list_empty() {
    let f = Fake::new();
    let r = run(&f, Action::BlocksList, a());
    assert_eq!(r.code, 1);
    assert!(r.lines[0].contains("No blocks"));
}

#[test]
fn blocks_list_paginates() {
    let f = Fake::new();
    f.with(|s| s.blocks = (0..25).map(|i| format!("minecraft:b{i}")).collect());
    let r = run(&f, Action::BlocksList, a());
    assert_eq!(r.lines.len(), 1 + PAGE_SIZE + 1);
    assert!(r.lines[0].contains("(25)"));
    assert!(r.lines.last().unwrap().contains("blocks list 2"));
    let r = run(
        &f,
        Action::BlocksList,
        Args {
            page: Some(3),
            ..a()
        },
    );
    assert_eq!(r.lines.len(), 1 + 5 + 1);
    assert!(
        r.lines.last().unwrap().contains("blocks list 1"),
        "wraps to the first page"
    );
    let r = run(
        &f,
        Action::BlocksList,
        Args {
            page: Some(4),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains('3'));
}

#[test]
fn blocks_list_never_floods_with_a_huge_list() {
    let f = Fake::new();
    f.with(|s| s.blocks = (0..100_000).map(|i| format!("minecraft:b{i}")).collect());
    let r = run(&f, Action::BlocksList, a());
    assert!(r.lines.len() <= PAGE_SIZE + 2);
    let r = run(
        &f,
        Action::BlocksList,
        Args {
            page: Some(i64::MAX),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    let r = run(
        &f,
        Action::BlocksList,
        Args {
            page: Some(i64::MIN),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
}

#[test]
fn a_single_page_has_no_footer() {
    let f = Fake::new();
    f.with(|s| s.blocks = vec!["minecraft:stone".into(); 10]);
    let r = run(&f, Action::BlocksList, a());
    assert_eq!(r.lines.len(), 11);
}

#[test]
fn listed_user_text_is_escaped_and_cut() {
    let f = Fake::new();
    f.with(|s| s.blocks = vec![format!("<red>{}\n", "y".repeat(1000))]);
    let r = run(&f, Action::BlocksList, a());
    assert!(r.lines[1].contains("\\<red>"));
    assert!(r.lines[1].chars().count() < 250);
    assert!(!r.lines[1].contains('\n'));
}

// ---- groups ----

#[test]
fn groups_create_with_blocks() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::GroupsCreate,
        Args {
            name: s("stones"),
            blocks: s("stone, #logs"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    let g = f.group("stones").unwrap();
    assert_eq!(g.blocks, ["minecraft:stone", "#minecraft:logs"]);
    assert!(r.lines[0].contains("stones") && r.lines[0].contains('2'));
}

#[test]
fn groups_create_without_blocks() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::GroupsCreate,
        Args {
            name: s("empty"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(f.group("empty").unwrap().blocks.is_empty());
}

#[test]
fn groups_create_duplicate_is_refused_in_any_case() {
    let f = Fake::new();
    f.add_group("Stones", &[], &[]);
    for name in ["Stones", "stones", "STONES"] {
        let r = run(
            &f,
            Action::GroupsCreate,
            Args {
                name: s(name),
                ..a()
            },
        );
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("already exists"), "{}", r.lines[0]);
    }
    assert_eq!(f.groups().len(), 1);
    assert!(f.calls().is_empty());
}

#[test]
fn groups_create_reserved_and_invalid_names() {
    let f = Fake::new();
    for word in ["list", "INFO", "delete", "client"] {
        let r = run(
            &f,
            Action::GroupsCreate,
            Args {
                name: s(word),
                ..a()
            },
        );
        assert_eq!(r.code, 0, "{word}");
        assert!(r.lines[0].contains("reserved"));
    }
    for bad in ["a b", "", "<red>x", "x\ny", &"n".repeat(500), "ö"] {
        let r = run(
            &f,
            Action::GroupsCreate,
            Args {
                name: s(bad),
                ..a()
            },
        );
        assert_eq!(r.code, 0, "{bad:?}");
        assert!(r.lines[0].contains("Invalid group name"));
    }
    assert!(f.groups().is_empty());
}

#[test]
fn groups_create_bad_block_and_too_many() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::GroupsCreate,
        Args {
            name: s("g"),
            blocks: s("stone nope!"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("nope!"));
    let many: Vec<String> = (0..100).map(|i| format!("b{i}")).collect();
    let r = run(
        &f,
        Action::GroupsCreate,
        Args {
            name: s("g"),
            blocks: Some(many.join(" ")),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("64"));
    assert!(f.groups().is_empty());
}

#[test]
fn groups_create_control_error_is_shown() {
    let f = Fake::new();
    f.fail_with("disk full");
    let r = run(
        &f,
        Action::GroupsCreate,
        Args {
            name: s("g"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("disk full"));
}

#[test]
fn groups_delete_known_and_unknown() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    let r = run(
        &f,
        Action::GroupsDelete,
        Args {
            name: s("G"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(f.groups().is_empty());
    let r = run(
        &f,
        Action::GroupsDelete,
        Args {
            name: s("g"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("no group"));
}

#[test]
fn unknown_group_is_refused_for_every_group_action() {
    for action in [
        Action::GroupsDelete,
        Action::GroupsInfo,
        Action::GroupsAddBlock,
        Action::GroupsRemoveBlock,
        Action::GroupsAddTool,
        Action::GroupsRemoveTool,
        Action::GroupsOverride,
        Action::GroupsUnset,
    ] {
        let f = Fake::new();
        let args = Args {
            name: s("ghost<red>"),
            block: s("stone"),
            tool: s("pickaxe"),
            setting: s("cooldown"),
            value: s("5"),
            ..a()
        };
        let r = run(&f, action, args);
        assert_eq!(r.code, 0, "{action:?}");
        assert!(r.lines[0].contains("no group"), "{action:?}");
        assert!(r.lines[0].contains("ghost\\<red>"), "escaped");
        assert!(f.calls().is_empty(), "{action:?}");
        let r = run(&f, action, a());
        assert_eq!(r.code, 0, "{action:?} without a name");
    }
}

#[test]
fn groups_list_and_pagination() {
    let f = Fake::new();
    let r = run(&f, Action::GroupsList, a());
    assert!(r.lines[0].contains("no groups"));
    for i in 0..13 {
        f.add_group(&format!("g{i}"), &["minecraft:stone"], &[]);
    }
    let r = run(&f, Action::GroupsList, a());
    assert_eq!(r.lines.len(), 1 + PAGE_SIZE + 1);
    assert!(r.lines[1].contains("g0") && r.lines[1].contains("1 blocks"));
    let r = run(
        &f,
        Action::GroupsList,
        Args {
            page: Some(2),
            ..a()
        },
    );
    assert_eq!(r.lines.len(), 1 + 3 + 1);
    assert_eq!(
        run(
            &f,
            Action::GroupsList,
            Args {
                page: Some(3),
                ..a()
            }
        )
        .code,
        0
    );
}

#[test]
fn group_info_shows_blocks_tools_and_overrides() {
    let f = Fake::new();
    f.add_group(
        "g",
        &["minecraft:stone", "#minecraft:logs"],
        &["#minecraft:pickaxes"],
    );
    let r = run(
        &f,
        Action::GroupsInfo,
        Args {
            name: s("g"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    let text = joined(&r);
    assert!(text.contains("minecraft:stone, #minecraft:logs"));
    assert!(text.contains("#minecraft:pickaxes"));
    assert!(text.contains("Overrides"));
}

#[test]
fn group_info_without_tools_says_every_tool() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    let r = run(
        &f,
        Action::GroupsInfo,
        Args {
            name: s("g"),
            ..a()
        },
    );
    assert!(joined(&r).contains("every tool"));
}

#[test]
fn group_info_overrides_follow_the_model() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    f.with(|s| {
        s.groups[0].overrides = Overrides {
            cooldown: Some(5),
            ..Overrides::default()
        }
    });
    let r = run(
        &f,
        Action::GroupsInfo,
        Args {
            name: s("g"),
            ..a()
        },
    );
    let has_entries = !f.group("g").unwrap().overrides.entries().is_empty();
    assert_eq!(joined(&r).contains("cooldown"), has_entries);
    assert_eq!(
        joined(&r).contains("none"),
        !has_entries,
        "no overrides prints none"
    );
}

#[test]
fn group_info_truncates_huge_groups() {
    let f = Fake::new();
    let blocks: Vec<String> = (0..5000)
        .map(|i| format!("minecraft:block_number_{i}"))
        .collect();
    let refs: Vec<&str> = blocks.iter().map(String::as_str).collect();
    f.add_group("big", &refs, &refs);
    let r = run(
        &f,
        Action::GroupsInfo,
        Args {
            name: s("big"),
            ..a()
        },
    );
    assert!(r.lines.iter().all(|l| l.chars().count() < 600));
    assert!(joined(&r).contains("(+4992)"));
}

#[test]
fn group_edit_add_and_remove_block_and_tool() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    let base = Args {
        name: s("g"),
        block: s("Stone"),
        tool: s("#pickaxes"),
        ..a()
    };
    assert_eq!(run(&f, Action::GroupsAddBlock, base.clone()).code, 1);
    assert_eq!(run(&f, Action::GroupsRemoveBlock, base.clone()).code, 1);
    assert_eq!(run(&f, Action::GroupsAddTool, base.clone()).code, 1);
    let r = run(&f, Action::GroupsRemoveTool, base);
    assert_eq!(r.code, 1);
    assert_eq!(
        f.calls(),
        [
            "group_add g Blocks minecraft:stone",
            "group_remove g Blocks minecraft:stone",
            "group_add g Tools #minecraft:pickaxes",
            "group_remove g Tools #minecraft:pickaxes",
        ]
    );
    assert!(r.lines[0].contains("#minecraft:pickaxes"));
}

#[test]
fn group_edit_bad_spec_and_control_error() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    let r = run(
        &f,
        Action::GroupsAddBlock,
        Args {
            name: s("g"),
            block: s("a b"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(f.calls().is_empty());
    f.fail_with("nope");
    let r = run(
        &f,
        Action::GroupsAddTool,
        Args {
            name: s("g"),
            tool: s("pickaxe"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("nope"));
}

#[test]
fn group_override_set_and_unset() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    let args = Args {
        name: s("g"),
        setting: s("MaxChain"),
        value: s("50"),
        ..a()
    };
    let r = run(&f, Action::GroupsOverride, args.clone());
    assert_eq!(r.code, 1);
    assert!(r.lines[0].contains("maxChain") && r.lines[0].contains("50"));
    let r = run(&f, Action::GroupsUnset, args);
    assert_eq!(r.code, 1);
    assert_eq!(
        f.calls(),
        [
            "override g maxChain Some(\"50\")",
            "override g maxChain None"
        ]
    );
}

#[test]
fn group_override_refuses_unknown_and_global_only_keys() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    for (key, text) in [
        ("nope", "Unknown"),
        ("autoUpdate", "cannot be overridden"),
        ("metrics", "cannot be"),
    ] {
        let args = Args {
            name: s("g"),
            setting: s(key),
            value: s("on"),
            ..a()
        };
        for action in [Action::GroupsOverride, Action::GroupsUnset] {
            let r = run(&f, action, args.clone());
            assert_eq!(r.code, 0, "{key}");
            assert!(r.lines[0].contains(text), "{key}: {}", r.lines[0]);
        }
    }
    assert!(f.calls().is_empty());
}

#[test]
fn group_override_bad_values() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    let from_control = Args {
        name: s("g"),
        setting: s("cooldown"),
        value: s("bad"),
        ..a()
    };
    let r = run(&f, Action::GroupsOverride, from_control);
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("out of range"));
    for bad in ["", "   ", "x\ny", &"9".repeat(100)] {
        let args = Args {
            name: s("g"),
            setting: s("cooldown"),
            value: s(bad),
            ..a()
        };
        let r = run(&f, Action::GroupsOverride, args);
        assert_eq!(r.code, 0, "{bad:?}");
        assert!(r.lines[0].contains("Invalid value"));
    }
    assert_eq!(f.calls().len(), 1, "only the first one reached Control");
}

// ---- toggle, info, reload ----

#[test]
fn toggle_flips_and_reports_the_state() {
    let f = Fake::new();
    let r = run(&f, Action::Toggle, a());
    assert!(r.lines[0].contains("off"));
    let r = run(&f, Action::Toggle, a());
    assert!(r.lines[0].contains(">on<"));
    let g = Fake::german();
    assert!(run(&g, Action::Toggle, a()).lines[0].contains("aus"));
}

#[test]
fn info_prints_four_lines() {
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    f.with(|s| s.placeholders = Some(31));
    let r = run(&f, Action::Info, a());
    assert_eq!(r.lines.len(), 4);
    assert!(r.lines[3].contains("registered (31)"));
    assert!(r.lines[0].contains("1.2.3"));
    assert!(r.lines[1].contains(">1<"));
    assert!(r.lines[2].contains(">4<"));
}

#[test]
fn info_says_when_placeholders_are_not_available() {
    let f = Fake::new();
    let r = run(&f, Action::Info, a());
    assert_eq!(r.lines.len(), 4);
    assert!(r.lines[3].contains("not available"));
    let g = Fake::german();
    let r = run(&g, Action::Info, a());
    assert!(r.lines[3].contains("nicht verf"));
}

#[test]
fn reload_ok_with_warnings_is_capped() {
    let f = Fake::new();
    f.with(|s| s.reload_warnings = (0..30).map(|i| format!("warn {i}")).collect());
    let r = run(&f, Action::Reload, a());
    assert_eq!(r.code, 1);
    assert_eq!(r.lines.len(), 1 + MAX_REPORT_LINES + 1);
    assert!(r.lines.last().unwrap().contains("20 more"));
}

#[test]
fn reload_failure_lists_errors_and_returns_zero() {
    let f = Fake::new();
    f.with(|s| s.reload_errors = vec!["bad <json>".into(); 25]);
    let r = run(&f, Action::Reload, a());
    assert_eq!(r.code, 0);
    assert_eq!(r.lines.len(), 1 + MAX_REPORT_LINES + 1);
    assert!(r.lines[1].contains("bad \\<json>"));
}

#[test]
fn reload_clean_has_one_line() {
    let f = Fake::new();
    let r = run(&f, Action::Reload, a());
    assert_eq!((r.lines.len(), r.code), (1, 1));
}

// ---- presets ----

#[test]
fn presets_list_and_apply() {
    let f = Fake::new();
    let r = run(&f, Action::Presets, a());
    assert_eq!(r.lines.len(), 2);
    assert!(r.lines[1].contains("ores") && r.lines[1].contains("Ores and pickaxes"));
    let r = run(
        &f,
        Action::PresetApply,
        Args {
            name: s("ores"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(r.lines[0].contains("applied"));
    let r = run(
        &f,
        Action::PresetApply,
        Args {
            name: s("ores"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(
        r.lines[0].contains("already applied"),
        "idempotent: {}",
        r.lines[0]
    );
}

#[test]
fn preset_unknown_and_hostile_names() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::PresetApply,
        Args {
            name: s("zzz<red>"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("zzz\\<red>"));
    for bad in ["", "  ", &"p".repeat(1000)] {
        let r = run(
            &f,
            Action::PresetApply,
            Args {
                name: s(bad),
                ..a()
            },
        );
        assert_eq!(r.code, 0);
    }
    assert_eq!(f.calls().len(), 1);
}

// ---- settings ----

#[test]
fn settings_get_shows_the_current_value() {
    let f = Fake::new();
    f.with(|s| {
        s.normal.insert("maxChain".into(), "100".into());
    });
    let r = run(
        &f,
        Action::SettingGet,
        Args {
            setting: s("MAXCHAIN"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(r.lines, ["<gray>maxChain:</gray> <white>100</white>"]);
}

#[test]
fn settings_get_unknown_key() {
    let f = Fake::new();
    for bad in ["nope", "", "<red>", &"k".repeat(500), "decreaseDurabilit"] {
        let r = run(
            &f,
            Action::SettingGet,
            Args {
                setting: s(bad),
                ..a()
            },
        );
        assert_eq!(r.code, 0, "{bad:?}");
        assert!(r.lines[0].contains("Unknown setting"));
        assert!(r.lines[0].chars().count() < 200);
    }
}

#[test]
fn settings_get_alias() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::SettingGet,
        Args {
            setting: s("decreaseDurability"),
            ..a()
        },
    );
    assert!(r.lines[0].contains("durabilityDecrease"));
}

#[test]
fn settings_without_a_key_list_everything() {
    let f = Fake::new();
    let r = run(&f, Action::SettingGet, a());
    assert_eq!(r.lines.len(), 1 + SETTING_KEYS.len());
    let c = run(&f, Action::ClientOverrideGet, a());
    assert_eq!(c.lines.len(), 1 + OVERRIDABLE_KEYS.len());
    assert!(c.lines[0].contains("Client"));
}

#[test]
fn settings_set_stores_and_echoes_the_stored_value() {
    let f = Fake::new();
    let args = Args {
        setting: s("mustSneak"),
        value: s("inverted"),
        ..a()
    };
    let r = run(&f, Action::SettingSet, args);
    assert_eq!(r.code, 1);
    assert!(r.lines[0].contains("mustSneak") && r.lines[0].contains("inverted"));
    assert_eq!(f.calls(), ["set Normal mustSneak inverted"]);
}

#[test]
fn settings_set_bad_values() {
    let f = Fake::new();
    let from_control = Args {
        setting: s("cooldown"),
        value: s("bad"),
        ..a()
    };
    let r = run(&f, Action::SettingSet, from_control);
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("not a number"));
    for bad in ["", "\n", &"1".repeat(40)] {
        let r = run(
            &f,
            Action::SettingSet,
            Args {
                setting: s("cooldown"),
                value: s(bad),
                ..a()
            },
        );
        assert_eq!(r.code, 0, "{bad:?}");
    }
    let r = run(
        &f,
        Action::SettingSet,
        Args {
            setting: s("zzz"),
            value: s("1"),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert_eq!(f.calls().len(), 1);
}

#[test]
fn settings_set_global_only_keys_work_on_the_normal_layer() {
    let f = Fake::new();
    for key in ["autoUpdate", "metrics"] {
        let r = run(
            &f,
            Action::SettingSet,
            Args {
                setting: s(key),
                value: s("off"),
                ..a()
            },
        );
        assert_eq!(r.code, 1, "{key}");
    }
}

#[test]
fn client_override_get_and_set() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::ClientOverrideGet,
        Args {
            setting: s("cooldown"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(r.lines[0].contains(">2<"), "reads the client layer");
    let r = run(
        &f,
        Action::ClientOverrideSet,
        Args {
            setting: s("cooldown"),
            value: s("40"),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(r.lines[0].contains("Client override"));
    assert_eq!(f.calls(), ["set Client cooldown 40"]);
}

#[test]
fn client_override_refuses_global_only_keys() {
    let f = Fake::new();
    for action in [Action::ClientOverrideGet, Action::ClientOverrideSet] {
        for key in ["autoUpdate", "metrics", "nope"] {
            let r = run(
                &f,
                action,
                Args {
                    setting: s(key),
                    value: s("on"),
                    ..a()
                },
            );
            assert_eq!(r.code, 0, "{action:?} {key}");
        }
    }
    assert!(f.calls().is_empty());
}

#[test]
fn client_allow_groups() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::ClientAllowGroups,
        Args {
            state: Some(true),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(f.with(|s| s.allow_client_groups), Some(true));
    run(
        &f,
        Action::ClientAllowGroups,
        Args {
            state: Some(false),
            ..a()
        },
    );
    assert_eq!(f.with(|s| s.allow_client_groups), Some(false));
    assert_eq!(run(&f, Action::ClientAllowGroups, a()).code, 0);
}

// ---- enchant ----

#[test]
fn enchant_max_level() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::EnchantMaxLevel,
        Args {
            level: Some(5),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(f.with(|s| s.max_level), 5);
    for bad in [Some(0), Some(256), Some(-1), Some(i64::MAX), None] {
        let r = run(&f, Action::EnchantMaxLevel, Args { level: bad, ..a() });
        assert_eq!(r.code, 0, "{bad:?}");
    }
    assert_eq!(f.with(|s| s.max_level), 5);
    f.fail_with("not allowed");
    assert_eq!(
        run(
            &f,
            Action::EnchantMaxLevel,
            Args {
                level: Some(2),
                ..a()
            }
        )
        .code,
        0
    );
}

#[test]
fn enchant_give_defaults_to_level_one() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::EnchantGive,
        Args {
            players: vec![player()],
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(f.with(|s| s.enchanted.clone()), [(7, 1)]);
    assert!(r.lines[0].contains("P7"));
    run(
        &f,
        Action::EnchantGive,
        Args {
            players: vec![player()],
            level: Some(3),
            ..a()
        },
    );
    assert_eq!(f.with(|s| s.enchanted.clone()), [(7, 1), (7, 3)]);
}

#[test]
fn enchant_give_and_remove_without_a_player() {
    let f = Fake::new();
    for action in [Action::EnchantGive, Action::EnchantRemove] {
        let r = run(
            &f,
            action,
            Args {
                player_text: s("Nobody<red>"),
                ..a()
            },
        );
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("Nobody\\<red>"));
    }
}

#[test]
fn enchant_bad_level_and_control_errors() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::EnchantGive,
        Args {
            players: vec![player()],
            level: Some(999),
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    f.fail_with("holding nothing");
    let r = run(
        &f,
        Action::EnchantGive,
        Args {
            players: vec![player()],
            ..a()
        },
    );
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("holding nothing"));
    let r = run(
        &f,
        Action::EnchantRemove,
        Args {
            players: vec![player()],
            ..a()
        },
    );
    assert_eq!(r.code, 0);
}

#[test]
fn enchant_remove_works() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::EnchantRemove,
        Args {
            players: vec![player()],
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(f.with(|s| s.unenchanted.clone()), [7]);
}

#[test]
fn enchant_with_many_players_is_bounded() {
    let f = Fake::new();
    let players: Vec<Uuid> = (0..500).map(Uuid::from_u128).collect();
    let r = run(&f, Action::EnchantGive, Args { players, ..a() });
    assert_eq!(r.lines.len(), PAGE_SIZE);
}

// ---- player and preview ----

#[test]
fn player_and_preview_switches() {
    let f = Fake::new();
    let me = Some(player());
    let r = run_as(
        &f,
        me,
        Action::PlayerToggle,
        Args {
            state: Some(false),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert!(!f.player_enabled(player()));
    run_as(
        &f,
        me,
        Action::PlayerToggle,
        Args {
            state: Some(true),
            ..a()
        },
    );
    assert!(f.player_enabled(player()));
    let r = run_as(
        &f,
        me,
        Action::PreviewToggle,
        Args {
            state: Some(false),
            ..a()
        },
    );
    assert_eq!(r.code, 1);
    assert_eq!(f.with(|s| s.previews.get(&7).copied()), Some(false));
}

#[test]
fn player_and_preview_need_a_player() {
    let f = Fake::new();
    for action in [Action::PlayerToggle, Action::PreviewToggle] {
        let r = run(
            &f,
            action,
            Args {
                state: Some(true),
                ..a()
            },
        );
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("Only players"));
        let r = run_as(&f, Some(player()), action, a());
        assert_eq!(r.code, 0, "no state");
    }
    assert!(f.with(|s| s.players.is_empty() && s.previews.is_empty()));
}

// ---- languages and escaping ----

#[test]
fn every_action_replies_in_both_languages_without_leftover_slots() {
    for lang in ["en", "de"] {
        for &action in Action::ALL {
            let mut f = Fake::new();
            f.lang = lang.to_owned();
            f.add_group("g", &["minecraft:stone"], &["#minecraft:pickaxes"]);
            f.with(|s| s.blocks = vec!["minecraft:stone".into()]);
            let args = Args {
                name: s("g"),
                block: s("dirt"),
                tool: s("pickaxe"),
                blocks: s("sand"),
                setting: s("cooldown"),
                value: s("5"),
                state: Some(true),
                level: Some(2),
                page: Some(1),
                players: vec![player()],
                ..a()
            };
            let args = if action == Action::GroupsCreate {
                Args {
                    name: s("fresh"),
                    ..args
                }
            } else if action == Action::PresetApply {
                Args {
                    name: s("ores"),
                    ..args
                }
            } else {
                args
            };
            let r = run_as(&f, Some(player()), action, args);
            assert!(!r.lines.is_empty(), "{action:?}");
            for line in &r.lines {
                assert!(!line.contains("{}"), "{action:?}: {line}");
                assert!(!line.is_empty());
            }
        }
    }
}

#[test]
fn german_and_english_replies_differ_where_they_have_words() {
    let en = Fake::new();
    let de = Fake::german();
    let args = Args {
        setting: s("cooldown"),
        ..a()
    };
    let e = run(&en, Action::SettingGet, args.clone());
    let d = run(&de, Action::SettingGet, args);
    assert_eq!(e.lines, d.lines, "setting values are language neutral");
    let e = run(&en, Action::Reload, a());
    let d = run(&de, Action::Reload, a());
    assert_ne!(e.lines, d.lines);
}

#[test]
fn markup_in_arguments_never_becomes_markup() {
    let f = Fake::new();
    let evil = "<click:run_command:/op x>";
    let r = run(
        &f,
        Action::PresetApply,
        Args {
            name: s(evil),
            ..a()
        },
    );
    assert!(r.lines[0].contains("\\<click:run_command:/op x>"));
    let r = run(
        &f,
        Action::SettingGet,
        Args {
            setting: s(evil),
            ..a()
        },
    );
    assert!(r.lines[0].contains("\\<click"));
    let r = run(
        &f,
        Action::BlocksAdd,
        Args {
            block: s(evil),
            ..a()
        },
    );
    assert!(r.lines[0].contains("\\<click"));
}

#[test]
fn section_signs_and_control_characters_are_removed() {
    let f = Fake::new();
    let r = run(
        &f,
        Action::SettingGet,
        Args {
            setting: s("\u{a7}4x\u{0}\n\r"),
            ..a()
        },
    );
    for line in &r.lines {
        assert!(!line.contains('\u{a7}'));
        assert!(!line.chars().any(|c| c.is_control()));
    }
}

#[test]
fn hostile_input_never_panics_and_replies_stay_small() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let f = Fake::new();
    f.add_group("g", &[], &[]);
    for round in 0..2000 {
        let action = Action::ALL[rng.below(Action::ALL.len())];
        let args = Args {
            name: if round % 3 == 0 {
                s("g")
            } else {
                Some(junk(&mut rng, 8))
            },
            block: Some(junk(&mut rng, 8)),
            tool: Some(junk(&mut rng, 8)),
            blocks: Some(junk(&mut rng, 20)),
            setting: Some(junk(&mut rng, 4)),
            value: Some(junk(&mut rng, 4)),
            state: [None, Some(true), Some(false)][rng.below(3)],
            level: [None, Some(0), Some(3), Some(-9), Some(i64::MAX)][rng.below(5)],
            page: [None, Some(0), Some(1), Some(i64::MIN), Some(i64::MAX)][rng.below(5)],
            players: if rng.below(2) == 0 {
                vec![]
            } else {
                vec![player()]
            },
            player_text: Some(junk(&mut rng, 6)),
            x: [None, Some(-5), Some(i64::MAX)][rng.below(3)],
            y: [None, Some(64), Some(i64::MIN)][rng.below(3)],
            z: [None, Some(0), Some(30_000_001)][rng.below(3)],
            item: Some(junk(&mut rng, 6)),
            count: [None, Some(0), Some(5), Some(i64::MAX)][rng.below(4)],
        };
        let sender = if rng.below(2) == 0 {
            None
        } else {
            Some(player())
        };
        let r = run_as(&f, sender, action, args);
        assert!(r.lines.len() <= 40, "{action:?}: {}", r.lines.len());
        assert!(matches!(r.code, 0 | 1));
        for line in &r.lines {
            assert!(line.chars().count() < 1500, "{action:?}: {}", line.len());
            assert!(!line.chars().any(|c| c.is_control()), "{line:?}");
            assert!(!line.contains('\u{a7}'));
        }
    }
}

#[test]
fn escaping_holds_for_random_arguments() {
    let mut rng = Rng(42);
    let f = Fake::new();
    for _ in 0..1000 {
        let text = junk(&mut rng, 8);
        let r = run(
            &f,
            Action::SettingGet,
            Args {
                setting: Some(text),
                ..a()
            },
        );
        for line in &r.lines {
            // Every `<` of user text is escaped: what is left unescaped is a tag of the template.
            let mut rest = line.as_str();
            let mut seen = 0;
            while let Some(i) = rest.find('<') {
                let escaped = rest[..i].ends_with('\\');
                let known = [
                    "<red>", "</red>", "<white>", "</white>", "<gray>", "</gray>",
                ]
                .iter()
                .any(|t| rest[i..].starts_with(t));
                assert!(escaped || known, "unescaped markup in {line:?}");
                seen += 1;
                rest = &rest[i + 1..];
            }
            assert!(seen > 0);
        }
    }
}

#[test]
fn lang_slot_counts_match_the_arguments_each_handler_passes() {
    let expect = [
        (Msg::GroupOverrideSet, 3),
        (Msg::GroupCreated, 2),
        (Msg::PageFooter, 3),
        (Msg::InfoState, 3),
        (Msg::InfoRuntime, 3),
        (Msg::InfoPlaceholdersOn, 1),
        (Msg::InfoPlaceholdersOff, 0),
        (Msg::GroupLine, 4),
        (Msg::PresetLine, 3),
        (Msg::HelpLine, 2),
        (Msg::BadValue, 2),
        (Msg::HelpTitle, 0),
    ];
    for (m, n) in expect {
        assert_eq!(crate::lang::slots(template(Lang::En, m)), n, "{m:?}");
        assert_eq!(crate::lang::slots(template(Lang::De, m)), n, "{m:?}");
    }
}

#[test]
fn templates_have_balanced_tags_and_no_bare_angle_brackets() {
    for &m in Msg::ALL {
        for lang in [Lang::En, Lang::De] {
            let t = template(lang, m);
            let mut stack: Vec<&str> = Vec::new();
            let mut rest = t;
            while let Some(i) = rest.find('<') {
                let j = rest[i..]
                    .find('>')
                    .unwrap_or_else(|| panic!("{m:?}: unclosed < in {t}"));
                let tag = &rest[i + 1..i + j];
                if let Some(close) = tag.strip_prefix('/') {
                    assert_eq!(stack.pop(), Some(close), "{m:?}: {t}");
                } else {
                    stack.push(tag);
                }
                rest = &rest[i + j + 1..];
            }
            assert!(stack.is_empty(), "{m:?}: unclosed tags in {t}");
        }
    }
}

#[test]
fn german_messages_are_really_translated() {
    let same = [
        Msg::SettingValue,
        Msg::Failed,
        Msg::ListEntry,
        Msg::InfoTitle,
        Msg::ReloadError,
        Msg::HelpLine,
    ];
    for &m in Msg::ALL {
        if !same.contains(&m) {
            assert_ne!(
                template(Lang::En, m),
                template(Lang::De, m),
                "{m:?} is not translated"
            );
        }
    }
}

#[test]
fn the_tree_builds() {
    let _ = root::<Fake>("veinminer");
    let _ = root::<Fake>("vm");
}

// ---- hidden `debug` diagnostics ----

fn debug_args() -> Args {
    Args {
        players: vec![player()],
        x: Some(-12),
        y: Some(-60),
        z: Some(300),
        item: s("diamond_pickaxe"),
        ..a()
    }
}

#[test]
fn coordinates_are_integers_including_negative() {
    assert_eq!(
        parse_coords(Some(-12), Some(-60), Some(300)),
        Ok((-12, -60, 300))
    );
    assert_eq!(
        parse_coords(Some(-30_000_000), Some(2048), Some(30_000_000)),
        Ok((-30_000_000, 2048, 30_000_000))
    );
    for bad in [
        (None, Some(1), Some(1)),
        (Some(1), None, Some(1)),
        (Some(1), Some(1), None),
        (Some(30_000_001), Some(0), Some(0)),
        (Some(0), Some(2049), Some(0)),
        (Some(0), Some(-2049), Some(0)),
        (Some(0), Some(0), Some(i64::MIN)),
        (Some(i64::MAX), Some(0), Some(0)),
    ] {
        assert_eq!(parse_coords(bad.0, bad.1, bad.2), Err(BadInput), "{bad:?}");
    }
}

#[test]
fn hold_arguments_are_checked() {
    assert_eq!(
        parse_hold(Some("Diamond_Pickaxe"), None),
        Ok(("minecraft:diamond_pickaxe".to_owned(), 1))
    );
    assert_eq!(
        parse_hold(Some("minecraft:stone"), Some(64)),
        Ok(("minecraft:stone".to_owned(), 64))
    );
    for (item, count) in [
        (None, None),
        (Some(""), None),
        (Some("#minecraft:logs"), None),
        (Some("stone[x=1]"), None),
        (Some("stone"), Some(0)),
        (Some("stone"), Some(65)),
        (Some("stone"), Some(-1)),
    ] {
        assert_eq!(parse_hold(item, count), Err(BadInput), "{item:?} {count:?}");
    }
}

#[test]
fn reach_and_refusals() {
    assert!(within_reach((0.5, 64.0, 0.5), (3, 64, -2), DEBUG_MAX_REACH));
    assert!(!within_reach((0.0, 0.0, 0.0), (200, 0, 0), DEBUG_MAX_REACH));
    assert!(within_reach((0.0, 0.0, 0.0), (-128, 0, 0), DEBUG_MAX_REACH));
    assert_eq!(refuse_reason(true, true, true), None);
    assert_eq!(
        refuse_reason(false, false, false),
        Some("the player is not online")
    );
    assert_eq!(
        refuse_reason(true, false, false),
        Some("the position is too far from the player")
    );
    assert_eq!(
        refuse_reason(true, true, false),
        Some("the position is not loaded")
    );
}

#[test]
fn debug_needs_its_node_and_never_calls_without_it() {
    let f = Fake::new();
    for action in [
        Action::DebugBreak,
        Action::DebugVein,
        Action::DebugHold,
        Action::DebugState,
    ] {
        assert_eq!(action.node(), "soulshale-veinminer.debug");
        let r = run_perm(
            &f,
            Some(player()),
            &|n| n != action.node(),
            action,
            debug_args(),
        );
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("soulshale-veinminer.debug"));
    }
    assert!(f.calls().is_empty());
}

#[test]
fn debug_is_not_in_help() {
    assert!(HELP.iter().all(|e| !e.usage.contains("debug")));
    let f = Fake::new();
    let r = run_perm(&f, Some(player()), &|_| true, Action::Help, a());
    assert!(r.lines.iter().all(|l| !l.contains("debug")));
}

#[test]
fn debug_requests_reach_the_control_with_the_parsed_arguments() {
    let f = Fake::new();
    let allow = |_: &str| true;
    for action in [
        Action::DebugBreak,
        Action::DebugVein,
        Action::DebugHold,
        Action::DebugState,
    ] {
        let r = run_perm(&f, Some(player()), &allow, action, debug_args());
        assert_eq!(r.code, 1, "{action:?}");
    }
    let calls = f.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls[0].contains("Break") && calls[0].contains("pos: (-12, -60, 300)"));
    assert!(calls[1].contains("Vein"));
    assert!(calls[2].contains("minecraft:diamond_pickaxe") && calls[2].contains("count: 1"));
    assert!(calls[3].contains("State"));
}

#[test]
fn debug_refuses_an_offline_player_and_bad_input_without_calling() {
    let f = Fake::new();
    let allow = |_: &str| true;
    let offline = Args {
        players: vec![],
        player_text: s("<red>nobody"),
        ..debug_args()
    };
    for action in [Action::DebugBreak, Action::DebugState] {
        let r = run_perm(&f, None, &allow, action, offline.clone());
        assert_eq!(r.code, 0);
        assert!(r.lines[0].contains("\\<red>"), "{:?}", r.lines);
    }
    let bad_pos = Args {
        x: Some(i64::MAX),
        ..debug_args()
    };
    assert_eq!(
        run_perm(&f, None, &allow, Action::DebugVein, bad_pos).code,
        0
    );
    let bad_item = Args {
        item: s("#tag"),
        ..debug_args()
    };
    assert_eq!(
        run_perm(&f, None, &allow, Action::DebugHold, bad_item).code,
        0
    );
    assert!(f.calls().is_empty());
}

#[test]
fn debug_refusal_from_the_control_is_reported() {
    let f = Fake::new();
    f.fail_with("the position is not loaded");
    let r = run_perm(&f, None, &|_| true, Action::DebugBreak, debug_args());
    assert_eq!(r.code, 0);
    assert!(r.lines[0].contains("not loaded"));
}

#[test]
fn the_default_control_has_no_diagnostics() {
    struct Bare;
    impl Control for Bare {
        fn reload(&self) -> Result<ReloadReport, Vec<String>> {
            unreachable!()
        }
        fn info(&self) -> Info {
            unreachable!()
        }
        fn toggle_enabled(&self) -> bool {
            unreachable!()
        }
        fn set_player_enabled(&self, _: Uuid, _: bool) {}
        fn player_enabled(&self, _: Uuid) -> bool {
            true
        }
        fn set_preview(&self, _: Uuid, _: bool) {}
        fn setting(&self, _: Layer, _: &str) -> Option<String> {
            None
        }
        fn set_setting(&self, _: Layer, _: &str, _: &str) -> Result<String, SettingError> {
            unreachable!()
        }
        fn set_allow_client_groups(&self, _: bool) {}
        fn set_enchant_max_level(&self, _: u32) -> Result<(), String> {
            Ok(())
        }
        fn blocks(&self) -> Vec<String> {
            vec![]
        }
        fn add_block(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn remove_block(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn groups(&self) -> Vec<Group> {
            vec![]
        }
        fn group(&self, _: &str) -> Option<Group> {
            None
        }
        fn create_group(&self, _: &str, _: &[String]) -> Result<(), String> {
            Ok(())
        }
        fn delete_group(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn group_add(&self, _: &str, _: GroupList, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn group_remove(&self, _: &str, _: GroupList, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn group_override(&self, _: &str, _: &str, _: Option<&str>) -> Result<(), SettingError> {
            Ok(())
        }
        fn presets(&self) -> Vec<Preset> {
            vec![]
        }
        fn apply_preset(&self, _: &str) -> Result<Vec<String>, String> {
            Ok(vec![])
        }
        fn enchant_give(&self, _: Uuid, _: u32) -> Result<(), String> {
            Ok(())
        }
        fn enchant_remove(&self, _: Uuid) -> Result<(), String> {
            Ok(())
        }
        fn explain(&self, _: &str, _: Option<&str>) -> Option<Resolved> {
            None
        }
        fn suggest_blocks(&self) -> Vec<String> {
            vec![]
        }
        fn suggest_items(&self) -> Vec<String> {
            vec![]
        }
        fn language(&self) -> String {
            "en".to_owned()
        }
    }
    assert!(
        Bare.debug(DebugReq::State { player: player() }, None)
            .is_err()
    );
}
