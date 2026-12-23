//! The SDK wiring: event handlers, the per-job tasks, the preview task, the mining speed
//! modifier and the real [`Effects`].
//!
//! The decisions live in [`crate::decide`] (pure) and the state in [`crate::plugin`]. This file
//! only reads the server, calls those, and schedules.
//!
//! # Threading and re-entrancy
//!
//! * `BlockBreak` and `BlockDrop` fire while a job breaks blocks (the engine is borrowed and its
//!   mutex is held by the job's task). The handlers therefore never lock an engine: they use the
//!   [`EngineHandle`](crate::engine::EngineHandle) of the job (`is_guarded`, `record_drops`).
//! * Nothing is broken inside a handler. A handler validates, queues, and a task on
//!   `Owner::Entity(player)` runs the vein on the following ticks (host-sdk.md 2.3). Each job
//!   owns a short-lived [`Engine`]: the host adapter can only touch the player and world its
//!   callback context owns, so one engine per player keeps every call on the right owner.
//! * Follow-ups use `scheduler::run_on`, never a nested call.
//! * The decision of the `BlockBreak` handler lives in [`process_break`], which `debug break`
//!   calls as well: a live test exercises everything except the event registration. The host
//!   does not run a non-nested handler for a break the plugin itself caused, so `debug break`
//!   decides first and breaks the first block itself.
//! * `BlockBreak` is handled at `Priority::MONITOR` with `ignore_cancelled`: protection plugins
//!   that cancel at HIGH or HIGHEST have spoken by then, so a refused source block never queues
//!   a vein. The handler changes nothing in the event. `BlockDrop` is changed (merged drops), so
//!   it runs at HIGHEST, after the other plugins changed the drops, and skips cancelled events.
//! * Merged drops are never lost: every path that ends a job while blocks are already destroyed
//!   (world change, game mode change, world unload, quit, disable, a stuck job, reload) delivers
//!   the bag, at the source when it is loaded, else to the player.
//! * `autoUpdate`: the SDK has no HTTP capability, so there is nothing to check. The setting is
//!   accepted and does nothing (the plugin never downloads anything either way).

use std::sync::{Arc, Mutex};

use soulshale_plugin::abi::block_state;
use soulshale_plugin::abi::worlds::{ray_hit, raytrace_flag};
use soulshale_plugin::prelude::*;
use soulshale_plugin::scheduler::{self, TaskId};
use soulshale_plugin::services::{self, ServicePriority};
use soulshale_plugin::{BlockAction, Concurrent, Key, abi, event, item_type, server};

use crate::commands::{DEBUG_MAX_REACH, refuse_reason, shorten, within_reach};
use crate::control::DebugReq;
use crate::decide::{
    Early, Facts, Skip, ToolRules, any_speed_modifier, eye_height, lock, modifier_amount,
    pre_check, should_veinmine, tool_is_correct_with, view_direction,
};
use crate::enchant;
use crate::engine::{DropBag, DropItem, Engine, Host, PlayerId, StartRefusal, StartSpec};
use crate::host::{
    Delivery, SdkHost, SdkRegistry, SdkWorld, deliver_item, deliver_xp, normalize_id,
};
use crate::lang::{Msg, msg};
use crate::model::{PluginConfig, Settings};
use crate::plugin::{
    DebugWatch, Effects, JobInfo, SEARCH_REUSE_TICKS, Veinminer, cooldown_left, sanitize_locale,
};
use crate::preview::draw;
use crate::rules::Rules;
use crate::vein::{DEFAULT_LOOKUP_BUDGET, Pos, find_vein_budget};

/// Fixed id of the mining speed modifier (removable by id, host-sdk.md 5).
pub const SPEED_MODIFIER_ID: &str = "soulshale_veinminer:slow";
/// The attribute that scales how fast a player digs.
pub const SPEED_ATTRIBUTE: &str = "minecraft:block_break_speed";
/// How far (blocks) the preview looks.
pub const PREVIEW_REACH: f64 = 6.0;
/// The held item slot (for `debug hold`).
const MAIN_HAND: &str = "weapon.mainhand";
/// Ticks between sweeps (cooldowns, stuck jobs, search caches).
const SWEEP_TICKS: u64 = 100;
/// Lookup budget of the searches that only size a vein (preview, mining speed).
const SIZING_LOOKUP_BUDGET: usize = 5_000;
/// Fewest ticks between two `BlockDamage` searches of one player.
const DAMAGE_SEARCH_TICKS: u64 = 5;

fn bpos(p: BlockPos) -> Pos {
    Pos::new(p.x, p.y, p.z)
}

// ---------------------------------------------------------------------------------------------
// Effects
// ---------------------------------------------------------------------------------------------

/// The real [`Effects`]: background jobs, marker writes and preview cleanup on the right owners.
#[derive(Default)]
pub struct SdkEffects {
    plugin_config: Mutex<Option<Arc<std::sync::RwLock<PluginConfig>>>>,
}

impl SdkEffects {
    /// Gives the effects the live plugin config (for the preview cleanup).
    pub fn attach(&self, vm: &Veinminer) {
        *lock(&self.plugin_config) = Some(Arc::clone(&vm.plugin_config));
    }

    fn preview_config(&self) -> crate::model::PreviewConfig {
        lock(&self.plugin_config)
            .as_ref()
            .map(|c| {
                c.read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .preview
                    .clone()
            })
            .unwrap_or_default()
    }
}

fn tell(player: Uuid, text: &str) {
    let _ = Player::new(player).send(Text::mini(text));
}

impl Effects for SdkEffects {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
        // `run_async` consumes its closure even when it fails, so the job waits in a cell the
        // closure and the error path share.
        type Cell = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;
        let cell: Cell = Arc::new(Mutex::new(Some(job)));
        let for_task = Arc::clone(&cell);
        let scheduled = scheduler::run_async(move || {
            let job = lock(&for_task).take();
            if let Some(job) = job {
                job();
            }
        });
        match scheduled {
            Ok(_) => Ok(()),
            Err(_) => match lock(&cell).take() {
                Some(job) => Err(job),
                None => Ok(()),
            },
        }
    }

    fn enchant_give(&self, player: Uuid, level: u32, max_level: u32) {
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            match enchant::mark_held(ctx, player, level, max_level) {
                Ok(_) => tell(player, &msg("en", Msg::Done, &[])),
                Err(e) => tell(player, &msg("en", Msg::Failed, &[&e.to_string()])),
            }
            Ok(())
        });
    }

    fn enchant_remove(&self, player: Uuid) {
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            match enchant::unmark_held(ctx, player) {
                Ok(()) => tell(player, &msg("en", Msg::Done, &[])),
                Err(e) => tell(player, &msg("en", Msg::Failed, &[&e.to_string()])),
            }
            Ok(())
        });
    }

    fn preview_off(&self, player: PlayerId, shown: Vec<Pos>) {
        let config = self.preview_config();
        let uuid = Uuid::from_u128(player);
        let _ = scheduler::run_on(Owner::of_entity(uuid), 0, move |ctx| {
            if let Ok(info) = Player::new(uuid).info() {
                draw::remove(ctx, uuid, info.world, &config, &shown);
            }
            Ok(())
        });
    }

    fn refresh_config_file(&self) -> Result<(), String> {
        soulshale_plugin::raw::data::config_load(crate::model::DEFAULT_CONFIG)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn warn(&self, message: &str) {
        soulshale_plugin::warn!("{message}");
    }

    fn sync_placeholders(&self, vm: &Veinminer) {
        register_placeholders(vm);
    }

    fn debug(&self, vm: &Veinminer, req: DebugReq, sender: Option<Uuid>) -> Result<(), String> {
        let player = req.player();
        if let Some(why) = refuse_reason(Player::new(player).info().is_ok(), true, true) {
            return Err(why.to_owned());
        }
        let vm = vm.clone();
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            debug_run(&vm, ctx, &req, sender);
            Ok(())
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Diagnostics (`/veinminer debug`)
// ---------------------------------------------------------------------------------------------

/// One diagnostics line to the sender (a player's chat, or the log for the console).
fn say(sender: Option<Uuid>, line: &str) {
    let line = shorten(line, 300);
    match sender {
        Some(p) => tell(p, &msg("en", Msg::ListEntry, &[&line])),
        None => soulshale_plugin::info!("debug: {line}"),
    }
}

/// Checks reach and loading of a debug target block; says why and returns `None` when refused.
fn debug_target(
    ctx: &Ctx<'_>,
    player: Uuid,
    world: WorldHandle,
    pos: (i32, i32, i32),
    sender: Option<Uuid>,
) -> Option<BlockPos> {
    let reach = ctx
        .player(player)
        .state()
        .is_ok_and(|s| within_reach((s.pos.x, s.pos.y, s.pos.z), pos, DEBUG_MAX_REACH));
    let at = BlockPos {
        x: pos.0,
        y: pos.1,
        z: pos.2,
    };
    let loaded = ctx
        .world(world)
        .block(at)
        .is_ok_and(|s| s.0 != block_state::NONE);
    if let Some(why) = refuse_reason(true, reach, loaded) {
        say(sender, why);
        return None;
    }
    Some(at)
}

fn debug_run(vm: &Veinminer, ctx: &Ctx<'_>, req: &DebugReq, sender: Option<Uuid>) {
    let player = req.player();
    let Ok(info) = Player::new(player).info() else {
        say(sender, "the player is not online");
        return;
    };
    let world = info.world;
    match req {
        DebugReq::Break { pos, .. } => {
            if let Some(at) = debug_target(ctx, player, world, *pos, sender) {
                debug_break(vm, ctx, player, world, at, sender);
            }
        }
        DebugReq::Vein { pos, .. } => {
            if let Some(at) = debug_target(ctx, player, world, *pos, sender) {
                debug_vein(vm, ctx, player, world, at, sender);
            }
        }
        DebugReq::Hold { item, count, .. } => debug_hold(ctx, player, item, *count, sender),
        DebugReq::State { .. } => debug_state(vm, ctx, player, sender),
    }
}

/// Runs the SAME decision pipeline as the `BlockBreak` handler ([`process_break`]: checks, vein
/// search, queue) and then breaks the first block itself through the host, like the player's dig
/// would. (The host does not run our non-nested handler for a break the plugin causes, so the
/// event alone could never start a job from here.) The watch ends with the job.
fn debug_break(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    player: Uuid,
    world: WorldHandle,
    at: BlockPos,
    sender: Option<Uuid>,
) {
    let id = player.to_u128();
    if lock(&vm.side.active).contains(&id) {
        say(sender, "a vein job of this player is still running");
        return;
    }
    let host = SdkHost::new(ctx, vm.side.sneak.clone());
    let tool = host.held_tool(id);
    lock(&vm.side.debug_watch).insert(
        id,
        DebugWatch {
            sender,
            start_tick: host.now_tick(),
            damage_before: (tool.max_damage > 0).then_some(tool.damage),
            exhaustion_before: ctx.player(player).exhaustion().unwrap_or(0.0),
            ..DebugWatch::default()
        },
    );
    let decision = process_break(vm, ctx, world, player, at);
    let broke = break_first_block(ctx, world, player, at);
    say(
        sender,
        &format!(
            "break at {} {} {}: {}",
            at.x,
            at.y,
            at.z,
            if broke { "broke" } else { "not broken" }
        ),
    );
    match decision {
        Decision::Started(n) if broke => {
            say(
                sender,
                &format!("a vein job of {n} block(s) started; the summary follows in the log"),
            );
        }
        Decision::Started(_) => {
            // The first block was refused: the vein would not have started in a real dig.
            vm.side.request_cancel(id, true);
            say(
                sender,
                "the first block was refused: the vein job is cancelled",
            );
        }
        Decision::Skipped(why) => {
            if let Some(w) = lock(&vm.side.debug_watch).remove(&id) {
                let line = w.summary(host.now_tick(), None, 0.0);
                soulshale_plugin::info!("{line} (no vein job started: {why})");
            }
            say(sender, &format!("no vein job started: {why}"));
        }
    }
}

/// The player's own first break of a dig: the vanilla break as the player.
fn break_first_block(ctx: &Ctx<'_>, world: WorldHandle, player: Uuid, at: BlockPos) -> bool {
    let action = BlockAction::break_as_player().target(player);
    let done = ctx.world(world).block_entity_at(at).act(&action);
    matches!(&done, Ok(v) if v.as_bool() == Some(true))
}

/// Called when a job ends: logs the summary of a watched `debug break`.
fn debug_finish(run: &Run, ctx: &Ctx<'_>) {
    let id = run.uuid.to_u128();
    let Some(w) = lock(&run.vm.side.debug_watch).remove(&id) else {
        return;
    };
    let host = SdkHost::new(ctx, run.vm.side.sneak.clone());
    let tool = host.held_tool(id);
    let damage = (tool.max_damage > 0).then_some(tool.damage);
    let exhaustion = ctx.player(run.uuid).exhaustion().unwrap_or(0.0);
    let line = w.summary(host.now_tick(), damage, exhaustion);
    soulshale_plugin::info!("{line}");
    say(w.sender, &line);
}

/// Dry run: the vein and the effective settings for a block, nothing is broken.
fn debug_vein(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    player: Uuid,
    world: WorldHandle,
    at: BlockPos,
    sender: Option<Uuid>,
) {
    match evaluate(
        vm,
        ctx,
        player.to_u128(),
        world,
        bpos(at),
        Search::sizing(true, None),
    ) {
        Ok(plan) => {
            say(
                sender,
                &format!("vein: {} block(s) besides the source", plan.vein.len()),
            );
            say(sender, &format!("settings: {:?}", plan.settings));
            for p in plan.vein.iter().take(5) {
                say(sender, &format!("at {} {} {}", p.x, p.y, p.z));
            }
        }
        Err(why) => say(sender, &format!("no vein: {why:?}")),
    }
}

/// Puts the item in the main hand.
fn debug_hold(ctx: &Ctx<'_>, player: Uuid, item: &str, count: u32, sender: Option<Uuid>) {
    let id = normalize_id(item);
    let Ok(kind) = Key::of(&id) else {
        say(sender, "not an item id");
        return;
    };
    let Ok(info) = item_type(kind) else {
        say(sender, "unknown item");
        return;
    };
    let count = count.min(info.max_stack_size.max(1));
    let given = ItemStack::new(kind, count)
        .and_then(|stack| ctx.player(player).set_slot(MAIN_HAND, &stack));
    match given {
        Ok(()) => say(sender, &format!("holding {count} x {id}")),
        Err(e) => say(sender, &format!("could not give the item: {e}")),
    }
}

/// The per-player state.
fn debug_state(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid, sender: Option<Uuid>) {
    let id = player.to_u128();
    let side = &vm.side;
    let host = SdkHost::new(ctx, side.sneak.clone());
    let now = host.now_tick();
    let tool = host.held_tool(id);
    let on = |b: bool| if b { "on" } else { "off" };
    let running = lock(&side.active).contains(&id);
    let preview = lock(&vm.preview).is_enabled(id);
    let left = cooldown_left(|t| side.cooldowns.ready(id, now + t));
    say(
        sender,
        &format!(
            "toggles: veinmining {} preview {} sneaking {}",
            on(side.player_enabled(id)),
            on(preview),
            on(host.is_sneaking(id))
        ),
    );
    say(
        sender,
        &format!(
            "cooldown left: {left} tick(s); job running: {running}; guard flag: {}",
            guarded(vm, id)
        ),
    );
    say(
        sender,
        &format!(
            "held tool: {} damage {}/{} marker level {}",
            if tool.id.is_empty() {
                "(none)"
            } else {
                &tool.id
            },
            tool.damage,
            tool.max_damage,
            tool.marker_level
        ),
    );
}

// ---------------------------------------------------------------------------------------------
// The decision for one break
// ---------------------------------------------------------------------------------------------

/// A vein that may start.
#[derive(Clone, Debug)]
pub struct Plan {
    pub source: Pos,
    pub vein: Vec<Pos>,
    /// The block id at each position of `vein` when it was planned (re-checked before the break).
    pub ids: Vec<String>,
    pub settings: Settings,
    pub bypass_cooldown: bool,
    /// The held item when the plan was made, at the start of the first break (empty = empty
    /// hand). The job stops when it changes or goes away.
    pub tool_id: String,
    /// A cap (chain length or lookup budget) cut the vein.
    pub capped: bool,
}

/// Why there is no plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPlan {
    Skip(Skip),
    /// No group or block list matches (or the tool is not allowed).
    NoRule,
    /// The vein is just the source block.
    Empty,
}

/// How a search is bounded.
#[derive(Clone, Copy, Debug)]
struct Search {
    /// A preview or a size probe: ignores the cooldown and a running job.
    preview: bool,
    /// Most block lookups.
    budget: usize,
    /// Extra cap on the chain length (the preview shows at most `maxBlocks`).
    chain_cap: Option<u32>,
}

impl Search {
    /// The search of a real break.
    const BREAK: Self = Self {
        preview: false,
        budget: DEFAULT_LOOKUP_BUDGET,
        chain_cap: None,
    };

    /// A search that only sizes or draws a vein.
    const fn sizing(preview: bool, chain_cap: Option<u32>) -> Self {
        Self {
            preview,
            budget: SIZING_LOOKUP_BUDGET,
            chain_cap,
        }
    }
}

/// Runs every check for a break (or a preview) of `source` by `player`, on the owner of both.
/// `search.preview` ignores the cooldown and a running job (the preview shows what WOULD happen).
/// The held tool is read here, at the start of the first break, and travels in the plan.
fn evaluate(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    player: PlayerId,
    world: WorldHandle,
    source: Pos,
    search: Search,
) -> Result<Plan, NoPlan> {
    let side = &vm.side;
    let host = SdkHost::new(ctx, side.sneak.clone());
    let enabled = vm
        .config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .enabled;
    let early = Early {
        guarded: false,
        server_enabled: enabled,
        player_enabled: side.player_enabled(player),
        game_mode: host.game_mode(player),
    };
    pre_check(&early).map_err(NoPlan::Skip)?;
    if host.is_dead(player) {
        return Err(NoPlan::Skip(Skip::Dead));
    }

    let sdk_world = SdkWorld::with_names(ctx, world, side.names.clone());
    let block = crate::vein::World::block_at(&sdk_world, source).ok_or(NoPlan::NoRule)?;
    let tool = host.held_tool(player);
    side.stats.set_tool_level(player, tool.marker_level);
    let tool_id = match tool.id.as_str() {
        "" | "minecraft:air" => String::new(),
        id => id.to_owned(),
    };
    let tool_opt = (!tool_id.is_empty()).then_some(tool_id.as_str());
    let overrides = side.player_overrides(player);
    let (resolved, max_level) = {
        let cfg = vm
            .config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let resolved = Rules::resolve(
            &cfg,
            side.registry.as_ref(),
            &block,
            tool_opt,
            overrides.as_ref(),
        );
        (resolved, cfg.enchant_max_level)
    };
    let resolved = resolved.ok_or(NoPlan::NoRule)?;

    let registry = side.registry.as_ref();
    let rules = tool.rules.as_deref().and_then(ToolRules::parse);
    // Vanilla's `isCorrectToolForDrops`, tier included, per block id.
    let correct_for = |id: &str| {
        tool_is_correct_with(
            registry,
            id,
            tool_opt,
            registry.block_requires_tool(id),
            rules.as_ref(),
        )
    };
    let now = host.now_tick();
    let bypass = host.has_permission(player, crate::engine::PERM_BYPASS_COOLDOWN);
    let facts = Facts {
        sneaking: host.is_sneaking(player),
        has_use_permission: host.has_permission(player, "soulshale-veinminer.use"),
        marker_level: tool.marker_level,
        enchant_max_level: max_level,
        cooldown_ready: search.preview || side.cooldowns.ready(player, now),
        bypass_cooldown: bypass,
        running: !search.preview && crate::decide::lock(&side.active).contains(&player),
        tool_correct: correct_for(&block),
    };
    should_veinmine(&resolved.settings, &facts).map_err(NoPlan::Skip)?;

    // With `needCorrectTool` every block of the vein must drop with this tool too, not only the
    // source: a block the tool is wrong for is simply not part of the vein.
    let need_correct = resolved.settings.need_correct_tool;
    let verdicts: std::cell::RefCell<std::collections::HashMap<String, bool>> =
        std::cell::RefCell::default();
    let accept = |id: &str| {
        if let Some(v) = verdicts.borrow().get(id) {
            return *v;
        }
        let v = resolved.matcher.accepts(registry, id) && (!need_correct || correct_for(id));
        verdicts.borrow_mut().insert(id.to_owned(), v);
        v
    };
    let chain = search.chain_cap.map_or(resolved.settings.max_chain, |cap| {
        resolved.settings.max_chain.min(cap)
    });
    let found = find_vein_budget(
        &sdk_world,
        source,
        &accept,
        chain,
        resolved.settings.search_radius,
        search.budget,
    );
    if found.positions.is_empty() {
        return Err(NoPlan::Empty);
    }
    if found.budget_hit {
        soulshale_plugin::debug!(
            "vein search stopped at its lookup budget ({} lookups, {} block(s))",
            found.lookups,
            found.positions.len()
        );
    }
    Ok(Plan {
        source,
        vein: found.positions,
        ids: found.ids,
        settings: resolved.settings,
        bypass_cooldown: bypass,
        tool_id,
        capped: found.capped,
    })
}

// ---------------------------------------------------------------------------------------------
// Jobs
// ---------------------------------------------------------------------------------------------

struct Run {
    vm: Veinminer,
    uuid: Uuid,
    engine: Engine,
    /// Present until the first step has started the engine job.
    start: Option<Plan>,
    /// Blocks the engine broke for this job so far (for the placeholders).
    broken: u32,
}

fn finish(run: &Run, ctx: &Ctx<'_>) {
    debug_finish(run, ctx);
    let id = run.uuid.to_u128();
    run.vm.side.stats.finish_vein(id, run.broken);
    run.vm.side.drop_job(id);
}

fn reschedule(run: Run) {
    let uuid = run.uuid;
    let vm = run.vm.clone();
    let id = uuid.to_u128();
    let held = Arc::new(Mutex::new(Some(run)));
    let for_task = Arc::clone(&held);
    let ok = scheduler::run_on(Owner::of_entity(uuid), 1, move |ctx| {
        let run = lock(&for_task).take();
        if let Some(run) = run {
            step(run, ctx);
        }
        Ok(())
    });
    if ok.is_err() {
        // The task could not be queued: forget the job so the player can start another. What a
        // started job already collected is not thrown away with it.
        let info = lock(&vm.side.jobs).get(&id).cloned();
        vm.side.drop_job(id);
        if let Some(info) = info
            && let Some(bag) = info.handle.take_bag(id)
            && !bag.is_empty()
        {
            retry_delivery(uuid, info.source, bag);
        }
    }
}

/// One pass of a job: apply a cancel request, start the engine job, tick, and queue the next
/// pass while the job lives. Runs on `Owner::Entity(player)`.
fn step(mut run: Run, ctx: &Ctx<'_>) {
    let id = run.uuid.to_u128();
    let side = Arc::clone(&run.vm.side);
    let host = SdkHost::new(ctx, side.sneak.clone()).with_names(side.names.clone());
    let now = host.now_tick();
    side.touch_job(id, now);

    let cancel = side.take_cancel(id);
    if side.stopped.load(std::sync::atomic::Ordering::Acquire) || cancel.is_some() {
        // Every cancel keeps what the job already destroyed: the merged drops are delivered.
        run.engine.cancel_flush(&host, id);
        finish(&run, ctx);
        return;
    }
    if let Some(plan) = run.start.take() {
        let started = run.engine.start_spec(
            &host,
            StartSpec {
                player: id,
                source: plan.source,
                vein: plan.vein,
                expect: plan.ids,
                settings: plan.settings,
                bypass_cooldown: plan.bypass_cooldown,
                tool_id: Some(plan.tool_id),
            },
        );
        if let Err(refusal) = started {
            debug_refusal(refusal);
            finish(&run, ctx);
            return;
        }
    }
    let cap = {
        let pc = run
            .vm
            .plugin_config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pc.engine.global_blocks_per_tick as usize
    };
    let left = side.budget.remaining(now, cap);
    if left == 0 {
        reschedule(run);
        return;
    }
    run.engine.config.global_blocks_per_tick = u32::try_from(left).unwrap_or(u32::MAX);
    let report = run.engine.tick(&host);
    run.broken = run.broken.saturating_add(report.broken);
    side.stats.add_blocks(id, report.broken);
    let attempts = report.broken + report.refused + report.unloaded;
    side.budget.spend(now, attempts as usize);
    if let Some(w) = lock(&side.debug_watch).get_mut(&id) {
        w.broken = w.broken.saturating_add(report.broken);
    }
    for (_, reason) in &report.stopped {
        soulshale_plugin::debug!("a vein job stopped early: {reason:?}");
    }
    if report.finished.contains(&id) || run.engine.running() == 0 {
        finish(&run, ctx);
    } else {
        reschedule(run);
    }
}

fn debug_refusal(refusal: StartRefusal) {
    soulshale_plugin::debug!("a vein was not started: {refusal:?}");
}

/// Queues the job of a plan: bookkeeping first (so a second break sees it), then the task.
fn queue(vm: &Veinminer, uuid: Uuid, world: WorldHandle, plan: Plan) {
    let id = uuid.to_u128();
    let side = &vm.side;
    let now = server::stats().map_or(0, |s| s.tick);
    if !plan.bypass_cooldown {
        side.cooldowns.set(id, now, plan.settings.cooldown);
    }
    let engine_config = vm
        .plugin_config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .engine
        .clone();
    let engine = Engine::new(engine_config);
    // A cancel request of an earlier, finished job must not kill this one at its first step.
    lock(&side.cancels).remove(&id);
    lock(&side.active).insert(id);
    lock(&side.jobs).insert(
        id,
        JobInfo {
            handle: engine.handle(),
            merge: plan.settings.merge_item_drops,
            source: plan.source,
            world: Some(world),
            last_step: now,
        },
    );
    reschedule(Run {
        vm: vm.clone(),
        uuid,
        engine,
        start: Some(plan),
        broken: 0,
    });
}

// ---------------------------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------------------------

fn guarded(vm: &Veinminer, id: PlayerId) -> bool {
    lock(&vm.side.jobs)
        .get(&id)
        .is_some_and(|j| j.handle.is_guarded(id))
}

/// What [`process_break`] decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// A vein job of this many blocks (besides the source) was queued.
    Started(usize),
    /// No vein, and why.
    Skipped(String),
}

/// The whole decision of a block break: guard, switches, rules, tool, vein search, cooldown and
/// queue. The `BlockBreak` handler and `debug break` both run exactly this; the first block is
/// broken by the caller (the player's own dig, or the debug command).
pub fn process_break(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    world: WorldHandle,
    player: Uuid,
    pos: BlockPos,
) -> Decision {
    let id = player.to_u128();
    // Our own breaks come first: they must never start a vein, nor touch anything else.
    if guarded(vm, id) {
        return Decision::Skipped("a break of the plugin itself".to_owned());
    }
    if vm.side.stopped.load(std::sync::atomic::Ordering::Acquire) {
        return Decision::Skipped("the plugin is disabled".to_owned());
    }
    remove_slow(ctx, vm, player);
    match evaluate(vm, ctx, id, world, bpos(pos), Search::BREAK) {
        Ok(plan) => {
            let n = plan.vein.len();
            if plan.capped {
                soulshale_plugin::debug!("the vein was cut at {n} block(s) by a cap");
            }
            queue(vm, player, world, plan);
            Decision::Started(n)
        }
        Err(NoPlan::Skip(s)) => Decision::Skipped(format!("{s:?}")),
        Err(NoPlan::NoRule) => Decision::Skipped("no group matches this block and tool".to_owned()),
        Err(NoPlan::Empty) => Decision::Skipped("the vein is only the source block".to_owned()),
    }
}

fn on_block_break(vm: &Veinminer, ctx: &Ctx<'_>, world: WorldHandle, player: Uuid, pos: BlockPos) {
    if let Decision::Skipped(why) = process_break(vm, ctx, world, player, pos) {
        soulshale_plugin::debug!("no vein: {why}");
    }
}

/// Snapshots a dropped stack with all its components: `(id, count, snbt of one item)`.
fn drop_item_of(d: &event::ItemRef<'_>) -> Option<DropItem> {
    let id = d.kind().ok()?.name().ok()?;
    let count = d.count().ok()?;
    let owned = d.to_owned().ok()?;
    owned.set_count(1).ok()?;
    let one = owned.to_snbt().ok()?;
    Some(DropItem::with_snbt(&id, count, &one))
}

fn on_block_drop(vm: &Veinminer, e: &mut event::BlockDropEvent<'_>) {
    let id = e.player().to_u128();
    let info = lock(&vm.side.jobs).get(&id).cloned();
    let Some(info) = info else { return };
    if !info.merge || !info.handle.is_guarded(id) {
        return;
    }
    let drops = e.drops();
    let items: Vec<DropItem> = drops.iter().filter_map(drop_item_of).collect();
    if items.len() != drops.len() {
        // A stack that cannot be copied with its components must not be rebuilt without them:
        // leave the whole drop alone, it falls at the block like a normal break.
        return;
    }
    let xp = u32::try_from(e.experience().max(0)).unwrap_or(0);
    if !info.handle.record_items(id, &items, xp) {
        return;
    }
    if let Some(w) = lock(&vm.side.debug_watch).get_mut(&id) {
        w.drop_items = w
            .drop_items
            .saturating_add(items.iter().fold(0, |n, i| n.saturating_add(i.count)));
        w.drop_xp = w.drop_xp.saturating_add(xp);
    }
    e.set_drops(&[]);
    e.set_experience(0);
}

/// Delivers the merged drops of a bag: at the source when it is loaded, otherwise to the player.
/// Returns what could not be delivered at all.
fn deliver_bag(
    ctx: &Ctx<'_>,
    player: Uuid,
    world: Option<WorldHandle>,
    source: Pos,
    bag: &DropBag,
) -> DropBag {
    let mut lost = DropBag::default();
    for item in &bag.items {
        if deliver_item(ctx, world, player, source, item) == Delivery::Lost {
            lost.items.push(item.clone());
        }
    }
    if bag.xp > 0 && deliver_xp(ctx, world, player, source, bag.xp) == Delivery::Lost {
        lost.xp = bag.xp;
    }
    lost
}

/// Takes the merged drops of the running job of `player` and delivers them now, from the context
/// of a handler. What fails is retried once on the player's own task.
fn flush_job_now(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid, to_source_world: bool) {
    let id = player.to_u128();
    let info = lock(&vm.side.jobs).get(&id).cloned();
    let Some(info) = info else { return };
    let Some(bag) = info.handle.take_bag(id) else {
        return;
    };
    if bag.is_empty() {
        return;
    }
    let world = if to_source_world { info.world } else { None };
    let lost = deliver_bag(ctx, player, world, info.source, &bag);
    if !lost.is_empty() {
        retry_delivery(player, info.source, lost);
    }
}

/// Delivers a bag on the player's own task (to the player: the source is not reachable).
fn retry_delivery(player: Uuid, source: Pos, bag: DropBag) {
    let queued = scheduler::run_on(Owner::of_entity(player), 1, move |ctx| {
        let lost = deliver_bag(ctx, player, None, source, &bag);
        if !lost.is_empty() {
            soulshale_plugin::warn!(
                "could not deliver {} merged drop kind(s) of a vein job: the player is gone",
                lost.items.len()
            );
        }
        Ok(())
    });
    if queued.is_err() {
        soulshale_plugin::warn!("could not schedule the delivery of merged vein drops");
    }
}

fn on_quit(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid) {
    let id = player.to_u128();
    // The blocks of a running job are already destroyed: their drops are delivered first.
    flush_job_now(vm, ctx, player, true);
    force_remove_slow(ctx, vm, player);
    vm.side.forget_player(id);
    if let Some(task) = lock(&vm.side.preview_tasks).remove(&id) {
        let _ = task.cancel();
    }
    let _ = lock(&vm.preview).clear(id);
}

/// A player joined or respawned: no stale modifier, no stale sneak state, no stale job.
fn on_fresh_start(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid) {
    let id = player.to_u128();
    force_remove_slow(ctx, vm, player);
    vm.side.sneak.forget(id);
    flush_job_now(vm, ctx, player, true);
    vm.side.request_cancel(id, true);
    vm.side.damage_cache.forget(id);
    vm.side.preview_cache.forget(id);
    // Highlights shown before a death must not stay in the diff base of the next preview.
    if let Some(task) = lock(&vm.side.preview_tasks).remove(&id) {
        let _ = task.cancel();
    }
    clear_preview(vm, ctx, player, None);
}

/// Stops the vein of the player and the preview (world change, game mode change). The drops the
/// job collected so far are delivered, in the source's world when this context can reach it.
fn on_context_change(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    player: Uuid,
    flush_world: Option<WorldHandle>,
) {
    let id = player.to_u128();
    flush_job_now(vm, ctx, player, true);
    vm.side.request_cancel(id, true);
    vm.side.sneak.forget(id);
    remove_slow(ctx, vm, player);
    clear_preview(vm, ctx, player, flush_world);
}

/// A world unloads: the jobs of that world end and their drops go to their players.
fn on_world_unload(vm: &Veinminer, world: WorldHandle) {
    let affected: Vec<(PlayerId, JobInfo)> = lock(&vm.side.jobs)
        .iter()
        .filter(|(_, j)| {
            j.world
                .is_none_or(|w| w.index == world.index && w.generation == world.generation)
        })
        .map(|(p, j)| (*p, j.clone()))
        .collect();
    for (id, info) in affected {
        if let Some(bag) = info.handle.take_bag(id)
            && !bag.is_empty()
        {
            retry_delivery(Uuid::from_u128(id), info.source, bag);
        }
    }
    vm.side.request_cancel_world(world);
}

fn clear_preview(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid, world: Option<WorldHandle>) {
    let id = player.to_u128();
    let shown = lock(&vm.preview).clear(id);
    if shown.is_empty() {
        return;
    }
    let config = vm
        .plugin_config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .preview
        .clone();
    let world = world.or_else(|| Player::new(player).info().ok().map(|i| i.world));
    if let Some(world) = world {
        draw::remove(ctx, player, world, &config, &shown);
    }
}

fn on_sneak(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid, sneaking: bool) {
    let id = player.to_u128();
    vm.side.sneak.set(id, sneaking);
    let wants_preview = {
        let pc = vm
            .plugin_config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pc.preview.enabled
    };
    if !sneaking {
        if let Some(task) = lock(&vm.side.preview_tasks).remove(&id) {
            let _ = task.cancel();
        }
        clear_preview(vm, ctx, player, None);
        return;
    }
    if !wants_preview || !lock(&vm.preview).is_enabled(id) {
        return;
    }
    if lock(&vm.side.preview_tasks).contains_key(&id) {
        return;
    }
    let interval = vm
        .plugin_config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .preview
        .interval_ticks
        .clamp(1, 100);
    let for_task = vm.clone();
    let started = scheduler::every(
        Owner::of_entity(player),
        1,
        u64::from(interval),
        move |ctx| {
            preview_pass(&for_task, ctx, player);
            Ok(())
        },
    );
    if let Ok(task) = started {
        let mut tasks = lock(&vm.side.preview_tasks);
        if let Some(old) = tasks.insert(id, task) {
            let _ = old.cancel();
        }
    }
}

/// One preview update: what would break if the player mined the block in view.
fn preview_pass(vm: &Veinminer, ctx: &Ctx<'_>, player: Uuid) {
    let id = player.to_u128();
    let sneaking = vm.side.sneak.get(id).unwrap_or(false);
    if !sneaking || vm.side.stopped.load(std::sync::atomic::Ordering::Acquire) {
        if let Some(task) = lock(&vm.side.preview_tasks).remove(&id) {
            let _ = task.cancel();
        }
        return;
    }
    let config = vm
        .plugin_config
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .preview
        .clone();
    if !config.enabled {
        // A reload switched the preview off while this task was running: stop and restore.
        if let Some(task) = lock(&vm.side.preview_tasks).remove(&id) {
            let _ = task.cancel();
        }
        clear_preview(vm, ctx, player, None);
        return;
    }
    let Ok(info) = Player::new(player).info() else {
        return;
    };
    let world = info.world;
    let Ok(state) = ctx.player(player).state() else {
        return;
    };
    let (dx, dy, dz) = view_direction(state.yaw, state.pitch);
    let from = Vec3 {
        x: state.pos.x,
        y: state.pos.y + eye_height(sneaking),
        z: state.pos.z,
    };
    let to = Vec3 {
        x: from.x + dx * PREVIEW_REACH,
        y: from.y + dy * PREVIEW_REACH,
        z: from.z + dz * PREVIEW_REACH,
    };
    let vein: Vec<Pos> = match ctx.world(world).raytrace(
        from,
        to,
        raytrace_flag::BLOCKS | raytrace_flag::OUTLINE,
        player,
    ) {
        Ok(hit) if hit.kind == ray_hit::BLOCK => {
            let now = server::stats().map_or(0, |s| s.tick);
            let at = (hit.block.x, hit.block.y, hit.block.z);
            // The same block was searched a moment ago: reuse that vein (rate limit).
            if let Some(cached) = vm.side.preview_cache.get(id, now, at, SEARCH_REUSE_TICKS) {
                cached
            } else {
                let cap = config.max_blocks;
                let found = match evaluate(
                    vm,
                    ctx,
                    id,
                    world,
                    bpos(hit.block),
                    Search::sizing(true, Some(cap)),
                ) {
                    Ok(plan) => plan.vein,
                    Err(_) => Vec::new(),
                };
                vm.side.preview_cache.put(id, now, at, found.clone());
                found
            }
        }
        _ => Vec::new(),
    };
    let now = server::stats().map_or(0, |s| s.tick);
    let (diff, shown) = {
        let mut pv = lock(&vm.preview);
        let diff = pv.update_at(&config, id, now, &vein);
        let shown = pv.shown(id).to_vec();
        (diff, shown)
    };
    if let Some(diff) = diff {
        draw::apply(ctx, player, world, &config, &diff, &shown);
    }
}

// ---------------------------------------------------------------------------------------------
// Mining speed
// ---------------------------------------------------------------------------------------------

fn remove_slow(ctx: &Ctx<'_>, vm: &Veinminer, player: Uuid) {
    let id = player.to_u128();
    if !lock(&vm.side.slowed).remove(&id) {
        return;
    }
    take_off_modifier(ctx, player);
}

/// Takes the speed modifier off whether or not the plugin remembers adding it (quit, join,
/// respawn, disable): the host saves attribute modifiers with the player, so one added before a
/// crash or a disconnect would stay.
fn force_remove_slow(ctx: &Ctx<'_>, vm: &Veinminer, player: Uuid) {
    lock(&vm.side.slowed).remove(&player.to_u128());
    take_off_modifier(ctx, player);
}

fn take_off_modifier(ctx: &Ctx<'_>, player: Uuid) {
    if let Ok(attribute) = Key::of(SPEED_ATTRIBUTE) {
        let _ = ctx
            .entity(player)
            .remove_modifier(attribute, SPEED_MODIFIER_ID);
    }
}

/// `BlockDamage`: the player starts digging. When the vein is large, slow the dig down.
fn on_block_damage(vm: &Veinminer, ctx: &Ctx<'_>, world: WorldHandle, player: Uuid, pos: BlockPos) {
    let id = player.to_u128();
    remove_slow(ctx, vm, player);
    let wanted = {
        let cfg = vm
            .config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        any_speed_modifier(&cfg)
    };
    if !wanted || guarded(vm, id) {
        return;
    }
    let now = server::stats().map_or(0, |s| s.tick);
    let at = (pos.x, pos.y, pos.z);
    // Digging fires this event again and again for the same block: one search per few ticks.
    let (size, k) = if let Some(hit) =
        vm.side
            .damage_cache
            .get(id, now, at, DAMAGE_SEARCH_TICKS.max(SEARCH_REUSE_TICKS))
    {
        hit
    } else {
        let Ok(plan) = evaluate(vm, ctx, id, world, bpos(pos), Search::sizing(false, None)) else {
            return;
        };
        let size = u32::try_from(plan.vein.len() + 1).unwrap_or(u32::MAX);
        let k = plan.settings.mining_speed_modifier;
        vm.side.damage_cache.put(id, now, at, (size, k));
        (size, k)
    };
    let amount = modifier_amount(k, size);
    if amount >= 0.0 {
        return;
    }
    let Ok(attribute) = Key::of(SPEED_ATTRIBUTE) else {
        return;
    };
    let added = ctx.entity(player).add_modifier(
        attribute,
        SPEED_MODIFIER_ID,
        amount,
        abi::entities::attribute_op::ADD_MULTIPLIED_TOTAL,
    );
    if added.is_ok() {
        lock(&vm.side.slowed).insert(id);
    }
}

// ---------------------------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------------------------

/// Subscribes every event and starts the housekeeping task.
///
/// # Errors
/// When the host refuses a subscription.
pub fn register(
    load: &mut Load<Veinminer, Concurrent>,
    _vm: &Veinminer,
    registry: &SdkRegistry,
) -> Result<()> {
    // MONITOR + `ignore_cancelled`: handlers of protection plugins (up to HIGHEST) ran before
    // this one, so a cancelled source block never queues a vein. Nothing in the event is changed
    // here. Not `nested`: the host skips this handler for breaks the plugin itself causes, which
    // is what we want (the guard in `process_break` is a second layer).
    load.on::<event::BlockBreak>()
        .priority(Priority::MONITOR)
        .ignore_cancelled()
        .handle(|this, ctx, e| {
            on_block_break(this, ctx, e.world(), e.player(), e.pos());
            Ok(())
        })?;
    // The drops are changed here: after every other plugin (HIGHEST), never for a cancelled
    // drop event. `nested`: our own breaks are exactly what it has to see.
    load.on::<event::BlockDrop>()
        .priority(Priority::HIGHEST)
        .ignore_cancelled()
        .nested()
        .handle(|this, _, e| {
            on_block_drop(this, e);
            Ok(())
        })?;
    load.on::<event::BlockDamage>()
        .ignore_cancelled()
        .handle(|this, ctx, e| {
            on_block_damage(this, ctx, e.world(), e.player(), e.pos());
            Ok(())
        })?;
    load.on::<event::BlockDamageAbort>()
        .handle(|this, ctx, e| {
            remove_slow(ctx, this, e.player());
            Ok(())
        })?;
    load.on::<event::PlayerToggleSneak>()
        .handle(|this, ctx, e| {
            on_sneak(this, ctx, e.player(), e.on());
            Ok(())
        })?;
    load.on::<event::PlayerJoin>().handle(|this, ctx, e| {
        // A job that was still stepping when the player quit may have recreated a counter
        // record after the quit cleanup: a new session starts at zero.
        this.side.stats.forget(e.player().to_u128());
        on_fresh_start(this, ctx, e.player());
        Ok(())
    })?;
    load.on::<event::PlayerRespawn>().handle(|this, ctx, e| {
        on_fresh_start(this, ctx, e.player());
        Ok(())
    })?;
    load.on::<event::PlayerDeath>().handle(|this, ctx, e| {
        let player = e.player();
        flush_job_now(this, ctx, player, true);
        this.side.request_cancel(player.to_u128(), true);
        Ok(())
    })?;
    load.on::<event::PlayerLeave>().handle(|this, ctx, e| {
        on_quit(this, ctx, e.player());
        Ok(())
    })?;
    load.on::<event::PlayerChangeWorld>()
        .handle(|this, ctx, e| {
            on_context_change(this, ctx, e.player(), None);
            Ok(())
        })?;
    load.on::<event::PlayerGameModeChange>()
        .handle(|this, ctx, e| {
            on_context_change(this, ctx, e.player(), None);
            Ok(())
        })?;
    load.on::<event::WorldUnload>().handle(|this, _, e| {
        on_world_unload(this, e.world());
        Ok(())
    })?;
    load.on::<event::PlayerClientOptions>()
        .handle(|this, _, e| {
            store_locale(this, e.player().to_u128(), e.locale());
            Ok(())
        })?;
    load.on::<event::PlayerLocaleChange>()
        .handle(|this, _, e| {
            store_locale(this, e.player().to_u128(), e.locale());
            Ok(())
        })?;
    let registry = registry.clone();
    load.on::<event::ResourcesReloaded>()
        .handle(move |this, _, _| {
            registry.reload();
            this.side.names.clear();
            let warnings = this.config_snapshot().validate(this.side.registry.as_ref());
            for w in warnings {
                soulshale_plugin::warn!("after the reload of the resources: {w}");
            }
            Ok(())
        })?;
    Ok(())
}

/// Stores the client's locale after cutting it down to a safe value (it is client input).
fn store_locale(vm: &Veinminer, player: PlayerId, raw: &str) {
    let locale = sanitize_locale(raw);
    lock(&vm.side.players).entry(player).or_default().locale = locale;
}

/// `enable`: housekeeping, the leftover-modifier sweep and a log line.
///
/// # Errors
/// When the host refuses a task.
pub fn enable(vm: &Veinminer) -> Result<()> {
    vm.side
        .stopped
        .store(false, std::sync::atomic::Ordering::Release);
    let for_task = vm.clone();
    scheduler::every(Owner::Global, SWEEP_TICKS, SWEEP_TICKS, move |_| {
        let now = server::stats().map_or(0, |s| s.tick);
        sweep(&for_task, now);
        Ok(())
    })?;
    // A crash or a reload may have left the speed modifier on someone: take it off.
    if let Ok(players) = Player::online() {
        for p in players {
            let uuid = p.uuid();
            let for_task = vm.clone();
            let _ = scheduler::run_on(Owner::of_entity(uuid), 0, move |ctx| {
                force_remove_slow(ctx, &for_task, uuid);
                Ok(())
            });
        }
    }
    register_placeholders_with_retry(vm, PLACEHOLDER_RETRIES);
    let cfg = vm.config_snapshot();
    soulshale_plugin::info!(
        "{} group(s), {} global block rule(s), {}",
        cfg.groups.len(),
        cfg.blocks.len(),
        if cfg.enabled { "on" } else { "off" }
    );
    for w in cfg.validate(vm.side.registry.as_ref()) {
        soulshale_plugin::warn!("{w}");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Placeholders (`%veinminer_<params>%`)
// ---------------------------------------------------------------------------------------------

/// Slow retries when the host refuses the first registration.
const PLACEHOLDER_RETRIES: u32 = 10;
/// Ticks between those retries (one minute).
const PLACEHOLDER_RETRY_TICKS: u64 = 1200;

/// What the placeholders read for one call: short read locks and atomics only, no SDK call apart
/// from the permission and the tick, never the host placeholder service.
struct LiveSource {
    vm: Veinminer,
    player: Option<Uuid>,
}

impl LiveSource {
    fn id(&self) -> PlayerId {
        self.player.map_or(0, Uuid::to_u128)
    }

    fn config<R>(&self, f: impl FnOnce(&crate::model::Config) -> R) -> R {
        f(&self
            .vm
            .config
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

impl crate::placeholders::Source for LiveSource {
    fn enabled(&self) -> bool {
        self.config(|c| c.enabled)
    }
    fn groups(&self) -> usize {
        self.config(|c| c.groups.len())
    }
    fn blocks(&self) -> usize {
        self.config(|c| c.blocks.len())
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }
    fn setting(&self, key: &str) -> Option<String> {
        self.config(|c| crate::model::get_setting_text(&c.settings, key))
    }
    fn has_player(&self) -> bool {
        self.player.is_some()
    }
    fn player_enabled(&self) -> bool {
        self.vm.side.player_enabled(self.id())
    }
    fn player_preview(&self) -> bool {
        lock(&self.vm.preview).is_enabled(self.id())
    }
    fn can_use(&self) -> bool {
        let Some(player) = self.player else {
            return false;
        };
        !self.config(|c| c.settings.permission_restricted)
            || Player::new(player)
                .has_permission("soulshale-veinminer.use")
                .unwrap_or(false)
    }
    fn cooldown_ticks(&self) -> u64 {
        let now = server::stats().map_or(0, |s| s.tick);
        self.vm.side.cooldowns.left(self.id(), now)
    }
    fn running(&self) -> bool {
        lock(&self.vm.side.active).contains(&self.id())
    }
    fn tool_level(&self) -> u32 {
        self.vm.side.stats.get(self.id()).tool_level
    }
    fn stats(&self) -> crate::placeholders::PlayerStats {
        self.vm.side.stats.get(self.id())
    }
}

/// Registers the `veinminer` namespace with the host (replacing an earlier registration of this
/// plugin, so it is also the re-registration after `reload`). The host keeps the registration
/// itself, so it does not matter whether a placeholder plugin loads before or after this one.
/// Returns whether it is registered.
pub fn register_placeholders(vm: &Veinminer) -> bool {
    let for_host = vm.clone();
    let result = services::register_placeholders(
        crate::placeholders::NAMESPACE,
        ServicePriority::Normal,
        move |player, params| {
            // Never panics, never calls back into the host placeholder service.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let source = LiveSource {
                    vm: for_host.clone(),
                    player,
                };
                crate::placeholders::resolve(params, &source)
            }))
            .unwrap_or(None)
        },
    );
    let ok = result.is_ok();
    if let Err(error) = result {
        soulshale_plugin::debug!("placeholders are not registered: {error}");
    }
    vm.side
        .placeholders_on
        .store(ok, std::sync::atomic::Ordering::Relaxed);
    ok
}

/// Tries to register now; when the host refuses, tries again on a slow timer a bounded number of
/// times (`/veinminer reload` tries too).
fn register_placeholders_with_retry(vm: &Veinminer, left: u32) {
    if register_placeholders(vm) || left == 0 {
        return;
    }
    let for_task = vm.clone();
    let _ = scheduler::run_on(Owner::Global, PLACEHOLDER_RETRY_TICKS, move |_| {
        if !for_task
            .side
            .stopped
            .load(std::sync::atomic::Ordering::Acquire)
        {
            register_placeholders_with_retry(&for_task, left - 1);
        }
        Ok(())
    });
}

/// The housekeeping pass: finished cooldowns, old search results, and jobs whose task vanished
/// (their drops are delivered to the player).
fn sweep(vm: &Veinminer, now: u64) {
    vm.side.cooldowns.sweep(now);
    vm.side.damage_cache.sweep(now, 200);
    vm.side.preview_cache.sweep(now, 200);
    for id in vm.side.stuck_jobs(now) {
        let info = lock(&vm.side.jobs).get(&id).cloned();
        vm.side.drop_job(id);
        soulshale_plugin::warn!("dropped a vein job that stopped stepping");
        if let Some(info) = info
            && let Some(bag) = info.handle.take_bag(id)
            && !bag.is_empty()
        {
            retry_delivery(Uuid::from_u128(id), info.source, bag);
        }
    }
}

/// `disable`: stop every vein, deliver what the jobs collected and take everything back.
pub fn disable(vm: &Veinminer, ctx: &Ctx<'_>) {
    vm.side
        .stopped
        .store(true, std::sync::atomic::Ordering::Release);
    let jobs: Vec<(PlayerId, JobInfo)> = lock(&vm.side.jobs)
        .iter()
        .map(|(p, j)| (*p, j.clone()))
        .collect();
    for (id, info) in jobs {
        let player = Uuid::from_u128(id);
        if let Some(bag) = info.handle.take_bag(id)
            && !bag.is_empty()
        {
            let lost = deliver_bag(ctx, player, info.world, info.source, &bag);
            if !lost.is_empty() {
                retry_delivery(player, info.source, lost);
            }
        }
    }
    vm.side.request_cancel_all(true);
    let _ = services::unregister_placeholders(crate::placeholders::NAMESPACE);
    vm.side
        .placeholders_on
        .store(false, std::sync::atomic::Ordering::Relaxed);
    let tasks: Vec<TaskId> = lock(&vm.side.preview_tasks)
        .drain()
        .map(|(_, t)| t)
        .collect();
    for t in tasks {
        let _ = t.cancel();
    }
    let slowed: Vec<PlayerId> = lock(&vm.side.slowed).iter().copied().collect();
    for id in slowed {
        let uuid = Uuid::from_u128(id);
        let _ = scheduler::run_on(Owner::of_entity(uuid), 0, move |ctx| {
            take_off_modifier(ctx, uuid);
            Ok(())
        });
    }
    let shown = lock(&vm.preview).clear_all();
    for (player, positions) in shown {
        vm.side.effects.preview_off(player, positions);
    }
}
