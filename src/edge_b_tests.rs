//! Edge case tests of area B: engine, decide, host helpers and enchant.

#![allow(clippy::field_reassign_with_default)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::decide::{
    Budget, Cooldowns, Early, Facts, SearchCache, Skip, ToolRules, modifier_amount, pre_check,
    should_veinmine, tool_is_correct, tool_is_correct_with,
};
use crate::enchant;
use crate::engine::{
    BreakOutcome, DropItem, Engine, GameMode, Host, MAX_BAG_KINDS, MAX_QUEUE, PlayerId,
    StartRefusal, StopReason, TargetCheck, Tool, mining_speed_extra_ticks,
};
use crate::host;
use crate::model::{EngineConfig, MustSneak, Settings};
use crate::registry::FakeRegistry;
use crate::vein::Pos;

const P: PlayerId = 1;
const Q: PlayerId = 2;
const R: PlayerId = 3;

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Break(PlayerId, Pos, bool),
    Exhaust(PlayerId, f32),
    Item(PlayerId, Pos, DropItem),
    Xp(PlayerId, Pos, u32),
}

struct St {
    tick: u64,
    mspt: f64,
    offline: HashSet<PlayerId>,
    dead: HashSet<PlayerId>,
    modes: HashMap<PlayerId, GameMode>,
    tool: String,
    /// The tool vanishes after this many breaks.
    vanish_after: Option<u32>,
    breaks: u32,
    outcomes: HashMap<Pos, BreakOutcome>,
    targets: HashMap<Pos, TargetCheck>,
    log: Vec<Ev>,
    panic_break: bool,
    panic_online: bool,
    panic_spawn: bool,
    guard_seen: Vec<bool>,
    /// What a break feeds into the drop bag (id, count, xp), as the `BlockDrop` handler does.
    drop_per_break: Option<(String, u32, u32)>,
    /// A break takes the bag away (a quit handler running re-entrantly).
    steal_bag: bool,
}

struct Fake {
    s: RefCell<St>,
    engine_handle: crate::engine::EngineHandle,
}

impl Fake {
    fn new(e: &Engine) -> Self {
        Self {
            s: RefCell::new(St {
                tick: 100,
                mspt: 5.0,
                offline: HashSet::new(),
                dead: HashSet::new(),
                modes: HashMap::new(),
                tool: "minecraft:iron_pickaxe".into(),
                vanish_after: None,
                breaks: 0,
                outcomes: HashMap::new(),
                targets: HashMap::new(),
                log: Vec::new(),
                panic_break: false,
                panic_online: false,
                panic_spawn: false,
                guard_seen: Vec::new(),
                drop_per_break: None,
                steal_bag: false,
            }),
            engine_handle: e.handle(),
        }
    }
    fn tick(&self, t: u64) {
        self.s.borrow_mut().tick = t;
    }
    fn log(&self) -> Vec<Ev> {
        self.s.borrow().log.clone()
    }
    fn breaks(&self) -> Vec<Pos> {
        self.log()
            .into_iter()
            .filter_map(|e| match e {
                Ev::Break(_, p, _) => Some(p),
                _ => None,
            })
            .collect()
    }
}

impl Host for Fake {
    fn now_tick(&self) -> u64 {
        self.s.borrow().tick
    }
    fn mspt(&self) -> f64 {
        self.s.borrow().mspt
    }
    fn is_online(&self, p: PlayerId) -> bool {
        assert!(!self.s.borrow().panic_online, "boom");
        !self.s.borrow().offline.contains(&p)
    }
    fn is_sneaking(&self, _: PlayerId) -> bool {
        false
    }
    fn game_mode(&self, p: PlayerId) -> GameMode {
        self.s
            .borrow()
            .modes
            .get(&p)
            .copied()
            .unwrap_or(GameMode::Survival)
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
    fn is_dead(&self, p: PlayerId) -> bool {
        self.s.borrow().dead.contains(&p)
    }
    fn check_target(&self, _: PlayerId, pos: Pos, _: Option<&str>) -> TargetCheck {
        self.s
            .borrow()
            .targets
            .get(&pos)
            .copied()
            .unwrap_or(TargetCheck::Ok)
    }
    fn break_block_as_player(&self, p: PlayerId, pos: Pos, charge: bool) -> BreakOutcome {
        let guarded = self.engine_handle.is_guarded(p);
        let mut s = self.s.borrow_mut();
        s.guard_seen.push(guarded);
        assert!(!s.panic_break, "boom");
        s.log.push(Ev::Break(p, pos, charge));
        s.breaks += 1;
        if let Some((id, n, xp)) = s.drop_per_break.clone() {
            self.engine_handle.record_drops(p, &[(id, n)], xp);
        }
        if s.steal_bag {
            let _ = self.engine_handle.take_bag(p);
        }
        if s.vanish_after.is_some_and(|n| s.breaks >= n) {
            s.tool = String::new();
        }
        s.outcomes
            .get(&pos)
            .copied()
            .unwrap_or(BreakOutcome::Broken)
    }
    fn add_exhaustion(&self, p: PlayerId, amount: f32) {
        self.s.borrow_mut().log.push(Ev::Exhaust(p, amount));
    }
    fn spawn_item(&self, p: PlayerId, pos: Pos, item: &DropItem) {
        assert!(!self.s.borrow().panic_spawn, "boom");
        self.s.borrow_mut().log.push(Ev::Item(p, pos, item.clone()));
    }
    fn spawn_xp(&self, p: PlayerId, pos: Pos, amount: u32) {
        self.s.borrow_mut().log.push(Ev::Xp(p, pos, amount));
    }
}

fn line(n: i32) -> Vec<Pos> {
    (1..=n).map(|i| Pos::new(i, 0, 0)).collect()
}

fn engine() -> Engine {
    Engine::new(EngineConfig::default())
}

fn settings() -> Settings {
    Settings {
        cooldown: 0,
        ..Settings::default()
    }
}

fn start(e: &mut Engine, h: &Fake, p: PlayerId, vein: Vec<Pos>, s: Settings) {
    e.start_with(h, p, Pos::new(0, 0, 0), vein, s, false)
        .expect("start");
}

// ---------------------------------------------------------------- engine: start

#[test]
fn start_refuses_a_vein_that_is_only_the_source_without_side_effects() {
    let mut e = engine();
    let h = Fake::new(&e);
    let s = Settings::default();
    let r = e.start_with(
        &h,
        P,
        Pos::new(0, 0, 0),
        vec![Pos::new(0, 0, 0); 3],
        s,
        false,
    );
    assert_eq!(r, Err(StartRefusal::EmptyVein));
    assert_eq!(e.cooldown_entries(), 0);
    assert_eq!(e.running(), 0);
}

#[test]
fn start_dedupes_and_drops_the_source_and_keeps_order() {
    let mut e = engine();
    let h = Fake::new(&e);
    let v = vec![
        Pos::new(2, 0, 0),
        Pos::new(0, 0, 0),
        Pos::new(2, 0, 0),
        Pos::new(1, 0, 0),
    ];
    start(&mut e, &h, P, v, settings());
    assert_eq!(e.remaining(P), 2);
    h.tick(101);
    e.tick(&h);
    assert_eq!(h.breaks(), vec![Pos::new(2, 0, 0), Pos::new(1, 0, 0)]);
}

#[test]
fn start_truncates_to_max_queue() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(MAX_QUEUE as i32 + 500), settings());
    assert_eq!(e.remaining(P), MAX_QUEUE);
}

#[test]
fn second_start_is_refused_and_keeps_the_first_job_and_cooldown() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = Settings::default();
    s.cooldown = 50;
    start(&mut e, &h, P, line(3), s.clone());
    let r = e.start_with(&h, P, Pos::new(0, 0, 0), line(9), s, true);
    assert_eq!(r, Err(StartRefusal::AlreadyRunning));
    assert_eq!(e.remaining(P), 3);
    assert!(!e.cooldown_ready(P, 149));
    assert!(e.cooldown_ready(P, 150));
}

#[test]
fn cooldown_is_refused_inside_and_allowed_at_the_boundary() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = Settings::default();
    s.cooldown = 20;
    start(&mut e, &h, P, line(1), s.clone());
    h.tick(101);
    e.tick(&h);
    assert_eq!(e.running(), 0);
    h.tick(119);
    assert_eq!(
        e.start_with(&h, P, Pos::default(), line(1), s.clone(), false),
        Err(StartRefusal::Cooldown)
    );
    h.tick(120);
    assert!(
        e.start_with(&h, P, Pos::default(), line(1), s, false)
            .is_ok()
    );
}

#[test]
fn bypass_neither_checks_nor_sets_the_cooldown() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = Settings::default();
    s.cooldown = 1000;
    e.start_with(&h, P, Pos::default(), line(1), s, true)
        .unwrap();
    assert_eq!(e.cooldown_entries(), 0);
}

#[test]
fn cooldown_arithmetic_saturates_at_the_end_of_time() {
    let mut e = engine();
    let h = Fake::new(&e);
    h.tick(u64::MAX - 5);
    let mut s = Settings::default();
    s.cooldown = u32::MAX;
    s.delay = u32::MAX;
    start(&mut e, &h, P, line(2), s);
    assert!(!e.cooldown_ready(P, u64::MAX - 1));
    e.tick(&h);
    assert_eq!(e.running(), 1);
}

#[test]
fn delay_zero_acts_as_one_and_never_runs_in_the_start_tick() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.delay = 0;
    start(&mut e, &h, P, line(4), s);
    let r = e.tick(&h);
    assert_eq!(r.broken, 0);
    h.tick(101);
    assert_eq!(e.tick(&h).broken, 4);
}

#[test]
fn delay_spaces_the_passes_exactly() {
    let mut e = engine();
    let h = Fake::new(&e);
    e.config.blocks_per_tick = 1;
    let mut s = settings();
    s.delay = 3;
    start(&mut e, &h, P, line(3), s);
    let mut at = Vec::new();
    for t in 100..120 {
        h.tick(t);
        if e.tick(&h).broken > 0 {
            at.push(t);
        }
    }
    assert_eq!(at, vec![103, 106, 109]);
}

#[test]
fn expect_shorter_or_with_empty_entries_is_tolerated() {
    let mut e = engine();
    let h = Fake::new(&e);
    let spec = crate::engine::StartSpec {
        player: P,
        source: Pos::default(),
        vein: line(3),
        expect: vec![String::new()],
        settings: settings(),
        bypass_cooldown: false,
        tool_id: Some("minecraft:air".into()),
    };
    e.start_spec(&h, spec).unwrap();
    h.tick(101);
    // Tool id air is normalised to an empty hand but the host holds a pickaxe: tool changed.
    let r = e.tick(&h);
    assert_eq!(r.stopped, vec![(P, StopReason::ToolChanged)]);
    assert!(h.breaks().is_empty());
}

// ---------------------------------------------------------------- engine: tick

#[test]
fn budget_clamps_zero_and_oversize_values() {
    let mut e = Engine::new(EngineConfig {
        blocks_per_tick: 0,
        global_blocks_per_tick: 0,
        mspt_brake: 40.0,
    });
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(5), settings());
    h.tick(101);
    assert_eq!(e.tick(&h).broken, 1);

    let mut e = Engine::new(EngineConfig {
        blocks_per_tick: u32::MAX,
        global_blocks_per_tick: u32::MAX,
        mspt_brake: 40.0,
    });
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(200), settings());
    h.tick(101);
    assert_eq!(e.tick(&h).broken, 64);
}

#[test]
fn global_budget_is_fair_round_robin() {
    let mut e = Engine::new(EngineConfig {
        blocks_per_tick: 8,
        global_blocks_per_tick: 1,
        mspt_brake: 40.0,
    });
    let h = Fake::new(&e);
    for p in [P, Q, R] {
        start(&mut e, &h, p, line(10), settings());
    }
    let mut order = Vec::new();
    for t in 101..107 {
        h.tick(t);
        let before = h.log().len();
        let r = e.tick(&h);
        assert_eq!(r.broken, 1);
        if let Ev::Break(p, _, _) = h.log()[before].clone() {
            order.push(p);
        }
    }
    assert_eq!(order, vec![P, Q, R, P, Q, R]);
}

#[test]
fn cursor_survives_the_largest_player_id() {
    let mut e = Engine::new(EngineConfig {
        blocks_per_tick: 8,
        global_blocks_per_tick: 1,
        mspt_brake: 40.0,
    });
    let h = Fake::new(&e);
    start(&mut e, &h, u128::MAX, line(4), settings());
    start(&mut e, &h, 5, line(4), settings());
    for t in 101..105 {
        h.tick(t);
        assert_eq!(e.tick(&h).broken, 1);
    }
    let who: Vec<PlayerId> = h
        .log()
        .iter()
        .filter_map(|e| {
            if let Ev::Break(p, ..) = e {
                Some(*p)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(who.iter().filter(|p| **p == 5).count(), 2);
}

#[test]
fn brake_is_strictly_above_and_nan_never_brakes() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.tick(101);
    h.s.borrow_mut().mspt = 40.0;
    assert!(!e.tick(&h).braked);

    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.tick(101);
    h.s.borrow_mut().mspt = 40.0001;
    let r = e.tick(&h);
    assert!(r.braked);
    assert_eq!(r.active, 1);
    assert!(h.breaks().is_empty());
    h.s.borrow_mut().mspt = f64::NAN;
    assert!(!e.tick(&h).braked);
}

#[test]
fn brake_causes_no_catch_up_burst() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(100), settings());
    h.s.borrow_mut().mspt = 99.0;
    for t in 101..130 {
        h.tick(t);
        e.tick(&h);
    }
    h.s.borrow_mut().mspt = 1.0;
    h.tick(130);
    assert_eq!(e.tick(&h).broken, 8);
}

#[test]
fn tool_vanishing_mid_pass_stops_at_once_and_flushes_drops() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(20), s);
    assert!(e.record_drops(P, &[("minecraft:coal".into(), 2)], 3));
    h.s.borrow_mut().vanish_after = Some(3);
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.broken, 3);
    assert_eq!(r.stopped, vec![(P, StopReason::ToolBroken)]);
    assert_eq!(e.running(), 0);
    assert!(
        h.log()
            .iter()
            .any(|ev| matches!(ev, Ev::Item(_, _, i) if i.count == 2))
    );
    assert!(h.log().iter().any(|ev| matches!(ev, Ev::Xp(_, _, 3))));
}

#[test]
fn last_block_breaking_the_tool_reports_a_stop_not_a_clean_finish() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(2), settings());
    h.s.borrow_mut().vanish_after = Some(2);
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.finished, vec![P]);
    assert_eq!(r.stopped.len(), 1);
}

#[test]
fn offline_dead_spectator_stop_before_any_break() {
    for (reason, setup) in [
        (StopReason::Offline, 0),
        (StopReason::Dead, 1),
        (StopReason::Spectator, 2),
    ] {
        let mut e = engine();
        let h = Fake::new(&e);
        start(&mut e, &h, P, line(5), settings());
        match setup {
            0 => {
                h.s.borrow_mut().offline.insert(P);
            }
            1 => {
                h.s.borrow_mut().dead.insert(P);
            }
            _ => {
                h.s.borrow_mut().modes.insert(P, GameMode::Spectator);
            }
        }
        h.tick(101);
        let r = e.tick(&h);
        assert_eq!(r.stopped, vec![(P, reason)]);
        assert!(h.breaks().is_empty());
        assert_eq!(e.running(), 0);
    }
}

#[test]
fn adventure_mode_mid_job_does_not_stop_it() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.s.borrow_mut().modes.insert(P, GameMode::Adventure);
    h.tick(101);
    assert_eq!(e.tick(&h).broken, 3);
}

#[test]
fn target_checks_skip_stop_and_count() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(6), settings());
    {
        let mut s = h.s.borrow_mut();
        s.targets.insert(Pos::new(1, 0, 0), TargetCheck::Changed);
        s.targets.insert(Pos::new(2, 0, 0), TargetCheck::Unloaded);
        s.targets.insert(Pos::new(4, 0, 0), TargetCheck::TooFar);
    }
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!((r.refused, r.unloaded, r.broken), (1, 1, 1));
    assert_eq!(r.stopped, vec![(P, StopReason::TooFar)]);
    assert_eq!(h.breaks(), vec![Pos::new(3, 0, 0)]);
}

#[test]
fn dead_during_check_target_stops_the_job() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.s.borrow_mut()
        .targets
        .insert(Pos::new(2, 0, 0), TargetCheck::Dead);
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.stopped, vec![(P, StopReason::Dead)]);
    assert_eq!(h.breaks().len(), 1);
}

#[test]
fn refused_and_unloaded_breaks_cost_budget_but_not_hunger() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.hunger_per_block = 2.0;
    start(&mut e, &h, P, line(3), s);
    {
        let mut st = h.s.borrow_mut();
        st.outcomes.insert(Pos::new(1, 0, 0), BreakOutcome::Refused);
        st.outcomes
            .insert(Pos::new(2, 0, 0), BreakOutcome::Unloaded);
    }
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!((r.refused, r.unloaded, r.broken), (1, 1, 1));
    let exhaust = h
        .log()
        .iter()
        .filter(|e| matches!(e, Ev::Exhaust(..)))
        .count();
    assert_eq!(exhaust, 1);
}

#[test]
fn hunger_values_are_clamped_and_hostile_values_ignored() {
    for (value, expected) in [
        (f64::NAN, None),
        (f64::INFINITY, None),
        (f64::NEG_INFINITY, None),
        (-3.0, None),
        (0.0, None),
        (0.5, Some(0.5_f32)),
        (1e300, Some(40.0)),
    ] {
        let mut e = engine();
        let h = Fake::new(&e);
        let mut s = settings();
        s.hunger_per_block = value;
        start(&mut e, &h, P, line(1), s);
        h.tick(101);
        e.tick(&h);
        let got = h.log().into_iter().find_map(|ev| match ev {
            Ev::Exhaust(_, a) => Some(a),
            _ => None,
        });
        assert_eq!(got, expected, "hunger {value}");
    }
}

#[test]
fn creative_pays_no_hunger() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.hunger_per_block = 5.0;
    start(&mut e, &h, P, line(3), s);
    h.s.borrow_mut().modes.insert(P, GameMode::Creative);
    h.tick(101);
    e.tick(&h);
    assert!(!h.log().iter().any(|e| matches!(e, Ev::Exhaust(..))));
}

#[test]
fn durability_flag_is_passed_through() {
    for charge in [true, false] {
        let mut e = engine();
        let h = Fake::new(&e);
        let mut s = settings();
        s.durability_decrease = charge;
        start(&mut e, &h, P, line(2), s);
        h.tick(101);
        e.tick(&h);
        assert!(
            h.log()
                .iter()
                .all(|ev| !matches!(ev, Ev::Break(_, _, c) if *c != charge))
        );
    }
}

#[test]
fn guard_is_set_during_every_break_and_balanced_after_a_panic() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.tick(101);
    e.tick(&h);
    assert_eq!(h.s.borrow().guard_seen, vec![true, true, true]);
    assert!(!e.is_guarded(P));

    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.s.borrow_mut().panic_break = true;
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.refused, 3);
    assert!(!e.is_guarded(P));
}

#[test]
fn panicking_host_queries_do_not_unwind_through_the_engine() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    h.s.borrow_mut().panic_online = true;
    h.tick(101);
    let r = e.tick(&h);
    // An unreadable online state counts as offline: the job ends and is flushed.
    assert_eq!(r.stopped, vec![(P, StopReason::Offline)]);
}

#[test]
fn panicking_spawn_during_flush_is_contained() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(1), s);
    e.record_drops(P, &[("minecraft:coal".into(), 1)], 5);
    h.s.borrow_mut().panic_spawn = true;
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.finished, vec![P]);
    // The xp is still paid although the item spawn panicked.
    assert!(h.log().iter().any(|ev| matches!(ev, Ev::Xp(_, _, 5))));
}

#[test]
fn clear_flush_and_cancel_semantics() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(3), s.clone());
    start(&mut e, &h, Q, line(3), s);
    e.record_drops(P, &[("minecraft:coal".into(), 1)], 0);
    e.record_drops(Q, &[("minecraft:coal".into(), 1)], 0);
    e.cancel(Q);
    assert!(e.handle().take_bag(Q).is_none());
    e.clear_flush(&h);
    assert_eq!(e.running(), 0);
    let items = h
        .log()
        .iter()
        .filter(|e| matches!(e, Ev::Item(P, ..)))
        .count();
    assert_eq!(items, 1);
    assert!(!e.cancel_flush(&h, P));
}

#[test]
fn forget_clears_the_cooldown_but_cancel_does_not() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = Settings::default();
    s.cooldown = 100;
    start(&mut e, &h, P, line(2), s);
    e.cancel(P);
    assert!(!e.cooldown_ready(P, 101));
    e.forget(P);
    assert!(e.cooldown_ready(P, 101));
}

#[test]
fn cooldown_map_is_pruned_when_idle() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = Settings::default();
    s.cooldown = 10;
    for p in 0..700_u128 {
        e.start_with(&h, p, Pos::default(), line(1), s.clone(), false)
            .unwrap();
        e.cancel(p);
    }
    assert!(e.cooldown_entries() >= 700);
    h.tick(10_000);
    e.tick(&h);
    assert_eq!(e.cooldown_entries(), 0);
}

// ---------------------------------------------------------------- engine: drop bag

#[test]
fn record_requires_a_merging_job() {
    let mut e = engine();
    let h = Fake::new(&e);
    assert!(!e.record_drops(P, &[("minecraft:coal".into(), 1)], 1));
    start(&mut e, &h, P, line(2), settings());
    assert!(!e.record_drops(P, &[("minecraft:coal".into(), 1)], 1));
}

#[test]
fn record_ignores_zero_counts_and_empty_ids_and_saturates() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(2), s);
    assert!(e.record_drops(
        P,
        &[
            (String::new(), 5),
            ("minecraft:coal".into(), 0),
            ("minecraft:coal".into(), u32::MAX),
            ("minecraft:coal".into(), 10),
        ],
        u32::MAX,
    ));
    assert!(e.record_drops(P, &[], u32::MAX));
    let bag = e.handle().take_bag(P).unwrap();
    assert_eq!(bag.items.len(), 1);
    assert_eq!(bag.items[0].count, u32::MAX);
    assert_eq!(bag.xp, u32::MAX);
    assert!(e.handle().take_bag(P).is_none());
}

#[test]
fn bag_kind_limit_rejects_atomically() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(2), s);
    let many: Vec<DropItem> = (0..MAX_BAG_KINDS)
        .map(|i| DropItem::plain(&format!("minecraft:i{i}"), 1))
        .collect();
    assert!(e.record_items(P, &many, 0));
    let extra = [
        DropItem::plain("minecraft:coal", 1),
        DropItem::plain("minecraft:i0", 4),
    ];
    assert!(!e.record_items(P, &extra, 9));
    let bag = e.handle().take_bag(P).unwrap();
    assert_eq!(bag.items.len(), MAX_BAG_KINDS);
    assert_eq!(bag.items[0].count, 1, "a rejected record changes nothing");
    assert_eq!(bag.xp, 0);
}

#[test]
fn same_id_with_different_components_stays_separate() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(2), s);
    e.record_items(
        P,
        &[
            DropItem::with_snbt("minecraft:diamond_pickaxe", 1, "{a:1}"),
            DropItem::with_snbt("minecraft:diamond_pickaxe", 1, "{a:2}"),
            DropItem::with_snbt("minecraft:diamond_pickaxe", 1, "{a:1}"),
            DropItem::plain("minecraft:diamond_pickaxe", 1),
        ],
        0,
    );
    let bag = e.handle().take_bag(P).unwrap();
    assert_eq!(bag.items.len(), 3);
    assert_eq!(bag.items[0].count, 2);
}

#[test]
fn restart_without_merging_discards_a_stale_bag() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(1), s);
    e.record_drops(P, &[("minecraft:coal".into(), 1)], 0);
    e.cancel(P);
    start(&mut e, &h, P, line(1), settings());
    assert!(e.handle().take_bag(P).is_none());
}

#[test]
fn speed_ticks_boundaries() {
    assert_eq!(mining_speed_extra_ticks(0, 5.0), 0);
    assert_eq!(mining_speed_extra_ticks(10, f64::NAN), 0);
    assert_eq!(mining_speed_extra_ticks(10, f64::INFINITY), 0);
    assert_eq!(mining_speed_extra_ticks(10, f64::NEG_INFINITY), 0);
    assert_eq!(mining_speed_extra_ticks(10, -1.0), 0);
    assert_eq!(mining_speed_extra_ticks(10, 0.04), 0);
    assert_eq!(mining_speed_extra_ticks(10, 0.05), 1);
    assert_eq!(mining_speed_extra_ticks(u32::MAX, 1e300), 1200);
    assert_eq!(mining_speed_extra_ticks(u32::MAX, f64::MAX), 1200);
}

// ---------------------------------------------------------------- decide

fn early() -> Early {
    Early {
        guarded: false,
        server_enabled: true,
        player_enabled: true,
        game_mode: GameMode::Survival,
    }
}

fn facts() -> Facts {
    Facts {
        sneaking: false,
        has_use_permission: true,
        marker_level: 1,
        enchant_max_level: 3,
        cooldown_ready: true,
        bypass_cooldown: false,
        running: false,
        tool_correct: true,
    }
}

#[test]
fn should_veinmine_order_is_documented_order() {
    let mut s = Settings::default();
    s.must_sneak = MustSneak::On;
    s.permission_restricted = true;
    s.min_enchant_level = 2;
    let f = Facts {
        sneaking: false,
        has_use_permission: false,
        marker_level: 0,
        enchant_max_level: 3,
        cooldown_ready: false,
        bypass_cooldown: false,
        running: true,
        tool_correct: false,
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::Sneak));
    let f = Facts {
        sneaking: true,
        ..f
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::Permission));
    let f = Facts {
        has_use_permission: true,
        ..f
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::Marker));
    let f = Facts {
        marker_level: 2,
        ..f
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::Running));
    let f = Facts {
        running: false,
        ..f
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::Cooldown));
    let f = Facts {
        bypass_cooldown: true,
        ..f
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::WrongTool));
    let f = Facts {
        tool_correct: true,
        ..f
    };
    assert_eq!(should_veinmine(&s, &f), Ok(()));
}

#[test]
fn sneak_modes_truth_table() {
    for (mode, sneaking, ok) in [
        (MustSneak::Off, false, true),
        (MustSneak::Off, true, true),
        (MustSneak::On, false, false),
        (MustSneak::On, true, true),
        (MustSneak::Inverted, false, true),
        (MustSneak::Inverted, true, false),
    ] {
        let mut s = Settings::default();
        s.must_sneak = mode;
        let f = Facts {
            sneaking,
            ..facts()
        };
        assert_eq!(should_veinmine(&s, &f).is_ok(), ok, "{mode:?} {sneaking}");
    }
}

#[test]
fn marker_levels_edge() {
    let mut s = Settings::default();
    s.min_enchant_level = u32::MAX;
    let f = Facts {
        marker_level: u32::MAX,
        ..facts()
    };
    assert_eq!(should_veinmine(&s, &f), Ok(()));
    let f = Facts {
        marker_level: u32::MAX - 1,
        ..facts()
    };
    assert_eq!(should_veinmine(&s, &f), Err(Skip::Marker));
    s.min_enchant_level = 0;
    let f = Facts {
        marker_level: 0,
        ..facts()
    };
    assert_eq!(should_veinmine(&s, &f), Ok(()));
}

#[test]
fn pre_check_covers_every_mode_and_priority() {
    let mut e = early();
    e.player_enabled = false;
    e.game_mode = GameMode::Adventure;
    assert_eq!(pre_check(&e), Err(Skip::PlayerOff));
    let mut e = early();
    e.game_mode = GameMode::Creative;
    assert_eq!(pre_check(&e), Ok(()));
}

#[test]
fn tool_rules_survive_garbage() {
    for text in [
        "",
        "{",
        "}",
        "[",
        "{rules:",
        "{rules:[}",
        "{rules:[{blocks:}]}",
        "{rules:[{blocks:\"unterminated}]}",
        "{rules:[{blocks:[\"a\",]}]}",
        "{rules:{}}",
        "{rules:[1,2,3]}",
        "\u{0}\u{1}",
        "{rules:[{blocks:\"\\",
        "{\"rules\":[{\"blocks\":\"#minecraft:x\",\"correct_for_drops\":true}]}",
    ] {
        let _ = ToolRules::parse(text);
    }
    let deep = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    assert!(ToolRules::parse(&deep).is_none());
    let huge = format!("{{rules:[{}]}}", "{blocks:\"a\"},".repeat(20_000));
    assert!(ToolRules::parse(&huge).is_none());
}

#[test]
fn tool_rules_first_deciding_rule_wins() {
    let reg = FakeRegistry::sample();
    let r = ToolRules::parse(
        "{rules:[{blocks:\"minecraft:stone\",correct_for_drops:false},\
         {blocks:\"minecraft:stone\",correct_for_drops:true}],default_mining_speed:1.0}",
    )
    .unwrap();
    assert!(!r.correct_for_drops(&reg, "minecraft:stone"));
    // A rule without a verdict does not decide; the next one does.
    let r = ToolRules::parse(
        "{rules:[{blocks:\"minecraft:stone\",speed:2.0},\
         {blocks:\"minecraft:stone\",correct_for_drops:1b}]}",
    )
    .unwrap();
    assert!(r.correct_for_drops(&reg, "minecraft:stone"));
    assert!(!r.correct_for_drops(&reg, "minecraft:dirt"));
    let empty = ToolRules::parse("{rules:[]}").unwrap();
    assert!(empty.is_empty());
    assert!(!empty.correct_for_drops(&reg, "minecraft:stone"));
}

#[test]
fn tool_correctness_basics() {
    let reg = FakeRegistry::sample();
    assert!(tool_is_correct(&reg, "minecraft:stone", None, false));
    assert!(!tool_is_correct(&reg, "minecraft:stone", None, true));
    // An empty-string tool is a tool of unknown kind and must not panic.
    let _ = tool_is_correct(&reg, "minecraft:stone", Some(""), true);
    let _ = tool_is_correct_with(&reg, "", Some("x"), true, None);
    let rules = ToolRules::parse("{rules:[]}").unwrap();
    assert!(!tool_is_correct_with(
        &reg,
        "minecraft:stone",
        Some("t"),
        true,
        Some(&rules)
    ));
    assert!(tool_is_correct_with(
        &reg,
        "minecraft:stone",
        Some("t"),
        false,
        Some(&rules)
    ));
}

#[test]
fn budget_resets_per_tick_and_saturates() {
    let b = Budget::default();
    assert_eq!(b.remaining(5, 10), 10);
    b.spend(5, 4);
    assert_eq!(b.remaining(5, 10), 6);
    b.spend(5, usize::MAX);
    assert_eq!(b.remaining(5, 10), 0);
    assert_eq!(b.remaining(6, 10), 10);
    b.spend(6, 1);
    assert_eq!(b.remaining(6, 10), 9);
}

#[test]
fn cooldown_mirror_edges() {
    let c = Cooldowns::default();
    assert!(c.ready(1, 0));
    c.set(1, 100, 20);
    assert!(!c.ready(1, 119));
    assert!(c.ready(1, 120));
    assert_eq!(c.left(1, 110), 10);
    assert_eq!(c.left(1, 500), 0);
    c.set(1, 100, 0);
    assert!(c.ready(1, 100));
    assert!(c.is_empty());
    c.set(2, u64::MAX, u32::MAX);
    assert_eq!(c.left(2, 0), u64::MAX);
    c.sweep(10);
    assert_eq!(c.len(), 1);
    c.forget(2);
    assert!(c.is_empty());
}

#[test]
fn search_cache_bounds_and_age() {
    let c: SearchCache<u32> = SearchCache::default();
    c.put(1, 100, (1, 2, 3), 7);
    assert_eq!(c.get(1, 100, (1, 2, 3), 0), Some(7));
    assert_eq!(c.get(1, 101, (1, 2, 3), 0), None);
    assert_eq!(c.get(1, 100, (1, 2, 4), 5), None);
    // A clock that went backwards still answers.
    assert_eq!(c.get(1, 50, (1, 2, 3), 0), Some(7));
    for p in 2..(crate::decide::SEARCH_CACHE_MAX as u128 + 50) {
        c.put(p, 100, (0, 0, 0), 1);
    }
    assert_eq!(c.len(), crate::decide::SEARCH_CACHE_MAX);
    c.put(1, 100, (9, 9, 9), 8);
    assert_eq!(c.get(1, 100, (9, 9, 9), 0), Some(8));
    c.sweep(1_000_000, 10);
    assert!(c.is_empty());
}

#[test]
fn modifier_amount_range() {
    assert_eq!(modifier_amount(0.0, 10), 0.0);
    assert_eq!(modifier_amount(f64::NAN, 10), 0.0);
    assert_eq!(modifier_amount(-1.0, 10), 0.0);
    assert_eq!(modifier_amount(1.0, 0), 0.0);
    assert_eq!(modifier_amount(f64::INFINITY, 10), 0.0);
    let m = modifier_amount(1e300, u32::MAX);
    assert!((-1.0..=0.0).contains(&m));
    assert!((modifier_amount(1.0, 1) + 0.5).abs() < 1e-12);
}

#[test]
fn view_direction_is_a_unit_vector_for_any_angle() {
    for (y, p) in [(0.0, 0.0), (90.0, 45.0), (-720.5, 90.0), (1e9, -90.0)] {
        let (x, yy, z) = crate::decide::view_direction(y, p);
        assert!(((x * x + yy * yy + z * z) - 1.0).abs() < 1e-6);
    }
}

// ---------------------------------------------------------------- enchant

#[test]
fn enchant_levels() {
    assert_eq!(enchant::clamp_level(0, 3), 1);
    assert_eq!(enchant::clamp_level(u32::MAX, 3), 3);
    assert_eq!(enchant::clamp_level(5, 0), 1);
    assert_eq!(enchant::clamp_level(2, u32::MAX), 2);
    assert_eq!(enchant::level_from_stored(-1), 0);
    assert_eq!(enchant::level_from_stored(i32::MIN), 0);
    assert_eq!(enchant::level_from_stored(i32::MAX), i32::MAX as u32);
    assert_eq!(enchant::roman(0), None);
    assert_eq!(enchant::roman(10), Some("X"));
    assert_eq!(enchant::roman(11), None);
    assert_eq!(enchant::roman(u32::MAX), None);
    assert_eq!(enchant::lore_line(0), "Veinminer 0");
    assert_eq!(enchant::lore_line(11), "Veinminer 11");
    assert!(enchant::passes(0, 0, 0));
    assert!(!enchant::passes(0, 1, 3));
    assert!(enchant::passes(1, 1, 3));
}

#[test]
fn every_lore_line_is_recognised_as_the_marker() {
    for level in 0..=300 {
        assert!(enchant::is_marker_element(&format!(
            "{{text:\"{}\"}}",
            enchant::lore_line(level)
        )));
    }
    assert!(enchant::is_marker_element("'{\"text\":\"Veinminer II\"}'"));
    assert!(!enchant::is_marker_element("\"Veinminer is great\""));
    assert!(!enchant::is_marker_element("\"Veinminer \""));
    assert!(!enchant::is_marker_element(""));
    assert!(!enchant::is_marker_element("\"Veinminers II\""));
}

#[test]
fn lore_list_parsing_is_total() {
    for text in [
        "",
        "[",
        "]",
        "[]",
        "[,]",
        "[,,]",
        "[\"a\"",
        "[\"a\\\"]",
        "[{]",
        "[}]",
        "[(]",
        "[a,,b]",
        "  [ a , b ]  ",
        "[\"a,b\",'c,d']",
        "[[1,2],{k:[3]}]",
        "[\"\\\\\",x]",
    ] {
        let _ = enchant::split_list_elements(text);
        let _ = enchant::strip_lore(text);
        let _ = enchant::merge_lore(Some(text), "\"x\"");
    }
    assert_eq!(enchant::split_list_elements("[]"), Some(vec![]));
    assert_eq!(
        enchant::split_list_elements("[,]").map(|v| v.len()),
        Some(0)
    );
    assert_eq!(
        enchant::split_list_elements("[\"a\\\\\",b]").unwrap().len(),
        2
    );
    assert_eq!(
        enchant::split_list_elements("[\"a,b\",'c,d']")
            .unwrap()
            .len(),
        2
    );
    assert_eq!(enchant::split_list_elements("[(1,2),3]").unwrap().len(), 2);
    assert!(enchant::split_list_elements("[}{]").is_none());
    assert!(enchant::split_list_elements("[\"a").is_none());
}

#[test]
fn merge_and_strip_lore_roundtrip() {
    let m = enchant::merge_lore(Some("[\"keep\"]"), "\"Veinminer III\"");
    assert_eq!(m, "[\"keep\",\"Veinminer III\"]");
    let again = enchant::merge_lore(Some(&m), "\"Veinminer I\"");
    assert_eq!(again, "[\"keep\",\"Veinminer I\"]");
    assert_eq!(enchant::strip_lore(&again).as_deref(), Some("[\"keep\"]"));
    assert_eq!(enchant::strip_lore("[\"Veinminer I\"]"), None);
    assert_eq!(enchant::strip_lore("garbage"), None);
    assert_eq!(enchant::merge_lore(None, "\"x\""), "[\"x\"]");
    assert_eq!(enchant::merge_lore(Some("garbage"), "\"x\""), "[\"x\"]");
}

// ---------------------------------------------------------------- host helpers

#[test]
fn int_components() {
    for (text, want) in [
        ("0", Some(0)),
        ("12", Some(12)),
        (" 12i ", Some(12)),
        ("+7", Some(7)),
        ("+7s", Some(7)),
        ("4294967295", Some(u32::MAX)),
        ("4294967296", None),
        ("-1", None),
        ("", None),
        ("i", None),
        ("+", None),
        ("1.5", None),
        ("1e3", None),
        ("0x10", None),
        ("12ii", None),
    ] {
        assert_eq!(host::parse_int_component(text), want, "{text:?}");
    }
}

#[test]
fn tool_from_parts_edges() {
    // Damage exactly one below max and exactly at max.
    let t = host::tool_from_parts("minecraft:iron_pickaxe", Some("249"), None, 250, 0);
    assert_eq!((t.damage, t.max_damage), (249, 250));
    let t = host::tool_from_parts("minecraft:iron_pickaxe", Some("250"), None, 250, 0);
    assert_eq!(t.damage, 250);
    // Not damageable.
    let t = host::tool_from_parts("minecraft:stick", Some("5"), None, 0, 0);
    assert_eq!((t.damage, t.max_damage), (0, 0));
    // A max_damage component of zero makes it undamageable.
    let t = host::tool_from_parts("minecraft:iron_pickaxe", Some("5"), Some("0"), 250, 0);
    assert_eq!(t.max_damage, 0);
    // Malformed components fall back to the defaults.
    let t = host::tool_from_parts("minecraft:iron_pickaxe", Some("x"), Some("y"), 250, 2);
    assert_eq!((t.damage, t.max_damage, t.marker_level), (0, 250, 2));
    // Blank and air ids are an empty hand with no marker.
    for id in ["", "  ", "minecraft:air", "AIR", "#minecraft:air"] {
        let t = host::tool_from_parts(id, Some("5"), None, 10, 9);
        assert_eq!(t.marker_level, 0, "{id:?}");
        assert!(t.id == "minecraft:air", "{id:?}");
    }
}

#[test]
fn stacks_and_xp_edges() {
    assert!(host::split_stacks(0, 64).is_empty());
    assert_eq!(host::split_stacks(5, 0), vec![1; 5]);
    assert_eq!(host::split_stacks(u32::MAX, u32::MAX), vec![u32::MAX]);
    let capped = host::split_stacks(u32::MAX, 1);
    assert_eq!(capped.len(), host::MAX_STACKS);
    assert_eq!(host::split_stacks(1024 * 64, 64).len(), 1024);
    assert_eq!(host::split_stacks(130, 64), vec![64, 64, 2]);
    assert!(host::split_xp(0).is_empty());
    assert_eq!(host::split_xp(1), vec![1]);
    for amount in [2, 6, 7, 8, 2477, 2478, 100_000, 5_000_000, u32::MAX] {
        let orbs = host::split_xp(amount);
        assert!(orbs.len() <= 256);
        assert!(orbs.iter().all(|o| *o >= 1 && *o <= 32_767));
        let sum: u64 = orbs.iter().map(|o| u64::from(*o)).sum();
        assert!(sum <= u64::from(amount));
        if amount < 5_000_000 {
            assert_eq!(sum, u64::from(amount));
        }
    }
}

#[test]
fn item_and_orb_nbt_edges() {
    assert!(host::item_entity_nbt("minecraft:stone", 0).is_none());
    assert!(host::item_entity_nbt("", 1).is_none());
    assert!(host::item_entity_nbt("a:b\"c", 1).is_none());
    assert!(host::item_entity_nbt("a:b}", 1).is_none());
    assert!(
        host::item_entity_nbt("Stone", 1)
            .unwrap()
            .contains("minecraft:stone")
    );
    assert_eq!(host::xp_orb_nbt(u32::MAX), "{Value:32767s}");
    assert_eq!(host::xp_orb_nbt(0), "{Value:0s}");
}

#[test]
fn exhaustion_is_always_in_range() {
    for cur in [f64::NAN, f64::INFINITY, -5.0, 0.0, 39.9, 40.0, 1e9] {
        for add in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            0.5,
            1e30,
        ] {
            let v = host::exhaustion_after(cur, add);
            assert!((0.0..=40.0).contains(&v), "{cur} {add} -> {v}");
        }
    }
}

#[test]
fn restore_plan_edges() {
    let b = |item_present, damage| host::Snapshot {
        item_present,
        damage,
    };
    // Mending repaired during the break: still put the tool back to the old damage.
    let plan = host::plan_restore(&b(true, Some(10)), Some(&b(true, Some(5))), false, false);
    assert_eq!(plan.damage, Some(10));
    // Tool gone.
    let plan = host::plan_restore(&b(true, Some(10)), Some(&b(false, None)), false, false);
    assert!(plan.is_empty());
    // Nothing in hand before: do not touch what appeared.
    let plan = host::plan_restore(&b(false, None), Some(&b(true, Some(3))), false, false);
    assert!(plan.is_empty());
    // Unreadable after.
    assert!(host::plan_restore(&b(true, Some(1)), None, false, false).is_empty());
    // Damage 0 vs absent is no change.
    assert!(host::plan_restore(&b(true, None), Some(&b(true, Some(0))), false, false).is_empty());
}

#[test]
fn break_distance_edges() {
    let at = (0.5, 0.5, 0.5);
    assert!(host::within_break_distance(at, Pos::new(0, 0, 0)));
    assert!(host::within_break_distance(at, Pos::new(128, 0, 0)));
    assert!(!host::within_break_distance(at, Pos::new(129, 0, 0)));
    assert!(!host::within_break_distance(
        (f64::NAN, 0.0, 0.0),
        Pos::new(0, 0, 0)
    ));
    assert!(!host::within_break_distance(
        (f64::INFINITY, 0.0, 0.0),
        Pos::new(0, 0, 0)
    ));
    assert!(!host::within_break_distance(
        at,
        Pos::new(i32::MAX, i32::MAX, i32::MAX)
    ));
}

#[test]
fn id_normalisation_edges() {
    assert_eq!(host::normalize_id("  #Stone "), "minecraft:stone");
    assert_eq!(host::normalize_id("##x"), "minecraft:x");
    assert_eq!(host::normalize_id("# "), "");
    assert_eq!(host::normalize_id("a:B"), "a:b");
    assert!(!host::valid_resource_id("a:"));
    assert!(!host::valid_resource_id(":a"));
    assert!(!host::valid_resource_id("a:b:c"));
    assert!(!host::valid_resource_id("a/b:c"));
    assert!(host::valid_resource_id("a:b/c"));
    assert!(!host::valid_resource_id("A:b"));
    assert_eq!(host::game_mode_from_raw(u32::MAX), GameMode::Survival);
}

#[test]
fn drops_recorded_re_entrantly_are_flushed_once_at_the_source() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(5), s);
    h.s.borrow_mut().drop_per_break = Some(("minecraft:coal".into(), 2, 1));
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.finished, vec![P]);
    let items: Vec<_> = h
        .log()
        .into_iter()
        .filter_map(|ev| match ev {
            Ev::Item(_, pos, i) => Some((pos, i.count)),
            _ => None,
        })
        .collect();
    assert_eq!(items, vec![(Pos::new(0, 0, 0), 10)]);
    assert!(h.log().iter().any(|ev| matches!(ev, Ev::Xp(_, _, 5))));
}

#[test]
fn bag_taken_away_mid_pass_does_not_break_the_job() {
    let mut e = engine();
    let h = Fake::new(&e);
    let mut s = settings();
    s.merge_item_drops = true;
    start(&mut e, &h, P, line(3), s);
    {
        let mut st = h.s.borrow_mut();
        st.drop_per_break = Some(("minecraft:coal".into(), 1, 0));
        st.steal_bag = true;
    }
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.broken, 3);
    assert!(!h.log().iter().any(|ev| matches!(ev, Ev::Item(..))));
}

#[test]
fn one_players_stop_does_not_touch_another_job() {
    let mut e = engine();
    let h = Fake::new(&e);
    start(&mut e, &h, P, line(3), settings());
    start(&mut e, &h, Q, line(3), settings());
    h.s.borrow_mut().offline.insert(P);
    h.tick(101);
    let r = e.tick(&h);
    assert_eq!(r.stopped, vec![(P, StopReason::Offline)]);
    assert_eq!(r.broken, 3);
    assert_eq!(r.finished.len(), 2);
}
