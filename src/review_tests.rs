//! Regression tests for the findings of the adversarial review (tool tiers, bare-hand jobs,
//! merged drops, re-validation, bounded searches, persisted switches, hostile client text ...).
//! They only use the public API, so they double as a check of what the wiring relies on.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use soulshale_plugin::abi::Uuid;

use crate::control::Control;
use crate::decide::{
    SEARCH_CACHE_MAX, SearchCache, ToolRules, tool_is_correct, tool_is_correct_with,
};
use crate::engine::{
    BreakOutcome, DropItem, Engine, GameMode, Host, MAX_BAG_KINDS, PlayerId, StartRefusal,
    StartSpec, StopReason, TargetCheck, Tool,
};
use crate::model::{Config, EngineConfig, PluginConfig, Settings};
use crate::plugin::{
    Effects, JobInfo, MAX_LOCALE_CHARS, STUCK_TICKS, Veinminer, language_of_locale, sanitize_locale,
};
use crate::registry::{FakeRegistry, Registry};
use crate::store::{self, Toggles};
use crate::vein::{DEFAULT_LOOKUP_BUDGET, Pos, World, find_vein_budget, find_vein_report};

// ---------------------------------------------------------------------------------------------
// Tool tiers (I-2)
// ---------------------------------------------------------------------------------------------

const WOODEN_RULES: &str = "{rules:[{blocks:\"#minecraft:incorrect_for_wooden_tool\",correct_for_drops:false},{blocks:\"#minecraft:mineable/pickaxe\",correct_for_drops:true,speed:2.0f}],default_mining_speed:1.0f,damage_per_block:1}";
const IRON_RULES: &str = "{rules:[{blocks:\"#minecraft:incorrect_for_iron_tool\",correct_for_drops:false},{blocks:\"#minecraft:mineable/pickaxe\",correct_for_drops:true,speed:6.0f}],default_mining_speed:1.0f,damage_per_block:1}";
const STONE_RULES: &str = "{rules:[{blocks:\"#minecraft:incorrect_for_stone_tool\",correct_for_drops:false},{blocks:\"#minecraft:mineable/pickaxe\",correct_for_drops:true,speed:4.0f}],default_mining_speed:1.0f,damage_per_block:1}";

fn tiers() -> FakeRegistry {
    FakeRegistry::default()
        .with_requires_tool(&[
            "minecraft:stone",
            "minecraft:coal_ore",
            "minecraft:iron_ore",
            "minecraft:diamond_ore",
        ])
        .with_block("minecraft:dirt")
        .with_block("minecraft:oak_log")
        .with_block_tag(
            "minecraft:mineable/pickaxe",
            &[
                "minecraft:stone",
                "minecraft:coal_ore",
                "minecraft:iron_ore",
                "minecraft:diamond_ore",
            ],
        )
        .with_block_tag("minecraft:mineable/shovel", &["minecraft:dirt"])
        .with_block_tag("minecraft:mineable/axe", &["minecraft:oak_log"])
        .with_block_tag("minecraft:needs_stone_tool", &["minecraft:iron_ore"])
        .with_block_tag("minecraft:needs_iron_tool", &["minecraft:diamond_ore"])
        .with_block_tag(
            "minecraft:incorrect_for_wooden_tool",
            &["minecraft:iron_ore", "minecraft:diamond_ore"],
        )
        .with_block_tag(
            "minecraft:incorrect_for_stone_tool",
            &["minecraft:diamond_ore"],
        )
        .with_item_tag(
            "minecraft:pickaxes",
            &[
                "minecraft:wooden_pickaxe",
                "minecraft:stone_pickaxe",
                "minecraft:iron_pickaxe",
                "minecraft:diamond_pickaxe",
                "mod:ruby_pickaxe",
            ],
        )
        .with_item_tag("minecraft:axes", &["minecraft:iron_axe"])
}

fn correct(r: &FakeRegistry, block: &str, tool: Option<&str>, rules: Option<&str>) -> bool {
    let parsed = rules.and_then(ToolRules::parse);
    tool_is_correct_with(
        r,
        block,
        tool,
        r.block_requires_tool(block),
        parsed.as_ref(),
    )
}

#[test]
fn wooden_pickaxe_is_wrong_for_diamond_ore_by_the_tool_rules() {
    let r = tiers();
    let t = Some("minecraft:wooden_pickaxe");
    assert!(!correct(&r, "minecraft:diamond_ore", t, Some(WOODEN_RULES)));
    assert!(!correct(&r, "minecraft:iron_ore", t, Some(WOODEN_RULES)));
    assert!(correct(&r, "minecraft:stone", t, Some(WOODEN_RULES)));
    assert!(correct(&r, "minecraft:coal_ore", t, Some(WOODEN_RULES)));
}

#[test]
fn wooden_pickaxe_is_wrong_for_diamond_ore_by_the_tier_tags() {
    let r = tiers();
    let t = Some("minecraft:wooden_pickaxe");
    assert!(!correct(&r, "minecraft:diamond_ore", t, None));
    assert!(!correct(&r, "minecraft:iron_ore", t, None));
    assert!(correct(&r, "minecraft:stone", t, None));
}

#[test]
fn stone_pickaxe_mines_iron_but_not_diamond() {
    let r = tiers();
    let t = Some("minecraft:stone_pickaxe");
    for rules in [Some(STONE_RULES), None] {
        assert!(correct(&r, "minecraft:iron_ore", t, rules));
        assert!(!correct(&r, "minecraft:diamond_ore", t, rules));
    }
}

#[test]
fn iron_pickaxe_mines_diamond() {
    let r = tiers();
    let t = Some("minecraft:iron_pickaxe");
    for rules in [Some(IRON_RULES), None] {
        assert!(correct(&r, "minecraft:diamond_ore", t, rules));
        assert!(correct(&r, "minecraft:iron_ore", t, rules));
    }
}

#[test]
fn wrong_family_is_wrong_even_with_a_high_tier() {
    let r = tiers();
    assert!(!correct(
        &r,
        "minecraft:diamond_ore",
        Some("minecraft:iron_axe"),
        None
    ));
}

#[test]
fn a_block_that_needs_no_tool_is_always_fine() {
    let r = tiers();
    assert!(correct(&r, "minecraft:dirt", None, None));
    assert!(correct(
        &r,
        "minecraft:dirt",
        Some("minecraft:wooden_pickaxe"),
        None
    ));
    assert!(correct(&r, "minecraft:oak_log", None, Some(WOODEN_RULES)));
}

#[test]
fn an_empty_hand_is_never_correct_for_a_block_that_needs_a_tool() {
    let r = tiers();
    assert!(!correct(&r, "minecraft:stone", None, None));
    assert!(!correct(&r, "minecraft:stone", None, Some(WOODEN_RULES)));
}

#[test]
fn unknown_material_falls_back_to_the_family() {
    let r = tiers();
    assert!(correct(
        &r,
        "minecraft:diamond_ore",
        Some("mod:ruby_pickaxe"),
        None
    ));
    assert!(!correct(
        &r,
        "minecraft:diamond_ore",
        Some("mod:ruby_shovel"),
        None
    ));
}

#[test]
fn rules_decide_even_when_the_tags_disagree() {
    let r = tiers();
    // A data pack tool whose own rules say "everything drops".
    let rules = "{rules:[{blocks:\"minecraft:diamond_ore\",correct_for_drops:true}]}";
    assert!(correct(
        &r,
        "minecraft:diamond_ore",
        Some("minecraft:wooden_pickaxe"),
        Some(rules)
    ));
    // And a tool whose rules never mention the block is wrong for it.
    assert!(!correct(
        &r,
        "minecraft:stone",
        Some("minecraft:wooden_pickaxe"),
        Some(rules)
    ));
}

#[test]
fn rules_with_a_list_of_blocks_and_byte_booleans() {
    let r = tiers();
    let rules = "{rules:[{blocks:[\"minecraft:stone\",\"#minecraft:mineable/shovel\"],correct_for_drops:1b},{blocks:\"minecraft:diamond_ore\",correct_for_drops:0b}]}";
    let t = Some("mod:x");
    assert!(correct(&r, "minecraft:stone", t, Some(rules)));
    assert!(!correct(&r, "minecraft:diamond_ore", t, Some(rules)));
}

#[test]
fn the_first_rule_with_a_verdict_wins() {
    let r = tiers();
    // The first rule has no `correct_for_drops` (speed only): the second one decides.
    let rules = "{rules:[{blocks:\"minecraft:stone\",speed:9.0f},{blocks:\"minecraft:stone\",correct_for_drops:true}]}";
    assert!(correct(&r, "minecraft:stone", Some("mod:x"), Some(rules)));
}

#[test]
fn tool_rules_parser_accepts_single_quotes_and_spaces() {
    let r = ToolRules::parse(
        "{ rules : [ { blocks : 'minecraft:stone' , correct_for_drops : true } ] }",
    )
    .expect("parses");
    assert_eq!(r.len(), 1);
    assert!(!r.is_empty());
}

#[test]
fn tool_rules_parser_survives_garbage() {
    for text in [
        "",
        "{",
        "}",
        "[",
        "{rules:",
        "{rules:[",
        "{rules:[{",
        "{rules:[{blocks:\"unterminated",
        "{rules:[{blocks:\"a\\",
        "{rules:5}",
        "{rules:[1,2,3]}",
        "not snbt at all",
        "\u{e4}\u{e4}\u{e4}",
        "{rules:[{blocks:\"\u{1f600}\",correct_for_drops:true}]}",
        "{\u{e4}:1}",
    ] {
        let parsed = ToolRules::parse(text);
        // Whatever it is, using it never panics.
        if let Some(p) = parsed {
            let _ = p.correct_for_drops(&tiers(), "minecraft:stone");
        }
    }
}

#[test]
fn tool_rules_parser_bounds_depth_and_size() {
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    assert!(ToolRules::parse(&deep).is_none());
    let nested = format!("{{rules:{}}}", "{a:".repeat(500));
    assert!(ToolRules::parse(&nested).is_none());
    let huge = format!(
        "{{rules:[{}]}}",
        "{blocks:\"minecraft:stone\"},".repeat(10_000)
    );
    assert!(ToolRules::parse(&huge).is_none(), "over the size limit");
}

#[test]
fn tool_rules_without_a_rules_list_are_none() {
    assert!(ToolRules::parse("{default_mining_speed:1.0f}").is_none());
    assert!(ToolRules::parse("{rules:[]}").is_some());
    let empty = ToolRules::parse("{rules:[]}").unwrap();
    assert!(empty.is_empty());
    assert!(!empty.correct_for_drops(&tiers(), "minecraft:stone"));
}

#[test]
fn old_four_argument_check_is_tier_aware_too() {
    let r = tiers();
    assert!(!tool_is_correct(
        &r,
        "minecraft:diamond_ore",
        Some("minecraft:wooden_pickaxe"),
        true
    ));
    assert!(tool_is_correct(
        &r,
        "minecraft:diamond_ore",
        Some("minecraft:iron_pickaxe"),
        true
    ));
    assert!(tool_is_correct(&r, "minecraft:diamond_ore", None, false));
}

#[test]
fn every_block_of_a_vein_is_checked_not_only_the_source() {
    // The accept function the wiring builds: matcher AND correct tool per block id.
    let r = tiers();
    let tool = Some("minecraft:stone_pickaxe");
    let rules = ToolRules::parse(STONE_RULES);
    let accept =
        |id: &str| tool_is_correct_with(&r, id, tool, r.block_requires_tool(id), rules.as_ref());
    let mut world = Grid::new();
    world.put(0, 0, 0, "minecraft:iron_ore");
    world.put(1, 0, 0, "minecraft:iron_ore");
    world.put(2, 0, 0, "minecraft:diamond_ore");
    world.put(3, 0, 0, "minecraft:iron_ore");
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &accept, 100, 1, 1000);
    // The diamond ore is a wall: the iron behind it is not reachable.
    assert_eq!(found.positions, vec![Pos::new(1, 0, 0)]);
}

// ---------------------------------------------------------------------------------------------
// Bounded searches (M-6)
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Grid {
    blocks: HashMap<Pos, String>,
    fill: Option<String>,
    lookups: std::cell::Cell<usize>,
}

impl Grid {
    fn new() -> Self {
        Self::default()
    }
    fn filled(id: &str) -> Self {
        Self {
            fill: Some(id.to_owned()),
            ..Self::default()
        }
    }
    fn put(&mut self, x: i32, y: i32, z: i32, id: &str) {
        self.blocks.insert(Pos::new(x, y, z), id.to_owned());
    }
}

impl World for Grid {
    fn block_at(&self, pos: Pos) -> Option<String> {
        self.lookups.set(self.lookups.get() + 1);
        self.blocks.get(&pos).cloned().or_else(|| self.fill.clone())
    }
}

fn is_ore(id: &str) -> bool {
    id == "ore"
}

#[test]
fn lookup_budget_bounds_a_huge_open_field() {
    let world = Grid::filled("ore");
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &is_ore, 1_000_000, 5, 500);
    assert!(found.budget_hit && found.capped);
    assert!(found.lookups <= 500);
    assert!(world.lookups.get() <= 500);
}

#[test]
fn the_default_budget_applies_to_the_plain_search() {
    let world = Grid::filled("ore");
    let found = find_vein_report(&world, Pos::new(0, 0, 0), &is_ore, 4096, 5);
    assert!(world.lookups.get() <= DEFAULT_LOOKUP_BUDGET);
    assert!(found.capped);
}

#[test]
fn a_zero_budget_finds_nothing_but_does_not_panic() {
    let world = Grid::filled("ore");
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &is_ore, 100, 1, 0);
    assert!(found.positions.is_empty());
    assert!(found.budget_hit);
    assert_eq!(world.lookups.get(), 0);
}

#[test]
fn a_budget_cut_still_emits_what_was_linked_nearest_first() {
    let mut world = Grid::new();
    for i in 0..50 {
        world.put(i, 0, 0, "ore");
    }
    // One block costs 27 lookups at radius 1: a budget of 100 reaches only the first few.
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &is_ore, 100, 1, 100);
    assert!(found.budget_hit);
    assert!(!found.positions.is_empty());
    assert!(found.positions.len() < 49);
    for (i, p) in found.positions.iter().enumerate() {
        assert_eq!(*p, Pos::new(i32::try_from(i).unwrap() + 1, 0, 0));
    }
}

#[test]
fn a_roomy_budget_changes_nothing() {
    let mut world = Grid::new();
    for i in 0..10 {
        world.put(i, 0, 0, "ore");
    }
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &is_ore, 100, 1, 100_000);
    assert!(!found.budget_hit && !found.capped);
    assert_eq!(found.positions.len(), 9);
}

#[test]
fn ids_line_up_with_positions() {
    let mut world = Grid::new();
    world.put(0, 0, 0, "ore");
    world.put(1, 0, 0, "ore");
    world.put(2, 0, 0, "ore");
    let accept = |id: &str| id == "ore" || id == "gem";
    world.put(3, 0, 0, "gem");
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &accept, 100, 1, 1000);
    assert_eq!(found.positions.len(), found.ids.len());
    assert_eq!(found.ids, vec!["ore", "ore", "gem"]);
}

#[test]
fn a_lattice_with_a_wide_radius_stays_inside_the_budget() {
    let mut world = Grid::new();
    for x in 0..40 {
        for y in 0..40 {
            world.put(x * 5, 0, y * 5, "ore");
        }
    }
    let found = find_vein_budget(&world, Pos::new(0, 0, 0), &is_ore, 4096, 5, 20_000);
    assert!(world.lookups.get() <= 20_000);
    assert!(found.positions.len() <= 4096);
}

// ---------------------------------------------------------------------------------------------
// Search cache (rate limit)
// ---------------------------------------------------------------------------------------------

#[test]
fn search_cache_hits_only_for_the_same_block_and_a_young_entry() {
    let c: SearchCache<u32> = SearchCache::default();
    assert!(c.is_empty());
    c.put(1, 100, (1, 2, 3), 7);
    assert_eq!(c.get(1, 100, (1, 2, 3), 10), Some(7));
    assert_eq!(c.get(1, 110, (1, 2, 3), 10), Some(7));
    assert_eq!(c.get(1, 111, (1, 2, 3), 10), None);
    assert_eq!(c.get(1, 100, (1, 2, 4), 10), None);
    assert_eq!(c.get(2, 100, (1, 2, 3), 10), None);
    assert_eq!(c.len(), 1);
}

#[test]
fn search_cache_forgets_and_sweeps() {
    let c: SearchCache<Vec<Pos>> = SearchCache::default();
    c.put(1, 0, (0, 0, 0), vec![Pos::new(1, 1, 1)]);
    c.put(2, 500, (0, 0, 0), Vec::new());
    c.sweep(600, 200);
    assert_eq!(c.len(), 1);
    c.forget(2);
    assert!(c.is_empty());
}

#[test]
fn search_cache_is_bounded() {
    let c: SearchCache<u8> = SearchCache::default();
    for p in 0..(SEARCH_CACHE_MAX as u128 + 50) {
        c.put(p, 0, (0, 0, 0), 1);
    }
    assert_eq!(c.len(), SEARCH_CACHE_MAX);
    // A known player can still be updated while the cache is full.
    c.put(0, 5, (1, 1, 1), 2);
    assert_eq!(c.get(0, 5, (1, 1, 1), 0), Some(2));
}

#[test]
fn a_clock_that_runs_backwards_does_not_panic() {
    let c: SearchCache<u8> = SearchCache::default();
    c.put(1, 1000, (0, 0, 0), 1);
    assert_eq!(c.get(1, 5, (0, 0, 0), 0), Some(1));
}

// ---------------------------------------------------------------------------------------------
// The engine against a fake host (I-3, I-4, I-5, M-1, M-9, M-10)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Break(Pos, bool),
    Exhaust(f32),
    Item(Pos, DropItem),
    Xp(Pos, u32),
}

struct State {
    tick: u64,
    tool: String,
    /// The tool vanishes after this many breaks.
    vanish_after: Option<u32>,
    /// The main hand holds another item after this many breaks.
    swap_after: Option<(u32, String)>,
    breaks: u32,
    checks: HashMap<Pos, TargetCheck>,
    dead: bool,
    offline: bool,
    mode: Option<GameMode>,
    log: Vec<Ev>,
    drops_per_break: Option<DropItem>,
}

struct Fake {
    s: RefCell<State>,
    handle: crate::engine::EngineHandle,
}

impl Fake {
    fn new(engine: &Engine) -> Self {
        Self {
            s: RefCell::new(State {
                tick: 100,
                tool: "minecraft:iron_pickaxe".to_owned(),
                vanish_after: None,
                swap_after: None,
                breaks: 0,
                checks: HashMap::new(),
                dead: false,
                offline: false,
                mode: None,
                log: Vec::new(),
                drops_per_break: None,
            }),
            handle: engine.handle(),
        }
    }
    fn advance(&self) {
        self.s.borrow_mut().tick += 1;
    }
    fn breaks(&self) -> Vec<(Pos, bool)> {
        self.s
            .borrow()
            .log
            .iter()
            .filter_map(|e| match e {
                Ev::Break(p, c) => Some((*p, *c)),
                _ => None,
            })
            .collect()
    }
    fn items(&self) -> Vec<DropItem> {
        self.s
            .borrow()
            .log
            .iter()
            .filter_map(|e| match e {
                Ev::Item(_, i) => Some(i.clone()),
                _ => None,
            })
            .collect()
    }
}

const P: PlayerId = 7;
const SRC: Pos = Pos::new(0, 0, 0);

impl Host for Fake {
    fn now_tick(&self) -> u64 {
        self.s.borrow().tick
    }
    fn mspt(&self) -> f64 {
        1.0
    }
    fn is_online(&self, _: PlayerId) -> bool {
        !self.s.borrow().offline
    }
    fn is_sneaking(&self, _: PlayerId) -> bool {
        false
    }
    fn game_mode(&self, _: PlayerId) -> GameMode {
        self.s.borrow().mode.unwrap_or(GameMode::Survival)
    }
    fn has_permission(&self, _: PlayerId, _: &str) -> bool {
        false
    }
    fn held_tool(&self, _: PlayerId) -> Tool {
        Tool {
            id: self.s.borrow().tool.clone(),
            ..Tool::default()
        }
    }
    fn is_dead(&self, _: PlayerId) -> bool {
        self.s.borrow().dead
    }
    fn check_target(&self, _: PlayerId, pos: Pos, _: Option<&str>) -> TargetCheck {
        self.s
            .borrow()
            .checks
            .get(&pos)
            .copied()
            .unwrap_or(TargetCheck::Ok)
    }
    fn break_block_as_player(&self, p: PlayerId, pos: Pos, charge: bool) -> BreakOutcome {
        assert!(self.handle.is_guarded(p), "breaks run with the guard set");
        let drop = {
            let mut s = self.s.borrow_mut();
            s.log.push(Ev::Break(pos, charge));
            s.breaks += 1;
            if s.vanish_after.is_some_and(|n| s.breaks >= n) {
                s.tool = "minecraft:air".to_owned();
            }
            if let Some((n, id)) = s.swap_after.clone()
                && s.breaks >= n
            {
                s.tool = id;
            }
            s.drops_per_break.clone()
        };
        if let Some(d) = drop {
            self.handle.record_items(p, &[d], 0);
        }
        BreakOutcome::Broken
    }
    fn add_exhaustion(&self, _: PlayerId, amount: f32) {
        self.s.borrow_mut().log.push(Ev::Exhaust(amount));
    }
    fn spawn_item(&self, _: PlayerId, pos: Pos, item: &DropItem) {
        self.s.borrow_mut().log.push(Ev::Item(pos, item.clone()));
    }
    fn spawn_xp(&self, _: PlayerId, pos: Pos, amount: u32) {
        self.s.borrow_mut().log.push(Ev::Xp(pos, amount));
    }
}

fn cfg() -> EngineConfig {
    EngineConfig {
        blocks_per_tick: 8,
        global_blocks_per_tick: 256,
        mspt_brake: 40.0,
    }
}

fn vein(n: i32) -> Vec<Pos> {
    (1..=n).map(|i| Pos::new(i, 0, 0)).collect()
}

fn settings() -> Settings {
    Settings {
        cooldown: 0,
        ..Settings::default()
    }
}

fn spec(n: i32, tool: Option<&str>, s: Settings) -> StartSpec {
    StartSpec {
        player: P,
        source: SRC,
        vein: vein(n),
        expect: Vec::new(),
        settings: s,
        bypass_cooldown: true,
        tool_id: tool.map(str::to_owned),
    }
}

fn run_all(e: &mut Engine, f: &Fake) -> Vec<crate::engine::TickReport> {
    let mut out = Vec::new();
    for _ in 0..2000 {
        f.advance();
        out.push(e.tick(f));
        if e.running() == 0 {
            return out;
        }
    }
    panic!("never idle");
}

fn stopped(reports: &[crate::engine::TickReport]) -> Vec<StopReason> {
    reports
        .iter()
        .flat_map(|r| r.stopped.iter().map(|(_, why)| *why))
        .collect()
}

#[test]
fn a_tool_that_broke_in_the_first_break_stops_the_job_before_any_block() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    // The plan read the pickaxe at the start of the first break; one tick later the hand is empty.
    e.start_spec(&f, spec(5, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    f.s.borrow_mut().tool = "minecraft:air".to_owned();
    let reports = run_all(&mut e, &f);
    assert_eq!(stopped(&reports), vec![StopReason::ToolBroken]);
    assert!(f.breaks().is_empty(), "nothing is broken bare-handed");
}

#[test]
fn reading_the_tool_late_would_have_missed_it_so_the_plan_value_wins() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut().tool = "minecraft:air".to_owned();
    // `start_with` (no plan) reads the empty hand: that is a bare-handed job on purpose.
    e.start_with(&f, P, SRC, vein(3), settings(), true).unwrap();
    let reports = run_all(&mut e, &f);
    assert!(stopped(&reports).is_empty());
    assert_eq!(f.breaks().len(), 3);
}

#[test]
fn a_tool_that_breaks_inside_a_pass_stops_the_rest_of_the_batch() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut().vanish_after = Some(2);
    e.start_spec(&f, spec(8, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    let reports = run_all(&mut e, &f);
    assert_eq!(f.breaks().len(), 2, "no break with an empty hand");
    assert_eq!(stopped(&reports), vec![StopReason::ToolBroken]);
}

#[test]
fn swapping_the_item_inside_a_pass_stops_the_job() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut().swap_after = Some((3, "minecraft:dirt".to_owned()));
    e.start_spec(&f, spec(8, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    let reports = run_all(&mut e, &f);
    assert_eq!(f.breaks().len(), 3);
    assert_eq!(stopped(&reports), vec![StopReason::ToolChanged]);
}

#[test]
fn a_bare_handed_job_stops_when_an_item_appears() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(8, Some(""), settings())).unwrap();
    f.s.borrow_mut().tool = "minecraft:stick".to_owned();
    let reports = run_all(&mut e, &f);
    assert_eq!(stopped(&reports), vec![StopReason::ToolChanged]);
}

#[test]
fn air_in_the_plan_means_an_empty_hand() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut().tool = "minecraft:air".to_owned();
    e.start_spec(&f, spec(3, Some("minecraft:air"), settings()))
        .unwrap();
    let reports = run_all(&mut e, &f);
    assert!(stopped(&reports).is_empty());
    assert_eq!(f.breaks().len(), 3);
}

#[test]
fn durability_is_charged_through_the_vanilla_break_when_on() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(4, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    run_all(&mut e, &f);
    assert!(f.breaks().iter().all(|(_, charge)| *charge));
}

#[test]
fn durability_off_asks_the_host_to_undo_the_damage() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    let s = Settings {
        durability_decrease: false,
        ..settings()
    };
    e.start_spec(&f, spec(4, Some("minecraft:iron_pickaxe"), s))
        .unwrap();
    run_all(&mut e, &f);
    assert!(f.breaks().iter().all(|(_, charge)| !*charge));
}

#[test]
fn hunger_per_block_is_extra_once_per_broken_block() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    let s = Settings {
        hunger_per_block: 0.5,
        ..settings()
    };
    e.start_spec(&f, spec(4, Some("minecraft:iron_pickaxe"), s))
        .unwrap();
    run_all(&mut e, &f);
    let ex: Vec<f32> =
        f.s.borrow()
            .log
            .iter()
            .filter_map(|e| match e {
                Ev::Exhaust(a) => Some(*a),
                _ => None,
            })
            .collect();
    assert_eq!(ex, vec![0.5; 4]);
}

#[test]
fn zero_hunger_adds_nothing_so_only_vanilla_exhaustion_remains() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(4, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    run_all(&mut e, &f);
    assert!(!f.s.borrow().log.iter().any(|e| matches!(e, Ev::Exhaust(_))));
}

#[test]
fn a_changed_block_is_skipped_not_broken() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut()
        .checks
        .insert(Pos::new(2, 0, 0), TargetCheck::Changed);
    f.s.borrow_mut()
        .checks
        .insert(Pos::new(3, 0, 0), TargetCheck::Unloaded);
    e.start_spec(&f, spec(5, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    let reports = run_all(&mut e, &f);
    let broken: Vec<Pos> = f.breaks().into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        broken,
        vec![Pos::new(1, 0, 0), Pos::new(4, 0, 0), Pos::new(5, 0, 0)]
    );
    assert_eq!(reports.iter().map(|r| r.refused).sum::<u32>(), 1);
    assert_eq!(reports.iter().map(|r| r.unloaded).sum::<u32>(), 1);
}

#[test]
fn a_player_who_ran_too_far_stops_the_job() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut()
        .checks
        .insert(Pos::new(3, 0, 0), TargetCheck::TooFar);
    e.start_spec(&f, spec(6, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    let reports = run_all(&mut e, &f);
    assert_eq!(f.breaks().len(), 2);
    assert_eq!(stopped(&reports), vec![StopReason::TooFar]);
}

#[test]
fn a_dead_player_stops_the_job_before_the_pass() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(6, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    f.s.borrow_mut().dead = true;
    let reports = run_all(&mut e, &f);
    assert!(f.breaks().is_empty());
    assert_eq!(stopped(&reports), vec![StopReason::Dead]);
}

#[test]
fn a_target_check_that_reports_death_stops_inside_the_pass() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut()
        .checks
        .insert(Pos::new(2, 0, 0), TargetCheck::Dead);
    e.start_spec(&f, spec(6, Some("minecraft:iron_pickaxe"), settings()))
        .unwrap();
    let reports = run_all(&mut e, &f);
    assert_eq!(f.breaks().len(), 1);
    assert_eq!(stopped(&reports), vec![StopReason::Dead]);
}

#[test]
fn the_expected_ids_follow_their_positions_through_dedup() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    let mut s = spec(0, Some("minecraft:iron_pickaxe"), settings());
    s.vein = vec![SRC, Pos::new(1, 0, 0), Pos::new(1, 0, 0), Pos::new(2, 0, 0)];
    s.expect = vec!["src".into(), "a".into(), "dup".into(), "b".into()];
    e.start_spec(&f, s).unwrap();
    assert_eq!(e.remaining(P), 2);
}

#[test]
fn start_spec_refuses_like_start() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    let mut empty = spec(0, None, settings());
    empty.vein = vec![SRC];
    assert_eq!(e.start_spec(&f, empty), Err(StartRefusal::EmptyVein));
    e.start_spec(&f, spec(2, None, settings())).unwrap();
    assert_eq!(
        e.start_spec(&f, spec(2, None, settings())),
        Err(StartRefusal::AlreadyRunning)
    );
}

// ---- merged drops ----

fn merging() -> Settings {
    Settings {
        merge_item_drops: true,
        ..settings()
    }
}

fn shulker(contents: &str) -> DropItem {
    DropItem::with_snbt(
        "minecraft:shulker_box",
        1,
        &format!(
            "{{id:\"minecraft:shulker_box\",count:1,components:{{\"minecraft:container\":[{contents}]}}}}"
        ),
    )
}

#[test]
fn drops_with_different_components_never_merge() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(1, None, merging())).unwrap();
    let h = e.handle();
    assert!(h.record_items(P, &[shulker("{slot:0}"), shulker("{slot:1}")], 0));
    assert!(h.record_items(P, &[shulker("{slot:0}")], 0));
    run_all(&mut e, &f);
    let items = f.items();
    assert_eq!(items.len(), 2);
    assert_eq!(items.iter().map(|i| i.count).sum::<u32>(), 3);
    assert!(items.iter().all(|i| i.snbt.is_some()), "components survive");
}

#[test]
fn plain_and_component_items_of_one_id_stay_apart() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(1, None, merging())).unwrap();
    let h = e.handle();
    h.record_items(
        P,
        &[
            DropItem::plain("minecraft:diamond", 2),
            DropItem::with_snbt(
                "minecraft:diamond",
                1,
                "{id:\"minecraft:diamond\",count:1,components:{\"minecraft:custom_name\":\"x\"}}",
            ),
        ],
        0,
    );
    run_all(&mut e, &f);
    assert_eq!(f.items().len(), 2);
}

#[test]
fn identical_stacks_merge_counts() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(1, None, merging())).unwrap();
    let h = e.handle();
    for _ in 0..5 {
        h.record_items(P, &[DropItem::plain("minecraft:coal", 3)], 1);
    }
    run_all(&mut e, &f);
    assert_eq!(f.items(), vec![DropItem::plain("minecraft:coal", 15)]);
    assert!(f.s.borrow().log.contains(&Ev::Xp(SRC, 5)));
}

#[test]
fn no_bag_means_the_drops_are_not_taken() {
    let e = Engine::new(cfg());
    assert!(!e.handle().record_items(P, &[DropItem::plain("a:b", 1)], 0));
    assert!(!e.handle().record_drops(P, &[("a:b".into(), 1)], 0));
}

#[test]
fn a_bag_that_cannot_take_a_new_kind_takes_nothing_of_that_drop() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(1, None, merging())).unwrap();
    let h = e.handle();
    let many: Vec<DropItem> = (0..MAX_BAG_KINDS)
        .map(|i| DropItem::plain(&format!("m:i{i}"), 1))
        .collect();
    assert!(h.record_items(P, &many, 0));
    // Mixed drop: one known kind and one new kind that does not fit: refused as a whole.
    assert!(!h.record_items(
        P,
        &[DropItem::plain("m:i0", 5), DropItem::plain("m:new", 1)],
        9
    ));
    run_all(&mut e, &f);
    let total: u32 = f.items().iter().map(|i| i.count).sum();
    assert_eq!(total, u32::try_from(MAX_BAG_KINDS).unwrap());
    assert!(!f.s.borrow().log.iter().any(|e| matches!(e, Ev::Xp(..))));
}

#[test]
fn take_bag_hands_everything_out_exactly_once() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    e.start_spec(&f, spec(3, None, merging())).unwrap();
    let h = e.handle();
    h.record_items(P, &[DropItem::plain("a:b", 4)], 6);
    let bag = h.take_bag(P).expect("a bag exists while the job runs");
    assert_eq!(bag.items, vec![DropItem::plain("a:b", 4)]);
    assert_eq!(bag.xp, 6);
    assert!(!bag.is_empty());
    assert!(h.take_bag(P).is_none());
    // The job's own end then finds nothing to spawn: no duplicate.
    run_all(&mut e, &f);
    assert!(f.items().is_empty());
}

#[test]
fn an_empty_bag_is_empty() {
    assert!(crate::engine::DropBag::default().is_empty());
}

#[test]
fn every_end_of_a_job_delivers_the_bag() {
    // Tool broke, player dead, too far, spectator, offline: the bag is always spawned.
    for case in 0..5 {
        let mut e = Engine::new(cfg());
        let f = Fake::new(&e);
        e.start_spec(&f, spec(20, Some("minecraft:iron_pickaxe"), merging()))
            .unwrap();
        e.handle().record_items(P, &[DropItem::plain("a:b", 2)], 3);
        match case {
            0 => f.s.borrow_mut().tool = "minecraft:air".to_owned(),
            1 => f.s.borrow_mut().dead = true,
            2 => f.s.borrow_mut().mode = Some(GameMode::Spectator),
            3 => f.s.borrow_mut().offline = true,
            _ => {
                f.s.borrow_mut()
                    .checks
                    .insert(Pos::new(1, 0, 0), TargetCheck::TooFar);
            }
        }
        run_all(&mut e, &f);
        assert_eq!(f.items(), vec![DropItem::plain("a:b", 2)], "case {case}");
        assert!(f.s.borrow().log.contains(&Ev::Xp(SRC, 3)), "case {case}");
    }
}

#[test]
fn cancel_flush_keeps_what_was_destroyed() {
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut().drops_per_break = Some(DropItem::plain("minecraft:coal", 1));
    e.start_spec(&f, spec(30, Some("minecraft:iron_pickaxe"), merging()))
        .unwrap();
    f.advance();
    e.tick(&f);
    assert!(e.cancel_flush(&f, P));
    assert_eq!(f.items(), vec![DropItem::plain("minecraft:coal", 8)]);
}

#[test]
fn drops_of_every_break_are_recorded_with_the_guard_set() {
    // The fake asserts the guard inside `break_block_as_player`; this just runs a long job.
    let mut e = Engine::new(cfg());
    let f = Fake::new(&e);
    f.s.borrow_mut().drops_per_break = Some(DropItem::plain("minecraft:coal", 2));
    e.start_spec(&f, spec(20, Some("minecraft:iron_pickaxe"), merging()))
        .unwrap();
    run_all(&mut e, &f);
    assert_eq!(f.items(), vec![DropItem::plain("minecraft:coal", 40)]);
    assert!(!e.is_guarded(P));
}

// ---------------------------------------------------------------------------------------------
// Hostile client text (I-1)
// ---------------------------------------------------------------------------------------------

#[test]
fn a_multibyte_character_at_byte_two_does_not_panic() {
    assert_eq!(language_of_locale("a\u{e9}"), "en");
    assert_eq!(language_of_locale("d\u{e9}"), "en");
    assert_eq!(language_of_locale("\u{1f600}"), "en");
    assert_eq!(language_of_locale("d\u{1f600}"), "en");
    assert_eq!(language_of_locale("de\u{1f600}"), "de");
    assert_eq!(language_of_locale("De"), "de");
    assert_eq!(language_of_locale("dE_de"), "de");
}

#[test]
fn every_prefix_of_a_hostile_locale_is_handled() {
    let text = "d\u{e9}\u{3042}\u{1f600}de_DE";
    for end in 0..=text.len() {
        if text.is_char_boundary(end) {
            let _ = language_of_locale(&text[..end]);
            let _ = sanitize_locale(&text[..end]);
        }
    }
}

#[test]
fn locales_are_clipped_on_character_boundaries_and_cleaned() {
    assert_eq!(sanitize_locale("de_DE").as_deref(), Some("de_DE"));
    assert_eq!(sanitize_locale("de\u{e9}_DE").as_deref(), Some("de_DE"));
    assert_eq!(sanitize_locale("\u{1f600}\u{1f600}"), None);
    assert_eq!(sanitize_locale(""), None);
    assert_eq!(sanitize_locale("<red>x"), Some("redx".to_owned()));
    let long = "a".repeat(100);
    assert_eq!(sanitize_locale(&long).unwrap().len(), MAX_LOCALE_CHARS);
    let wide = "\u{3042}".repeat(100);
    assert_eq!(sanitize_locale(&wide), None);
    let mixed = format!("{}{}", "\u{3042}".repeat(3), "ab");
    assert_eq!(sanitize_locale(&mixed).as_deref(), Some("ab"));
}

#[test]
fn language_for_with_a_hostile_stored_locale_never_panics() {
    let vm = plain();
    for raw in ["a\u{e9}", "\u{1f600}", "de\u{e9}", "\u{0}\u{0}"] {
        crate::decide::lock(&vm.side.players)
            .entry(1)
            .or_default()
            .locale = Some(raw.to_owned());
        let lang = vm.language_for(Some(Uuid::from_u128(1)));
        assert!(lang == "en" || lang == "de");
    }
}

// ---------------------------------------------------------------------------------------------
// Plugin state: persisted switches, reload, stuck jobs (M-4, M-5, M-7)
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Quiet {
    warnings: Mutex<Vec<String>>,
}

impl Effects for Quiet {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
        job();
        Ok(())
    }
    fn enchant_give(&self, _: Uuid, _: u32, _: u32) {}
    fn enchant_remove(&self, _: Uuid) {}
    fn preview_off(&self, _: PlayerId, _: Vec<Pos>) {}
    fn refresh_config_file(&self) -> Result<(), String> {
        Ok(())
    }
    fn warn(&self, message: &str) {
        crate::decide::lock(&self.warnings).push(message.to_owned());
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vm-review-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn make(dir: Option<PathBuf>) -> Veinminer {
    Veinminer::build(
        Config::default(),
        PluginConfig::default(),
        Arc::new(FakeRegistry::sample()),
        Arc::new(Quiet::default()),
        dir,
    )
}

fn plain() -> Veinminer {
    make(None)
}

fn job_info(last_step: u64) -> JobInfo {
    JobInfo {
        handle: crate::engine::EngineHandle::default(),
        merge: false,
        source: SRC,
        world: None,
        last_step,
    }
}

#[test]
fn a_player_switch_is_written_to_players_json() {
    let dir = scratch("toggles-write");
    let vm = make(Some(dir.clone()));
    vm.set_player_enabled(Uuid::from_u128(5), false);
    let (loaded, notes) = store::load_players(&dir);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        loaded.get(&5),
        Some(&Toggles {
            veinmining_off: true,
            preview_off: false
        })
    );
}

#[test]
fn switches_survive_a_restart() {
    let dir = scratch("toggles-restart");
    let first = make(Some(dir.clone()));
    first.set_player_enabled(Uuid::from_u128(5), false);
    first.set_preview(Uuid::from_u128(6), false);
    let second = make(Some(dir.clone()));
    let (loaded, _) = store::load_players(&dir);
    second.load_toggles(loaded);
    assert!(!second.player_enabled(Uuid::from_u128(5)));
    assert!(second.player_enabled(Uuid::from_u128(6)));
    assert!(!crate::decide::lock(&second.preview).is_enabled(6));
    assert!(crate::decide::lock(&second.preview).is_enabled(5));
}

#[test]
fn switching_back_on_removes_the_entry() {
    let dir = scratch("toggles-back");
    let vm = make(Some(dir.clone()));
    vm.set_player_enabled(Uuid::from_u128(5), false);
    vm.set_player_enabled(Uuid::from_u128(5), true);
    let (loaded, _) = store::load_players(&dir);
    assert!(loaded.is_empty());
}

#[test]
fn the_two_switches_of_one_player_are_stored_together() {
    let dir = scratch("toggles-both");
    let vm = make(Some(dir.clone()));
    vm.set_player_enabled(Uuid::from_u128(5), false);
    vm.set_preview(Uuid::from_u128(5), false);
    let (loaded, _) = store::load_players(&dir);
    assert_eq!(
        loaded.get(&5),
        Some(&Toggles {
            veinmining_off: true,
            preview_off: true
        })
    );
    vm.set_preview(Uuid::from_u128(5), true);
    let (loaded, _) = store::load_players(&dir);
    assert_eq!(
        loaded.get(&5),
        Some(&Toggles {
            veinmining_off: true,
            preview_off: false
        })
    );
}

#[test]
fn the_switch_table_is_bounded() {
    let dir = scratch("toggles-bound");
    let vm = make(Some(dir.clone()));
    let mut map = HashMap::new();
    for i in 0..store::MAX_PLAYER_ENTRIES as u128 {
        map.insert(
            i,
            Toggles {
                veinmining_off: true,
                preview_off: false,
            },
        );
    }
    vm.load_toggles(map);
    let extra = Uuid::from_u128(1_000_000);
    vm.set_player_enabled(extra, false);
    // Still off for this session, but not added to the persisted table.
    assert!(!vm.player_enabled(extra));
    assert_eq!(
        crate::decide::lock(&vm.side.toggles).len(),
        store::MAX_PLAYER_ENTRIES
    );
    // A known player can still change.
    vm.set_player_enabled(Uuid::from_u128(1), true);
    assert_eq!(
        crate::decide::lock(&vm.side.toggles).len(),
        store::MAX_PLAYER_ENTRIES - 1
    );
}

#[test]
fn switching_off_without_a_data_dir_still_works_in_memory() {
    let vm = plain();
    vm.set_player_enabled(Uuid::from_u128(9), false);
    assert!(!vm.player_enabled(Uuid::from_u128(9)));
}

#[test]
fn reload_with_a_bad_settings_field_keeps_the_running_config() {
    let dir = scratch("reload-keep");
    let vm = make(Some(dir.clone()));
    vm.add_block("stone").unwrap();
    vm.set_setting(crate::control::Layer::Normal, "cooldown", "77")
        .unwrap();
    // A negative cooldown is a bad field.
    std::fs::write(
        dir.join(store::SETTINGS_FILE),
        "{\"settings\":{\"cooldown\":-1,\"permissionRestricted\":true}}",
    )
    .unwrap();
    let before = vm.config_snapshot();
    let err = vm.reload_from(&dir).expect_err("must be refused");
    assert!(err.iter().any(|e| e.contains("settings.json")), "{err:?}");
    assert!(err.iter().any(|e| e.contains("kept the running settings")));
    assert_eq!(vm.config_snapshot(), before);
    assert!(dir.join(store::SETTINGS_FILE).exists(), "not moved aside");
}

#[test]
fn reload_with_broken_groups_keeps_the_running_config() {
    let dir = scratch("reload-groups");
    let vm = make(Some(dir.clone()));
    vm.create_group("g", &["stone".to_owned()]).unwrap();
    let before = vm.config_snapshot();
    std::fs::write(dir.join(store::GROUPS_FILE), "{ nope").unwrap();
    assert!(vm.reload_from(&dir).is_err());
    assert_eq!(vm.config_snapshot(), before);
}

#[test]
fn reload_reports_every_broken_file() {
    let dir = scratch("reload-both");
    let vm = make(Some(dir.clone()));
    std::fs::write(dir.join(store::SETTINGS_FILE), "[]").unwrap();
    std::fs::write(dir.join(store::GROUPS_FILE), "{ nope").unwrap();
    let err = vm.reload_from(&dir).expect_err("refused");
    assert_eq!(err.len(), 2, "{err:?}");
}

#[test]
fn reload_after_the_files_are_fixed_works_again() {
    let dir = scratch("reload-fixed");
    let vm = make(Some(dir.clone()));
    std::fs::write(dir.join(store::SETTINGS_FILE), "{ nope").unwrap();
    assert!(vm.reload_from(&dir).is_err());
    std::fs::write(
        dir.join(store::SETTINGS_FILE),
        "{\"settings\":{\"cooldown\":5}}",
    )
    .unwrap();
    assert!(vm.reload_from(&dir).is_ok());
    assert_eq!(vm.config_snapshot().settings.cooldown, 5);
}

#[test]
fn stuck_jobs_are_found_by_their_last_step() {
    let vm = plain();
    crate::decide::lock(&vm.side.jobs).insert(1, job_info(1000));
    crate::decide::lock(&vm.side.jobs).insert(2, job_info(1000 + STUCK_TICKS));
    crate::decide::lock(&vm.side.active).extend([1, 2]);
    assert!(vm.side.stuck_jobs(1000 + STUCK_TICKS).is_empty());
    assert_eq!(vm.side.stuck_jobs(1000 + STUCK_TICKS + 1), vec![1]);
    assert_eq!(vm.side.stuck_jobs(1000 + 2 * STUCK_TICKS + 1), vec![1, 2]);
}

#[test]
fn touching_a_job_keeps_it_alive_and_dropping_clears_everything() {
    let vm = plain();
    crate::decide::lock(&vm.side.jobs).insert(1, job_info(0));
    crate::decide::lock(&vm.side.active).insert(1);
    crate::decide::lock(&vm.side.cancels).insert(1, true);
    vm.side.touch_job(1, 10_000);
    assert!(vm.side.stuck_jobs(10_000 + STUCK_TICKS).is_empty());
    vm.side.touch_job(99, 1); // unknown player: nothing happens
    vm.side.drop_job(1);
    assert_eq!(vm.side.running_jobs(), 0);
    assert!(crate::decide::lock(&vm.side.jobs).is_empty());
    assert!(crate::decide::lock(&vm.side.cancels).is_empty());
}

#[test]
fn a_clock_before_the_last_step_is_not_stuck() {
    let vm = plain();
    crate::decide::lock(&vm.side.jobs).insert(1, job_info(5000));
    assert!(vm.side.stuck_jobs(10).is_empty());
}

#[test]
fn a_world_unload_only_cancels_the_jobs_of_that_world() {
    use soulshale_plugin::abi::WorldHandle;
    let vm = plain();
    let a = WorldHandle {
        index: 1,
        generation: 1,
    };
    let b = WorldHandle {
        index: 2,
        generation: 1,
    };
    let stale = WorldHandle {
        index: 1,
        generation: 2,
    };
    for (p, w) in [(1u128, a), (2, b)] {
        let mut info = job_info(0);
        info.world = Some(w);
        crate::decide::lock(&vm.side.jobs).insert(p, info);
        crate::decide::lock(&vm.side.active).insert(p);
    }
    vm.side.request_cancel_world(stale);
    assert_eq!(
        vm.side.take_cancel(1),
        None,
        "another generation of the index"
    );
    vm.side.request_cancel_world(a);
    assert_eq!(vm.side.take_cancel(1), Some(true));
    assert_eq!(vm.side.take_cancel(2), None);
}

#[test]
fn forgetting_a_player_clears_their_search_caches() {
    let vm = plain();
    vm.side.damage_cache.put(4, 0, (0, 0, 0), (3, 0.5));
    vm.side.preview_cache.put(4, 0, (0, 0, 0), vec![SRC]);
    vm.side.forget_player(4);
    assert!(vm.side.damage_cache.is_empty());
    assert!(vm.side.preview_cache.is_empty());
}

// ---------------------------------------------------------------------------------------------
// Files: players.json and the strict loader
// ---------------------------------------------------------------------------------------------

#[test]
fn uuid_text_round_trips() {
    for id in [
        0u128,
        1,
        u128::MAX,
        0x1234_5678_9abc_def0_1234_5678_9abc_def0,
    ] {
        let text = store::uuid_text(id);
        assert_eq!(text.len(), 36);
        assert_eq!(store::parse_uuid(&text), Some(id));
    }
}

#[test]
fn uuid_parsing_rejects_hostile_text() {
    for bad in [
        "",
        "nope",
        "1234",
        "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz",
        "\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}-0000-0000-0000-000000000000",
        &"f".repeat(33),
        "+0000000-0000-0000-0000-000000000000",
    ] {
        assert_eq!(store::parse_uuid(bad), None, "{bad:?}");
    }
    assert_eq!(
        store::parse_uuid("00000000000000000000000000000001"),
        Some(1)
    );
}

#[test]
fn players_json_only_stores_non_defaults_and_is_stable() {
    let dir = scratch("players-file");
    let mut map = HashMap::new();
    map.insert(
        2u128,
        Toggles {
            veinmining_off: true,
            preview_off: false,
        },
    );
    map.insert(1, Toggles::default());
    store::save_players(&dir, &map).unwrap();
    let text = std::fs::read_to_string(dir.join(store::PLAYERS_FILE)).unwrap();
    assert!(text.contains(&store::uuid_text(2)));
    assert!(!text.contains(&store::uuid_text(1)));
    store::save_players(&dir, &map).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join(store::PLAYERS_FILE)).unwrap(),
        text
    );
}

#[test]
fn a_corrupt_players_file_is_moved_aside() {
    let dir = scratch("players-corrupt");
    std::fs::write(dir.join(store::PLAYERS_FILE), "{ nope").unwrap();
    let (loaded, notes) = store::load_players(&dir);
    assert!(loaded.is_empty());
    assert_eq!(notes.len(), 1);
    assert!(!dir.join(store::PLAYERS_FILE).exists());
}

#[test]
fn bad_ids_and_default_entries_in_players_json_are_skipped() {
    let dir = scratch("players-skip");
    let good = store::uuid_text(9);
    std::fs::write(
        dir.join(store::PLAYERS_FILE),
        format!(
            "{{\"version\":1,\"players\":{{\"{good}\":{{\"enabled\":false}},\"junk\":{{\"enabled\":false}},\"{}\":{{}}}}}}",
            store::uuid_text(10)
        ),
    )
    .unwrap();
    let (loaded, notes) = store::load_players(&dir);
    assert_eq!(loaded.len(), 1);
    assert!(loaded.contains_key(&9));
    assert_eq!(notes.len(), 1, "{notes:?}");
}

#[test]
fn players_json_beyond_the_cap_is_cut() {
    let dir = scratch("players-cap");
    let mut body = String::from("{\"players\":{");
    for i in 0..(store::MAX_PLAYER_ENTRIES + 20) {
        if i > 0 {
            body.push(',');
        }
        body.push_str(&format!(
            "\"{}\":{{\"enabled\":false}}",
            store::uuid_text(i as u128)
        ));
    }
    body.push_str("}}");
    std::fs::write(dir.join(store::PLAYERS_FILE), body).unwrap();
    let (loaded, notes) = store::load_players(&dir);
    assert_eq!(loaded.len(), store::MAX_PLAYER_ENTRIES);
    assert!(!notes.is_empty());
}

#[test]
fn a_missing_players_file_is_empty_and_silent() {
    let dir = scratch("players-missing");
    let (loaded, notes) = store::load_players(&dir);
    assert!(loaded.is_empty() && notes.is_empty());
}

#[test]
fn the_strict_loader_does_not_touch_broken_files() {
    let dir = scratch("strict");
    std::fs::write(dir.join(store::SETTINGS_FILE), "{ nope").unwrap();
    let err = store::load_strict(&dir).expect_err("broken");
    assert_eq!(err.len(), 1);
    assert!(dir.join(store::SETTINGS_FILE).exists());
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        1,
        "nothing was renamed or created"
    );
}

#[test]
fn the_strict_loader_reads_good_files_and_treats_missing_ones_as_defaults() {
    let dir = scratch("strict-ok");
    assert_eq!(store::load_strict(&dir).unwrap().config, Config::default());
    let c = Config {
        blocks: vec!["minecraft:stone".into()],
        ..Config::default()
    };
    store::save(&dir, &c).unwrap();
    assert_eq!(store::load_strict(&dir).unwrap().config.blocks, c.blocks);
}

#[test]
fn only_a_set_of_unique_names_would_collide_in_a_dedup_check() {
    // Guards the helper the other tests use to compare spawned stacks.
    let a = shulker("{slot:0}");
    let b = shulker("{slot:0}");
    let set: HashSet<String> = [a.snbt.unwrap(), b.snbt.unwrap()].into_iter().collect();
    assert_eq!(set.len(), 1);
}
