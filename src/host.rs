//! The SDK adapter: implements [`Registry`], [`World`] and [`Host`] on the real server.
//!
//! All SDK calls live here (and in `lib.rs`, `commands.rs`, `enchant.rs`, `preview.rs`). The
//! SDK-free helpers (id normalisation, component parsing, stack splitting, caches) sit at the top
//! and are unit tested; the adapters below them are thin.
//!
//! `break_block_as_player` is the SDK's `BREAK_AS_PLAYER`, which runs the vanilla destroy path:
//! tool damage (Unbreaking rolled per block, none for items without durability, none in
//! creative) and vanilla's 0.005 exhaustion. Both are KEPT, so a veinmined block costs what a
//! dug block costs. The only thing the host undoes is the tool damage when `durabilityDecrease`
//! is off (`plan_restore`); hunger is never restored. `hungerPerBlock` is extra exhaustion the
//! engine adds on top.
//!
//! Threading: [`SdkRegistry`] only uses `[global]` calls and works on any thread. [`SdkWorld`]
//! and [`SdkHost`] hold the [`Ctx`] of the running callback; they can only touch what that
//! context owns, i.e. the world and the player of the callback (a task on
//! `Owner::Entity(player)` owns both). A call about another player fails inside the SDK and
//! answers the safe default (offline, refused, no tool ...).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use soulshale_plugin::abi::block_state;
use soulshale_plugin::abi::data::block_state_flag;
use soulshale_plugin::abi::players::player_flag;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{
    BlockAction, BlockState, abi, item_type, registry_entries, registry_tags, server, tag_entries,
};

use crate::enchant;
use crate::engine::{BreakOutcome, DropItem, GameMode, Host, PlayerId, TargetCheck, Tool};
use crate::registry::Registry;
use crate::vein::{Pos, World as VeinWorld};

// ---------------------------------------------------------------------------------------------
// SDK-free helpers
// ---------------------------------------------------------------------------------------------

/// Normalises a resource id: trims, lower-cases, drops a leading `#` and adds the `minecraft:`
/// namespace when there is none (`Stone` -> `minecraft:stone`).
#[must_use]
pub fn normalize_id(raw: &str) -> String {
    let id = raw
        .trim()
        .trim_start_matches('#')
        .trim()
        .to_ascii_lowercase();
    if id.is_empty() || id.contains(':') {
        id
    } else {
        format!("minecraft:{id}")
    }
}

/// Whether `id` is a syntactically valid namespaced id (safe to put into SNBT).
#[must_use]
pub fn valid_resource_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    let ns_ok = !namespace.is_empty()
        && namespace.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        });
    let path_ok = !path.is_empty()
        && path.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.' | b'/')
        });
    ns_ok && path_ok
}

/// Parses an integer component (`minecraft:damage`, `minecraft:max_damage`) given as SNBT:
/// `12`, `12i`, `+7`, with surrounding spaces. Negative or malformed values give `None`.
#[must_use]
pub fn parse_int_component(snbt: &str) -> Option<u32> {
    let s = snbt.trim();
    let s = s
        .strip_suffix(['i', 'I', 'b', 'B', 's', 'S', 'l', 'L'])
        .unwrap_or(s);
    let s = s.strip_prefix('+').unwrap_or(s);
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

/// Builds the engine's [`Tool`] from the raw facts of the held stack. `damage_snbt` /
/// `max_damage_snbt` are the component values when present; `default_max_damage` is the item
/// type's static durability. Air and empty ids give an empty tool.
#[must_use]
pub fn tool_from_parts(
    id: &str,
    damage_snbt: Option<&str>,
    max_damage_snbt: Option<&str>,
    default_max_damage: u32,
    marker_level: u32,
) -> Tool {
    let id = normalize_id(id);
    if id.is_empty() || id == "minecraft:air" {
        return Tool {
            id: "minecraft:air".to_owned(),
            ..Tool::default()
        };
    }
    let max_damage = max_damage_snbt
        .and_then(parse_int_component)
        .unwrap_or(default_max_damage);
    let damage = if max_damage == 0 {
        0
    } else {
        damage_snbt
            .and_then(parse_int_component)
            .unwrap_or(0)
            .min(max_damage)
    };
    Tool {
        id,
        damage,
        max_damage,
        marker_level,
        rules: None,
    }
}

/// Most stacks one item kind is split into by [`split_stacks`] (a hostile count of an item that
/// stacks to 1 must not allocate billions of entries or spawn that many entities).
pub const MAX_STACKS: usize = 1024;

/// Splits `count` items into stacks of at most `max_stack` (at least 1), at most [`MAX_STACKS`]
/// stacks; items beyond that are not paid out.
#[must_use]
pub fn split_stacks(count: u32, max_stack: u32) -> Vec<u32> {
    let max_stack = max_stack.max(1);
    let mut left = count;
    let mut out = Vec::new();
    while left > 0 && out.len() < MAX_STACKS {
        let take = left.min(max_stack);
        out.push(take);
        left -= take;
    }
    out
}

/// Vanilla's experience orb sizes, largest first (`ExperienceOrb.getExperienceValue`).
const ORB_SIZES: [u32; 11] = [2477, 1237, 617, 307, 149, 73, 37, 17, 7, 3, 1];

/// Most orbs one flush spawns, and the largest value one orb holds (the orb's value is a short).
const MAX_ORBS: usize = 256;
const MAX_ORB_VALUE: u32 = 32_767;

/// Splits `amount` experience into orbs the way Vanilla does (greedy by the orb sizes, at most 63
/// of them), then into orbs of at most 32767 each. At most 256 orbs are made so a hostile value
/// cannot spawn thousands of entities; xp beyond that (about 6 million) is not paid out. The sum
/// of the result is `amount` below that cap.
#[must_use]
pub fn split_xp(amount: u32) -> Vec<u32> {
    let mut left = amount;
    let mut out: Vec<u32> = Vec::new();
    while left > 0 && out.len() < 63 {
        let size = ORB_SIZES.iter().copied().find(|s| *s <= left).unwrap_or(1);
        out.push(size);
        left -= size;
    }
    while left > 0 && out.len() < MAX_ORBS {
        let chunk = left.min(MAX_ORB_VALUE);
        out.push(chunk);
        left -= chunk;
    }
    out
}

/// SNBT for spawning an item entity: `{Item:{id:"minecraft:stone",count:3}}`. `None` for an
/// invalid id or a zero count.
#[must_use]
pub fn item_entity_nbt(id: &str, count: u32) -> Option<String> {
    let id = normalize_id(id);
    if count == 0 || !valid_resource_id(&id) {
        return None;
    }
    Some(format!("{{Item:{{id:\"{id}\",count:{count}}}}}"))
}

/// SNBT for an item entity from the SNBT of a whole stack (`{id:"...",count:3,components:{...}}`).
#[must_use]
pub fn item_entity_nbt_from_stack(stack_snbt: &str) -> String {
    format!("{{Item:{stack_snbt}}}")
}

/// SNBT for an experience orb: `{Value:7s}` (the orb's value is a short).
#[must_use]
pub fn xp_orb_nbt(value: u32) -> String {
    format!("{{Value:{}s}}", value.min(MAX_ORB_VALUE))
}

/// The exhaustion after adding `add` to `current`, kept in the game's range `0..=40`; NaN and
/// negative additions are ignored.
#[must_use]
pub fn exhaustion_after(current: f64, add: f32) -> f64 {
    let add = if add.is_finite() && add > 0.0 {
        f64::from(add)
    } else {
        0.0
    };
    let current = if current.is_finite() { current } else { 0.0 };
    (current + add).clamp(0.0, 40.0)
}

/// The centre of a block as a position.
#[must_use]
pub fn block_center(pos: Pos) -> (f64, f64, f64) {
    (
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    )
}

/// A cache of name sets filled on first use by a loader and dropped as a whole on reload.
#[derive(Debug, Default)]
pub struct SetCache {
    sets: Mutex<HashMap<String, Arc<HashSet<String>>>>,
}

impl SetCache {
    /// The set of `name`; calls `loader` once when it is not cached. `None` from the loader
    /// (unknown name) is cached as an empty set, so a failing lookup is not repeated.
    pub fn get_or_load(
        &self,
        name: &str,
        loader: impl FnOnce() -> Option<Vec<String>>,
    ) -> Arc<HashSet<String>> {
        {
            let sets = self.sets.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(set) = sets.get(name) {
                return Arc::clone(set);
            }
        }
        let set: HashSet<String> = loader().unwrap_or_default().into_iter().collect();
        let set = Arc::new(set);
        self.sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(name.to_owned())
            .or_insert_with(|| Arc::clone(&set));
        set
    }

    /// Drops every cached set.
    pub fn clear(&self) {
        self.sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Number of cached sets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Per-player sneak state from `PlayerToggleSneak` (the `BlockBreak` handler runs from the dig
/// packet, where the flag may lag). Cheap to clone: clones share the state.
#[derive(Clone, Debug, Default)]
pub struct SneakCache {
    inner: Arc<Mutex<HashMap<PlayerId, bool>>>,
}

impl SneakCache {
    pub fn set(&self, player: PlayerId, sneaking: bool) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(player, sneaking);
    }

    #[must_use]
    pub fn get(&self, player: PlayerId) -> Option<bool> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&player)
            .copied()
    }

    /// Forgets a player (quit).
    pub fn forget(&self, player: PlayerId) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&player);
    }
}

/// The held item's facts before a break (needed to undo the tool damage).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// A stack was in the main hand.
    pub item_present: bool,
    /// The `minecraft:damage` component; `None` = absent (counts as 0).
    pub damage: Option<u32>,
}

/// What to put back after a break.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RestorePlan {
    pub damage: Option<u32>,
}

impl RestorePlan {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Decides what to restore. Vanilla's tool damage stays when `charge_durability` is true and in
/// creative nothing is touched. With `charge_durability` false the damage the break caused is
/// put back. `after` is `None` when the player could not be read. If the item is gone after the
/// break (the tool broke) there is nothing to restore. Exhaustion, saturation and food are never
/// restored: vanilla's own cost of a break stays.
#[must_use]
pub fn plan_restore(
    before: &Snapshot,
    after: Option<&Snapshot>,
    creative: bool,
    charge_durability: bool,
) -> RestorePlan {
    let Some(after) = after else {
        return RestorePlan::default();
    };
    if creative || charge_durability {
        return RestorePlan::default();
    }
    let b_damage = before.damage.unwrap_or(0);
    RestorePlan {
        damage: (before.item_present
            && after.item_present
            && after.damage.unwrap_or(0) != b_damage)
            .then_some(b_damage),
    }
}

/// Maps the ABI game mode number.
#[must_use]
pub fn game_mode_from_raw(raw: u32) -> GameMode {
    match raw {
        abi::game_mode::CREATIVE => GameMode::Creative,
        abi::game_mode::ADVENTURE => GameMode::Adventure,
        abi::game_mode::SPECTATOR => GameMode::Spectator,
        _ => GameMode::Survival,
    }
}

fn uuid_of(player: PlayerId) -> Uuid {
    Uuid::from_u128(player)
}

fn block_pos(pos: Pos) -> BlockPos {
    BlockPos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

// ---------------------------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------------------------

const BLOCK_REGISTRY: &str = "minecraft:block";
const ITEM_REGISTRY: &str = "minecraft:item";
const ALL: &str = "*";

#[derive(Debug, Default)]
struct RegistryCaches {
    block_ids: SetCache,
    item_ids: SetCache,
    block_tags: SetCache,
    item_tags: SetCache,
    /// Whether a block drops only with the correct tool, by block id.
    requires_tool: Mutex<HashMap<String, bool>>,
}

/// Registry adapter: id membership and tag sets are fetched once and cached; call
/// [`SdkRegistry::reload`] on `event::ResourcesReloaded`. Clones share the caches.
#[derive(Clone, Debug, Default)]
pub struct SdkRegistry {
    caches: Arc<RegistryCaches>,
}

impl SdkRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops all cached sets (data packs may have changed ids and tags).
    pub fn reload(&self) {
        self.caches.block_ids.clear();
        self.caches.item_ids.clear();
        self.caches.block_tags.clear();
        self.caches.item_tags.clear();
        self.caches
            .requires_tool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn ids(cache: &SetCache, registry: &str) -> Arc<HashSet<String>> {
        cache.get_or_load(ALL, || registry_entries(registry).ok())
    }

    fn tag(cache: &SetCache, registry: &str, tag: &str) -> Arc<HashSet<String>> {
        let tag = normalize_id(tag);
        cache.get_or_load(&tag, || tag_entries(registry, &tag).ok())
    }
}

impl Registry for SdkRegistry {
    fn is_block(&self, id: &str) -> bool {
        Self::ids(&self.caches.block_ids, BLOCK_REGISTRY).contains(&normalize_id(id))
    }
    fn is_item(&self, id: &str) -> bool {
        Self::ids(&self.caches.item_ids, ITEM_REGISTRY).contains(&normalize_id(id))
    }
    fn block_in_tag(&self, tag: &str, block: &str) -> bool {
        Self::tag(&self.caches.block_tags, BLOCK_REGISTRY, tag).contains(&normalize_id(block))
    }
    fn item_in_tag(&self, tag: &str, item: &str) -> bool {
        Self::tag(&self.caches.item_tags, ITEM_REGISTRY, tag).contains(&normalize_id(item))
    }
    fn block_ids(&self) -> Vec<String> {
        registry_entries(BLOCK_REGISTRY).unwrap_or_default()
    }
    fn item_ids(&self) -> Vec<String> {
        registry_entries(ITEM_REGISTRY).unwrap_or_default()
    }
    fn block_tags(&self) -> Vec<String> {
        registry_tags(BLOCK_REGISTRY).unwrap_or_default()
    }
    fn item_tags(&self) -> Vec<String> {
        registry_tags(ITEM_REGISTRY).unwrap_or_default()
    }
    fn block_requires_tool(&self, block: &str) -> bool {
        let id = normalize_id(block);
        if let Some(hit) = self
            .caches
            .requires_tool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
        {
            return *hit;
        }
        let requires = Key::of(&id)
            .and_then(soulshale_plugin::block_type)
            .and_then(|info| soulshale_plugin::raw::data::block_state_info(info.default_state))
            .is_ok_and(|info| info.flags & block_state_flag::REQUIRES_TOOL != 0);
        self.caches
            .requires_tool
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, requires);
        requires
    }
}

// ---------------------------------------------------------------------------------------------
// World
// ---------------------------------------------------------------------------------------------

/// Block state number to block id, shared between worlds of one run (state numbers are stable
/// for the server run).
#[derive(Clone, Debug, Default)]
pub struct BlockNames {
    inner: Arc<Mutex<HashMap<u32, Option<String>>>>,
}

impl BlockNames {
    fn name(&self, state: BlockState) -> Option<String> {
        if let Some(hit) = self
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&state.0)
        {
            return hit.clone();
        }
        let name = state.kind().and_then(Key::name).ok();
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(state.0, name.clone());
        name
    }

    /// Forgets all names (resources reloaded).
    pub fn clear(&self) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

/// The world of one player, read on the owner thread of the callback's [`Ctx`].
pub struct SdkWorld<'a> {
    ctx: &'a Ctx<'a>,
    world: WorldHandle,
    names: BlockNames,
}

impl<'a> SdkWorld<'a> {
    /// A view of `world` with its own name cache.
    #[must_use]
    pub fn new(ctx: &'a Ctx<'a>, world: WorldHandle) -> Self {
        Self::with_names(ctx, world, BlockNames::default())
    }

    /// A view sharing a name cache (keep one [`BlockNames`] in the plugin).
    #[must_use]
    pub fn with_names(ctx: &'a Ctx<'a>, world: WorldHandle, names: BlockNames) -> Self {
        Self { ctx, world, names }
    }

    /// The world of `player` (`None` when offline).
    #[must_use]
    pub fn of_player(ctx: &'a Ctx<'a>, player: PlayerId, names: BlockNames) -> Option<Self> {
        let info = Player::new(uuid_of(player)).info().ok()?;
        Some(Self::with_names(ctx, info.world, names))
    }
}

impl VeinWorld for SdkWorld<'_> {
    fn block_at(&self, pos: Pos) -> Option<String> {
        let state = self.ctx.world(self.world).block(block_pos(pos)).ok()?;
        if state.0 == block_state::NONE {
            return None;
        }
        self.names.name(state)
    }
}

// ---------------------------------------------------------------------------------------------
// Host
// ---------------------------------------------------------------------------------------------

/// The held item slot.
const MAIN_HAND: &str = "weapon.mainhand";

/// The host adapter for one callback. Build it from the callback's [`Ctx`] and the shared
/// [`SneakCache`]; the per-player methods only work for the player the context owns.
pub struct SdkHost<'a> {
    ctx: &'a Ctx<'a>,
    sneak: SneakCache,
    names: BlockNames,
}

/// Farthest a planned block may be from the player when it is broken (blocks).
pub const MAX_BREAK_DISTANCE: f64 = 128.0;

/// Whether a block at `pos` is within [`MAX_BREAK_DISTANCE`] of the feet position `from`.
#[must_use]
pub fn within_break_distance(from: (f64, f64, f64), pos: Pos) -> bool {
    let (cx, cy, cz) = block_center(pos);
    let (dx, dy, dz) = (from.0 - cx, from.1 - cy, from.2 - cz);
    let d2 = dx * dx + dy * dy + dz * dz;
    d2.is_finite() && d2 <= MAX_BREAK_DISTANCE * MAX_BREAK_DISTANCE
}

/// What became of a delivered item or experience.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Spawned at the source block.
    AtSource,
    /// Given to the player's inventory (the source was not loaded or not in reach).
    ToPlayer,
    /// Spawned at the player (the inventory refused or the source was not loaded).
    AtPlayer,
    /// Nothing worked (the player is gone and the source is not loaded).
    Lost,
}

/// Whether two handles name the same world.
#[must_use]
pub fn same_world(a: WorldHandle, b: WorldHandle) -> bool {
    a.index == b.index && a.generation == b.generation
}

fn spawn_in(ctx: &Ctx<'_>, world: WorldHandle, at: (f64, f64, f64), kind: &str, nbt: &str) -> bool {
    let Ok(kind) = Key::of(kind) else {
        return false;
    };
    ctx.world(world)
        .spawn(
            kind,
            Vec3 {
                x: at.0,
                y: at.1,
                z: at.2,
            },
            0.0,
            0.0,
            nbt,
        )
        .is_ok()
}

fn chunk_loaded(ctx: &Ctx<'_>, world: WorldHandle, pos: Pos) -> bool {
    ctx.world(world)
        .is_chunk_loaded(pos.x >> 4, pos.z >> 4)
        .unwrap_or(false)
}

/// The position of the feet of `player`, when readable by this context.
fn feet_of(ctx: &Ctx<'_>, player: Uuid) -> Option<(f64, f64, f64)> {
    ctx.player(player)
        .state()
        .ok()
        .map(|s| (s.pos.x, s.pos.y, s.pos.z))
}

/// Delivers `item` for `player`: at the source block when `world` is known and the chunk there is
/// loaded, otherwise into the player's inventory (which drops what does not fit), otherwise at
/// the player. Never loses an item while the player or the source is reachable.
pub fn deliver_item(
    ctx: &Ctx<'_>,
    world: Option<WorldHandle>,
    player: Uuid,
    pos: Pos,
    item: &DropItem,
) -> Delivery {
    let id = normalize_id(&item.id);
    let Ok(kind) = Key::of(&id) else {
        return Delivery::Lost;
    };
    let default_max = item_type(kind).map_or(64, |t| t.max_stack_size.max(1));
    let template = item
        .snbt
        .as_deref()
        .and_then(|snbt| ItemStack::from_snbt(snbt).ok());
    let max_stack = template
        .as_ref()
        .and_then(|t| t.component("minecraft:max_stack_size").ok())
        .and_then(|c| parse_int_component(&c))
        .filter(|n| *n >= 1)
        .unwrap_or(default_max);
    let source_ok = world.is_some_and(|w| chunk_loaded(ctx, w, pos));
    let mut best = Delivery::AtSource;
    for count in split_stacks(item.count, max_stack) {
        let stack_snbt = stack_snbt_of(&id, count, template.as_ref());
        let spawned_at_source = source_ok
            && world.is_some_and(|w| {
                spawn_in(
                    ctx,
                    w,
                    block_center(pos),
                    "minecraft:item",
                    &item_entity_nbt_from_stack(&stack_snbt),
                )
            });
        if spawned_at_source {
            continue;
        }
        let given = ItemStack::from_snbt(&stack_snbt)
            .or_else(|_| ItemStack::new(kind, count))
            .and_then(|stack| ctx.player(player).give(&stack))
            .is_ok();
        if given {
            best = Delivery::ToPlayer;
            continue;
        }
        let dropped = Player::new(player).info().ok().is_some_and(|info| {
            feet_of(ctx, player).is_some_and(|at| {
                spawn_in(
                    ctx,
                    info.world,
                    at,
                    "minecraft:item",
                    &item_entity_nbt_from_stack(&stack_snbt),
                )
            })
        });
        if dropped {
            best = Delivery::AtPlayer;
        } else {
            return Delivery::Lost;
        }
    }
    best
}

/// The SNBT of a stack of `count` items: the template's components when there are any, a plain
/// `{id,count}` otherwise.
fn stack_snbt_of(id: &str, count: u32, template: Option<&ItemStack>) -> String {
    if let Some(t) = template
        && t.set_count(count).is_ok()
        && let Ok(snbt) = t.to_snbt()
    {
        return snbt;
    }
    format!("{{id:\"{id}\",count:{count}}}")
}

/// Delivers experience for `player`: orbs at the source when it is loaded, otherwise at the
/// player.
pub fn deliver_xp(
    ctx: &Ctx<'_>,
    world: Option<WorldHandle>,
    player: Uuid,
    pos: Pos,
    amount: u32,
) -> Delivery {
    let source_ok = world.is_some_and(|w| chunk_loaded(ctx, w, pos));
    let mut best = Delivery::AtSource;
    for orb in split_xp(amount) {
        let nbt = xp_orb_nbt(orb);
        if source_ok
            && world.is_some_and(|w| {
                spawn_in(ctx, w, block_center(pos), "minecraft:experience_orb", &nbt)
            })
        {
            continue;
        }
        let at_player = Player::new(player).info().ok().is_some_and(|info| {
            feet_of(ctx, player)
                .is_some_and(|at| spawn_in(ctx, info.world, at, "minecraft:experience_orb", &nbt))
        });
        if at_player {
            best = Delivery::AtPlayer;
        } else {
            return Delivery::Lost;
        }
    }
    best
}

impl<'a> SdkHost<'a> {
    #[must_use]
    pub fn new(ctx: &'a Ctx<'a>, sneak: SneakCache) -> Self {
        Self {
            ctx,
            sneak,
            names: BlockNames::default(),
        }
    }

    /// Shares the block-name cache of the plugin (used by [`Host::check_target`]).
    #[must_use]
    pub fn with_names(mut self, names: BlockNames) -> Self {
        self.names = names;
        self
    }

    fn world_of(&self, player: PlayerId) -> Option<WorldHandle> {
        Player::new(uuid_of(player)).info().ok().map(|i| i.world)
    }

    fn mode_of(&self, player: PlayerId) -> Option<GameMode> {
        Player::new(uuid_of(player))
            .info()
            .ok()
            .map(|i| game_mode_from_raw(i.game_mode))
    }

    /// The held item's damage; `None` when the player cannot be read.
    fn snapshot(&self, player: PlayerId) -> Option<Snapshot> {
        let p = self.ctx.player(uuid_of(player));
        let stack = p.slot(MAIN_HAND).ok()?;
        let item_present = !stack.is_empty();
        let damage = if item_present {
            stack
                .component("minecraft:damage")
                .ok()
                .and_then(|c| parse_int_component(&c))
        } else {
            None
        };
        Some(Snapshot {
            item_present,
            damage,
        })
    }

    fn restore(&self, player: PlayerId, plan: &RestorePlan) {
        let p = self.ctx.player(uuid_of(player));
        if let Some(damage) = plan.damage
            && let Ok(stack) = p.slot(MAIN_HAND)
            && !stack.is_empty()
        {
            let _ = stack.set_component("minecraft:damage", &damage.to_string());
            let _ = p.set_slot(MAIN_HAND, &stack);
        }
    }
}

impl Host for SdkHost<'_> {
    fn now_tick(&self) -> u64 {
        server::stats().map_or(0, |s| s.tick)
    }

    fn mspt(&self) -> f64 {
        server::stats().map_or(0.0, |s| s.mspt)
    }

    fn is_online(&self, player: PlayerId) -> bool {
        Player::new(uuid_of(player)).info().is_ok()
    }

    fn is_sneaking(&self, player: PlayerId) -> bool {
        if let Some(cached) = self.sneak.get(player) {
            return cached;
        }
        self.ctx
            .player(uuid_of(player))
            .state()
            .is_ok_and(|s| s.flags & player_flag::SNEAKING != 0)
    }

    fn game_mode(&self, player: PlayerId) -> GameMode {
        self.mode_of(player).unwrap_or(GameMode::Survival)
    }

    fn has_permission(&self, player: PlayerId, node: &str) -> bool {
        Player::new(uuid_of(player))
            .has_permission(node)
            .unwrap_or(false)
    }

    fn held_tool(&self, player: PlayerId) -> Tool {
        let Ok(stack) = self.ctx.player(uuid_of(player)).slot(MAIN_HAND) else {
            return Tool::default();
        };
        if stack.is_empty() {
            return tool_from_parts("minecraft:air", None, None, 0, 0);
        }
        let Ok(kind) = stack.kind() else {
            return Tool::default();
        };
        let Ok(id) = kind.name() else {
            return Tool::default();
        };
        let default_max = item_type(kind).map_or(0, |t| t.max_damage);
        let damage = stack.component("minecraft:damage").ok();
        let max_damage = stack.component("minecraft:max_damage").ok();
        let marker = enchant::read_marker(&stack);
        let mut tool = tool_from_parts(
            &id,
            damage.as_deref(),
            max_damage.as_deref(),
            default_max,
            marker,
        );
        tool.rules = stack
            .component("minecraft:tool")
            .ok()
            .filter(|c| !c.trim().is_empty());
        tool
    }

    fn held_id(&self, player: PlayerId) -> String {
        let Ok(stack) = self.ctx.player(uuid_of(player)).slot(MAIN_HAND) else {
            return String::new();
        };
        if stack.is_empty() {
            return String::new();
        }
        stack
            .kind()
            .and_then(Key::name)
            .map(|n| normalize_id(&n))
            .map(|n| {
                if n == "minecraft:air" {
                    String::new()
                } else {
                    n
                }
            })
            .unwrap_or_default()
    }

    fn is_dead(&self, player: PlayerId) -> bool {
        self.ctx
            .entity(uuid_of(player))
            .get(abi::entities::prop::HEALTH)
            .ok()
            .and_then(|v| v.as_f64())
            .is_some_and(|health| health <= 0.0)
    }

    fn check_target(&self, player: PlayerId, pos: Pos, expect: Option<&str>) -> TargetCheck {
        if self.is_dead(player) {
            return TargetCheck::Dead;
        }
        let Some(world) = self.world_of(player) else {
            return TargetCheck::Changed;
        };
        let near =
            feet_of(self.ctx, uuid_of(player)).is_none_or(|at| within_break_distance(at, pos));
        if !near {
            return TargetCheck::TooFar;
        }
        match self.ctx.world(world).block(block_pos(pos)) {
            Ok(state) if state.0 == block_state::NONE => TargetCheck::Unloaded,
            Ok(state) => match expect {
                Some(want) => match self.names.name(state) {
                    Some(have) if normalize_id(&have) == normalize_id(want) => TargetCheck::Ok,
                    _ => TargetCheck::Changed,
                },
                None => TargetCheck::Ok,
            },
            Err(_) => TargetCheck::Unloaded,
        }
    }

    fn break_block_as_player(
        &self,
        player: PlayerId,
        pos: Pos,
        charge_durability: bool,
    ) -> BreakOutcome {
        let Some(world) = self.world_of(player) else {
            return BreakOutcome::Refused;
        };
        let at = block_pos(pos);
        let w = self.ctx.world(world);
        match w.block(at) {
            Ok(state) if state.0 == block_state::NONE => return BreakOutcome::Unloaded,
            Ok(_) => {}
            Err(_) => return BreakOutcome::Unloaded,
        }
        let creative = self.mode_of(player) == Some(GameMode::Creative);
        let before = if charge_durability || creative {
            None
        } else {
            self.snapshot(player)
        };
        let action = BlockAction::break_as_player().target(uuid_of(player));
        let outcome = match w.block_entity_at(at).act(&action) {
            Ok(value) if value.as_bool() == Some(true) => BreakOutcome::Broken,
            _ => BreakOutcome::Refused,
        };
        if let Some(before) = before {
            let plan = plan_restore(&before, self.snapshot(player).as_ref(), creative, false);
            if !plan.is_empty() {
                self.restore(player, &plan);
            }
        }
        outcome
    }

    fn add_exhaustion(&self, player: PlayerId, amount: f32) {
        let p = self.ctx.player(uuid_of(player));
        let Ok(current) = p.exhaustion() else {
            return;
        };
        let _ = p.set_exhaustion(exhaustion_after(current, amount));
    }

    fn spawn_item(&self, player: PlayerId, pos: Pos, item: &DropItem) {
        let world = self.world_of(player);
        deliver_item(self.ctx, world, uuid_of(player), pos, item);
    }

    fn spawn_xp(&self, player: PlayerId, pos: Pos, amount: u32) {
        let world = self.world_of(player);
        deliver_xp(self.ctx, world, uuid_of(player), pos, amount);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn normalize_adds_namespace_and_strips_hash() {
        assert_eq!(normalize_id("stone"), "minecraft:stone");
        assert_eq!(normalize_id("  Stone "), "minecraft:stone");
        assert_eq!(normalize_id("#minecraft:logs"), "minecraft:logs");
        assert_eq!(normalize_id("#logs"), "minecraft:logs");
        assert_eq!(normalize_id("mod:Thing"), "mod:thing");
        assert_eq!(normalize_id(""), "");
        assert_eq!(normalize_id("#"), "");
    }

    #[test]
    fn normalize_is_idempotent() {
        let mut rng = Rng(7);
        for _ in 0..500 {
            let len = (rng.next() % 12) as usize;
            let s: String = (0..len)
                .map(|_| b"aZ:#_ /9"[(rng.next() % 8) as usize] as char)
                .collect();
            let once = normalize_id(&s);
            assert_eq!(normalize_id(&once), once, "input {s:?}");
        }
    }

    #[test]
    fn resource_id_validation() {
        assert!(valid_resource_id("minecraft:stone"));
        assert!(valid_resource_id("mod_x:a/b.c-d"));
        assert!(!valid_resource_id("stone"));
        assert!(!valid_resource_id(":stone"));
        assert!(!valid_resource_id("minecraft:"));
        assert!(!valid_resource_id("minecraft:Stone"));
        assert!(!valid_resource_id("minecraft:a\"b"));
        assert!(!valid_resource_id("minecraft:a}b"));
        assert!(!valid_resource_id("minecraft:a b"));
        assert!(!valid_resource_id("a:b:c"));
    }

    #[test]
    fn int_component_parsing() {
        assert_eq!(parse_int_component("12"), Some(12));
        assert_eq!(parse_int_component(" 12 "), Some(12));
        assert_eq!(parse_int_component("12i"), Some(12));
        assert_eq!(parse_int_component("+7"), Some(7));
        assert_eq!(parse_int_component("0"), Some(0));
        assert_eq!(parse_int_component("-1"), None);
        assert_eq!(parse_int_component(""), None);
        assert_eq!(parse_int_component("i"), None);
        assert_eq!(parse_int_component("1.5"), None);
        assert_eq!(parse_int_component("{}"), None);
        assert_eq!(parse_int_component("99999999999"), None);
        assert_eq!(parse_int_component("1 2"), None);
    }

    #[test]
    fn tool_from_components() {
        let t = tool_from_parts("minecraft:iron_pickaxe", Some("12"), Some("250"), 250, 2);
        assert_eq!(
            t,
            Tool {
                id: "minecraft:iron_pickaxe".into(),
                damage: 12,
                max_damage: 250,
                marker_level: 2,
                rules: None,
            }
        );
    }

    #[test]
    fn tool_uses_default_max_damage() {
        let t = tool_from_parts("minecraft:iron_pickaxe", None, None, 250, 0);
        assert_eq!((t.damage, t.max_damage), (0, 250));
        let t = tool_from_parts("minecraft:iron_pickaxe", Some("5"), Some("junk"), 250, 0);
        assert_eq!((t.damage, t.max_damage), (5, 250));
    }

    #[test]
    fn tool_not_damageable_ignores_damage() {
        let t = tool_from_parts("minecraft:stick", Some("5"), None, 0, 0);
        assert_eq!((t.damage, t.max_damage), (0, 0));
    }

    #[test]
    fn tool_damage_is_capped_to_max() {
        let t = tool_from_parts("minecraft:iron_pickaxe", Some("9999"), Some("250"), 250, 0);
        assert_eq!(t.damage, 250);
    }

    #[test]
    fn tool_air_and_empty_are_empty_hand() {
        for id in ["minecraft:air", "air", ""] {
            let t = tool_from_parts(id, Some("1"), Some("2"), 3, 4);
            assert_eq!(t.id, "minecraft:air");
            assert_eq!((t.damage, t.max_damage, t.marker_level), (0, 0, 0));
        }
    }

    #[test]
    fn stacks_split_exactly() {
        assert_eq!(split_stacks(0, 64), Vec::<u32>::new());
        assert_eq!(split_stacks(64, 64), vec![64]);
        assert_eq!(split_stacks(130, 64), vec![64, 64, 2]);
        assert_eq!(split_stacks(5, 16), vec![5]);
        assert_eq!(split_stacks(3, 0), vec![1, 1, 1]);
    }

    #[test]
    fn stacks_split_property() {
        let mut rng = Rng(99);
        for _ in 0..300 {
            let count = (rng.next() % 5000) as u32;
            let max = (rng.next() % 70) as u32;
            let parts = split_stacks(count, max);
            if parts.len() < MAX_STACKS {
                assert_eq!(parts.iter().sum::<u32>(), count);
            }
            assert!(parts.iter().all(|p| *p >= 1 && *p <= max.max(1)));
        }
    }

    #[test]
    fn xp_split_sums_and_is_bounded() {
        assert!(split_xp(0).is_empty());
        assert_eq!(split_xp(1), vec![1]);
        assert_eq!(split_xp(2477), vec![2477]);
        assert_eq!(split_xp(5), vec![3, 1, 1]);
        let mut rng = Rng(5);
        for _ in 0..300 {
            let amount = (rng.next() % 2_000_000) as u32;
            let orbs = split_xp(amount);
            assert_eq!(orbs.iter().sum::<u32>(), amount);
            assert!(orbs.len() <= 256);
        }
    }

    #[test]
    fn item_nbt_shape_and_rejects_bad_ids() {
        assert_eq!(
            item_entity_nbt("diamond", 3).as_deref(),
            Some("{Item:{id:\"minecraft:diamond\",count:3}}")
        );
        assert_eq!(item_entity_nbt("minecraft:stone", 0), None);
        assert_eq!(item_entity_nbt("minecraft:a\"}", 1), None);
        assert_eq!(item_entity_nbt("", 1), None);
    }

    #[test]
    fn xp_nbt_clamps_to_short() {
        assert_eq!(xp_orb_nbt(7), "{Value:7s}");
        assert_eq!(xp_orb_nbt(100_000), "{Value:32767s}");
    }

    #[test]
    fn exhaustion_is_clamped_and_robust() {
        assert!((exhaustion_after(1.0, 0.5) - 1.5).abs() < 1e-9);
        assert!((exhaustion_after(39.9, 5.0) - 40.0).abs() < 1e-9);
        assert!((exhaustion_after(f64::NAN, 1.0) - 1.0).abs() < 1e-9);
        assert!((exhaustion_after(2.0, -3.0) - 2.0).abs() < 1e-9);
        assert!((exhaustion_after(2.0, f32::NAN) - 2.0).abs() < 1e-9);
        assert!((exhaustion_after(2.0, f32::INFINITY) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn center_is_half_a_block() {
        assert_eq!(block_center(Pos::new(-1, 64, 3)), (-0.5, 64.5, 3.5));
    }

    #[test]
    fn set_cache_loads_once_and_clears() {
        let cache = SetCache::default();
        let mut calls = 0;
        for _ in 0..3 {
            let s = cache.get_or_load("a", || {
                calls += 1;
                Some(vec!["x".into(), "y".into(), "x".into()])
            });
            assert_eq!(s.len(), 2);
            assert!(s.contains("x"));
        }
        assert_eq!(calls, 1);
        assert_eq!(cache.len(), 1);
        cache.clear();
        assert!(cache.is_empty());
        let s = cache.get_or_load("a", || {
            calls += 1;
            Some(vec!["z".into()])
        });
        assert_eq!(calls, 2);
        assert!(s.contains("z") && !s.contains("x"));
    }

    #[test]
    fn set_cache_caches_failures_as_empty() {
        let cache = SetCache::default();
        let mut calls = 0;
        for _ in 0..2 {
            let s = cache.get_or_load("missing", || {
                calls += 1;
                None
            });
            assert!(s.is_empty());
        }
        assert_eq!(calls, 1);
    }

    #[test]
    fn sneak_cache_is_shared_between_clones() {
        let a = SneakCache::default();
        let b = a.clone();
        assert_eq!(a.get(1), None);
        b.set(1, true);
        assert_eq!(a.get(1), Some(true));
        a.set(1, false);
        assert_eq!(b.get(1), Some(false));
        b.forget(1);
        assert_eq!(a.get(1), None);
    }

    #[test]
    fn game_modes_map() {
        assert_eq!(game_mode_from_raw(0), GameMode::Survival);
        assert_eq!(game_mode_from_raw(1), GameMode::Creative);
        assert_eq!(game_mode_from_raw(2), GameMode::Adventure);
        assert_eq!(game_mode_from_raw(3), GameMode::Spectator);
        assert_eq!(game_mode_from_raw(99), GameMode::Survival);
    }

    #[test]
    fn default_registry_is_constructible_and_cheap_to_clone() {
        let r = SdkRegistry::new();
        let r2 = r.clone();
        r2.reload();
        assert!(Arc::ptr_eq(&r.caches, &r2.caches));
    }

    fn snap(item: bool, damage: Option<u32>) -> Snapshot {
        Snapshot {
            item_present: item,
            damage,
        }
    }

    #[test]
    fn vanilla_damage_stays_when_durability_is_charged() {
        let b = snap(true, Some(10));
        let a = snap(true, Some(11));
        assert!(plan_restore(&b, Some(&a), false, true).is_empty());
    }

    #[test]
    fn damage_is_put_back_when_durability_is_off() {
        let b = snap(true, Some(10));
        let a = snap(true, Some(11));
        assert_eq!(plan_restore(&b, Some(&a), false, false).damage, Some(10));
    }

    #[test]
    fn nothing_to_restore_when_unchanged() {
        let a = snap(true, Some(10));
        assert!(plan_restore(&a, Some(&a), false, false).is_empty());
    }

    #[test]
    fn creative_is_never_touched() {
        let b = snap(true, Some(1));
        let a = snap(true, Some(9));
        assert!(plan_restore(&b, Some(&a), true, false).is_empty());
    }

    #[test]
    fn empty_hand_has_no_damage_restore() {
        let b = snap(false, None);
        let a = snap(false, None);
        assert!(plan_restore(&b, Some(&a), false, false).is_empty());
    }

    #[test]
    fn absent_damage_counts_as_zero() {
        let b = snap(true, None);
        let same = snap(true, Some(0));
        assert!(plan_restore(&b, Some(&same), false, false).is_empty());
        let hurt = snap(true, Some(1));
        assert_eq!(plan_restore(&b, Some(&hurt), false, false).damage, Some(0));
    }

    #[test]
    fn broken_tool_is_not_restored() {
        let b = snap(true, Some(249));
        let a = snap(false, None);
        assert!(plan_restore(&b, Some(&a), false, false).is_empty());
    }

    #[test]
    fn failed_break_changes_nothing() {
        let b = snap(true, Some(3));
        assert!(plan_restore(&b, Some(&b), false, false).is_empty());
        assert!(plan_restore(&b, None, false, false).is_empty());
    }

    #[test]
    fn xp_split_is_exact_below_the_cap_and_bounded_above() {
        assert_eq!(split_xp(40_000).iter().sum::<u32>(), 40_000);
        assert!(split_xp(40_000).iter().all(|o| *o <= 32_767));
        // 63 greedy orbs, then at most 193 chunks.
        let huge = split_xp(u32::MAX);
        assert!(huge.len() <= 256);
        assert!(huge.iter().all(|o| *o <= 32_767));
    }

    #[test]
    fn xp_orbs_above_a_short_are_split_not_clamped() {
        let orbs = split_xp(100_000);
        assert_eq!(orbs.iter().sum::<u32>(), 100_000);
        for orb in orbs {
            assert!(xp_orb_nbt(orb).contains(&format!("{orb}s")));
        }
    }

    #[test]
    fn item_entity_from_a_full_stack_keeps_every_component() {
        let stack = "{id:\"minecraft:shulker_box\",count:1,components:{\"minecraft:container\":[{slot:0,item:{id:\"minecraft:diamond\",count:3}}]}}";
        let nbt = item_entity_nbt_from_stack(stack);
        assert!(nbt.starts_with("{Item:{id:\"minecraft:shulker_box\""));
        assert!(nbt.contains("minecraft:container"));
        assert!(nbt.ends_with("}}"));
    }

    #[test]
    fn break_distance_is_bounded() {
        assert!(within_break_distance(
            (0.0, 64.0, 0.0),
            Pos::new(10, 64, 10)
        ));
        assert!(within_break_distance(
            (0.0, 64.0, 0.0),
            Pos::new(127, 64, 0)
        ));
        assert!(!within_break_distance(
            (0.0, 64.0, 0.0),
            Pos::new(200, 64, 0)
        ));
        assert!(!within_break_distance((0.0, 0.0, 0.0), Pos::new(0, 300, 0)));
        assert!(!within_break_distance(
            (f64::NAN, 0.0, 0.0),
            Pos::new(0, 0, 0)
        ));
    }

    #[test]
    fn same_world_compares_index_and_generation() {
        let a = WorldHandle {
            index: 1,
            generation: 2,
        };
        let b = WorldHandle {
            index: 1,
            generation: 3,
        };
        assert!(same_world(a, a));
        assert!(!same_world(a, b));
    }

    #[test]
    fn tool_from_parts_has_no_rules() {
        assert_eq!(
            tool_from_parts("minecraft:iron_pickaxe", None, None, 250, 0).rules,
            None
        );
    }
}
