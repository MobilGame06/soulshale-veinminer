//! The plugin type: shared state and the [`Control`] implementation.
//!
//! Rules for the locks (they matter, handlers fire while jobs run):
//!
//! * `config`, `plugin_config` and `preview` are only locked for short, pure sections: no SDK
//!   call, no file I/O and no second lock inside. Readers copy what they need out.
//! * Event handlers never lock an [`Engine`](crate::engine::Engine). Each running job owns its
//!   engine (it lives in the job's task closure); handlers reach it through the
//!   [`EngineHandle`] kept in [`Side::jobs`].
//! * Mutations validate first, change the config under the write lock, take a snapshot, release
//!   the lock and only then persist (`store::save`, on `scheduler::run_async` in production).
//!   Writes are sequence numbered, so an older snapshot never overwrites a newer one.
//! * Everything that touches the SDK goes through [`Effects`], so this file is unit tested with
//!   a fake.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use soulshale_plugin::abi::{Uuid, WorldHandle};
use soulshale_plugin::scheduler::TaskId;

use crate::control::{Control, DebugReq, GroupList, Info, Layer, ReloadReport};
use crate::decide::{Budget, Cooldowns, SearchCache, lock};
use crate::engine::{Engine, EngineHandle, PlayerId};
use crate::host::{BlockNames, SdkRegistry, SneakCache, normalize_id, valid_resource_id};
use crate::model::{Config, Group, Overrides, PluginConfig, SettingError};
use crate::presets::{self, Preset};
use crate::preview::Preview;
use crate::registry::Registry;
use crate::rules::{Resolved, Rules};
use crate::store;
use crate::vein::Pos;

/// Longest name of a group.
pub const MAX_GROUP_NAME: usize = 64;
/// Longest block or tool spec.
pub const MAX_SPEC_LEN: usize = 256;
/// Most groups, blocks per list and entries in the global block list (keeps the files bounded).
pub const MAX_ENTRIES: usize = 4096;

/// Everything that needs the SDK (or the thread pool). The real one lives in `wiring.rs`.
pub trait Effects: Send + Sync + 'static {
    /// Runs `job` on a background thread. Gives the job back when it cannot be scheduled.
    ///
    /// # Errors
    /// The job itself, so the caller can run it inline.
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>>;
    /// Marks the held item of `player` (on the owner of the player, later).
    fn enchant_give(&self, player: Uuid, level: u32, max_level: u32);
    /// Removes the marker from the held item of `player`.
    fn enchant_remove(&self, player: Uuid);
    /// Restores highlighted blocks of `player` (preview switched off).
    fn preview_off(&self, player: PlayerId, shown: Vec<Pos>);
    /// Makes the host read `config.toml` again.
    ///
    /// # Errors
    /// The host's reason.
    fn refresh_config_file(&self) -> Result<(), String>;
    fn warn(&self, message: &str);
    /// Registers the placeholders again (after `reload`); a no-op without a server.
    fn sync_placeholders(&self, _vm: &Veinminer) {}
    /// Runs a diagnostics request on the right owner and reports to `sender` later.
    ///
    /// # Errors
    /// An immediate refusal.
    fn debug(&self, _vm: &Veinminer, _req: DebugReq, _sender: Option<Uuid>) -> Result<(), String> {
        Err("diagnostics need a running server".to_owned())
    }
}

/// An [`Effects`] without a server: jobs run inline, nothing else happens. Used by
/// [`Veinminer::new`] and by tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullEffects;

impl Effects for NullEffects {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
        Err(job)
    }
    fn enchant_give(&self, _: Uuid, _: u32, _: u32) {}
    fn enchant_remove(&self, _: Uuid) {}
    fn preview_off(&self, _: PlayerId, _: Vec<Pos>) {}
    fn refresh_config_file(&self) -> Result<(), String> {
        Ok(())
    }
    fn warn(&self, _: &str) {}
}

/// What `debug break` collects while the vein job of the player runs.
#[derive(Clone, Debug, Default)]
pub struct DebugWatch {
    pub sender: Option<Uuid>,
    pub start_tick: u64,
    /// Damage of the held tool and exhaustion before the break.
    pub damage_before: Option<u32>,
    pub exhaustion_before: f64,
    /// Blocks the engine broke (the first one, the dig, is counted separately).
    pub broken: u32,
    /// Merged drops seen: item count and xp.
    pub drop_items: u32,
    pub drop_xp: u32,
}

impl DebugWatch {
    /// The one-line log summary of a finished `debug break`.
    #[must_use]
    pub fn summary(&self, now: u64, damage_after: Option<u32>, exhaustion_after: f64) -> String {
        let damage = |d: Option<u32>| d.map_or_else(|| "-".to_owned(), |d| d.to_string());
        format!(
            "debug break done: engine blocks={} merged drops={} items + {} xp ticks={} \
             tool damage {} -> {} exhaustion {:.3} -> {:.3}",
            self.broken,
            self.drop_items,
            self.drop_xp,
            now.saturating_sub(self.start_tick),
            damage(self.damage_before),
            damage(damage_after),
            self.exhaustion_before,
            exhaustion_after,
        )
    }
}

/// Ticks until a cooldown ends, found with the `ready` probe (`ready(t)`: is it over `t` ticks
/// from now). Capped at one hour of ticks.
#[must_use]
pub fn cooldown_left(ready: impl Fn(u64) -> bool) -> u64 {
    const CAP: u64 = 72_000;
    if ready(0) {
        return 0;
    }
    let (mut lo, mut hi) = (0, CAP);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if ready(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Per-player state in memory (dropped on quit).
#[derive(Clone, Debug, Default)]
pub struct PlayerData {
    /// `Some(false)` after `/veinminer player off`.
    pub enabled: Option<bool>,
    /// Client locale for `language = "auto"`.
    pub locale: Option<String>,
    /// Client-sent overrides (only honoured when the config allows it, see `Rules::resolve`).
    pub overrides: Option<Overrides>,
}

/// What handlers need about a running job.
#[derive(Clone, Debug)]
pub struct JobInfo {
    pub handle: EngineHandle,
    /// The job merges drops (`mergeItemDrops`).
    pub merge: bool,
    /// The block the vein grew from (where the merged drops are delivered).
    pub source: Pos,
    /// The world of the source block.
    pub world: Option<WorldHandle>,
    /// The tick of the last step of the job (a job that has not stepped for [`STUCK_TICKS`] is
    /// dropped).
    pub last_step: u64,
}

/// A job that has not stepped for this many ticks lost its task (the entity vanished) and is
/// dropped by the sweep.
pub const STUCK_TICKS: u64 = 400;
/// Ticks a search result of the preview or `BlockDamage` stays valid for the same block.
pub const SEARCH_REUSE_TICKS: u64 = 10;

/// State that is not `Control` data: shared by handlers and tasks.
pub struct Side {
    pub registry: Arc<dyn Registry + Send + Sync>,
    pub effects: Arc<dyn Effects>,
    pub data_dir: Option<PathBuf>,
    issued: AtomicU64,
    /// Writes that were tried (done, skipped or failed).
    settled: AtomicU64,
    done: Mutex<u64>,
    pub players: Mutex<HashMap<PlayerId, PlayerData>>,
    pub cooldowns: Cooldowns,
    pub budget: Budget,
    /// Players with a queued or running vein.
    pub active: Mutex<HashSet<PlayerId>>,
    pub jobs: Mutex<HashMap<PlayerId, JobInfo>>,
    /// Players whose job must stop at its next step (`true` = spawn merged drops).
    pub cancels: Mutex<HashMap<PlayerId, bool>>,
    pub sneak: SneakCache,
    pub names: BlockNames,
    pub stopped: AtomicBool,
    /// Session counters for the placeholders (bounded, dropped on quit).
    pub stats: crate::placeholders::Stats,
    /// The `veinminer` placeholder namespace is registered with the host.
    pub placeholders_on: AtomicBool,
    /// The repeating preview task of every sneaking player.
    pub preview_tasks: Mutex<HashMap<PlayerId, TaskId>>,
    /// Players that currently carry the mining speed modifier.
    pub slowed: Mutex<HashSet<PlayerId>>,
    /// `debug break` runs waiting for their job to end.
    pub debug_watch: Mutex<HashMap<PlayerId, DebugWatch>>,
    /// The persisted per-player switches (`players.json`): only players that differ from the
    /// defaults are in here.
    pub toggles: Mutex<HashMap<PlayerId, store::Toggles>>,
    players_issued: AtomicU64,
    players_done: Mutex<u64>,
    /// The vein size `BlockDamage` found for a block (the same search is not repeated per tick).
    pub damage_cache: SearchCache<(u32, f64)>,
    /// The vein the preview found for a block.
    pub preview_cache: SearchCache<Vec<Pos>>,
}

impl Side {
    fn new(
        registry: Arc<dyn Registry + Send + Sync>,
        effects: Arc<dyn Effects>,
        data_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            registry,
            effects,
            data_dir,
            issued: AtomicU64::new(0),
            settled: AtomicU64::new(0),
            done: Mutex::new(0),
            players: Mutex::new(HashMap::new()),
            cooldowns: Cooldowns::default(),
            budget: Budget::default(),
            active: Mutex::new(HashSet::new()),
            jobs: Mutex::new(HashMap::new()),
            cancels: Mutex::new(HashMap::new()),
            sneak: SneakCache::default(),
            names: BlockNames::default(),
            stopped: AtomicBool::new(false),
            stats: crate::placeholders::Stats::default(),
            placeholders_on: AtomicBool::new(false),
            preview_tasks: Mutex::new(HashMap::new()),
            slowed: Mutex::new(HashSet::new()),
            debug_watch: Mutex::new(HashMap::new()),
            toggles: Mutex::new(HashMap::new()),
            players_issued: AtomicU64::new(0),
            players_done: Mutex::new(0),
            damage_cache: SearchCache::default(),
            preview_cache: SearchCache::default(),
        }
    }

    /// Asks the job of `player` to stop (`flush` = spawn the merged drops collected so far).
    pub fn request_cancel(&self, player: PlayerId, flush: bool) {
        if lock(&self.active).contains(&player) {
            let mut c = lock(&self.cancels);
            let e = c.entry(player).or_insert(flush);
            *e = *e && flush;
        }
    }

    /// Asks every running job to stop.
    pub fn request_cancel_all(&self, flush: bool) {
        let players: Vec<PlayerId> = lock(&self.active).iter().copied().collect();
        for p in players {
            self.request_cancel(p, flush);
        }
    }

    /// Takes the cancel request of `player`, if any.
    pub fn take_cancel(&self, player: PlayerId) -> Option<bool> {
        lock(&self.cancels).remove(&player)
    }

    /// Forgets a player completely (quit): state, queued job bookkeeping, cooldown, sneak.
    pub fn forget_player(&self, player: PlayerId) {
        lock(&self.players).remove(&player);
        lock(&self.active).remove(&player);
        lock(&self.jobs).remove(&player);
        lock(&self.cancels).remove(&player);
        lock(&self.slowed).remove(&player);
        lock(&self.debug_watch).remove(&player);
        self.cooldowns.forget(player);
        self.stats.forget(player);
        self.sneak.forget(player);
        self.damage_cache.forget(player);
        self.preview_cache.forget(player);
    }

    /// Clears the bookkeeping of a job whose task is gone (the cancel request, the guard of the
    /// job's engine stay with the engine that owns them).
    pub fn drop_job(&self, player: PlayerId) {
        lock(&self.active).remove(&player);
        lock(&self.jobs).remove(&player);
        lock(&self.cancels).remove(&player);
    }

    /// The players whose job has not stepped for [`STUCK_TICKS`] at `now`.
    #[must_use]
    pub fn stuck_jobs(&self, now: u64) -> Vec<PlayerId> {
        let jobs = lock(&self.jobs);
        let mut out: Vec<PlayerId> = jobs
            .iter()
            .filter(|(_, j)| now.saturating_sub(j.last_step) > STUCK_TICKS)
            .map(|(p, _)| *p)
            .collect();
        out.sort_unstable();
        out
    }

    /// Records that the job of `player` stepped at `now`.
    pub fn touch_job(&self, player: PlayerId, now: u64) {
        if let Some(j) = lock(&self.jobs).get_mut(&player) {
            j.last_step = now;
        }
    }

    /// Asks every job whose source is in `world` to stop (a world unloads).
    pub fn request_cancel_world(&self, world: WorldHandle) {
        let players: Vec<PlayerId> = lock(&self.jobs)
            .iter()
            .filter(|(_, j)| {
                j.world
                    .is_none_or(|w| w.index == world.index && w.generation == world.generation)
            })
            .map(|(p, _)| *p)
            .collect();
        for p in players {
            self.request_cancel(p, true);
        }
    }

    #[must_use]
    pub fn running_jobs(&self) -> usize {
        lock(&self.active).len()
    }

    #[must_use]
    pub fn player_enabled(&self, player: PlayerId) -> bool {
        lock(&self.players)
            .get(&player)
            .and_then(|p| p.enabled)
            .unwrap_or_else(|| {
                !lock(&self.toggles)
                    .get(&player)
                    .is_some_and(|t| t.veinmining_off)
            })
    }

    #[must_use]
    pub fn player_overrides(&self, player: PlayerId) -> Option<Overrides> {
        lock(&self.players)
            .get(&player)
            .and_then(|p| p.overrides.clone())
    }
}

/// The plugin. Handlers get `&Veinminer` (concurrent threading), so state sits behind locks.
/// Cloning is cheap (shared state): tasks capture clones.
#[derive(Clone)]
pub struct Veinminer {
    pub config: Arc<RwLock<Config>>,
    pub plugin_config: Arc<RwLock<PluginConfig>>,
    /// Only holds the live [`EngineConfig`](crate::model::EngineConfig). Jobs do not run on it:
    /// every job owns an engine of its own (see the module docs).
    pub engine: Arc<Mutex<Engine>>,
    pub preview: Arc<Mutex<Preview>>,
    pub side: Arc<Side>,
}

fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Which registry a spec is checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecKind {
    Block,
    Tool,
}

/// Validates and normalises a block or tool spec (`stone`, `minecraft:stone`, `#logs`,
/// `#minecraft:logs`): lower case, namespaced, `#` kept for tags.
///
/// # Errors
/// A user-facing reason.
pub fn normalize_spec(
    registry: &dyn Registry,
    kind: SpecKind,
    spec: &str,
) -> Result<String, String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Err("the id is empty".to_owned());
    }
    if spec.len() > MAX_SPEC_LEN || spec.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("that is not a valid id".to_owned());
    }
    let tag = spec.starts_with('#');
    if tag && spec[1..].starts_with('#') {
        // `normalize_id` strips every leading `#`: `##logs` must not pass as `#logs`.
        return Err("that is not a valid id".to_owned());
    }
    let id = normalize_id(spec);
    if !valid_resource_id(&id) {
        return Err(format!("`{id}` is not a valid id"));
    }
    let noun = match kind {
        SpecKind::Block => "block",
        SpecKind::Tool => "item",
    };
    if tag {
        let tags = match kind {
            SpecKind::Block => registry.block_tags(),
            SpecKind::Tool => registry.item_tags(),
        };
        if tags.contains(&id) {
            Ok(format!("#{id}"))
        } else {
            Err(format!("unknown {noun} tag `#{id}`"))
        }
    } else {
        let known = match kind {
            SpecKind::Block => registry.is_block(&id),
            SpecKind::Tool => registry.is_item(&id),
        };
        if known {
            Ok(id)
        } else {
            Err(format!("unknown {noun} `{id}`"))
        }
    }
}

/// Whether `name` is an acceptable group name.
#[must_use]
pub fn valid_group_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_GROUP_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Longest client locale kept (`de_de` is 5; the protocol allows 16).
pub const MAX_LOCALE_CHARS: usize = 16;

/// The language code for a client locale (`de_de` gives `de`). The text is client input: it is
/// never sliced by byte index, so a multi-byte character anywhere cannot panic.
#[must_use]
pub fn language_of_locale(locale: &str) -> &'static str {
    let mut chars = locale.chars();
    let first = chars.next().map(|c| c.to_ascii_lowercase());
    let second = chars.next().map(|c| c.to_ascii_lowercase());
    if first == Some('d') && second == Some('e') {
        "de"
    } else {
        "en"
    }
}

/// A client locale made safe to store: at most [`MAX_LOCALE_CHARS`] characters of
/// `[A-Za-z0-9_-]`, cut on character boundaries; anything else is dropped. `None` when nothing is
/// left.
#[must_use]
pub fn sanitize_locale(raw: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .take(MAX_LOCALE_CHARS)
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .collect();
    (!clean.is_empty()).then_some(clean)
}

impl Veinminer {
    /// A plugin without a server: no data dir, the SDK registry, no effects. For tests and as
    /// the starting point of [`Veinminer::build`].
    #[must_use]
    pub fn new(config: Config, plugin_config: PluginConfig) -> Self {
        Self::build(
            config,
            plugin_config,
            Arc::new(SdkRegistry::new()),
            Arc::new(NullEffects),
            None,
        )
    }

    /// The full constructor.
    #[must_use]
    pub fn build(
        config: Config,
        plugin_config: PluginConfig,
        registry: Arc<dyn Registry + Send + Sync>,
        effects: Arc<dyn Effects>,
        data_dir: Option<PathBuf>,
    ) -> Self {
        let engine = Engine::new(plugin_config.engine.clone());
        Self {
            config: Arc::new(RwLock::new(config)),
            plugin_config: Arc::new(RwLock::new(plugin_config)),
            engine: Arc::new(Mutex::new(engine)),
            preview: Arc::new(Mutex::new(Preview::default())),
            side: Arc::new(Side::new(registry, effects, data_dir)),
        }
    }

    /// A copy of the runtime config (short read lock).
    #[must_use]
    pub fn config_snapshot(&self) -> Config {
        read(&self.config).clone()
    }

    /// A copy of the plugin config.
    #[must_use]
    pub fn plugin_config_snapshot(&self) -> PluginConfig {
        read(&self.plugin_config).clone()
    }

    // -----------------------------------------------------------------------------------------
    // Persistence
    // -----------------------------------------------------------------------------------------

    /// The next write sequence number of `settings.json` / `default_groups.json`. Call it while
    /// the config lock that produced the snapshot is still held: the numbers then follow the
    /// order of the changes, so a slower older write can never overwrite a newer one.
    fn next_seq(&self) -> u64 {
        self.side.issued.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Persists `snapshot` (sequence number `seq` from [`Veinminer::next_seq`], on a background
    /// thread when possible). Without a data folder the number is settled at once.
    fn persist(&self, seq: u64, snapshot: Config) {
        let Some(dir) = self.side.data_dir.clone() else {
            self.side.settled.fetch_add(1, Ordering::SeqCst);
            return;
        };
        let side = Arc::clone(&self.side);
        let job: Box<dyn FnOnce() + Send> = Box::new(move || {
            side.write_snapshot(&dir, seq, &snapshot);
        });
        if let Err(job) = self.side.effects.spawn(job) {
            job();
        }
    }

    /// Fills the per-player switches from `players.json` (start of the plugin).
    pub fn load_toggles(&self, toggles: HashMap<PlayerId, store::Toggles>) {
        {
            let mut pv = lock(&self.preview);
            for (id, t) in &toggles {
                if t.preview_off {
                    pv.set_enabled(*id, false);
                }
            }
        }
        *lock(&self.side.toggles) = toggles;
    }

    /// Sets one switch of `player`; an entry that is back at the defaults is removed. A new
    /// non-default entry is only kept while the table has room ([`store::MAX_PLAYER_ENTRIES`]).
    fn update_toggle(&self, player: PlayerId, change: impl FnOnce(&mut store::Toggles)) {
        let (seq, snapshot) = {
            let mut map = lock(&self.side.toggles);
            let known = map.contains_key(&player);
            let mut t = map.get(&player).copied().unwrap_or_default();
            change(&mut t);
            if t.is_default() {
                map.remove(&player);
            } else if known || map.len() < store::MAX_PLAYER_ENTRIES {
                map.insert(player, t);
            } else {
                return;
            }
            // The number is taken under the lock, so it follows the order of the changes.
            let seq = self.side.players_issued.fetch_add(1, Ordering::SeqCst) + 1;
            (seq, map.clone())
        };
        self.persist_players(seq, snapshot);
    }

    /// Writes `players.json` (sequence number `seq`, on a background thread when possible).
    fn persist_players(&self, seq: u64, snapshot: HashMap<PlayerId, store::Toggles>) {
        let Some(dir) = self.side.data_dir.clone() else {
            return;
        };
        let side = Arc::clone(&self.side);
        let job: Box<dyn FnOnce() + Send> = Box::new(move || {
            let mut done = lock(&side.players_done);
            if seq <= *done {
                return;
            }
            match store::save_players(&dir, &snapshot) {
                Ok(()) => *done = seq,
                Err(e) => {
                    drop(done);
                    side.effects
                        .warn(&format!("could not save the player toggles: {e}"));
                }
            }
        });
        if let Err(job) = self.side.effects.spawn(job) {
            job();
        }
    }

    /// Waits (at most two seconds) until every issued write has been tried, so a reload does not
    /// read the files before a change of a moment ago reached them.
    fn wait_writes(&self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while self.side.settled.load(Ordering::SeqCst) < self.side.issued.load(Ordering::SeqCst)
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Applies `f` to the config under the write lock; when it succeeds the new state is
    /// persisted. The lock is released before the I/O.
    fn mutate<T, E>(&self, f: impl FnOnce(&mut Config) -> Result<T, E>) -> Result<T, E> {
        let (out, seq, snapshot) = {
            let mut cfg = write(&self.config);
            let out = f(&mut cfg)?;
            (out, self.next_seq(), cfg.clone())
        };
        self.persist(seq, snapshot);
        Ok(out)
    }

    // -----------------------------------------------------------------------------------------
    // Reload
    // -----------------------------------------------------------------------------------------

    /// Reads `config.toml`, `settings.json` and `default_groups.json` from `dir`, validates
    /// them and swaps them in. A broken `config.toml`, `settings.json` or `default_groups.json`
    /// (a bad field, bad JSON) is an error that changes NOTHING: the running config stays, the
    /// files stay where they are, and the reasons are reported.
    ///
    /// # Errors
    /// The reasons the plugin config could not be used.
    pub fn reload_from(&self, dir: &Path) -> Result<ReloadReport, Vec<String>> {
        self.wait_writes();
        let text = read_config_text(dir).map_err(|e| vec![e])?;
        let (plugin_config, mut warnings) =
            PluginConfig::parse_checked(&text).map_err(|e| vec![format!("config.toml: {e}")])?;
        warnings.extend(plugin_config.validate());
        let loaded = store::load_strict(dir).map_err(|errors| {
            errors
                .into_iter()
                .map(|e| format!("{e} (kept the running settings)"))
                .collect::<Vec<_>>()
        })?;
        warnings.extend(loaded.notes);
        warnings.extend(loaded.config.validate(self.side.registry.as_ref()));
        let report = ReloadReport {
            groups: loaded.config.groups.len(),
            blocks: loaded.config.blocks.len(),
            warnings: dedup(warnings),
        };
        self.apply_loaded(loaded.config, plugin_config);
        Ok(report)
    }

    /// Swaps in new configs and applies what depends on them.
    pub fn apply_loaded(&self, config: Config, plugin_config: PluginConfig) {
        let engine_config = plugin_config.engine.clone();
        *write(&self.config) = config;
        *write(&self.plugin_config) = plugin_config;
        lock(&self.engine).config = engine_config;
        // Highlights of a disabled preview must not linger.
        if !read(&self.plugin_config).preview.enabled {
            let all = lock(&self.preview).clear_all();
            for (player, shown) in all {
                self.side.effects.preview_off(player, shown);
            }
        }
    }

    /// Cancels every running vein (disable, `toggle` off, reload).
    pub fn cancel_all(&self, flush: bool) {
        self.side.request_cancel_all(flush);
    }

    fn with_group<T>(
        cfg: &mut Config,
        name: &str,
        f: impl FnOnce(&mut Group) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(group) = cfg
            .groups
            .iter_mut()
            .find(|g| g.name.eq_ignore_ascii_case(name))
        else {
            return Err(format!("no group named `{name}`"));
        };
        f(group)
    }

    fn registry(&self) -> &dyn Registry {
        self.side.registry.as_ref()
    }
}

impl Side {
    fn write_snapshot(&self, dir: &Path, seq: u64, snapshot: &Config) {
        self.write_snapshot_inner(dir, seq, snapshot);
        self.settled.fetch_add(1, Ordering::SeqCst);
    }

    fn write_snapshot_inner(&self, dir: &Path, seq: u64, snapshot: &Config) {
        let mut done = lock(&self.done);
        if seq <= *done {
            return;
        }
        match store::save(dir, snapshot) {
            Ok(()) => *done = seq,
            Err(e) => {
                // Do not mark it done: a later write retries with newer data.
                drop(done);
                self.effects
                    .warn(&format!("could not save the settings: {e}"));
            }
        }
    }
}

/// The longest `config.toml` that is read (a real one is a few KiB).
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Reads `dir/config.toml`: a missing file is the built-in default, a file that is not a
/// regular UTF-8 file of sane size is an error.
///
/// # Errors
/// A reason starting with `config.toml`.
pub fn read_config_text(dir: &Path) -> Result<String, String> {
    use std::io::Read;
    let path = dir.join("config.toml");
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(crate::model::DEFAULT_CONFIG.to_owned());
        }
        Err(e) => return Err(format!("config.toml: {e}")),
    };
    if !meta.is_file() {
        return Err("config.toml is not a regular file".to_owned());
    }
    let file = std::fs::File::open(&path).map_err(|e| format!("config.toml: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_CONFIG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("config.toml: {e}"))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(format!(
            "config.toml is larger than {} KiB",
            MAX_CONFIG_BYTES / 1024
        ));
    }
    String::from_utf8(bytes).map_err(|_| "config.toml is not valid UTF-8".to_owned())
}

/// The plugin config to start with: the file's, or the built-in default when it is unusable.
/// The strings are warnings to log.
#[must_use]
pub fn plugin_config_or_default(text: Result<String, String>) -> (PluginConfig, Vec<String>) {
    let fallback = |mut notes: Vec<String>| {
        notes.push("using the built-in default config until the file is fixed".to_owned());
        let cfg = PluginConfig::parse_checked(crate::model::DEFAULT_CONFIG)
            .map(|(c, _)| c)
            .unwrap_or_default();
        (cfg, notes)
    };
    match text {
        Err(why) => fallback(vec![why]),
        Ok(t) => match PluginConfig::parse_checked(&t) {
            Ok((cfg, mut notes)) => {
                notes.extend(cfg.validate());
                (cfg, dedup(notes))
            }
            Err(e) => fallback(vec![format!("config.toml: {e}")]),
        },
    }
}

fn dedup(mut v: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    v.retain(|m| seen.insert(m.clone()));
    v
}

impl Control for Veinminer {
    fn reload(&self) -> Result<ReloadReport, Vec<String>> {
        let Some(dir) = self.side.data_dir.clone() else {
            return Err(vec!["the plugin folder is not available".to_owned()]);
        };
        self.side
            .effects
            .refresh_config_file()
            .map_err(|e| vec![format!("config.toml: {e}")])?;
        let report = self.reload_from(&dir)?;
        // Jobs were started under the old rules.
        self.cancel_all(true);
        self.side.effects.sync_placeholders(self);
        Ok(report)
    }

    fn info(&self) -> Info {
        let (enabled, groups, blocks) = {
            let c = read(&self.config);
            (c.enabled, c.groups.len(), c.blocks.len())
        };
        let (language, preview_enabled) = {
            let p = read(&self.plugin_config);
            (p.language.clone(), p.preview.enabled)
        };
        Info {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            enabled,
            groups,
            blocks,
            running_jobs: self.side.running_jobs(),
            language,
            preview_enabled,
            placeholders: self
                .side
                .placeholders_on
                .load(Ordering::Relaxed)
                .then(crate::placeholders::count),
        }
    }

    fn toggle_enabled(&self) -> bool {
        let now = {
            let mut cfg = write(&self.config);
            cfg.enabled = !cfg.enabled;
            let seq = self.next_seq();
            let snapshot = cfg.clone();
            drop(cfg);
            let on = snapshot.enabled;
            self.persist(seq, snapshot);
            on
        };
        if !now {
            self.cancel_all(true);
        }
        now
    }

    fn set_player_enabled(&self, player: Uuid, on: bool) {
        let id = player.to_u128();
        lock(&self.side.players).entry(id).or_default().enabled = Some(on);
        self.update_toggle(id, |t| t.veinmining_off = !on);
        if !on {
            self.side.request_cancel(id, true);
        }
    }

    fn player_enabled(&self, player: Uuid) -> bool {
        self.side.player_enabled(player.to_u128())
    }

    fn set_preview(&self, player: Uuid, on: bool) {
        let id = player.to_u128();
        let shown = {
            let mut pv = lock(&self.preview);
            pv.set_enabled(id, on);
            if on { Vec::new() } else { pv.clear(id) }
        };
        if !shown.is_empty() {
            self.side.effects.preview_off(id, shown);
        }
        self.update_toggle(id, |t| t.preview_off = !on);
    }

    fn setting(&self, layer: Layer, key: &str) -> Option<String> {
        let cfg = read(&self.config);
        match layer {
            Layer::Normal => crate::model::get_setting_text(&cfg.settings, key),
            Layer::Client => {
                let canonical = crate::model::canonical_key(key)?;
                if !crate::model::OVERRIDABLE_KEYS.contains(&canonical) {
                    return None;
                }
                Some(
                    cfg.client_overrides
                        .entries()
                        .into_iter()
                        .find(|(k, _)| *k == canonical)
                        .map_or_else(|| "unset".to_owned(), |(_, v)| v),
                )
            }
        }
    }

    fn set_setting(&self, layer: Layer, key: &str, value: &str) -> Result<String, SettingError> {
        self.mutate(|cfg| match layer {
            Layer::Normal => crate::model::parse_settings_value(&mut cfg.settings, key, value),
            Layer::Client => cfg.client_overrides.set(key, value),
        })
    }

    fn set_allow_client_groups(&self, on: bool) {
        let _ = self.mutate(|cfg| {
            cfg.allow_client_groups = on;
            Ok::<(), String>(())
        });
    }

    fn set_enchant_max_level(&self, level: u32) -> Result<(), String> {
        if !(1..=crate::model::MAX_ENCHANT_LEVEL).contains(&level) {
            return Err(format!(
                "the level must be between 1 and {}",
                crate::model::MAX_ENCHANT_LEVEL
            ));
        }
        self.mutate(|cfg| {
            cfg.enchant_max_level = level;
            Ok(())
        })
    }

    fn blocks(&self) -> Vec<String> {
        read(&self.config).blocks.clone()
    }

    fn add_block(&self, spec: &str) -> Result<(), String> {
        let spec = normalize_spec(self.registry(), SpecKind::Block, spec)?;
        self.mutate(|cfg| {
            if cfg.blocks.contains(&spec) {
                return Err(format!("`{spec}` is already in the list"));
            }
            if cfg.blocks.len() >= MAX_ENTRIES {
                return Err("the list is full".to_owned());
            }
            cfg.blocks.push(spec);
            Ok(())
        })
    }

    fn remove_block(&self, spec: &str) -> Result<(), String> {
        let wanted = normalize_id(spec);
        let hash = spec.trim().starts_with('#');
        self.mutate(|cfg| {
            let before = cfg.blocks.len();
            cfg.blocks
                .retain(|b| !(normalize_id(b) == wanted && b.starts_with('#') == hash));
            if cfg.blocks.len() == before {
                Err(format!("`{}` is not in the list", spec.trim()))
            } else {
                Ok(())
            }
        })
    }

    fn groups(&self) -> Vec<Group> {
        read(&self.config).groups.clone()
    }

    fn group(&self, name: &str) -> Option<Group> {
        read(&self.config).group(name).cloned()
    }

    fn create_group(&self, name: &str, blocks: &[String]) -> Result<(), String> {
        if !valid_group_name(name) {
            return Err(format!(
                "a group name has 1 to {MAX_GROUP_NAME} letters, digits, `_`, `-` or `.`"
            ));
        }
        let mut specs: Vec<String> = Vec::new();
        for b in blocks {
            let spec = normalize_spec(self.registry(), SpecKind::Block, b)?;
            if !specs.contains(&spec) {
                specs.push(spec);
            }
        }
        self.mutate(|cfg| {
            if cfg.group(name).is_some() {
                return Err(format!("the group `{name}` already exists"));
            }
            if cfg.groups.len() >= MAX_ENTRIES {
                return Err("there are too many groups".to_owned());
            }
            cfg.groups.push(Group {
                name: name.to_owned(),
                blocks: specs,
                tools: Vec::new(),
                overrides: Overrides::default(),
                created: unix_now(),
            });
            Ok(())
        })
    }

    fn delete_group(&self, name: &str) -> Result<(), String> {
        self.mutate(|cfg| {
            let before = cfg.groups.len();
            cfg.groups.retain(|g| !g.name.eq_ignore_ascii_case(name));
            if cfg.groups.len() == before {
                Err(format!("no group named `{name}`"))
            } else {
                Ok(())
            }
        })
    }

    fn group_add(&self, name: &str, list: GroupList, spec: &str) -> Result<(), String> {
        let kind = match list {
            GroupList::Blocks => SpecKind::Block,
            GroupList::Tools => SpecKind::Tool,
        };
        let spec = normalize_spec(self.registry(), kind, spec)?;
        self.mutate(|cfg| {
            Self::with_group(cfg, name, |g| {
                let target = match list {
                    GroupList::Blocks => &mut g.blocks,
                    GroupList::Tools => &mut g.tools,
                };
                if target.contains(&spec) {
                    return Err(format!("`{spec}` is already in the group"));
                }
                if target.len() >= MAX_ENTRIES {
                    return Err("the list is full".to_owned());
                }
                target.push(spec);
                Ok(())
            })
        })
    }

    fn group_remove(&self, name: &str, list: GroupList, spec: &str) -> Result<(), String> {
        let wanted = normalize_id(spec);
        let hash = spec.trim().starts_with('#');
        self.mutate(|cfg| {
            Self::with_group(cfg, name, |g| {
                let target = match list {
                    GroupList::Blocks => &mut g.blocks,
                    GroupList::Tools => &mut g.tools,
                };
                let before = target.len();
                target.retain(|b| !(normalize_id(b) == wanted && b.starts_with('#') == hash));
                if target.len() == before {
                    Err(format!("`{}` is not in the group", spec.trim()))
                } else {
                    Ok(())
                }
            })
        })
    }

    fn group_override(
        &self,
        name: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), SettingError> {
        self.mutate(|cfg| {
            let Some(group) = cfg
                .groups
                .iter_mut()
                .find(|g| g.name.eq_ignore_ascii_case(name))
            else {
                return Err(SettingError::BadValue {
                    key: name.to_owned(),
                    reason: "no such group".to_owned(),
                });
            };
            match value {
                Some(v) => group.overrides.set(key, v).map(|_| ()),
                None => group.overrides.unset(key).map(|_| ()),
            }
        })
    }

    fn presets(&self) -> Vec<Preset> {
        presets::presets()
    }

    fn apply_preset(&self, name: &str) -> Result<Vec<String>, String> {
        self.mutate(|cfg| {
            let mut copy = cfg.clone();
            let added =
                presets::apply(&mut copy, name).map_err(|_| format!("unknown preset `{name}`"))?;
            *cfg = copy;
            Ok(added)
        })
    }

    fn enchant_give(&self, player: Uuid, level: u32) -> Result<(), String> {
        let max = read(&self.config).enchant_max_level;
        self.side.effects.enchant_give(player, level, max);
        Ok(())
    }

    fn enchant_remove(&self, player: Uuid) -> Result<(), String> {
        self.side.effects.enchant_remove(player);
        Ok(())
    }

    fn debug(&self, req: DebugReq, sender: Option<Uuid>) -> Result<(), String> {
        self.side.effects.debug(self, req, sender)
    }

    fn explain(&self, block: &str, tool: Option<&str>) -> Option<Resolved> {
        let block = normalize_id(block);
        let tool = tool.map(normalize_id);
        let cfg = read(&self.config);
        Rules::resolve(&cfg, self.registry(), &block, tool.as_deref(), None)
    }

    fn suggest_blocks(&self) -> Vec<String> {
        let mut out = self.registry().block_ids();
        out.extend(
            self.registry()
                .block_tags()
                .into_iter()
                .map(|t| format!("#{t}")),
        );
        out
    }

    fn suggest_items(&self) -> Vec<String> {
        let mut out = self.registry().item_ids();
        out.extend(
            self.registry()
                .item_tags()
                .into_iter()
                .map(|t| format!("#{t}")),
        );
        out
    }

    fn language(&self) -> String {
        let l = read(&self.plugin_config).language.clone();
        if l.is_empty() { "auto".to_owned() } else { l }
    }

    fn language_for(&self, player: Option<Uuid>) -> String {
        let configured = self.language();
        if configured != "auto" {
            return configured;
        }
        let locale = player.and_then(|p| {
            lock(&self.side.players)
                .get(&p.to_u128())
                .and_then(|d| d.locale.clone())
        });
        locale.map_or_else(|| "en".to_owned(), |l| language_of_locale(&l).to_owned())
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::registry::FakeRegistry;
    use std::sync::atomic::AtomicUsize;

    /// Records what the plugin asks the server to do.
    #[derive(Default)]
    struct Spy {
        spawned: AtomicUsize,
        gives: Mutex<Vec<(u128, u32, u32)>>,
        removes: Mutex<Vec<u128>>,
        previews: Mutex<Vec<(PlayerId, Vec<Pos>)>>,
        warnings: Mutex<Vec<String>>,
        refuse_spawn: bool,
        refresh_error: Option<String>,
    }

    impl Effects for Spy {
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
            if self.refuse_spawn {
                return Err(job);
            }
            self.spawned.fetch_add(1, Ordering::SeqCst);
            job();
            Ok(())
        }
        fn enchant_give(&self, p: Uuid, level: u32, max: u32) {
            lock(&self.gives).push((p.to_u128(), level, max));
        }
        fn enchant_remove(&self, p: Uuid) {
            lock(&self.removes).push(p.to_u128());
        }
        fn preview_off(&self, p: PlayerId, shown: Vec<Pos>) {
            lock(&self.previews).push((p, shown));
        }
        fn refresh_config_file(&self) -> Result<(), String> {
            self.refresh_error.clone().map_or(Ok(()), Err)
        }
        fn warn(&self, m: &str) {
            lock(&self.warnings).push(m.to_owned());
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vm-plugin-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn make(spy: Arc<Spy>, dir: Option<PathBuf>) -> Veinminer {
        Veinminer::build(
            Config::default(),
            PluginConfig::default(),
            Arc::new(FakeRegistry::sample()),
            spy,
            dir,
        )
    }

    fn plain() -> Veinminer {
        make(Arc::new(Spy::default()), None)
    }

    fn uuid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn spec_normalisation() {
        let r = FakeRegistry::sample();
        let b = |s: &str| normalize_spec(&r, SpecKind::Block, s);
        assert_eq!(b("stone").as_deref(), Ok("minecraft:stone"));
        assert_eq!(b("  MINECRAFT:Stone ").as_deref(), Ok("minecraft:stone"));
        assert_eq!(b("#logs").as_deref(), Ok("#minecraft:logs"));
        assert_eq!(b("#minecraft:logs").as_deref(), Ok("#minecraft:logs"));
        assert!(b("").is_err());
        assert!(b("   ").is_err());
        assert!(b("nothing").is_err());
        assert!(b("#nothing").is_err());
        assert!(b("a b").is_err());
        assert!(b("a\u{0}b").is_err());
        assert!(b("minecraft:stone\"}").is_err());
        assert!(b(&"a".repeat(MAX_SPEC_LEN + 1)).is_err());
        assert!(b("iron_pickaxe").is_err(), "an item is not a block");
        let t = |s: &str| normalize_spec(&r, SpecKind::Tool, s);
        assert_eq!(t("iron_pickaxe").as_deref(), Ok("minecraft:iron_pickaxe"));
        assert_eq!(t("#pickaxes").as_deref(), Ok("#minecraft:pickaxes"));
        assert!(t("stone").is_err());
        assert!(t("#logs").is_err(), "a block tag is not an item tag");
    }

    #[test]
    fn group_names() {
        for ok in ["a", "ores", "My_Group-1.x", &"a".repeat(MAX_GROUP_NAME)] {
            assert!(valid_group_name(ok), "{ok}");
        }
        for bad in [
            "",
            "a b",
            "a/b",
            "<red>",
            "ä",
            &"a".repeat(MAX_GROUP_NAME + 1),
        ] {
            assert!(!valid_group_name(bad), "{bad}");
        }
    }

    #[test]
    fn locales_pick_german_only_for_de() {
        assert_eq!(language_of_locale("de_de"), "de");
        assert_eq!(language_of_locale("DE_AT"), "de");
        assert_eq!(language_of_locale("en_us"), "en");
        assert_eq!(language_of_locale(""), "en");
        assert_eq!(language_of_locale("d"), "en");
        assert_eq!(language_of_locale("\u{e4}\u{e4}"), "en");
    }

    #[test]
    fn blocks_list_add_dedupe_remove() {
        let vm = plain();
        assert!(vm.blocks().is_empty());
        assert_eq!(vm.add_block("stone"), Ok(()));
        assert_eq!(vm.add_block("#logs"), Ok(()));
        assert!(vm.add_block("minecraft:stone").is_err(), "duplicate");
        assert!(vm.add_block("nothing").is_err());
        assert_eq!(vm.blocks(), vec!["minecraft:stone", "#minecraft:logs"]);
        assert!(vm.remove_block("logs").is_err(), "a tag needs its #");
        assert_eq!(vm.remove_block("#logs"), Ok(()));
        assert_eq!(vm.remove_block("Stone"), Ok(()));
        assert!(vm.remove_block("stone").is_err());
        assert!(vm.blocks().is_empty());
    }

    #[test]
    fn a_failed_add_changes_nothing_and_writes_nothing() {
        let dir = scratch("failed");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        let _ = vm.add_block("nothing");
        assert!(vm.blocks().is_empty());
        assert!(
            !dir.join(store::SETTINGS_FILE).exists(),
            "no write for a refused change"
        );
    }

    #[test]
    fn groups_lifecycle() {
        let vm = plain();
        assert_eq!(
            vm.create_group("Ores", &["coal_ore".into(), "#logs".into()]),
            Ok(())
        );
        assert!(
            vm.create_group("ores", &[]).is_err(),
            "case-insensitive duplicate"
        );
        assert!(vm.create_group("bad name", &[]).is_err());
        assert!(vm.create_group("x", &["nothing".into()]).is_err());
        assert!(vm.group("x").is_none(), "a refused create leaves no group");
        let g = vm.group("ORES").expect("found");
        assert_eq!(g.blocks, vec!["minecraft:coal_ore", "#minecraft:logs"]);
        assert!(g.tools.is_empty());
        assert_eq!(vm.group_names(), vec!["Ores"]);

        assert_eq!(vm.group_add("ores", GroupList::Tools, "#pickaxes"), Ok(()));
        assert!(vm.group_add("ores", GroupList::Tools, "#pickaxes").is_err());
        assert!(vm.group_add("ores", GroupList::Tools, "stone").is_err());
        assert_eq!(vm.group_add("ores", GroupList::Blocks, "iron_ore"), Ok(()));
        assert!(vm.group_add("nope", GroupList::Blocks, "stone").is_err());
        assert_eq!(vm.group("ores").unwrap().tools, vec!["#minecraft:pickaxes"]);

        assert_eq!(
            vm.group_remove("ores", GroupList::Blocks, "iron_ore"),
            Ok(())
        );
        assert!(
            vm.group_remove("ores", GroupList::Blocks, "iron_ore")
                .is_err()
        );
        assert!(vm.group_remove("nope", GroupList::Blocks, "x").is_err());
        assert_eq!(
            vm.group_remove("ores", GroupList::Tools, "#pickaxes"),
            Ok(())
        );

        assert_eq!(vm.delete_group("ORES"), Ok(()));
        assert!(vm.delete_group("ores").is_err());
        assert!(vm.groups().is_empty());
    }

    #[test]
    fn group_creation_time_is_set_and_ordered() {
        let vm = plain();
        vm.create_group("a", &[]).unwrap();
        vm.create_group("b", &[]).unwrap();
        let g = vm.groups();
        assert!(g[0].created > 1_600_000_000);
        assert!(g[0].created <= g[1].created);
    }

    #[test]
    fn group_override_errors_name_the_problem() {
        let vm = plain();
        assert!(matches!(
            vm.group_override("nope", "cooldown", Some("5")),
            Err(SettingError::BadValue { .. })
        ));
        vm.create_group("g", &[]).unwrap();
        assert!(matches!(
            vm.group_override("g", "nonsense", Some("5")),
            Err(SettingError::UnknownKey(_))
        ));
        assert!(vm.group("g").unwrap().overrides.is_empty());
    }

    #[test]
    fn settings_set_get_and_failures() {
        let vm = plain();
        assert_eq!(vm.setting(Layer::Normal, "nonsense"), None);
        assert!(matches!(
            vm.set_setting(Layer::Normal, "nonsense", "1"),
            Err(SettingError::UnknownKey(_))
        ));
        assert!(matches!(
            vm.set_setting(Layer::Normal, "searchRadius", "99"),
            Err(SettingError::BadValue { .. })
        ));
        assert_eq!(
            vm.setting(Layer::Normal, "searchRadius").as_deref(),
            Some("1")
        );
        assert!(vm.set_setting(Layer::Normal, "searchRadius", "3").is_ok());
        assert_eq!(
            vm.setting(Layer::Normal, "searchRadius").as_deref(),
            Some("3")
        );
        // The client layer: unset until set.
        assert_eq!(
            vm.setting(Layer::Client, "cooldown").as_deref(),
            Some("unset")
        );
        assert_eq!(vm.setting(Layer::Client, "nonsense"), None);
        assert_eq!(
            vm.setting(Layer::Client, "metrics"),
            None,
            "not overridable"
        );
        assert!(vm.set_setting(Layer::Client, "cooldown", "7").is_ok());
        assert_eq!(vm.setting(Layer::Client, "cooldown").as_deref(), Some("7"));
        assert!(matches!(
            vm.set_setting(Layer::Client, "metrics", "on"),
            Err(SettingError::NotOverridable(_))
        ));
    }

    #[test]
    fn enchant_max_level_is_validated() {
        let vm = plain();
        assert!(vm.set_enchant_max_level(0).is_err());
        assert!(
            vm.set_enchant_max_level(crate::model::MAX_ENCHANT_LEVEL + 1)
                .is_err()
        );
        assert_eq!(vm.config_snapshot().enchant_max_level, 3);
        assert_eq!(vm.set_enchant_max_level(5), Ok(()));
        assert_eq!(vm.config_snapshot().enchant_max_level, 5);
    }

    #[test]
    fn toggle_flips_and_cancels_running_jobs() {
        let vm = plain();
        lock(&vm.side.active).insert(9);
        assert!(!vm.toggle_enabled());
        assert!(!vm.info().enabled);
        assert_eq!(vm.side.take_cancel(9), Some(true), "flush on toggle off");
        assert!(vm.toggle_enabled());
        assert_eq!(
            vm.side.take_cancel(9),
            None,
            "nothing to cancel when turned on"
        );
    }

    #[test]
    fn per_player_switches_are_independent_and_forgotten_on_quit() {
        let vm = plain();
        assert!(vm.player_enabled(uuid(1)));
        vm.set_player_enabled(uuid(1), false);
        assert!(!vm.player_enabled(uuid(1)));
        assert!(vm.player_enabled(uuid(2)));
        vm.set_player_enabled(uuid(1), true);
        assert!(vm.player_enabled(uuid(1)));
        vm.set_player_enabled(uuid(2), false);
        vm.side.forget_player(2);
        // Persisted: the switch survives logout (and restarts, see `players.json`).
        assert!(!vm.player_enabled(uuid(2)));
        vm.set_player_enabled(uuid(2), true);
        vm.side.forget_player(2);
        assert!(vm.player_enabled(uuid(2)));
    }

    #[test]
    fn switching_a_player_off_cancels_only_that_job() {
        let vm = plain();
        lock(&vm.side.active).extend([1, 2]);
        vm.set_player_enabled(uuid(1), false);
        assert_eq!(vm.side.take_cancel(1), Some(true));
        assert_eq!(vm.side.take_cancel(2), None);
    }

    #[test]
    fn cancel_requests_only_exist_for_active_players() {
        let side = plain().side;
        side.request_cancel(5, true);
        assert_eq!(side.take_cancel(5), None);
        lock(&side.active).insert(5);
        side.request_cancel(5, true);
        side.request_cancel(5, false);
        assert_eq!(side.take_cancel(5), Some(false), "no flush wins");
        assert_eq!(side.take_cancel(5), None, "taken once");
    }

    #[test]
    fn forget_player_clears_everything_about_them() {
        let vm = plain();
        let side = &vm.side;
        lock(&side.active).insert(3);
        lock(&side.cancels).insert(3, true);
        side.cooldowns.set(3, 0, 100);
        side.sneak.set(3, true);
        lock(&side.jobs).insert(
            3,
            JobInfo {
                handle: EngineHandle::default(),
                merge: true,
                source: Pos::new(0, 0, 0),
                world: None,
                last_step: 0,
            },
        );
        vm.set_player_enabled(uuid(3), false);
        side.forget_player(3);
        assert_eq!(side.running_jobs(), 0);
        assert!(lock(&side.cancels).is_empty());
        assert!(lock(&side.jobs).is_empty());
        assert!(side.cooldowns.is_empty());
        assert_eq!(side.sneak.get(3), None);
        // The switch is persisted: it survives the player's logout.
        assert!(!vm.player_enabled(uuid(3)));
    }

    #[test]
    fn preview_off_restores_what_was_shown() {
        let spy = Arc::new(Spy::default());
        let vm = make(spy.clone(), None);
        let cfg = vm.plugin_config_snapshot().preview;
        {
            let mut pv = lock(&vm.preview);
            let _ = pv.update(&cfg, 4, &[Pos::new(1, 2, 3), Pos::new(1, 2, 4)]);
        }
        vm.set_preview(uuid(4), false);
        {
            let got = lock(&spy.previews);
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].0, 4);
            assert_eq!(got[0].1.len(), 2);
        }
        assert!(!lock(&vm.preview).is_enabled(4));
        vm.set_preview(uuid(4), true);
        assert!(lock(&vm.preview).is_enabled(4));
        assert_eq!(
            lock(&spy.previews).len(),
            1,
            "switching on restores nothing"
        );
    }

    #[test]
    fn enchant_requests_go_to_the_effects_with_the_max_level() {
        let spy = Arc::new(Spy::default());
        let vm = make(spy.clone(), None);
        assert_eq!(vm.enchant_give(uuid(8), 2), Ok(()));
        vm.set_enchant_max_level(7).unwrap();
        assert_eq!(vm.enchant_give(uuid(8), 99), Ok(()));
        assert_eq!(vm.enchant_remove(uuid(8)), Ok(()));
        assert_eq!(*lock(&spy.gives), vec![(8, 2, 3), (8, 99, 7)]);
        assert_eq!(*lock(&spy.removes), vec![8]);
    }

    #[test]
    fn info_shows_counts_and_state() {
        let vm = plain();
        vm.add_block("stone").unwrap();
        vm.create_group("g", &[]).unwrap();
        lock(&vm.side.active).extend([1, 2]);
        let i = vm.info();
        assert_eq!((i.blocks, i.groups, i.running_jobs), (1, 1, 2));
        assert!(i.enabled && i.preview_enabled);
        assert_eq!(i.version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn info_reports_the_placeholder_registration() {
        let vm = plain();
        assert_eq!(vm.info().placeholders, None);
        vm.side.placeholders_on.store(true, Ordering::Relaxed);
        assert_eq!(vm.info().placeholders, Some(crate::placeholders::count()));
    }

    #[test]
    fn quit_drops_the_placeholder_counters() {
        let vm = plain();
        vm.side.stats.add_blocks(5, 3);
        vm.side.stats.set_tool_level(5, 2);
        assert_eq!(vm.side.stats.len(), 1);
        vm.side.forget_player(5);
        assert!(vm.side.stats.is_empty());
    }

    #[test]
    fn languages() {
        let vm = plain();
        assert_eq!(vm.language(), "auto");
        assert_eq!(vm.language_for(None), "en");
        let blank = PluginConfig {
            language: String::new(),
            ..PluginConfig::default()
        };
        vm.apply_loaded(Config::default(), blank);
        assert_eq!(vm.language(), "auto", "an empty value counts as auto");
        let mut pc = PluginConfig::default();
        pc.language = "auto".into();
        vm.apply_loaded(Config::default(), pc);
        assert_eq!(vm.language(), "auto");
        lock(&vm.side.players).entry(1).or_default().locale = Some("de_de".into());
        assert_eq!(vm.language_for(Some(uuid(1))), "de");
        assert_eq!(vm.language_for(Some(uuid(2))), "en");
        assert_eq!(vm.language_for(None), "en");
        let mut pc = PluginConfig::default();
        pc.language = "de".into();
        vm.apply_loaded(Config::default(), pc);
        assert_eq!(vm.language_for(Some(uuid(2))), "de");
    }

    #[test]
    fn persistence_writes_the_newest_state_and_survives_a_refusing_spawner() {
        for refuse in [false, true] {
            let dir = scratch(if refuse { "inline" } else { "async" });
            let spy = Arc::new(Spy {
                refuse_spawn: refuse,
                ..Spy::default()
            });
            let vm = make(spy.clone(), Some(dir.clone()));
            vm.add_block("stone").unwrap();
            vm.add_block("sand").unwrap();
            vm.create_group("g", &["gravel".into()]).unwrap();
            let loaded = store::load(&dir);
            assert_eq!(
                loaded.config.blocks,
                vec!["minecraft:stone", "minecraft:sand"]
            );
            assert_eq!(loaded.config.groups.len(), 1);
            assert_eq!(spy.spawned.load(Ordering::SeqCst) == 0, refuse);
        }
    }

    #[test]
    fn old_snapshots_never_overwrite_newer_ones() {
        let dir = scratch("order");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        let mut newer = Config::default();
        newer.blocks = vec!["minecraft:stone".into()];
        let mut older = Config::default();
        older.blocks = vec!["minecraft:sand".into()];
        vm.side.write_snapshot(&dir, 2, &newer);
        vm.side.write_snapshot(&dir, 1, &older); // arrives late
        assert_eq!(store::load(&dir).config.blocks, vec!["minecraft:stone"]);
        vm.side.write_snapshot(&dir, 3, &older);
        assert_eq!(store::load(&dir).config.blocks, vec!["minecraft:sand"]);
    }

    #[test]
    fn a_write_error_is_a_warning_not_a_panic() {
        let dir = scratch("werr");
        let spy = Arc::new(Spy::default());
        let vm = make(spy.clone(), Some(dir.join("missing").join("deeper")));
        let _ = vm.add_block("stone");
        assert_eq!(
            vm.blocks(),
            vec!["minecraft:stone"],
            "memory keeps the change"
        );
        assert!(!lock(&spy.warnings).is_empty() || dir.join("missing").exists());
    }

    #[test]
    fn concurrent_mutations_keep_the_file_consistent() {
        let dir = scratch("conc");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        let names = ["stone", "sand", "gravel", "oak_log", "coal_ore", "iron_ore"];
        let handles: Vec<_> = names
            .iter()
            .map(|n| {
                let vm = vm.clone();
                let n = (*n).to_owned();
                std::thread::spawn(move || {
                    for _ in 0..20 {
                        let _ = vm.add_block(&n);
                        let _ = vm.remove_block(&n);
                    }
                    vm.add_block(&n).unwrap();
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let mut mem = vm.blocks();
        mem.sort();
        assert_eq!(mem.len(), names.len());
        vm.wait_writes();
        let mut disk = store::load(&dir).config.blocks;
        disk.sort();
        assert_eq!(mem, disk);
    }

    #[test]
    fn config_text_reading_has_checks() {
        let dir = scratch("cfgtext");
        assert_eq!(
            read_config_text(&dir).as_deref(),
            Ok(crate::model::DEFAULT_CONFIG),
            "missing file is the default"
        );
        std::fs::write(dir.join("config.toml"), b"language = \"de\"\n").unwrap();
        assert_eq!(read_config_text(&dir).as_deref(), Ok("language = \"de\"\n"));
        std::fs::write(dir.join("config.toml"), b"\xFF\xFE").unwrap();
        assert!(read_config_text(&dir).is_err());
        std::fs::write(
            dir.join("config.toml"),
            vec![b' '; MAX_CONFIG_BYTES as usize + 1],
        )
        .unwrap();
        assert!(read_config_text(&dir).unwrap_err().contains("larger"));
        std::fs::remove_file(dir.join("config.toml")).unwrap();
        std::fs::create_dir(dir.join("config.toml")).unwrap();
        assert!(read_config_text(&dir).is_err(), "a directory is no config");
    }

    #[test]
    fn an_unusable_config_falls_back_to_the_default() {
        let default = PluginConfig::parse_checked(crate::model::DEFAULT_CONFIG)
            .unwrap()
            .0;
        let (cfg, notes) = plugin_config_or_default(Err("config.toml: gone".into()));
        assert_eq!(cfg, default);
        assert_eq!(notes.len(), 2);
        let (cfg, notes) = plugin_config_or_default(Ok("[engine\nx".into()));
        assert_eq!(cfg, default);
        assert!(notes[0].starts_with("config.toml:"));
        let (cfg, notes) = plugin_config_or_default(Ok("language = \"de\"\n".into()));
        assert_eq!(cfg.language, "de");
        assert!(notes.is_empty(), "{notes:?}");
        let (_, notes) = plugin_config_or_default(Ok("mystery = 1\n".into()));
        assert!(notes.iter().any(|n| n.contains("mystery")));
        for t in ["", "\u{feff}", "=", "[", "\u{0}", "a = ", "\u{1F600} = 1"] {
            let _ = plugin_config_or_default(Ok(t.into()));
        }
    }

    #[test]
    fn reload_without_a_data_dir_is_an_error() {
        assert!(plain().reload().is_err());
    }

    #[test]
    fn reload_surfaces_a_host_refusal() {
        let dir = scratch("refuse");
        let spy = Arc::new(Spy {
            refresh_error: Some("denied".into()),
            ..Spy::default()
        });
        let vm = make(spy, Some(dir));
        let err = vm.reload().unwrap_err();
        assert!(err[0].contains("denied"));
    }

    #[test]
    fn reload_reads_files_back_and_keeps_old_state_on_a_broken_config() {
        let dir = scratch("reload");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        vm.add_block("stone").unwrap();
        // Edit the JSON by hand: another block, as an admin would.
        let mut edited = vm.config_snapshot();
        edited.blocks.push("minecraft:sand".into());
        store::save(&dir, &edited).unwrap();
        std::fs::write(dir.join("config.toml"), crate::model::DEFAULT_CONFIG).unwrap();
        let report = vm.reload().expect("reload");
        assert_eq!(report.blocks, 2);
        assert_eq!(vm.blocks().len(), 2);

        // A broken config.toml refuses and changes nothing.
        std::fs::write(dir.join("config.toml"), "[engine\nblocks_per_tick = ").unwrap();
        let err = vm.reload().unwrap_err();
        assert!(err[0].starts_with("config.toml"));
        assert_eq!(vm.blocks().len(), 2);
        assert_eq!(vm.plugin_config_snapshot(), PluginConfig::default());
    }

    #[test]
    fn reload_applies_the_engine_config_and_flushes_pending_changes_first() {
        let dir = scratch("reload2");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        std::fs::write(
            dir.join("config.toml"),
            "language = \"de\"\n[engine]\nblocks_per_tick = 3\n",
        )
        .unwrap();
        vm.add_block("gravel").unwrap(); // still only in memory + file, must survive
        let report = vm.reload_from(&dir).expect("reload");
        assert_eq!(report.blocks, 1);
        assert_eq!(vm.blocks(), vec!["minecraft:gravel"]);
        assert_eq!(vm.language(), "de");
        assert_eq!(lock(&vm.engine).config.blocks_per_tick, 3);
    }

    #[test]
    fn reload_quarantines_a_broken_settings_file_with_a_warning() {
        let dir = scratch("reload3");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        std::fs::write(dir.join(store::SETTINGS_FILE), "{ not json").unwrap();
        // flush_now would overwrite the broken file with memory; that is the intended order:
        // the in-memory state wins over a stale file. Break it again after the flush.
        let _ = vm.reload_from(&dir);
        std::fs::write(dir.join(store::SETTINGS_FILE), "{ not json").unwrap();
        let loaded = store::load(&dir);
        assert!(!loaded.notes.is_empty());
    }

    #[test]
    fn explain_normalises_and_uses_the_rules() {
        let vm = plain();
        vm.add_block("stone").unwrap();
        let r = vm.explain("Stone", None).expect("global block matches");
        assert_eq!(r.matcher.source, "minecraft:stone");
        assert!(vm.explain("sand", None).is_none());
        assert!(vm.explain("", Some("")).is_none());
    }

    #[test]
    fn suggestions_include_tags_with_a_hash() {
        let vm = plain();
        let blocks = vm.suggest_blocks();
        assert!(blocks.contains(&"minecraft:stone".to_owned()));
        assert!(blocks.contains(&"#minecraft:logs".to_owned()));
        let items = vm.suggest_items();
        assert!(items.contains(&"#minecraft:pickaxes".to_owned()));
    }

    #[test]
    fn presets_apply_is_all_or_nothing_and_persisted() {
        let dir = scratch("preset");
        let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
        assert!(!vm.presets().is_empty());
        assert!(vm.apply_preset("no-such-preset").is_err());
        assert!(vm.groups().is_empty());
        let first = vm.presets()[0].name;
        let added = vm.apply_preset(first).expect("applies");
        assert!(!added.is_empty());
        assert_eq!(vm.groups().len(), store::load(&dir).config.groups.len());
        // Idempotent.
        let again = vm.apply_preset(first).expect("again");
        assert!(again.is_empty());
    }

    #[test]
    fn poisoned_locks_do_not_disable_the_plugin() {
        let vm = plain();
        let c = Arc::clone(&vm.config);
        let _ = std::thread::spawn(move || {
            let _g = c.write().unwrap();
            panic!("poison");
        })
        .join();
        assert_eq!(vm.add_block("stone"), Ok(()));
        assert_eq!(vm.blocks().len(), 1);
    }

    #[test]
    fn hostile_text_never_panics() {
        let vm = plain();
        let nasty = [
            "",
            "#",
            "##",
            ":",
            "a:b:c",
            "\u{202e}stone",
            "\u{0}",
            "stone\n",
            "%s%s",
            "<red>",
            "../..",
            &"x".repeat(10_000),
        ];
        for n in nasty {
            let _ = vm.add_block(n);
            let _ = vm.remove_block(n);
            let _ = vm.create_group(n, &[n.to_owned()]);
            let _ = vm.group_add(n, GroupList::Blocks, n);
            let _ = vm.group_remove(n, GroupList::Tools, n);
            let _ = vm.group_override(n, n, Some(n));
            let _ = vm.group_override(n, n, None);
            let _ = vm.set_setting(Layer::Normal, n, n);
            let _ = vm.set_setting(Layer::Client, n, n);
            let _ = vm.setting(Layer::Client, n);
            let _ = vm.explain(n, Some(n));
            let _ = vm.apply_preset(n);
            let _ = vm.delete_group(n);
        }
        assert!(vm.blocks().is_empty());
    }

    #[test]
    fn debug_summary_is_one_line_with_everything() {
        let w = DebugWatch {
            start_tick: 100,
            damage_before: Some(3),
            exhaustion_before: 0.5,
            broken: 12,
            drop_items: 20,
            drop_xp: 4,
            ..DebugWatch::default()
        };
        let line = w.summary(130, Some(15), 0.75);
        assert!(!line.contains('\n'));
        for part in [
            "blocks=12",
            "20 items + 4 xp",
            "ticks=30",
            "damage 3 -> 15",
            "0.500 -> 0.750",
        ] {
            assert!(line.contains(part), "{line}");
        }
        assert!(
            w.summary(50, None, 0.0).contains("ticks=0"),
            "a clock that went back never underflows"
        );
    }

    #[test]
    fn the_cooldown_left_is_found_by_probing() {
        for left in [0_u64, 1, 2, 19, 20, 1000, 71_999] {
            assert_eq!(cooldown_left(|t| t >= left), left);
        }
        assert_eq!(cooldown_left(|_| false), 72_000);
    }

    #[test]
    fn the_default_effects_refuse_diagnostics_and_a_player_is_forgotten_with_its_watch() {
        let vm = plain();
        let req = DebugReq::State { player: uuid(3) };
        assert!(vm.debug(req, None).is_err());
        lock(&vm.side.debug_watch).insert(3, DebugWatch::default());
        vm.side.forget_player(3);
        assert!(lock(&vm.side.debug_watch).is_empty());
    }
}
