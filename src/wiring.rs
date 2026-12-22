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
//! * `autoUpdate`: the SDK has no HTTP capability, so there is nothing to check. The setting is
//!   accepted and does nothing (the plugin never downloads anything either way).

use std::sync::{Arc, Mutex};

use soulshale_plugin::abi::data::block_state_flag;
use soulshale_plugin::abi::worlds::{ray_hit, raytrace_flag};
use soulshale_plugin::prelude::*;
use soulshale_plugin::scheduler::{self, TaskId};
use soulshale_plugin::{Concurrent, Key, abi, event, server};

use crate::decide::{
    Early, Facts, Skip, any_speed_modifier, eye_height, lock, modifier_amount, pre_check,
    should_veinmine, tool_is_correct, view_direction,
};
use crate::enchant;
use crate::engine::{Engine, Host, PlayerId, StartRefusal};
use crate::host::{SdkHost, SdkRegistry, SdkWorld};
use crate::lang::{Msg, msg};
use crate::model::{PluginConfig, Settings};
use crate::plugin::{Effects, JobInfo, Veinminer};
use crate::preview::draw;
use crate::rules::Rules;
use crate::vein::{Pos, find_vein};

/// Fixed id of the mining speed modifier (removable by id, host-sdk.md 5).
pub const SPEED_MODIFIER_ID: &str = "soulshale_veinminer:slow";
/// The attribute that scales how fast a player digs.
pub const SPEED_ATTRIBUTE: &str = "minecraft:block_break_speed";
/// How far (blocks) the preview looks.
pub const PREVIEW_REACH: f64 = 6.0;
/// Ticks between cooldown sweeps.
const SWEEP_TICKS: u64 = 1200;

fn bpos(p: BlockPos) -> Pos {
    Pos::new(p.x, p.y, p.z)
}

fn to_block_pos(p: Pos) -> BlockPos {
    BlockPos {
        x: p.x,
        y: p.y,
        z: p.z,
    }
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
}

// ---------------------------------------------------------------------------------------------
// The decision for one break
// ---------------------------------------------------------------------------------------------

/// A vein that may start.
#[derive(Clone, Debug)]
pub struct Plan {
    pub source: Pos,
    pub vein: Vec<Pos>,
    pub settings: Settings,
    pub bypass_cooldown: bool,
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

/// `requiresCorrectToolForDrops` of a block state (unknown: false).
fn requires_tool(state: abi::BlockState) -> bool {
    soulshale_plugin::raw::data::block_state_info(state)
        .is_ok_and(|i| i.flags & block_state_flag::REQUIRES_TOOL != 0)
}

/// Runs every check for a break (or a preview) of `source` by `player`, on the owner of both.
/// `preview` ignores the cooldown and a running job (the preview shows what WOULD happen).
fn evaluate(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    player: PlayerId,
    world: WorldHandle,
    source: Pos,
    preview: bool,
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

    let sdk_world = SdkWorld::with_names(ctx, world, side.names.clone());
    let block = crate::vein::World::block_at(&sdk_world, source).ok_or(NoPlan::NoRule)?;
    let tool = host.held_tool(player);
    let tool_id = match tool.id.as_str() {
        "" | "minecraft:air" => None,
        id => Some(id),
    };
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
            tool_id,
            overrides.as_ref(),
        );
        (resolved, cfg.enchant_max_level)
    };
    let resolved = resolved.ok_or(NoPlan::NoRule)?;

    let now = host.now_tick();
    let state_requires = ctx
        .world(world)
        .block(to_block_pos(source))
        .is_ok_and(|s| requires_tool(s.0));
    let bypass = host.has_permission(player, crate::engine::PERM_BYPASS_COOLDOWN);
    let facts = Facts {
        sneaking: host.is_sneaking(player),
        has_use_permission: host.has_permission(player, "soulshale-veinminer.use"),
        marker_level: tool.marker_level,
        enchant_max_level: max_level,
        cooldown_ready: preview || side.cooldowns.ready(player, now),
        bypass_cooldown: bypass,
        running: !preview && crate::decide::lock(&side.active).contains(&player),
        tool_correct: tool_is_correct(side.registry.as_ref(), &block, tool_id, state_requires),
    };
    should_veinmine(&resolved.settings, &facts).map_err(NoPlan::Skip)?;

    let registry = side.registry.as_ref();
    let vein = find_vein(
        &sdk_world,
        source,
        &|id| resolved.matcher.accepts(registry, id),
        resolved.settings.max_chain,
        resolved.settings.search_radius,
    );
    if vein.is_empty() {
        return Err(NoPlan::Empty);
    }
    Ok(Plan {
        source,
        vein,
        settings: resolved.settings,
        bypass_cooldown: bypass,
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
}

fn finish(run: &Run) {
    let id = run.uuid.to_u128();
    lock(&run.vm.side.active).remove(&id);
    lock(&run.vm.side.jobs).remove(&id);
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
        // The task could not be queued: forget the job so the player can start another.
        lock(&vm.side.active).remove(&id);
        lock(&vm.side.jobs).remove(&id);
    }
}

/// One pass of a job: apply a cancel request, start the engine job, tick, and queue the next
/// pass while the job lives. Runs on `Owner::Entity(player)`.
fn step(mut run: Run, ctx: &Ctx<'_>) {
    let id = run.uuid.to_u128();
    let side = Arc::clone(&run.vm.side);
    let host = SdkHost::new(ctx, side.sneak.clone());

    let cancel = side.take_cancel(id);
    if side.stopped.load(std::sync::atomic::Ordering::Acquire) || cancel.is_some() {
        if cancel == Some(true) && run.start.is_none() {
            run.engine.cancel_flush(&host, id);
        } else {
            run.engine.cancel(id);
        }
        finish(&run);
        return;
    }
    if let Some(plan) = run.start.take() {
        let started = run.engine.start_with(
            &host,
            id,
            plan.source,
            plan.vein,
            plan.settings,
            plan.bypass_cooldown,
        );
        if let Err(refusal) = started {
            debug_refusal(refusal);
            finish(&run);
            return;
        }
    }
    let now = host.now_tick();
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
    let attempts = report.broken + report.refused + report.unloaded;
    side.budget.spend(now, attempts as usize);
    if report.finished.contains(&id) || run.engine.running() == 0 {
        finish(&run);
    } else {
        reschedule(run);
    }
}

fn debug_refusal(refusal: StartRefusal) {
    soulshale_plugin::debug!("a vein was not started: {refusal:?}");
}

/// Queues the job of a plan: bookkeeping first (so a second break sees it), then the task.
fn queue(vm: &Veinminer, ctx: &Ctx<'_>, uuid: Uuid, plan: Plan) {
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
    lock(&side.active).insert(id);
    lock(&side.jobs).insert(
        id,
        JobInfo {
            handle: engine.handle(),
            merge: plan.settings.merge_item_drops,
        },
    );
    let _ = ctx;
    reschedule(Run {
        vm: vm.clone(),
        uuid,
        engine,
        start: Some(plan),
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

fn on_block_break(vm: &Veinminer, ctx: &Ctx<'_>, world: WorldHandle, player: Uuid, pos: BlockPos) {
    let id = player.to_u128();
    // Our own breaks come first: they must never start a vein, nor touch anything else.
    if guarded(vm, id) || vm.side.stopped.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    remove_slow(ctx, vm, player);
    match evaluate(vm, ctx, id, world, bpos(pos), false) {
        Ok(plan) => queue(vm, ctx, player, plan),
        Err(NoPlan::Skip(s)) => soulshale_plugin::debug!("no vein: {s:?}"),
        Err(_) => {}
    }
}

fn on_block_drop(vm: &Veinminer, e: &mut event::BlockDropEvent<'_>) {
    let id = e.player().to_u128();
    let info = lock(&vm.side.jobs).get(&id).cloned();
    let Some(info) = info else { return };
    if !info.merge || !info.handle.is_guarded(id) {
        return;
    }
    let items: Vec<(String, u32)> = e
        .drops()
        .iter()
        .filter_map(|d| {
            let name = d.kind().ok()?.name().ok()?;
            Some((name, d.count().ok()?))
        })
        .collect();
    let xp = u32::try_from(e.experience().max(0)).unwrap_or(0);
    info.handle.record_drops(id, &items, xp);
    e.set_drops(&[]);
    e.set_experience(0);
}

fn on_quit(vm: &Veinminer, player: Uuid) {
    let id = player.to_u128();
    vm.side.forget_player(id);
    if let Some(task) = lock(&vm.side.preview_tasks).remove(&id) {
        let _ = task.cancel();
    }
    let _ = lock(&vm.preview).clear(id);
}

/// Stops the vein of the player and the preview (world change, game mode change).
fn on_context_change(
    vm: &Veinminer,
    ctx: &Ctx<'_>,
    player: Uuid,
    flush_world: Option<WorldHandle>,
) {
    let id = player.to_u128();
    vm.side.request_cancel(id, false);
    remove_slow(ctx, vm, player);
    clear_preview(vm, ctx, player, flush_world);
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
            match evaluate(vm, ctx, id, world, bpos(hit.block), true) {
                Ok(plan) => plan.vein,
                Err(_) => Vec::new(),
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
    let Ok(plan) = evaluate(vm, ctx, id, world, bpos(pos), false) else {
        return;
    };
    let size = u32::try_from(plan.vein.len() + 1).unwrap_or(u32::MAX);
    let amount = modifier_amount(plan.settings.mining_speed_modifier, size);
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
    vm: &Veinminer,
    registry: &SdkRegistry,
) -> Result<()> {
    load.on::<event::BlockBreak>()
        .ignore_cancelled()
        .handle(|this, ctx, e| {
            on_block_break(this, ctx, e.world(), e.player(), e.pos());
            Ok(())
        })?;
    load.on::<event::BlockDrop>()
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
    load.on::<event::PlayerLeave>().handle(|this, _, e| {
        on_quit(this, e.player());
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
    load.on::<event::WorldUnload>().handle(|this, _, _| {
        this.side.request_cancel_all(false);
        Ok(())
    })?;
    load.on::<event::PlayerClientOptions>()
        .handle(|this, _, e| {
            lock(&this.side.players)
                .entry(e.player().to_u128())
                .or_default()
                .locale = Some(e.locale().to_owned());
            Ok(())
        })?;
    load.on::<event::PlayerLocaleChange>()
        .handle(|this, _, e| {
            lock(&this.side.players)
                .entry(e.player().to_u128())
                .or_default()
                .locale = Some(e.locale().to_owned());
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
    let _ = vm;
    Ok(())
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
        for_task.side.cooldowns.sweep(now);
        Ok(())
    })?;
    // A crash or a reload may have left the speed modifier on someone: take it off.
    if let Ok(players) = Player::online() {
        for p in players {
            let uuid = p.uuid();
            let for_task = vm.clone();
            let _ = scheduler::run_on(Owner::of_entity(uuid), 0, move |ctx| {
                if let Ok(attribute) = Key::of(SPEED_ATTRIBUTE) {
                    let _ = ctx
                        .entity(uuid)
                        .remove_modifier(attribute, SPEED_MODIFIER_ID);
                }
                lock(&for_task.side.slowed).remove(&uuid.to_u128());
                Ok(())
            });
        }
    }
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

/// `disable`: stop every vein and take everything back.
pub fn disable(vm: &Veinminer) {
    vm.side
        .stopped
        .store(true, std::sync::atomic::Ordering::Release);
    vm.side.request_cancel_all(false);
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
            if let Ok(attribute) = Key::of(SPEED_ATTRIBUTE) {
                let _ = ctx
                    .entity(uuid)
                    .remove_modifier(attribute, SPEED_MODIFIER_ID);
            }
            Ok(())
        });
    }
    let shown = lock(&vm.preview).clear_all();
    for (player, positions) in shown {
        vm.side.effects.preview_off(player, positions);
    }
}
