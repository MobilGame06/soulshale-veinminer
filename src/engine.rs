//! Runtime state of running veins: cooldowns, guards, the job queue, the per-tick budget, the
//! mspt brake and the merged-drop accumulator. Written against [`Host`] so it is unit tested with
//! a fake host.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::model::{EngineConfig, Settings};
use crate::vein::Pos;

/// A player id (`Uuid::to_u128`).
pub type PlayerId = u128;

/// Game modes the engine cares about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

/// The held tool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tool {
    /// Item id, `minecraft:air` or empty for an empty hand.
    pub id: String,
    pub damage: u32,
    /// 0 = not damageable.
    pub max_damage: u32,
    /// Level of the veinminer marker (0 = none), see `enchant.rs`.
    pub marker_level: u32,
    /// The SNBT of the `minecraft:tool` component (the rules that say which blocks drop with
    /// this tool), when the server told it.
    pub rules: Option<String>,
}

/// Result of one break attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakOutcome {
    Broken,
    /// Refused (cancelled by another plugin, unbreakable, wrong tool ...): skip the block.
    Refused,
    /// The chunk is not loaded: skip the block.
    Unloaded,
}

/// What [`Host::check_target`] found right before a break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetCheck {
    /// Still the block that was planned, loaded and near the player.
    Ok,
    /// The block is a different one now (or the position cannot be read): skip it.
    Changed,
    /// The chunk is not loaded: skip the block.
    Unloaded,
    /// The player is too far from the block: the job stops.
    TooFar,
    /// The player is dead: the job stops.
    Dead,
}

/// One kind of dropped item, with its count. `snbt` is the SNBT of ONE such item with all its
/// components (shulker contents, banner patterns, enchantments, names ...); `None` is a plain
/// item of that id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropItem {
    pub id: String,
    pub count: u32,
    pub snbt: Option<String>,
}

impl DropItem {
    /// A plain item (no components).
    #[must_use]
    pub fn plain(id: &str, count: u32) -> Self {
        Self {
            id: id.to_owned(),
            count,
            snbt: None,
        }
    }

    /// An item with its full component data.
    #[must_use]
    pub fn with_snbt(id: &str, count: u32, snbt: &str) -> Self {
        Self {
            id: id.to_owned(),
            count,
            snbt: Some(snbt.to_owned()),
        }
    }

    fn same_kind(&self, other: &Self) -> bool {
        self.id == other.id && self.snbt == other.snbt
    }
}

/// Everything the engine needs from the server. Implemented by `host::SdkHost` and by test fakes.
pub trait Host {
    fn now_tick(&self) -> u64;
    /// Milliseconds per tick (`server::stats().mspt`).
    fn mspt(&self) -> f64;
    fn is_online(&self, player: PlayerId) -> bool;
    fn is_sneaking(&self, player: PlayerId) -> bool;
    fn game_mode(&self, player: PlayerId) -> GameMode;
    fn has_permission(&self, player: PlayerId, node: &str) -> bool;
    /// The main-hand tool.
    fn held_tool(&self, player: PlayerId) -> Tool;
    /// The id of the main-hand item, empty for an empty hand (cheaper than [`Host::held_tool`]).
    fn held_id(&self, player: PlayerId) -> String {
        norm_tool_id(&self.held_tool(player).id).to_owned()
    }
    /// Whether the player is dead.
    fn is_dead(&self, _player: PlayerId) -> bool {
        false
    }
    /// Re-validates a planned block right before it is broken: still `expect` (when given),
    /// loaded, near the player, player alive.
    fn check_target(&self, _player: PlayerId, _pos: Pos, _expect: Option<&str>) -> TargetCheck {
        TargetCheck::Ok
    }
    /// Breaks one block as the player: the vanilla path with its events, loot, tool damage
    /// (Unbreaking included) and exhaustion. `charge_durability` false undoes the tool damage
    /// (`durabilityDecrease` off); the vanilla exhaustion always stays.
    fn break_block_as_player(
        &self,
        player: PlayerId,
        pos: Pos,
        charge_durability: bool,
    ) -> BreakOutcome;
    /// Adds `amount` exhaustion (`hungerPerBlock`).
    fn add_exhaustion(&self, player: PlayerId, amount: f32);
    /// Spawns an item stack at `pos` (the host picks the world; when the source is gone it
    /// hands the items to the player instead).
    fn spawn_item(&self, player: PlayerId, pos: Pos, item: &DropItem);
    /// Spawns experience at `pos`.
    fn spawn_xp(&self, player: PlayerId, pos: Pos, amount: u32);
}

/// Most positions one job may queue (memory bound; longer veins are truncated, nearest first).
pub const MAX_QUEUE: usize = 4096;
/// Most distinct item kinds one merged-drop bag holds. A drop that would add more is left alone
/// (it drops normally at the block).
pub const MAX_BAG_KINDS: usize = 512;
/// Cooldown bypass permission node, checked by [`Engine::start`] through the host.
pub const PERM_BYPASS_COOLDOWN: &str = "soulshale-veinminer.bypass_cooldown";
/// Upper bound of [`mining_speed_extra_ticks`] (one minute).
pub const MAX_EXTRA_MINING_TICKS: u32 = 1200;
/// Highest exhaustion value a single block may add (vanilla caps exhaustion at 40).
pub const MAX_EXHAUSTION_PER_BLOCK: f64 = 40.0;
/// Cooldown entries are pruned from [`Engine::tick`] once the map grows past this.
const COOLDOWN_PRUNE_AT: usize = 512;

/// `miningSpeedModifier` as pure data: the extra mining ticks a vein of `vein_size` blocks costs
/// (`size * modifier`, rounded, clamped to `0..=`[`MAX_EXTRA_MINING_TICKS`]; NaN, infinite or
/// negative modifiers give 0; a finite modifier whose product overflows gives the maximum). The SDK wiring (attribute modifier on `BlockDamage`) lives elsewhere.
#[must_use]
pub fn mining_speed_extra_ticks(vein_size: u32, modifier: f64) -> u32 {
    if !modifier.is_finite() {
        return 0;
    }
    let raw = f64::from(vein_size) * modifier;
    // A finite modifier whose product overflowed to +inf is the largest slowdown, not none.
    if raw <= 0.0 {
        return 0;
    }
    // Truncation is fine: the value is clamped into `u32` range first.
    raw.round().min(f64::from(MAX_EXTRA_MINING_TICKS)) as u32
}

/// Why a running job ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Offline,
    Spectator,
    /// The main-hand item is a different item than at the start.
    ToolChanged,
    /// The tool is gone: it broke or was removed, the hand is empty.
    ToolBroken,
    /// The player died.
    Dead,
    /// The player is too far from the blocks.
    TooFar,
}

/// State shared with the event handlers without taking the engine lock: the engine is borrowed
/// mutably while it breaks blocks, and the breaks fire `BlockBreak`/`BlockDrop` re-entrantly.
#[derive(Debug, Default)]
struct Shared {
    guards: Mutex<HashMap<PlayerId, u32>>,
    /// A bag exists only for players with a running job that merges drops.
    bags: Mutex<HashMap<PlayerId, DropBag>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn is_guarded(&self, player: PlayerId) -> bool {
        lock(&self.guards).get(&player).is_some_and(|n| *n > 0)
    }

    fn enter(&self, player: PlayerId) {
        let mut g = lock(&self.guards);
        let n = g.entry(player).or_insert(0);
        *n = n.saturating_add(1);
    }

    fn leave(&self, player: PlayerId) {
        let mut g = lock(&self.guards);
        if let Some(n) = g.get_mut(&player) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                g.remove(&player);
            }
        }
    }

    /// Adds the items and the xp to the bag of `player`. Returns whether they were taken: false
    /// when the player has no bag, or when the new kinds would not fit ([`MAX_BAG_KINDS`]); then
    /// nothing is recorded and the caller must leave the drops alone.
    fn record(&self, player: PlayerId, items: &[DropItem], xp: u32) -> bool {
        let mut bags = lock(&self.bags);
        let Some(bag) = bags.get_mut(&player) else {
            return false;
        };
        let mut fresh: Vec<&DropItem> = Vec::new();
        for item in items {
            if item.id.is_empty()
                || item.count == 0
                || bag.items.iter().any(|b| b.same_kind(item))
                || fresh.iter().any(|b| b.same_kind(item))
            {
                continue;
            }
            fresh.push(item);
        }
        if bag.items.len() + fresh.len() > MAX_BAG_KINDS {
            return false;
        }
        for item in items {
            if item.id.is_empty() || item.count == 0 {
                continue;
            }
            if let Some(entry) = bag.items.iter_mut().find(|b| b.same_kind(item)) {
                entry.count = entry.count.saturating_add(item.count);
            } else {
                bag.items.push(item.clone());
            }
        }
        bag.xp = bag.xp.saturating_add(xp);
        true
    }
}

/// A cheap, lock-free view of the engine for event handlers that fire while [`Engine::tick`]
/// runs (so the engine mutex is held by the task): guard queries and drop recording.
#[derive(Clone, Debug, Default)]
pub struct EngineHandle(Arc<Shared>);

impl EngineHandle {
    /// Same as [`Engine::is_guarded`].
    #[must_use]
    pub fn is_guarded(&self, player: PlayerId) -> bool {
        self.0.is_guarded(player)
    }

    /// Same as [`Engine::record_drops`].
    pub fn record_drops(&self, player: PlayerId, items: &[(String, u32)], xp: u32) -> bool {
        let items: Vec<DropItem> = items
            .iter()
            .map(|(id, n)| DropItem::plain(id, *n))
            .collect();
        self.0.record(player, &items, xp)
    }

    /// Same as [`Engine::record_items`].
    pub fn record_items(&self, player: PlayerId, items: &[DropItem], xp: u32) -> bool {
        self.0.record(player, items, xp)
    }

    /// Takes the merged drops collected so far (the bag is gone afterwards). For the handlers
    /// that end a job from outside its task (quit, world unload, disable): they deliver the bag
    /// themselves, so nothing a job already destroyed is lost.
    #[must_use]
    pub fn take_bag(&self, player: PlayerId) -> Option<DropBag> {
        lock(&self.0.bags).remove(&player)
    }
}

/// One queued vein.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub player: PlayerId,
    pub source: Pos,
    /// Positions still to break, nearest first.
    pub queue: Vec<Pos>,
    /// The block id each position held when the vein was planned. A position without an entry is
    /// not re-checked against an id.
    pub expect: HashMap<Pos, String>,
    /// Effective settings snapshot taken at start.
    pub settings: Settings,
    /// Tick of the next pass for this job.
    pub next_tick: u64,
    pub broken: u32,
    /// Item id of the tool when the vein was planned (empty for an empty hand); a different one
    /// stops the job, and so does an empty hand when it had a tool.
    pub tool_id: String,
}

/// Why a start was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartRefusal {
    Cooldown,
    AlreadyRunning,
    Guarded,
    EmptyVein,
}

/// Everything a vein needs to start.
#[derive(Clone, Debug)]
pub struct StartSpec {
    pub player: PlayerId,
    pub source: Pos,
    pub vein: Vec<Pos>,
    /// The block id of each position of `vein` (same order; may be empty or shorter: positions
    /// without an id are not re-checked against one).
    pub expect: Vec<String>,
    pub settings: Settings,
    pub bypass_cooldown: bool,
    /// The tool id read when the vein was planned (at the start of the first break). `None`
    /// reads it from the host now.
    pub tool_id: Option<String>,
}

/// What one [`Engine::tick`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Blocks actually broken this tick.
    pub broken: u32,
    /// Break attempts refused by the host (skipped blocks).
    pub refused: u32,
    /// Break attempts on unloaded chunks (skipped blocks).
    pub unloaded: u32,
    /// Every job that ended this tick (completed or stopped).
    pub finished: Vec<PlayerId>,
    /// The subset of `finished` that ended early, with the reason.
    pub stopped: Vec<(PlayerId, StopReason)>,
    /// The pass was skipped because mspt was above the brake.
    pub braked: bool,
    /// Due jobs were left for the next tick because the global budget ran out.
    pub budget_exhausted: bool,
    /// Jobs still queued after this tick.
    pub active: usize,
}

/// Merged drops of a running job (`mergeItemDrops`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropBag {
    pub items: Vec<DropItem>,
    pub xp: u32,
}

impl DropBag {
    /// Whether nothing was collected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.xp == 0
    }
}

fn norm_tool_id(id: &str) -> &str {
    if id == "minecraft:air" { "" } else { id }
}

/// Runs a host call; a panic inside it is contained and replaced by `fallback`.
fn contained<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// The engine. Keep it behind one `Mutex` in the plugin; all methods take `&mut self`.
///
/// Semantics worth knowing:
/// - `start` only queues; the first block is the vanilla break of the event. The first automated
///   pass runs `settings.delay` ticks later (never in the same tick as `start`).
/// - Per pass a job takes `min(blocks_per_tick, 64)` positions; every attempt (broken, refused,
///   unloaded) costs budget. The global budget is shared in round-robin order: when it runs out
///   the remaining due jobs stay due and are served first on the next tick.
/// - mspt brake: while `host.mspt() > mspt_brake` the whole tick is skipped (`braked`); nothing
///   is lost and no catch-up burst follows, jobs simply resume with the normal budgets.
/// - Right before every break the block is re-validated through [`Host::check_target`] (still the
///   planned block, loaded, near the player, player alive); a changed block is skipped.
/// - Tool wear and hunger are VANILLA's: the host's `break_block_as_player` damages the tool the
///   way a real dig does (once per block, Unbreaking rolled per block, none for items without
///   durability, none in creative) and adds vanilla's exhaustion. `durabilityDecrease` off makes
///   the host undo the tool damage. `hungerPerBlock` is EXTRA exhaustion on top of vanilla's
///   (`add_exhaustion`, clamped to `0..=40`, none in creative).
/// - After every break the main hand is checked: a tool that broke (empty hand) or changed stops
///   the job at once, also inside a pass.
/// - Merged drops: the host's `BlockDrop` handler feeds [`Engine::record_items`] (or an
///   [`EngineHandle`]); at the end of a job (also when stopped or cancelled with
///   [`Engine::cancel_flush`]) one `spawn_item` per item kind (full count; the host splits by max
///   stack size) and one `spawn_xp` happen at the source. The host decides what to do when the
///   source is not available any more.
#[derive(Debug, Default)]
pub struct Engine {
    pub config: EngineConfig,
    cooldowns: HashMap<PlayerId, u64>,
    shared: Arc<Shared>,
    jobs: HashMap<PlayerId, Job>,
    /// Round-robin cursor: the next tick starts with the first due player id >= this.
    cursor: PlayerId,
}

impl Engine {
    #[must_use]
    pub fn new(config: EngineConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// A handle for event handlers (guard query, drop recording) that needs no engine lock.
    #[must_use]
    pub fn handle(&self) -> EngineHandle {
        EngineHandle(Arc::clone(&self.shared))
    }

    /// Whether plugin-triggered breaks of `player` are running right now (the `BlockBreak` and
    /// `BlockDrop` handlers return at once when true).
    #[must_use]
    pub fn is_guarded(&self, player: PlayerId) -> bool {
        self.shared.is_guarded(player)
    }

    /// Whether the cooldown of `player` has passed at `now`.
    #[must_use]
    pub fn cooldown_ready(&self, player: PlayerId, now: u64) -> bool {
        self.cooldowns
            .get(&player)
            .is_none_or(|until| *until <= now)
    }

    /// Queues a vein. Sets the cooldown (`settings.cooldown`), unless the player has
    /// `veinminer.bypass_cooldown` (`host`).
    ///
    /// # Errors
    /// [`StartRefusal`].
    pub fn start(
        &mut self,
        host: &dyn Host,
        player: PlayerId,
        source: Pos,
        vein: Vec<Pos>,
        settings: Settings,
    ) -> Result<(), StartRefusal> {
        let bypass = host.has_permission(player, PERM_BYPASS_COOLDOWN);
        self.start_with(host, player, source, vein, settings, bypass)
    }

    /// [`Engine::start`] with the cooldown bypass decided by the caller. A bypassing start
    /// neither checks nor sets the cooldown. `vein` is de-duplicated, loses `source` and is
    /// truncated to [`MAX_QUEUE`]. The tool is read from the host now.
    ///
    /// # Errors
    /// [`StartRefusal`]; nothing changes on an error.
    pub fn start_with(
        &mut self,
        host: &dyn Host,
        player: PlayerId,
        source: Pos,
        vein: Vec<Pos>,
        settings: Settings,
        bypass_cooldown: bool,
    ) -> Result<(), StartRefusal> {
        self.start_spec(
            host,
            StartSpec {
                player,
                source,
                vein,
                expect: Vec::new(),
                settings,
                bypass_cooldown,
                tool_id: None,
            },
        )
    }

    /// The full start: see [`StartSpec`].
    ///
    /// # Errors
    /// [`StartRefusal`]; nothing changes on an error.
    pub fn start_spec(&mut self, host: &dyn Host, spec: StartSpec) -> Result<(), StartRefusal> {
        let StartSpec {
            player,
            source,
            vein,
            expect,
            settings,
            bypass_cooldown,
            tool_id,
        } = spec;
        if self.is_guarded(player) {
            return Err(StartRefusal::Guarded);
        }
        if self.jobs.contains_key(&player) {
            return Err(StartRefusal::AlreadyRunning);
        }
        let now = host.now_tick();
        if !bypass_cooldown && !self.cooldown_ready(player, now) {
            return Err(StartRefusal::Cooldown);
        }
        let mut seen = std::collections::HashSet::with_capacity(vein.len().min(MAX_QUEUE));
        let mut queue = Vec::with_capacity(vein.len().min(MAX_QUEUE));
        let mut expected = HashMap::new();
        for (i, pos) in vein.into_iter().enumerate() {
            if queue.len() >= MAX_QUEUE {
                break;
            }
            if pos != source && seen.insert(pos) {
                queue.push(pos);
                if let Some(id) = expect.get(i).filter(|id| !id.is_empty()) {
                    expected.insert(pos, id.clone());
                }
            }
        }
        if queue.is_empty() {
            return Err(StartRefusal::EmptyVein);
        }
        if !bypass_cooldown && settings.cooldown > 0 {
            self.cooldowns
                .insert(player, now.saturating_add(u64::from(settings.cooldown)));
        }
        let tool_id = match tool_id {
            Some(id) => norm_tool_id(&id).to_owned(),
            None => contained(String::new(), || host.held_id(player)),
        };
        let mut bags = lock(&self.shared.bags);
        if settings.merge_item_drops {
            bags.insert(player, DropBag::default());
        } else {
            bags.remove(&player);
        }
        drop(bags);
        let next_tick = now.saturating_add(u64::from(settings.delay.max(1)));
        self.jobs.insert(
            player,
            Job {
                player,
                source,
                queue,
                expect: expected,
                settings,
                next_tick,
                broken: 0,
                tool_id,
            },
        );
        Ok(())
    }

    /// Runs one pass: for every job due at `host.now_tick()` break up to
    /// `min(blocks_per_tick, HARD_CAP)` blocks (global cap `global_blocks_per_tick`), with the
    /// guard set around each break, the tool and the target re-checked, hunger, merged drops and
    /// re-scheduling by `settings.delay`. Skips everything while `host.mspt() > mspt_brake`.
    pub fn tick(&mut self, host: &dyn Host) -> TickReport {
        let mut report = TickReport::default();
        let now = host.now_tick();
        if self.cooldowns.len() > COOLDOWN_PRUNE_AT {
            self.cooldowns.retain(|_, until| *until > now);
        }
        if self.jobs.is_empty() {
            return report;
        }
        if host.mspt() > self.config.mspt_brake {
            report.braked = true;
            report.active = self.jobs.len();
            return report;
        }
        let per_player = self.config.blocks_per_tick.clamp(1, EngineConfig::HARD_CAP) as usize;
        let mut global = self.config.global_blocks_per_tick.max(1) as usize;

        let mut due: Vec<PlayerId> = self
            .jobs
            .values()
            .filter(|j| j.next_tick <= now)
            .map(|j| j.player)
            .collect();
        due.sort_unstable();
        let split = due.partition_point(|p| *p < self.cursor);
        due.rotate_left(split);
        if let Some(first) = due.first() {
            self.cursor = first.saturating_add(1);
        }

        for player in due {
            if global == 0 {
                report.budget_exhausted = true;
                self.cursor = player;
                break;
            }
            let Some(mut job) = self.jobs.remove(&player) else {
                continue;
            };
            if let Some(reason) = Self::stop_reason(host, &job) {
                self.end(host, job, Some(reason), &mut report);
                continue;
            }
            let take = per_player.min(global).min(job.queue.len());
            let batch: Vec<Pos> = job.queue.drain(..take).collect();
            let creative =
                contained(GameMode::Survival, || host.game_mode(player)) == GameMode::Creative;
            let charge = job.settings.durability_decrease;
            let mut stop = None;
            for pos in batch {
                global -= 1;
                let expect = job.expect.get(&pos).map(String::as_str);
                match contained(TargetCheck::Changed, || {
                    host.check_target(player, pos, expect)
                }) {
                    TargetCheck::Ok => {}
                    TargetCheck::Changed => {
                        report.refused += 1;
                        continue;
                    }
                    TargetCheck::Unloaded => {
                        report.unloaded += 1;
                        continue;
                    }
                    TargetCheck::TooFar => {
                        stop = Some(StopReason::TooFar);
                        break;
                    }
                    TargetCheck::Dead => {
                        stop = Some(StopReason::Dead);
                        break;
                    }
                }
                self.shared.enter(player);
                let outcome = contained(BreakOutcome::Refused, || {
                    host.break_block_as_player(player, pos, charge)
                });
                self.shared.leave(player);
                match outcome {
                    BreakOutcome::Refused => report.refused += 1,
                    BreakOutcome::Unloaded => report.unloaded += 1,
                    BreakOutcome::Broken => {
                        job.broken += 1;
                        report.broken += 1;
                        let hunger = job.settings.hunger_per_block;
                        if !creative && hunger.is_finite() && hunger > 0.0 {
                            let amount = hunger.min(MAX_EXHAUSTION_PER_BLOCK) as f32;
                            contained((), || host.add_exhaustion(player, amount));
                        }
                    }
                }
                // The vanilla break may have used the tool up: never go on with an empty hand.
                if let Some(reason) = Self::tool_stop(host, &job) {
                    stop = Some(reason);
                    break;
                }
            }
            if stop.is_some() {
                self.end(host, job, stop, &mut report);
            } else if job.queue.is_empty() {
                self.end(host, job, None, &mut report);
            } else {
                job.next_tick = now.saturating_add(u64::from(job.settings.delay.max(1)));
                self.jobs.insert(player, job);
            }
        }
        report.active = self.jobs.len();
        report
    }

    /// The stop reason when the main hand no longer holds the tool the job started with.
    fn tool_stop(host: &dyn Host, job: &Job) -> Option<StopReason> {
        let held = contained(job.tool_id.clone(), || host.held_id(job.player));
        let now_id = norm_tool_id(&held);
        if now_id == job.tool_id {
            None
        } else if now_id.is_empty() {
            Some(StopReason::ToolBroken)
        } else {
            Some(StopReason::ToolChanged)
        }
    }

    fn stop_reason(host: &dyn Host, job: &Job) -> Option<StopReason> {
        let player = job.player;
        if !contained(false, || host.is_online(player)) {
            return Some(StopReason::Offline);
        }
        if contained(false, || host.is_dead(player)) {
            return Some(StopReason::Dead);
        }
        if contained(GameMode::Survival, || host.game_mode(player)) == GameMode::Spectator {
            return Some(StopReason::Spectator);
        }
        Self::tool_stop(host, job)
    }

    fn end(
        &mut self,
        host: &dyn Host,
        job: Job,
        reason: Option<StopReason>,
        report: &mut TickReport,
    ) {
        self.flush(host, job.player, job.source);
        report.finished.push(job.player);
        if let Some(reason) = reason {
            report.stopped.push((job.player, reason));
        }
    }

    /// Spawns and removes the merged drops of `player` at `source`. The host decides where they
    /// end up when the source (or the player) is not available any more.
    fn flush(&mut self, host: &dyn Host, player: PlayerId, source: Pos) {
        let bag = lock(&self.shared.bags).remove(&player);
        let Some(bag) = bag else { return };
        for item in &bag.items {
            contained((), || host.spawn_item(player, source, item));
        }
        if bag.xp > 0 {
            contained((), || host.spawn_xp(player, source, bag.xp));
        }
    }

    /// Adds the drops of one break to the bag of `player` (called from the `BlockDrop` handler
    /// while guarded and `mergeItemDrops`). Flushed at the end of the job. Ignored unless the
    /// player has a running job that merges drops; zero counts and empty ids are ignored.
    /// Returns whether the drops were taken.
    pub fn record_drops(&mut self, player: PlayerId, items: &[(String, u32)], xp: u32) -> bool {
        self.handle().record_drops(player, items, xp)
    }

    /// [`Engine::record_drops`] for items with components.
    pub fn record_items(&mut self, player: PlayerId, items: &[DropItem], xp: u32) -> bool {
        self.shared.record(player, items, xp)
    }

    /// Drops a running job of `player`; merged drops collected so far are DISCARDED. Only for a
    /// job whose drops are no longer wanted; every real cancel path uses
    /// [`Engine::cancel_flush`].
    pub fn cancel(&mut self, player: PlayerId) {
        self.jobs.remove(&player);
        lock(&self.shared.bags).remove(&player);
        lock(&self.shared.guards).remove(&player);
    }

    /// Like [`Engine::cancel`] but spawns the merged drops collected so far at the source.
    /// Returns whether a job was cancelled.
    pub fn cancel_flush(&mut self, host: &dyn Host, player: PlayerId) -> bool {
        let job = self.jobs.remove(&player);
        if let Some(job) = &job {
            self.flush(host, player, job.source);
        }
        self.cancel(player);
        job.is_some()
    }

    /// Forgets everything about `player` (cooldown too).
    pub fn forget(&mut self, player: PlayerId) {
        self.cancel(player);
        self.cooldowns.remove(&player);
    }

    /// Cancels every job (merged drops are discarded).
    pub fn clear(&mut self) {
        self.jobs.clear();
        lock(&self.shared.bags).clear();
        lock(&self.shared.guards).clear();
    }

    /// Cancels every job and spawns the merged drops.
    pub fn clear_flush(&mut self, host: &dyn Host) {
        let mut players: Vec<PlayerId> = self.jobs.keys().copied().collect();
        players.sort_unstable();
        for player in players {
            self.cancel_flush(host, player);
        }
        self.clear();
    }

    /// Number of queued jobs.
    #[must_use]
    pub fn running(&self) -> usize {
        self.jobs.len()
    }

    /// Positions still queued for `player`.
    #[must_use]
    pub fn remaining(&self, player: PlayerId) -> usize {
        self.jobs.get(&player).map_or(0, |j| j.queue.len())
    }

    /// Number of cooldown entries held (bounded: pruned during `tick`, removed by `forget`).
    #[must_use]
    pub fn cooldown_entries(&self) -> usize {
        self.cooldowns.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;

    #[derive(Clone, Debug, PartialEq)]
    enum Ev {
        Break(PlayerId, Pos),
        Exhaust(PlayerId, f32),
        Item(PlayerId, Pos, String, u32),
        Xp(PlayerId, Pos, u32),
    }

    struct State {
        tick: u64,
        mspt: f64,
        offline: HashSet<PlayerId>,
        modes: HashMap<PlayerId, GameMode>,
        perms: HashSet<PlayerId>,
        tools: HashMap<PlayerId, Tool>,
        outcomes: HashMap<Pos, BreakOutcome>,
        /// The tool is used up (empty hand) once this many breaks happened.
        break_tool_after: Option<u32>,
        break_calls: u32,
        /// The `charge_durability` flag of every break.
        charges: Vec<bool>,
        spawned: Vec<DropItem>,
        targets: HashMap<Pos, TargetCheck>,
        dead: HashSet<PlayerId>,
        log: Vec<Ev>,
        guard_seen: Vec<bool>,
        drop_per_break: Option<(String, u32, u32)>,
        panic_on_break: bool,
    }

    struct Fake {
        s: RefCell<State>,
        handle: EngineHandle,
    }

    fn pick() -> Tool {
        Tool {
            id: "minecraft:iron_pickaxe".into(),
            damage: 0,
            max_damage: 250,
            marker_level: 0,
            rules: None,
        }
    }

    impl Fake {
        fn new(engine: &Engine) -> Self {
            Self {
                s: RefCell::new(State {
                    tick: 100,
                    mspt: 5.0,
                    offline: HashSet::new(),
                    modes: HashMap::new(),
                    perms: HashSet::new(),
                    tools: HashMap::new(),
                    outcomes: HashMap::new(),
                    break_tool_after: None,
                    break_calls: 0,
                    charges: Vec::new(),
                    spawned: Vec::new(),
                    targets: HashMap::new(),
                    dead: HashSet::new(),
                    log: Vec::new(),
                    guard_seen: Vec::new(),
                    drop_per_break: None,
                    panic_on_break: false,
                }),
                handle: engine.handle(),
            }
        }
        fn set_tick(&self, t: u64) {
            self.s.borrow_mut().tick = t;
        }
        fn advance(&self) {
            self.s.borrow_mut().tick += 1;
        }
        fn log(&self) -> Vec<Ev> {
            self.s.borrow().log.clone()
        }
        fn clear_log(&self) {
            self.s.borrow_mut().log.clear();
        }
        fn breaks(&self) -> Vec<(PlayerId, Pos)> {
            self.log()
                .into_iter()
                .filter_map(|e| match e {
                    Ev::Break(p, pos) => Some((p, pos)),
                    _ => None,
                })
                .collect()
        }
        fn count_breaks(&self) -> usize {
            self.breaks().len()
        }
        fn count(&self, f: impl Fn(&Ev) -> bool) -> usize {
            self.log().iter().filter(|e| f(e)).count()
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
            !self.s.borrow().offline.contains(&p)
        }
        fn is_sneaking(&self, _p: PlayerId) -> bool {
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
        fn has_permission(&self, p: PlayerId, node: &str) -> bool {
            node == PERM_BYPASS_COOLDOWN && self.s.borrow().perms.contains(&p)
        }
        fn held_tool(&self, p: PlayerId) -> Tool {
            self.s.borrow().tools.get(&p).cloned().unwrap_or_else(pick)
        }
        fn is_dead(&self, p: PlayerId) -> bool {
            self.s.borrow().dead.contains(&p)
        }
        fn check_target(&self, _p: PlayerId, pos: Pos, _expect: Option<&str>) -> TargetCheck {
            self.s
                .borrow()
                .targets
                .get(&pos)
                .copied()
                .unwrap_or(TargetCheck::Ok)
        }
        fn break_block_as_player(&self, p: PlayerId, pos: Pos, charge: bool) -> BreakOutcome {
            let guarded = self.handle.is_guarded(p);
            let (drop, panic_now) = {
                let mut s = self.s.borrow_mut();
                s.guard_seen.push(guarded);
                if !s.panic_on_break {
                    s.log.push(Ev::Break(p, pos));
                    s.charges.push(charge);
                    s.break_calls += 1;
                    if s.break_tool_after.is_some_and(|n| s.break_calls >= n) {
                        s.tools.insert(p, Tool::default());
                    }
                }
                (s.drop_per_break.clone(), s.panic_on_break)
            };
            if panic_now {
                panic!("host exploded");
            }
            let outcome = self
                .s
                .borrow()
                .outcomes
                .get(&pos)
                .copied()
                .unwrap_or(BreakOutcome::Broken);
            if outcome == BreakOutcome::Broken
                && let Some((id, n, xp)) = drop
            {
                self.handle.record_drops(p, &[(id, n)], xp);
            }
            outcome
        }
        fn add_exhaustion(&self, p: PlayerId, amount: f32) {
            self.s.borrow_mut().log.push(Ev::Exhaust(p, amount));
        }
        fn spawn_item(&self, p: PlayerId, pos: Pos, item: &DropItem) {
            let mut s = self.s.borrow_mut();
            s.log.push(Ev::Item(p, pos, item.id.clone(), item.count));
            s.spawned.push(item.clone());
        }
        fn spawn_xp(&self, p: PlayerId, pos: Pos, amount: u32) {
            self.s.borrow_mut().log.push(Ev::Xp(p, pos, amount));
        }
    }

    const P1: PlayerId = 1;
    const P2: PlayerId = 2;
    const SRC: Pos = Pos::new(0, 0, 0);

    fn line(n: i32) -> Vec<Pos> {
        (1..=n).map(|i| Pos::new(i, 0, 0)).collect()
    }
    fn cfg(per: u32, global: u32) -> EngineConfig {
        EngineConfig {
            blocks_per_tick: per,
            global_blocks_per_tick: global,
            mspt_brake: 40.0,
        }
    }
    fn st() -> Settings {
        Settings {
            cooldown: 20,
            ..Settings::default()
        }
    }
    fn setup(per: u32, global: u32) -> (Engine, Fake) {
        let e = Engine::new(cfg(per, global));
        let f = Fake::new(&e);
        (e, f)
    }
    fn go(e: &mut Engine, f: &Fake, p: PlayerId, n: i32, s: Settings) {
        e.start(f, p, SRC, line(n), s).unwrap();
    }
    /// Ticks until idle (bounded), returns the reports.
    fn drain(e: &mut Engine, f: &Fake) -> Vec<TickReport> {
        let mut out = Vec::new();
        for _ in 0..10_000 {
            f.advance();
            out.push(e.tick(f));
            if e.running() == 0 {
                return out;
            }
        }
        panic!("engine never became idle");
    }
    fn later(f: &Fake) {
        f.set_tick(f.now_tick() + 1000);
    }

    // ---- start ----

    #[test]
    fn start_queues_without_breaking() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        assert_eq!(e.running(), 1);
        assert_eq!(e.remaining(P1), 5);
        assert_eq!(f.count_breaks(), 0);
    }

    #[test]
    fn first_pass_is_not_in_the_start_tick() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 3, st());
        let r = e.tick(&f);
        assert_eq!(r.broken, 0);
        assert_eq!(r.active, 1);
        f.advance();
        assert_eq!(e.tick(&f).broken, 3);
    }

    #[test]
    fn empty_vein_is_refused_and_sets_no_cooldown() {
        let (mut e, f) = setup(8, 256);
        assert_eq!(
            e.start(&f, P1, SRC, vec![], st()),
            Err(StartRefusal::EmptyVein)
        );
        assert!(e.cooldown_ready(P1, 100));
        assert_eq!(e.cooldown_entries(), 0);
        assert_eq!(
            e.start(&f, P1, SRC, vec![SRC, SRC], st()),
            Err(StartRefusal::EmptyVein)
        );
    }

    #[test]
    fn source_and_duplicates_are_removed() {
        let (mut e, f) = setup(8, 256);
        let v = vec![SRC, Pos::new(1, 0, 0), Pos::new(1, 0, 0), Pos::new(2, 0, 0)];
        e.start(&f, P1, SRC, v, st()).unwrap();
        assert_eq!(e.remaining(P1), 2);
        drain(&mut e, &f);
        assert_eq!(f.count_breaks(), 2);
    }

    #[test]
    fn queue_is_capped() {
        let (mut e, f) = setup(8, 256);
        e.start(&f, P1, SRC, line(100_000), st()).unwrap();
        assert_eq!(e.remaining(P1), MAX_QUEUE);
    }

    #[test]
    fn already_running_refused_and_state_unchanged() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        let s = Settings {
            cooldown: 0,
            ..st()
        };
        assert_eq!(
            e.start(&f, P1, SRC, line(2), s),
            Err(StartRefusal::AlreadyRunning)
        );
        assert_eq!(e.remaining(P1), 5);
    }

    #[test]
    fn cooldown_blocks_second_start() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, st());
        drain(&mut e, &f);
        assert_eq!(
            e.start(&f, P1, SRC, line(2), st()),
            Err(StartRefusal::Cooldown)
        );
        f.set_tick(120);
        assert!(e.start(&f, P1, SRC, line(2), st()).is_ok());
    }

    #[test]
    fn cooldown_ready_boundaries() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, st());
        assert!(!e.cooldown_ready(P1, 119));
        assert!(e.cooldown_ready(P1, 120));
        assert!(e.cooldown_ready(P2, 0));
    }

    #[test]
    fn cooldown_zero_sets_nothing() {
        let (mut e, f) = setup(8, 256);
        let s = Settings {
            cooldown: 0,
            ..st()
        };
        go(&mut e, &f, P1, 1, s.clone());
        assert_eq!(e.cooldown_entries(), 0);
        drain(&mut e, &f);
        assert!(e.start(&f, P1, SRC, line(1), s).is_ok());
    }

    #[test]
    fn cooldown_is_per_player() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, st());
        assert!(e.start(&f, P2, SRC, line(1), st()).is_ok());
    }

    #[test]
    fn bypass_permission_skips_cooldown() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut().perms.insert(P1);
        go(&mut e, &f, P1, 1, st());
        drain(&mut e, &f);
        assert!(e.cooldown_ready(P1, 100), "bypass sets no cooldown");
        assert!(e.start(&f, P1, SRC, line(1), st()).is_ok());
    }

    #[test]
    fn start_with_explicit_bypass_ignores_existing_cooldown() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, st());
        drain(&mut e, &f);
        assert!(e.start_with(&f, P1, SRC, line(1), st(), true).is_ok());
        e.cancel(P1);
        assert_eq!(
            e.start_with(&f, P1, SRC, line(1), st(), false),
            Err(StartRefusal::Cooldown)
        );
    }

    #[test]
    fn start_refused_while_guarded() {
        let (mut e, f) = setup(8, 256);
        e.shared.enter(P1);
        assert_eq!(
            e.start(&f, P1, SRC, line(2), st()),
            Err(StartRefusal::Guarded)
        );
        e.shared.leave(P1);
        assert!(e.start(&f, P1, SRC, line(2), st()).is_ok());
    }

    // ---- budgets and delay ----

    #[test]
    fn per_tick_budget_limits_breaks() {
        let (mut e, f) = setup(4, 256);
        go(&mut e, &f, P1, 10, st());
        f.advance();
        assert_eq!(e.tick(&f).broken, 4);
        f.advance();
        assert_eq!(e.tick(&f).broken, 4);
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.broken, 2);
        assert_eq!(r.finished, vec![P1]);
        assert_eq!(e.running(), 0);
    }

    #[test]
    fn hard_cap_is_64() {
        let (mut e, f) = setup(1000, 100_000);
        go(&mut e, &f, P1, 200, st());
        f.advance();
        assert_eq!(e.tick(&f).broken, 64);
    }

    #[test]
    fn zero_budget_still_makes_progress() {
        let (mut e, f) = setup(0, 0);
        go(&mut e, &f, P1, 3, st());
        f.advance();
        assert_eq!(e.tick(&f).broken, 1);
    }

    #[test]
    fn global_budget_is_shared() {
        let (mut e, f) = setup(8, 10);
        for p in 1..=4 {
            go(&mut e, &f, p, 20, st());
        }
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.broken, 10);
        assert!(r.budget_exhausted);
    }

    #[test]
    fn round_robin_serves_everyone() {
        let (mut e, f) = setup(8, 8);
        for p in 1..=4 {
            go(&mut e, &f, p, 16, st());
        }
        let mut per: HashMap<PlayerId, usize> = HashMap::new();
        for _ in 0..4 {
            f.advance();
            e.tick(&f);
        }
        for (p, _) in f.breaks() {
            *per.entry(p).or_default() += 1;
        }
        assert_eq!(per.len(), 4, "{per:?}");
        assert!(per.values().all(|n| *n >= 4), "{per:?}");
    }

    #[test]
    fn exhausted_budget_defers_not_drops() {
        let (mut e, f) = setup(8, 8);
        go(&mut e, &f, P1, 8, st());
        go(&mut e, &f, P2, 8, st());
        f.advance();
        e.tick(&f);
        f.advance();
        e.tick(&f);
        assert_eq!(f.count_breaks(), 16);
        assert_eq!(e.running(), 0);
    }

    #[test]
    fn delay_spaces_passes() {
        let (mut e, f) = setup(2, 256);
        let s = Settings { delay: 3, ..st() };
        go(&mut e, &f, P1, 6, s);
        let mut at = Vec::new();
        for _ in 0..12 {
            f.advance();
            if e.tick(&f).broken > 0 {
                at.push(f.now_tick());
            }
        }
        assert_eq!(at, vec![103, 106, 109]);
    }

    #[test]
    fn delay_zero_acts_as_one() {
        let (mut e, f) = setup(1, 256);
        let s = Settings { delay: 0, ..st() };
        go(&mut e, &f, P1, 3, s);
        f.advance();
        e.tick(&f);
        f.advance();
        e.tick(&f);
        assert_eq!(f.count_breaks(), 2);
    }

    #[test]
    fn nearest_first_order_kept() {
        let (mut e, f) = setup(3, 256);
        go(&mut e, &f, P1, 9, st());
        drain(&mut e, &f);
        let got: Vec<Pos> = f.breaks().into_iter().map(|b| b.1).collect();
        assert_eq!(got, line(9));
    }

    #[test]
    fn jobs_with_different_delays_run_independently() {
        let (mut e, f) = setup(1, 256);
        go(&mut e, &f, P1, 3, Settings { delay: 1, ..st() });
        go(&mut e, &f, P2, 3, Settings { delay: 2, ..st() });
        for _ in 0..3 {
            f.advance();
            e.tick(&f);
        }
        let p1 = f.breaks().iter().filter(|b| b.0 == P1).count();
        let p2 = f.breaks().iter().filter(|b| b.0 == P2).count();
        assert_eq!((p1, p2), (3, 1));
    }

    // ---- mspt brake ----

    #[test]
    fn brake_skips_and_resumes() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        f.s.borrow_mut().mspt = 55.0;
        f.advance();
        let r = e.tick(&f);
        assert!(r.braked);
        assert_eq!(r.broken, 0);
        assert_eq!(r.active, 1);
        assert_eq!(e.remaining(P1), 5);
        f.s.borrow_mut().mspt = 10.0;
        f.advance();
        let r = e.tick(&f);
        assert!(!r.braked);
        assert_eq!(r.broken, 5);
    }

    #[test]
    fn brake_threshold_is_exclusive_and_nan_is_ignored() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 2, st());
        f.s.borrow_mut().mspt = 40.0;
        f.advance();
        assert!(!e.tick(&f).braked);
        later(&f);
        go(&mut e, &f, P1, 2, st());
        f.s.borrow_mut().mspt = f64::NAN;
        f.advance();
        let r = e.tick(&f);
        assert!(!r.braked);
        assert_eq!(r.broken, 2);
    }

    #[test]
    fn brake_does_not_burst_after_resume() {
        let (mut e, f) = setup(2, 256);
        go(&mut e, &f, P1, 10, st());
        f.s.borrow_mut().mspt = 99.0;
        for _ in 0..5 {
            f.advance();
            e.tick(&f);
        }
        f.s.borrow_mut().mspt = 1.0;
        f.advance();
        assert_eq!(e.tick(&f).broken, 2);
    }

    #[test]
    fn brake_with_no_jobs_reports_nothing() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut().mspt = 99.0;
        let r = e.tick(&f);
        assert!(!r.braked);
        assert_eq!(r, TickReport::default());
    }

    // ---- guard ----

    #[test]
    fn guard_set_during_every_break_and_cleared_after() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 6, st());
        go(&mut e, &f, P2, 6, st());
        drain(&mut e, &f);
        let seen = f.s.borrow().guard_seen.clone();
        assert_eq!(seen.len(), 12);
        assert!(seen.iter().all(|g| *g));
        assert!(!e.is_guarded(P1) && !e.is_guarded(P2));
    }

    #[test]
    fn guard_is_per_player() {
        let (e, _f) = setup(8, 256);
        e.shared.enter(P1);
        assert!(e.is_guarded(P1));
        assert!(!e.is_guarded(P2));
        assert!(e.handle().is_guarded(P1));
    }

    #[test]
    fn guard_nests() {
        let (e, _f) = setup(8, 256);
        e.shared.enter(P1);
        e.shared.enter(P1);
        e.shared.leave(P1);
        assert!(e.is_guarded(P1));
        e.shared.leave(P1);
        assert!(!e.is_guarded(P1));
        e.shared.leave(P1);
        assert!(!e.is_guarded(P1));
    }

    #[test]
    fn guard_cleared_when_host_panics() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 3, st());
        f.s.borrow_mut().panic_on_break = true;
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.broken, 0);
        assert_eq!(r.refused, 3);
        assert!(!e.is_guarded(P1));
        assert_eq!(e.running(), 0);
    }

    // ---- cancel / forget / clear ----

    #[test]
    fn cancel_drops_job_but_keeps_cooldown() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        e.cancel(P1);
        assert_eq!(e.running(), 0);
        assert!(!e.cooldown_ready(P1, 101));
        f.advance();
        assert_eq!(e.tick(&f).broken, 0);
    }

    #[test]
    fn forget_clears_cooldown() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        e.forget(P1);
        assert_eq!(e.running(), 0);
        assert!(e.cooldown_ready(P1, 101));
        assert_eq!(e.cooldown_entries(), 0);
    }

    #[test]
    fn clear_cancels_everything() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        go(&mut e, &f, P2, 5, st());
        e.clear();
        assert_eq!(e.running(), 0);
        f.advance();
        assert_eq!(e.tick(&f).broken, 0);
    }

    #[test]
    fn cancel_unknown_player_is_harmless() {
        let (mut e, _f) = setup(8, 256);
        e.cancel(77);
        e.forget(77);
        e.clear();
        assert_eq!(e.running(), 0);
    }

    #[test]
    fn can_restart_after_cancel_once_cooldown_over() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        e.cancel(P1);
        f.set_tick(200);
        assert!(e.start(&f, P1, SRC, line(2), st()).is_ok());
    }

    // ---- stop conditions ----

    #[test]
    fn stops_when_offline() {
        let (mut e, f) = setup(2, 256);
        go(&mut e, &f, P1, 10, st());
        f.advance();
        e.tick(&f);
        f.s.borrow_mut().offline.insert(P1);
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.broken, 0);
        assert_eq!(r.stopped, vec![(P1, StopReason::Offline)]);
        assert_eq!(r.finished, vec![P1]);
        assert_eq!(e.running(), 0);
    }

    #[test]
    fn stops_in_spectator() {
        let (mut e, f) = setup(2, 256);
        go(&mut e, &f, P1, 10, st());
        f.s.borrow_mut().modes.insert(P1, GameMode::Spectator);
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.stopped, vec![(P1, StopReason::Spectator)]);
        assert_eq!(f.count_breaks(), 0);
    }

    #[test]
    fn stops_when_tool_changed() {
        let (mut e, f) = setup(2, 256);
        go(&mut e, &f, P1, 10, st());
        f.s.borrow_mut().tools.insert(
            P1,
            Tool {
                id: "minecraft:diamond_pickaxe".into(),
                ..pick()
            },
        );
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.stopped, vec![(P1, StopReason::ToolChanged)]);
    }

    #[test]
    fn stops_when_tool_gone() {
        let (mut e, f) = setup(2, 256);
        go(&mut e, &f, P1, 10, st());
        f.s.borrow_mut().tools.insert(P1, Tool::default());
        f.advance();
        assert_eq!(e.tick(&f).stopped, vec![(P1, StopReason::ToolBroken)]);
        later(&f);
        f.s.borrow_mut().tools.insert(P1, pick());
        go(&mut e, &f, P1, 10, st());
        f.s.borrow_mut().tools.insert(
            P1,
            Tool {
                id: "minecraft:air".into(),
                ..Tool::default()
            },
        );
        f.advance();
        assert_eq!(e.tick(&f).stopped, vec![(P1, StopReason::ToolBroken)]);
    }

    #[test]
    fn damage_change_of_same_tool_is_fine() {
        let (mut e, f) = setup(2, 256);
        go(&mut e, &f, P1, 4, st());
        f.s.borrow_mut().tools.insert(
            P1,
            Tool {
                damage: 99,
                ..pick()
            },
        );
        f.advance();
        assert_eq!(e.tick(&f).broken, 2);
    }

    #[test]
    fn empty_hand_job_continues_with_empty_hand() {
        let (mut e, f) = setup(2, 256);
        f.s.borrow_mut().tools.insert(P1, Tool::default());
        go(&mut e, &f, P1, 4, st());
        drain(&mut e, &f);
        assert_eq!(f.count_breaks(), 4);
        assert!(f.s.borrow().charges.iter().all(|c| *c));
    }

    #[test]
    fn tool_breaking_mid_pass_ends_job() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut().break_tool_after = Some(3);
        go(&mut e, &f, P1, 10, st());
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.broken, 3);
        assert_eq!(r.stopped, vec![(P1, StopReason::ToolBroken)]);
        assert_eq!(e.running(), 0);
        assert!(!e.is_guarded(P1));
    }

    #[test]
    fn stopped_job_does_not_break_more_later() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut().break_tool_after = Some(2);
        go(&mut e, &f, P1, 10, st());
        drain(&mut e, &f);
        assert_eq!(f.count_breaks(), 2);
    }

    // ---- durability and hunger ----

    #[test]
    fn durability_one_per_broken_block() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 5, st());
        drain(&mut e, &f);
        assert_eq!(f.s.borrow().charges, vec![true; 5]);
    }

    #[test]
    fn durability_off_never_damages() {
        let (mut e, f) = setup(8, 256);
        let s = Settings {
            durability_decrease: false,
            ..st()
        };
        go(&mut e, &f, P1, 5, s);
        drain(&mut e, &f);
        assert_eq!(f.s.borrow().charges, vec![false; 5]);
    }

    #[test]
    fn creative_has_no_damage_and_no_hunger() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut().modes.insert(P1, GameMode::Creative);
        let s = Settings {
            hunger_per_block: 1.0,
            ..st()
        };
        go(&mut e, &f, P1, 5, s);
        drain(&mut e, &f);
        assert_eq!(f.count_breaks(), 5);
        assert_eq!(f.count(|e| matches!(e, Ev::Exhaust(..))), 0);
    }

    #[test]
    fn refused_and_unloaded_cost_no_durability_or_hunger() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut()
            .outcomes
            .insert(Pos::new(1, 0, 0), BreakOutcome::Refused);
        f.s.borrow_mut()
            .outcomes
            .insert(Pos::new(2, 0, 0), BreakOutcome::Unloaded);
        let s = Settings {
            hunger_per_block: 0.5,
            ..st()
        };
        go(&mut e, &f, P1, 4, s);
        f.advance();
        let r = e.tick(&f);
        assert_eq!((r.broken, r.refused, r.unloaded), (2, 1, 1));
        assert_eq!(f.s.borrow().charges.len(), 4);
        assert_eq!(f.count(|e| matches!(e, Ev::Exhaust(..))), 2);
    }

    #[test]
    fn hunger_per_block_uses_exhaustion_units() {
        let (mut e, f) = setup(8, 256);
        let s = Settings {
            hunger_per_block: 0.25,
            ..st()
        };
        go(&mut e, &f, P1, 3, s);
        drain(&mut e, &f);
        let ex: Vec<f32> = f
            .log()
            .iter()
            .filter_map(|e| match e {
                Ev::Exhaust(_, a) => Some(*a),
                _ => None,
            })
            .collect();
        assert_eq!(ex, vec![0.25; 3]);
    }

    #[test]
    fn hunger_bad_values_ignored_and_huge_is_clamped() {
        for h in [0.0, -1.0, f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
            let (mut e, f) = setup(8, 256);
            let s = Settings {
                hunger_per_block: h,
                ..st()
            };
            go(&mut e, &f, P1, 2, s);
            drain(&mut e, &f);
            assert_eq!(f.count(|e| matches!(e, Ev::Exhaust(..))), 0, "{h}");
        }
        let (mut e, f) = setup(8, 256);
        let s = Settings {
            hunger_per_block: 1e30,
            ..st()
        };
        go(&mut e, &f, P1, 1, s);
        drain(&mut e, &f);
        assert!(f.log().contains(&Ev::Exhaust(P1, 40.0)));
    }

    // ---- merged drops ----

    fn merge() -> Settings {
        Settings {
            merge_item_drops: true,
            ..st()
        }
    }

    fn spawned(f: &Fake) -> Vec<Ev> {
        f.log()
            .into_iter()
            .filter(|e| matches!(e, Ev::Item(..) | Ev::Xp(..)))
            .collect()
    }

    #[test]
    fn merged_drops_spawn_once_at_source_at_the_end() {
        let (mut e, f) = setup(4, 256);
        f.s.borrow_mut().drop_per_break = Some(("minecraft:diamond".into(), 2, 3));
        go(&mut e, &f, P1, 10, merge());
        f.advance();
        e.tick(&f);
        assert!(spawned(&f).is_empty(), "nothing before the job ends");
        drain(&mut e, &f);
        assert_eq!(
            spawned(&f),
            vec![
                Ev::Item(P1, SRC, "minecraft:diamond".into(), 20),
                Ev::Xp(P1, SRC, 30)
            ]
        );
    }

    #[test]
    fn unmerged_job_records_nothing() {
        let (mut e, f) = setup(4, 256);
        f.s.borrow_mut().drop_per_break = Some(("minecraft:diamond".into(), 2, 3));
        go(&mut e, &f, P1, 4, st());
        drain(&mut e, &f);
        assert!(spawned(&f).is_empty());
    }

    #[test]
    fn drop_kinds_merge_and_keep_first_seen_order() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, merge());
        e.record_drops(P1, &[("a".into(), 1), ("b".into(), 2)], 1);
        e.record_drops(P1, &[("a".into(), 4), ("c".into(), 1)], 0);
        drain(&mut e, &f);
        assert_eq!(
            spawned(&f),
            vec![
                Ev::Item(P1, SRC, "a".into(), 5),
                Ev::Item(P1, SRC, "b".into(), 2),
                Ev::Item(P1, SRC, "c".into(), 1),
                Ev::Xp(P1, SRC, 1)
            ]
        );
    }

    #[test]
    fn xp_only_and_item_only_bags() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, merge());
        e.record_drops(P1, &[], 7);
        drain(&mut e, &f);
        assert_eq!(spawned(&f), vec![Ev::Xp(P1, SRC, 7)]);
        f.clear_log();
        later(&f);
        go(&mut e, &f, P1, 1, merge());
        e.record_drops(P1, &[("a".into(), 1)], 0);
        drain(&mut e, &f);
        assert_eq!(spawned(&f), vec![Ev::Item(P1, SRC, "a".into(), 1)]);
    }

    #[test]
    fn empty_bag_spawns_nothing() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 2, merge());
        drain(&mut e, &f);
        assert!(spawned(&f).is_empty());
    }

    #[test]
    fn record_without_job_is_ignored_and_does_not_leak() {
        let (mut e, f) = setup(8, 256);
        e.record_drops(P1, &[("a".into(), 5)], 5);
        go(&mut e, &f, P1, 1, merge());
        drain(&mut e, &f);
        assert!(spawned(&f).is_empty());
    }

    #[test]
    fn bad_drop_entries_are_ignored_and_counts_saturate() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, merge());
        e.record_drops(P1, &[(String::new(), 3), ("a".into(), 0)], 0);
        e.record_drops(P1, &[("a".into(), u32::MAX)], u32::MAX);
        e.record_drops(P1, &[("a".into(), 5)], 5);
        drain(&mut e, &f);
        assert_eq!(
            spawned(&f),
            vec![
                Ev::Item(P1, SRC, "a".into(), u32::MAX),
                Ev::Xp(P1, SRC, u32::MAX)
            ]
        );
    }

    #[test]
    fn bag_kinds_are_bounded() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, merge());
        let items: Vec<(String, u32)> = (0..MAX_BAG_KINDS + 100)
            .map(|i| (format!("i{i}"), 1))
            .collect();
        // A drop that would not fit is refused as a whole (it then falls at the block).
        assert!(!e.record_drops(P1, &items, 0));
        drain(&mut e, &f);
        assert!(spawned(&f).is_empty());
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, merge());
        let items: Vec<(String, u32)> = (0..MAX_BAG_KINDS).map(|i| (format!("i{i}"), 1)).collect();
        assert!(e.record_drops(P1, &items, 0));
        assert!(!e.record_drops(P1, &[("extra".into(), 1)], 0));
        assert!(
            e.record_drops(P1, &[("i3".into(), 4)], 0),
            "a known kind still fits"
        );
        drain(&mut e, &f);
        assert_eq!(spawned(&f).len(), MAX_BAG_KINDS);
    }

    #[test]
    fn drops_flush_when_job_stopped_by_tool_break() {
        let (mut e, f) = setup(8, 256);
        f.s.borrow_mut().break_tool_after = Some(2);
        f.s.borrow_mut().drop_per_break = Some(("x".into(), 1, 0));
        go(&mut e, &f, P1, 10, merge());
        drain(&mut e, &f);
        assert_eq!(spawned(&f), vec![Ev::Item(P1, SRC, "x".into(), 2)]);
    }

    #[test]
    fn drops_flush_when_spectator_and_when_offline() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 10, merge());
        e.record_drops(P1, &[("x".into(), 3)], 0);
        f.s.borrow_mut().modes.insert(P1, GameMode::Spectator);
        drain(&mut e, &f);
        assert_eq!(spawned(&f), vec![Ev::Item(P1, SRC, "x".into(), 3)]);

        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 10, merge());
        e.record_drops(P1, &[("x".into(), 3)], 0);
        f.s.borrow_mut().offline.insert(P1);
        drain(&mut e, &f);
        // The host decides where drops of a player who left go; the engine never discards them.
        assert_eq!(spawned(&f), vec![Ev::Item(P1, SRC, "x".into(), 3)]);
    }

    #[test]
    fn cancel_flush_spawns_and_cancel_discards() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 10, merge());
        e.record_drops(P1, &[("x".into(), 3)], 2);
        assert!(e.cancel_flush(&f, P1));
        assert_eq!(
            spawned(&f),
            vec![Ev::Item(P1, SRC, "x".into(), 3), Ev::Xp(P1, SRC, 2)]
        );
        assert_eq!(e.running(), 0);
        assert!(!e.cancel_flush(&f, P1));

        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 10, merge());
        e.record_drops(P1, &[("x".into(), 3)], 2);
        e.cancel(P1);
        assert!(spawned(&f).is_empty());
        e.record_drops(P1, &[("x".into(), 3)], 2);
        assert!(spawned(&f).is_empty());
    }

    #[test]
    fn cancel_flush_offline_still_hands_the_drops_to_the_host() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 10, merge());
        e.record_drops(P1, &[("x".into(), 3)], 2);
        f.s.borrow_mut().offline.insert(P1);
        assert!(e.cancel_flush(&f, P1));
        assert_eq!(
            spawned(&f),
            vec![Ev::Item(P1, SRC, "x".into(), 3), Ev::Xp(P1, SRC, 2)]
        );
    }

    #[test]
    fn clear_flush_spawns_for_all() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 10, merge());
        go(&mut e, &f, P2, 10, merge());
        e.record_drops(P1, &[("a".into(), 1)], 0);
        e.record_drops(P2, &[("b".into(), 1)], 0);
        e.clear_flush(&f);
        assert_eq!(spawned(&f).len(), 2);
        assert_eq!(e.running(), 0);
    }

    #[test]
    fn bags_are_per_player() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 1, merge());
        go(&mut e, &f, P2, 1, merge());
        e.record_drops(P1, &[("a".into(), 1)], 0);
        e.record_drops(P2, &[("b".into(), 1)], 0);
        drain(&mut e, &f);
        let s = spawned(&f);
        assert!(s.contains(&Ev::Item(P1, SRC, "a".into(), 1)));
        assert!(s.contains(&Ev::Item(P2, SRC, "b".into(), 1)));
    }

    #[test]
    fn handle_shares_state_with_engine() {
        let (mut e, f) = setup(8, 256);
        let h = e.handle();
        go(&mut e, &f, P1, 1, merge());
        h.record_drops(P1, &[("a".into(), 2)], 0);
        drain(&mut e, &f);
        assert_eq!(spawned(&f), vec![Ev::Item(P1, SRC, "a".into(), 2)]);
    }

    // ---- mining speed ----

    #[test]
    fn mining_speed_extra_ticks_cases() {
        assert_eq!(mining_speed_extra_ticks(10, 0.0), 0);
        assert_eq!(mining_speed_extra_ticks(10, 0.5), 5);
        assert_eq!(mining_speed_extra_ticks(10, 0.25), 3);
        assert_eq!(mining_speed_extra_ticks(0, 2.0), 0);
        assert_eq!(mining_speed_extra_ticks(10, -1.0), 0);
        assert_eq!(mining_speed_extra_ticks(10, f64::NAN), 0);
        assert_eq!(mining_speed_extra_ticks(10, f64::INFINITY), 0);
        assert_eq!(
            mining_speed_extra_ticks(u32::MAX, 1e9),
            MAX_EXTRA_MINING_TICKS
        );
        assert_eq!(mining_speed_extra_ticks(100, 100.0), MAX_EXTRA_MINING_TICKS);
    }

    #[test]
    fn mining_speed_is_monotonic_in_size() {
        let mut last = 0;
        for n in 0..500 {
            let v = mining_speed_extra_ticks(n, 0.7);
            assert!(v >= last);
            last = v;
        }
    }

    // ---- misc robustness ----

    #[test]
    fn finished_report_and_active_count() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 2, st());
        go(&mut e, &f, P2, 20, st());
        f.advance();
        let r = e.tick(&f);
        assert_eq!(r.finished, vec![P1]);
        assert!(r.stopped.is_empty());
        assert_eq!(r.active, 1);
    }

    #[test]
    fn cooldown_map_is_pruned() {
        let (mut e, f) = setup(8, 256);
        let s = Settings {
            cooldown: 5,
            ..st()
        };
        for p in 0..(COOLDOWN_PRUNE_AT as u128 + 50) {
            let _ = e.start(&f, p + 10, SRC, line(1), s.clone());
            e.cancel(p + 10);
        }
        assert!(e.cooldown_entries() > COOLDOWN_PRUNE_AT);
        f.set_tick(10_000);
        go(&mut e, &f, 5, 1, s);
        f.advance();
        e.tick(&f);
        assert!(e.cooldown_entries() <= 2);
    }

    #[test]
    fn tick_without_jobs_is_a_noop() {
        let (mut e, f) = setup(8, 256);
        assert_eq!(e.tick(&f), TickReport::default());
    }

    #[test]
    fn tick_is_deterministic() {
        let run = || {
            let (mut e, f) = setup(3, 7);
            for p in [5u128, 1, 9, 3] {
                go(&mut e, &f, p, 11, st());
            }
            drain(&mut e, &f);
            f.breaks()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn huge_tick_values_do_not_overflow() {
        let (mut e, f) = setup(8, 256);
        f.set_tick(u64::MAX - 1);
        let s = Settings {
            cooldown: u32::MAX,
            delay: u32::MAX,
            ..st()
        };
        go(&mut e, &f, P1, 3, s);
        f.set_tick(u64::MAX);
        let r = e.tick(&f);
        assert!(r.broken <= 3);
    }

    #[test]
    fn huge_settings_do_not_panic() {
        let (mut e, f) = setup(u32::MAX, u32::MAX);
        let s = Settings {
            delay: u32::MAX,
            ..st()
        };
        go(&mut e, &f, P1, 100, s);
        f.advance();
        e.tick(&f);
        assert!(f.count_breaks() <= 64);
    }

    #[test]
    fn job_uses_its_settings_snapshot() {
        let (mut e, f) = setup(8, 256);
        go(&mut e, &f, P1, 2, st());
        drain(&mut e, &f);
        assert_eq!(f.s.borrow().charges, vec![true; 2]);
    }

    #[test]
    fn no_block_is_broken_twice_in_one_job() {
        let (mut e, f) = setup(5, 256);
        e.start(&f, P1, SRC, [line(30), line(30)].concat(), st())
            .unwrap();
        drain(&mut e, &f);
        let b = f.breaks();
        let set: HashSet<_> = b.iter().collect();
        assert_eq!(set.len(), b.len());
        assert_eq!(b.len(), 30);
    }

    // ---- randomized simulation ----

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    #[test]
    fn randomized_multi_player_simulation() {
        for seed in 1..=25u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let per = 1 + rng.below(20) as u32;
            let global = 1 + rng.below(60) as u32;
            let (mut e, f) = setup(per, global);
            let players = 10u128;
            let mut next_x = [1i32; 10];
            let (mut started, mut cancelled, mut finished) = (0usize, 0usize, 0usize);
            let mut seen: HashSet<(PlayerId, Pos)> = HashSet::new();
            for step in 0..400 {
                f.advance();
                let p = 1 + rng.below(players as u64) as PlayerId;
                match rng.below(14) {
                    0..=3 => {
                        let n = 1 + rng.below(40) as i32;
                        let x0 = next_x[(p - 1) as usize];
                        let py = p as i32;
                        let vein: Vec<Pos> = (0..n).map(|i| Pos::new(x0 + i, py, 0)).collect();
                        let s = Settings {
                            cooldown: rng.below(10) as u32,
                            delay: rng.below(4) as u32,
                            merge_item_drops: rng.below(2) == 0,
                            hunger_per_block: if rng.below(2) == 0 { 0.1 } else { 0.0 },
                            durability_decrease: rng.below(2) == 0,
                            ..st()
                        };
                        let bypass = rng.below(3) == 0;
                        let src = Pos::new(x0 - 1, py, 0);
                        if e.start_with(&f, p, src, vein, s, bypass).is_ok() {
                            next_x[(p - 1) as usize] += n;
                            started += 1;
                        }
                    }
                    4 => {
                        if e.remaining(p) > 0 {
                            cancelled += 1;
                        }
                        if rng.below(2) == 0 {
                            e.cancel(p);
                        } else {
                            e.cancel_flush(&f, p);
                        }
                    }
                    5 => {
                        if e.remaining(p) > 0 {
                            cancelled += 1;
                        }
                        e.forget(p);
                    }
                    6 => {
                        let mut s = f.s.borrow_mut();
                        if !s.offline.remove(&p) {
                            s.offline.insert(p);
                        }
                    }
                    7 => {
                        f.s.borrow_mut().mspt = if rng.below(2) == 0 { 80.0 } else { 3.0 };
                    }
                    8 => {
                        let mode = [GameMode::Survival, GameMode::Creative, GameMode::Spectator]
                            [rng.below(3) as usize];
                        f.s.borrow_mut().modes.insert(p, mode);
                    }
                    9 => {
                        let t = if rng.below(2) == 0 {
                            pick()
                        } else {
                            Tool::default()
                        };
                        f.s.borrow_mut().tools.insert(p, t);
                    }
                    10 => {
                        f.s.borrow_mut().drop_per_break = Some(("x".into(), 1, 1));
                    }
                    _ => {}
                }
                f.clear_log();
                let before = f.s.borrow().guard_seen.len();
                let r = e.tick(&f);
                let attempts = r.broken + r.refused + r.unloaded;
                assert!(attempts <= global, "seed {seed} step {step}");
                let mut per_player: HashMap<PlayerId, u32> = HashMap::new();
                for (pl, pos) in f.breaks() {
                    *per_player.entry(pl).or_default() += 1;
                    assert!(seen.insert((pl, pos)), "block broken twice seed {seed}");
                }
                assert!(
                    per_player.values().all(|n| *n <= per.min(64)),
                    "seed {seed}"
                );
                assert_eq!(f.breaks().len() as u32, attempts);
                assert!(f.s.borrow().guard_seen[before..].iter().all(|g| *g));
                for pl in 1..=players {
                    assert!(!e.is_guarded(pl), "guard leaked seed {seed}");
                }
                finished += r.finished.len();
                assert_eq!(r.active, e.running());
            }
            {
                let mut s = f.s.borrow_mut();
                s.offline.clear();
                s.mspt = 1.0;
                s.modes.clear();
                s.tools.clear();
            }
            for _ in 0..5000 {
                f.advance();
                let r = e.tick(&f);
                finished += r.finished.len();
                if e.running() == 0 {
                    break;
                }
            }
            assert_eq!(e.running(), 0, "seed {seed}");
            assert_eq!(started, finished + cancelled, "seed {seed}");
        }
    }
}
