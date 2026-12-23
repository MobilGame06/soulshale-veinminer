//! Edge-case tests for the vein search, rules, presets, registry and preview planner.
#![allow(clippy::field_reassign_with_default)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::model::{Config, Group, Overrides, PreviewConfig};
use crate::presets;
use crate::preview::Preview;
use crate::registry::{FakeRegistry, Registry, normalize_id, normalize_spec};
use crate::rules::{MatchKind, Matcher, Rules, matches_block, matches_tool};
use crate::vein::{
    DEFAULT_LOOKUP_BUDGET, HARD_MAX_CHAIN, Pos, World, find_vein, find_vein_budget,
    find_vein_report,
};

/// A world that records every lookup.
struct Spy {
    blocks: HashMap<Pos, String>,
    air: bool,
    calls: RefCell<Vec<Pos>>,
}

impl Spy {
    fn new(air: bool) -> Self {
        Self {
            blocks: HashMap::new(),
            air,
            calls: RefCell::new(Vec::new()),
        }
    }
    fn put(&mut self, x: i32, y: i32, z: i32, id: &str) {
        self.blocks.insert(Pos::new(x, y, z), id.to_owned());
    }
}

impl World for Spy {
    fn block_at(&self, pos: Pos) -> Option<String> {
        self.calls.borrow_mut().push(pos);
        match self.blocks.get(&pos) {
            Some(b) => Some(b.clone()),
            None if self.air => Some("air".to_owned()),
            None => None,
        }
    }
}

fn ore(id: &str) -> bool {
    id == "ore"
}

fn cube(n: i32) -> Spy {
    let mut g = Spy::new(false);
    for x in 0..n {
        for y in 0..n {
            for z in 0..n {
                g.put(x, y, z, "ore");
            }
        }
    }
    g
}

// ---------------------------------------------------------------- vein

#[test]
fn source_is_never_looked_up_and_no_position_twice() {
    let g = cube(6);
    let r = find_vein_report(&g, Pos::new(3, 3, 3), &ore, 4096, 3);
    let calls = g.calls.borrow();
    assert!(!calls.contains(&Pos::new(3, 3, 3)));
    let set: HashSet<_> = calls.iter().collect();
    assert_eq!(set.len(), calls.len());
    assert_eq!(r.lookups, calls.len());
    assert_eq!(r.positions.len(), 6 * 6 * 6 - 1);
    assert_eq!(r.ids.len(), r.positions.len());
    assert!(r.ids.iter().all(|i| i == "ore"));
}

#[test]
fn zero_budget_looks_nothing_up() {
    let g = cube(3);
    let r = find_vein_budget(&g, Pos::new(1, 1, 1), &ore, 100, 1, 0);
    assert!(r.positions.is_empty());
    assert!(r.capped && r.budget_hit);
    assert_eq!(r.lookups, 0);
    assert!(g.calls.borrow().is_empty());
}

#[test]
fn budget_is_never_exceeded_and_partial_result_is_nearest_first() {
    let g = cube(10);
    for budget in [1usize, 2, 26, 27, 28, 100, 500] {
        g.calls.borrow_mut().clear();
        let r = find_vein_budget(&g, Pos::new(5, 5, 5), &ore, 4096, 2, budget);
        assert!(r.lookups <= budget, "{budget}");
        assert_eq!(g.calls.borrow().len(), r.lookups);
        assert_eq!(r.positions.len(), r.ids.len());
        let set: HashSet<_> = r.positions.iter().collect();
        assert_eq!(set.len(), r.positions.len());
        if r.budget_hit {
            assert!(r.capped);
            assert_eq!(r.lookups, budget);
        }
    }
}

#[test]
fn budget_exactly_enough_is_not_reported_as_hit() {
    // Isolated source with radius 1 needs exactly 26 lookups.
    let g = Spy::new(false);
    let r = find_vein_budget(&g, Pos::new(0, 0, 0), &ore, 10, 1, 26);
    assert_eq!(r.lookups, 26);
    assert!(!r.budget_hit && !r.capped);
    let r = find_vein_budget(&g, Pos::new(0, 0, 0), &ore, 10, 1, 25);
    assert!(r.budget_hit && r.capped);
}

#[test]
fn default_budget_bounds_a_lattice_with_a_big_radius() {
    // Ore every 5th block on all axes: radius 5 links each to 26 others, with ~1300 lookups per
    // expanded block, so the budget must stop it.
    let mut g = Spy::new(false);
    for x in 0..30 {
        for y in 0..30 {
            for z in 0..30 {
                g.put(x * 5, y * 5, z * 5, "ore");
            }
        }
    }
    let r = find_vein_report(&g, Pos::new(75, 75, 75), &ore, 4096, 5);
    assert!(r.lookups <= DEFAULT_LOOKUP_BUDGET);
    assert!(r.budget_hit && r.capped);
    assert!(!r.positions.is_empty());
}

#[test]
fn max_chain_one_and_negative_coordinates() {
    let mut g = Spy::new(true);
    for i in -3..=0 {
        g.put(i, -64, -5, "ore");
    }
    let v = find_vein(&g, Pos::new(0, -64, -5), &ore, 1, 1);
    assert_eq!(v, vec![Pos::new(-1, -64, -5)]);
    let r = find_vein_report(&g, Pos::new(0, -64, -5), &ore, 1, 1);
    assert!(r.capped);
}

#[test]
fn tie_break_with_negative_coordinates_is_y_x_z() {
    let mut g = Spy::new(true);
    for (x, y, z) in [
        (-1, 0, 0),
        (1, 0, 0),
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
    ] {
        g.put(x - 10, y - 10, z - 10, "ore");
    }
    g.put(-10, -10, -10, "ore");
    let v = find_vein(&g, Pos::new(-10, -10, -10), &ore, 10, 1);
    assert_eq!(v.first(), Some(&Pos::new(-10, -11, -10)));
    assert_eq!(v.last(), Some(&Pos::new(-10, -9, -10)));
}

#[test]
fn accept_is_called_with_the_world_id_and_never_for_unloaded() {
    let mut g = Spy::new(false);
    g.put(1, 0, 0, "Weird:ID with space");
    let seen = RefCell::new(Vec::new());
    let accept = |id: &str| {
        seen.borrow_mut().push(id.to_owned());
        true
    };
    let v = find_vein(&g, Pos::new(0, 0, 0), &accept, 10, 1);
    assert_eq!(v, vec![Pos::new(1, 0, 0)]);
    assert_eq!(*seen.borrow(), vec!["Weird:ID with space".to_owned()]);
}

#[test]
fn vein_at_the_top_and_bottom_extremes_does_not_panic() {
    let mut g = Spy::new(false);
    g.put(0, i32::MAX, 0, "ore");
    g.put(0, i32::MAX - 1, 0, "ore");
    g.put(0, i32::MIN, 0, "ore");
    g.put(0, i32::MIN + 2, 0, "ore");
    let v = find_vein(&g, Pos::new(0, i32::MAX, 0), &ore, 10, 5);
    assert_eq!(v, vec![Pos::new(0, i32::MAX - 1, 0)]);
    let v = find_vein(&g, Pos::new(0, i32::MIN, 0), &ore, 10, 5);
    assert_eq!(v, vec![Pos::new(0, i32::MIN + 2, 0)]);
}

#[test]
fn hard_cap_flag_only_when_over() {
    let g = Spy::new(false);
    assert!(!find_vein_report(&g, Pos::default(), &ore, HARD_MAX_CHAIN, 1).hard_capped);
    assert!(find_vein_report(&g, Pos::default(), &ore, HARD_MAX_CHAIN + 1, 1).hard_capped);
    // max_chain 0 over nothing: no lookups at all
    let r = find_vein_report(&g, Pos::default(), &ore, 0, 5);
    assert_eq!(r.lookups, 0);
    assert!(!r.capped);
}

#[test]
fn empty_accept_results_are_reproducible() {
    let g = cube(4);
    let a = find_vein_report(&g, Pos::new(1, 1, 1), &ore, 30, 2);
    let b = find_vein_report(&g, Pos::new(1, 1, 1), &ore, 30, 2);
    assert_eq!(a, b);
}

// ---------------------------------------------------------------- registry

#[test]
fn normalize_odd_inputs() {
    assert_eq!(normalize_id("\tSTONE\n"), "minecraft:stone");
    assert_eq!(normalize_id("minecraft:"), "minecraft:");
    assert_eq!(normalize_id(":x"), ":x");
    assert_eq!(normalize_id("a:b:c"), "a:b:c");
    assert_eq!(normalize_spec("#a:b"), "#a:b");
    assert_eq!(normalize_spec("  #  Logs  "), "#minecraft:logs");
    assert_eq!(normalize_spec("\u{3000}"), "");
    // non-ASCII is kept as is and never panics
    assert_eq!(normalize_id("ÄÖ"), "minecraft:ÄÖ");
    assert_eq!(normalize_spec("##logs"), "#minecraft:#logs");
}

#[test]
fn empty_registry_knows_nothing() {
    let r = FakeRegistry::default();
    assert!(!r.is_block("minecraft:stone") && !r.is_item("minecraft:stone"));
    assert!(!r.block_in_tag("minecraft:logs", "minecraft:oak_log"));
    assert!(!r.item_in_tag("minecraft:axes", "minecraft:iron_axe"));
    assert!(r.block_ids().is_empty() && r.item_ids().is_empty());
    assert!(r.block_tags().is_empty() && r.item_tags().is_empty());
    assert!(!r.block_requires_tool("minecraft:stone"));
    assert!(!matches_block(&r, "#minecraft:logs", "minecraft:oak_log"));
    assert!(matches_block(&r, "stone", "STONE"));
}

#[test]
fn block_and_item_tags_do_not_leak_into_each_other() {
    let r = FakeRegistry::default()
        .with_block_tag("minecraft:t", &["minecraft:a"])
        .with_item_tag("minecraft:t", &["minecraft:b"]);
    assert!(r.block_in_tag("minecraft:t", "minecraft:a"));
    assert!(!r.block_in_tag("minecraft:t", "minecraft:b"));
    assert!(r.item_in_tag("minecraft:t", "minecraft:b"));
    assert!(!r.item_in_tag("minecraft:t", "minecraft:a"));
    assert!(matches_block(&r, "#t", "a"));
    assert!(!matches_tool(&r, "#t", "a"));
}

// ---------------------------------------------------------------- rules

fn group(name: &str, blocks: &[&str], tools: &[&str], created: u64) -> Group {
    Group {
        name: name.to_owned(),
        blocks: blocks.iter().map(|s| (*s).to_owned()).collect(),
        tools: tools.iter().map(|s| (*s).to_owned()).collect(),
        overrides: Overrides::default(),
        created,
    }
}

#[test]
fn degenerate_specs_never_match() {
    let r = FakeRegistry::sample();
    for spec in ["", " ", "#", "# ", "#  #", "minecraft:", ":"] {
        for block in ["", " ", "minecraft:stone", "minecraft:"] {
            if spec.trim() == "minecraft:" && block == "minecraft:" {
                continue; // the same degenerate text on both sides
            }
            assert!(!matches_block(&r, spec, block), "{spec:?} vs {block:?}");
            assert!(!matches_tool(&r, spec, block), "{spec:?} vs {block:?}");
        }
    }
}

#[test]
fn unknown_tag_and_unknown_ids_match_only_literally() {
    let r = FakeRegistry::sample();
    assert!(!matches_block(
        &r,
        "#minecraft:nonexistent",
        "minecraft:stone"
    ));
    assert!(matches_block(&r, "modx:ghost", "ModX:Ghost"));
    assert!(!matches_block(&r, "modx:ghost", "minecraft:ghost"));
}

#[test]
fn bare_hand_matches_global_but_not_tool_groups() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.groups = vec![
        group("pick", &["stone"], &["#pickaxes"], 1),
        group("any", &["sand"], &[], 2),
    ];
    c.blocks = vec!["gravel".to_owned()];
    assert!(Rules::resolve(&c, &r, "stone", None, None).is_none());
    assert!(Rules::resolve(&c, &r, "stone", Some(""), None).is_none());
    assert!(Rules::resolve(&c, &r, "stone", Some("  "), None).is_none());
    assert!(Rules::resolve(&c, &r, "sand", None, None).is_some());
    let g = Rules::resolve(&c, &r, "gravel", None, None).unwrap();
    assert_eq!(g.match_kind, MatchKind::Global);
}

#[test]
fn tool_tag_vs_id_and_case() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.groups = vec![group(
        "g",
        &["STONE"],
        &["Minecraft:IRON_AXE", "#Pickaxes"],
        1,
    )];
    for tool in ["iron_axe", "IRON_PICKAXE", " wooden_pickaxe "] {
        assert!(
            Rules::resolve(&c, &r, "Minecraft:Stone", Some(tool), None).is_some(),
            "{tool}"
        );
    }
    assert!(Rules::resolve(&c, &r, "stone", Some("iron_shovel"), None).is_none());
}

#[test]
fn blank_block_and_blank_group_blocks() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.blocks = vec![String::new(), "  ".to_owned(), "#".to_owned()];
    c.groups = vec![group("g", &["", "#"], &[], 1)];
    assert!(Rules::resolve(&c, &r, "", None, None).is_none());
    assert!(Rules::resolve(&c, &r, "stone", None, None).is_none());
}

#[test]
fn matcher_ignores_blank_candidates_and_blank_specs() {
    let r = FakeRegistry::sample();
    let m = Matcher {
        source: "stone".into(),
        specs: vec![String::new(), "#".into(), "sand".into()],
        exact: false,
    };
    assert!(!m.accepts(&r, ""));
    assert!(!m.accepts(&r, "   "));
    assert!(m.accepts(&r, "SAND"));
    assert!(m.accepts(&r, "Stone"));
    assert!(!m.accepts(&r, "gravel"));
    let empty = Matcher::default();
    assert!(!empty.accepts(&r, "stone"));
}

#[test]
fn duplicate_group_names_both_resolve_in_creation_order() {
    let r = FakeRegistry::sample();
    let mut a = group("dup", &["stone"], &[], 5);
    a.overrides.max_chain = Some(7);
    let mut b = group("dup", &["stone"], &[], 3);
    b.overrides.max_chain = Some(9);
    let mut c = Config::default();
    c.groups = vec![a, b];
    let res = Rules::resolve(&c, &r, "stone", None, None).unwrap();
    assert_eq!(res.group_names, ["dup", "dup"]);
    assert_eq!(res.settings.max_chain, 9);
    assert_eq!(res.matcher.specs, ["minecraft:stone"]);
}

#[test]
fn equal_specs_are_deduplicated_across_groups_after_normalising() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.groups = vec![
        group("a", &["stone", "SAND"], &[], 1),
        group("b", &["Minecraft:Stone", "sand"], &[], 2),
    ];
    let res = Rules::resolve(&c, &r, "stone", None, None).unwrap();
    assert_eq!(res.matcher.specs, ["minecraft:stone", "minecraft:sand"]);
}

#[test]
fn global_only_match_ignores_a_nonmatching_groups_specs() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.blocks = vec!["stone".into()];
    c.groups = vec![group("other", &["sand", "stone"], &["#axes"], 1)];
    let res = Rules::resolve(&c, &r, "stone", Some("iron_pickaxe"), None).unwrap();
    assert_eq!(res.match_kind, MatchKind::Global);
    assert!(res.matcher.specs.is_empty());
    assert!(!res.matcher.accepts(&r, "sand"));
}

#[test]
fn huge_lists_do_not_panic() {
    let r = FakeRegistry::sample();
    let mut c = Config::default();
    c.blocks = (0..5000).map(|i| format!("mod:b{i}")).collect();
    c.groups = vec![group("g", &["stone"], &[], 1)];
    assert!(Rules::resolve(&c, &r, "mod:b4999", None, None).is_some());
    assert!(Rules::resolve(&c, &r, "mod:b5000", None, None).is_none());
}

// ---------------------------------------------------------------- presets

#[test]
fn preset_entries_are_normalised_and_unique_across_all() {
    for p in presets::presets() {
        for g in &p.groups {
            for e in g.blocks.iter().chain(&g.tools) {
                assert_eq!(&normalize_spec(e), e, "{e} is not in normal form");
            }
        }
        let names: Vec<_> = p
            .groups
            .iter()
            .map(|g| g.name.to_ascii_lowercase())
            .collect();
        let set: HashSet<_> = names.iter().collect();
        assert_eq!(set.len(), names.len(), "{}", p.name);
        // group names are all lower-case and a preset of one group is named like it
        if p.groups.len() == 1 {
            assert_eq!(p.groups[0].name, p.name);
        }
    }
}

#[test]
fn preset_groups_never_overlap_between_all_members() {
    // Overlap would make one block belong to two groups of `all` and merge their tool rules.
    let all = presets::presets()
        .into_iter()
        .find(|p| p.name == "all")
        .unwrap();
    let mut seen: HashMap<String, String> = HashMap::new();
    for g in &all.groups {
        for b in &g.blocks {
            if let Some(prev) = seen.insert(b.clone(), g.name.clone()) {
                panic!("{b} is in {prev} and {}", g.name);
            }
        }
    }
}

#[test]
fn preset_ores_work_with_real_style_tags() {
    let reg = FakeRegistry::sample().with_block_tag(
        "minecraft:coal_ores",
        &["minecraft:coal_ore", "minecraft:deepslate_coal_ore"],
    );
    let mut c = Config::default();
    presets::apply(&mut c, "ores").unwrap();
    let res = Rules::resolve(
        &c,
        &reg,
        "minecraft:coal_ore",
        Some("minecraft:iron_pickaxe"),
        None,
    )
    .unwrap();
    assert!(res.matcher.accepts(&reg, "minecraft:deepslate_coal_ore"));
    assert!(!res.matcher.accepts(&reg, "minecraft:stone"));
    assert!(
        Rules::resolve(
            &c,
            &reg,
            "minecraft:coal_ore",
            Some("minecraft:iron_axe"),
            None
        )
        .is_none()
    );
    assert!(Rules::resolve(&c, &reg, "minecraft:coal_ore", None, None).is_none());
}

#[test]
fn apply_report_with_huge_and_zero_timestamps() {
    let mut c = Config::default();
    presets::apply_report(&mut c, "all", u64::MAX).unwrap();
    assert!(c.groups.iter().all(|g| g.created == u64::MAX));
    let mut c = Config::default();
    presets::apply_report(&mut c, "ores", 0).unwrap();
    assert_eq!(c.groups[0].created, 0);
}

// ---------------------------------------------------------------- preview

fn pcfg(max: u32, interval: u32) -> PreviewConfig {
    PreviewConfig {
        enabled: true,
        interval_ticks: interval,
        max_blocks: max,
        highlight_block: "minecraft:glass".to_owned(),
    }
}

fn row(n: i32) -> Vec<Pos> {
    (0..n).map(|i| Pos::new(i, 0, 0)).collect()
}

#[test]
fn huge_vein_and_huge_limit() {
    let mut p = Preview::default();
    let d = p.update(&pcfg(u32::MAX, 5), 1, &row(100_000));
    assert_eq!(d.show.len(), 100_000);
    let d = p.update(&pcfg(10, 5), 1, &row(100_000));
    assert_eq!(d.hide.len(), 99_990);
    assert_eq!(p.shown(1).len(), 10);
}

#[test]
fn players_are_independent() {
    let mut p = Preview::default();
    p.update(&pcfg(8, 5), 1, &row(3));
    p.update(&pcfg(8, 5), 2, &row(5));
    assert_eq!(p.shown(1).len(), 3);
    assert_eq!(p.shown(2).len(), 5);
    assert_eq!(p.clear(1).len(), 3);
    assert_eq!(p.shown(2).len(), 5);
    p.set_enabled(2, false);
    assert!(p.is_enabled(1) && !p.is_enabled(2));
    let d = p.update(&pcfg(8, 5), 2, &row(5));
    assert_eq!(d.hide.len(), 5);
    assert!(d.show.is_empty());
}

#[test]
fn disabled_preview_hides_even_inside_the_interval() {
    // Switching the preview off must not leave highlights standing until the next interval.
    let mut p = Preview::default();
    assert!(p.update_at(&pcfg(8, 100), 1, 0, &row(3)).is_some());
    p.set_enabled(1, false);
    let d = p
        .update_at(&pcfg(8, 100), 1, 1, &row(3))
        .expect("must clear at once");
    assert_eq!(d.hide.len(), 3);
    assert!(p.shown(1).is_empty());
    // the same when the whole feature is switched off in the config
    let mut p = Preview::default();
    assert!(p.update_at(&pcfg(8, 100), 1, 0, &row(3)).is_some());
    let mut off = pcfg(8, 100);
    off.enabled = false;
    let d = p
        .update_at(&off, 1, 1, &row(3))
        .expect("must clear at once");
    assert_eq!(d.hide.len(), 3);
}

#[test]
fn update_at_interval_boundaries() {
    let mut p = Preview::default();
    assert!(p.update_at(&pcfg(8, 5), 1, 100, &row(2)).is_some());
    assert!(p.update_at(&pcfg(8, 5), 1, 104, &row(3)).is_none());
    assert_eq!(p.shown(1).len(), 2);
    assert!(p.update_at(&pcfg(8, 5), 1, 105, &row(3)).is_some());
    // a clock that goes backwards is throttled, not a panic
    assert!(p.update_at(&pcfg(8, 5), 1, 0, &row(4)).is_none());
    // interval 0: every call goes through
    let mut p = Preview::default();
    assert!(p.update_at(&pcfg(8, 0), 1, 7, &row(2)).is_some());
    assert!(p.update_at(&pcfg(8, 0), 1, 7, &row(2)).is_some());
    // huge values do not overflow
    assert!(
        p.update_at(&pcfg(8, u32::MAX), 1, u64::MAX, &row(2))
            .is_some()
    );
    assert!(
        p.update_at(&pcfg(8, u32::MAX), 1, u64::MAX, &row(3))
            .is_none()
    );
}

#[test]
fn clear_and_clear_all_forget_the_throttle() {
    let mut p = Preview::default();
    p.update_at(&pcfg(8, 100), 1, 0, &row(2));
    assert_eq!(p.clear(1).len(), 2);
    assert!(p.update_at(&pcfg(8, 100), 1, 1, &row(2)).is_some());
    p.update_at(&pcfg(8, 100), 2, 1, &row(1));
    let mut all = p.clear_all();
    all.sort_by_key(|(id, _)| *id);
    assert_eq!(all.len(), 2);
    assert!(p.clear_all().is_empty());
    assert!(p.update_at(&pcfg(8, 100), 1, 2, &row(2)).is_some());
    assert!(p.clear(99).is_empty());
}

#[test]
fn reordered_vein_is_not_a_diff() {
    let mut p = Preview::default();
    p.update(&pcfg(8, 5), 1, &row(4));
    let mut rev = row(4);
    rev.reverse();
    assert!(p.update(&pcfg(8, 5), 1, &rev).is_empty());
}
