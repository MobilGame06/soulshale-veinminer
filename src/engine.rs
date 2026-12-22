//! Runtime state of running veins: cooldowns, guards, the job queue, the per-tick budget, the
//! mspt brake and the merged-drop accumulator. Written against [`Host`] so it is unit tested with
//! a fake host.

use std::collections::HashMap;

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
    /// Breaks one block as the player (vanilla path: events, loot, durability, 0.005 exhaustion).
    fn break_block_as_player(&self, player: PlayerId, pos: Pos) -> BreakOutcome;
    /// Damages the held tool by `amount` outside the vanilla path. Returns false when it broke.
    fn damage_tool(&self, player: PlayerId, amount: u32) -> bool;
    /// Adds `amount` exhaustion (`hungerPerBlock`).
    fn add_exhaustion(&self, player: PlayerId, amount: f32);
    /// Spawns an item stack at `pos` in the player's world.
    fn spawn_item(&self, player: PlayerId, pos: Pos, item: &str, count: u32);
    /// Spawns experience at `pos`.
    fn spawn_xp(&self, player: PlayerId, pos: Pos, amount: u32);
}

/// One queued vein.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub player: PlayerId,
    pub source: Pos,
    /// Positions still to break, nearest first.
    pub queue: Vec<Pos>,
    /// Effective settings snapshot taken at start.
    pub settings: Settings,
    /// Tick of the next pass for this job.
    pub next_tick: u64,
    pub broken: u32,
}

/// Why a start was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartRefusal {
    Cooldown,
    AlreadyRunning,
    Guarded,
    EmptyVein,
}

/// What one [`Engine::tick`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    pub broken: u32,
    pub finished: Vec<PlayerId>,
    /// The pass was skipped because mspt was above the brake.
    pub braked: bool,
}

/// Merged drops of a running job (`mergeItemDrops`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DropBag {
    pub items: Vec<(String, u32)>,
    pub xp: u32,
}

/// The engine. Keep it behind one `Mutex` in the plugin; all methods take `&mut self`.
#[derive(Debug, Default)]
pub struct Engine {
    pub config: EngineConfig,
    cooldowns: HashMap<PlayerId, u64>,
    guards: HashMap<PlayerId, u32>,
    jobs: HashMap<PlayerId, Job>,
    bags: HashMap<PlayerId, DropBag>,
}

impl Engine {
    #[must_use]
    pub fn new(config: EngineConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// Whether plugin-triggered breaks of `player` are running right now (the `BlockBreak` and
    /// `BlockDrop` handlers return at once when true).
    #[must_use]
    pub fn is_guarded(&self, player: PlayerId) -> bool {
        self.guards.get(&player).is_some_and(|n| *n > 0)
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
        let _ = (host, player, source, vein, settings);
        Err(StartRefusal::EmptyVein)
    }

    /// Runs one pass: for every job due at `host.now_tick()` break up to
    /// `min(blocks_per_tick, HARD_CAP)` blocks (global cap `global_blocks_per_tick`), with the
    /// guard set around each break, durability stop, hunger, merged drops and re-scheduling by
    /// `settings.delay`. Skips everything while `host.mspt() > mspt_brake`.
    pub fn tick(&mut self, host: &dyn Host) -> TickReport {
        let _ = host;
        TickReport::default()
    }

    /// Adds the drops of one break to the bag of `player` (called from the `BlockDrop` handler
    /// while guarded and `mergeItemDrops`). Flushed at the end of the job.
    pub fn record_drops(&mut self, player: PlayerId, items: &[(String, u32)], xp: u32) {
        let _ = (player, items, xp);
    }

    /// Drops a running job of `player` (quit, world change, game mode change, disable).
    pub fn cancel(&mut self, player: PlayerId) {
        self.jobs.remove(&player);
        self.bags.remove(&player);
        self.guards.remove(&player);
    }

    /// Forgets everything about `player` (cooldown too).
    pub fn forget(&mut self, player: PlayerId) {
        self.cancel(player);
        self.cooldowns.remove(&player);
    }

    /// Cancels every job.
    pub fn clear(&mut self) {
        self.jobs.clear();
        self.bags.clear();
        self.guards.clear();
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
}
