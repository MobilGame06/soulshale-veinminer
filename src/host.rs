//! The SDK adapter: implements [`Registry`], [`World`] and [`Host`] on the real server.
//!
//! Stubs for now. Each body names the item of `docs/research/host-sdk.md` it must use. All
//! SDK calls live here (and in `lib.rs`/`commands.rs`), nothing else imports the SDK.

use crate::engine::{BreakOutcome, GameMode, Host, PlayerId, Tool};
use crate::registry::Registry;
use crate::vein::{Pos, World};

/// Registry adapter. TODO: cache `HashSet`s per tag, rebuild on `event::ResourcesReloaded`
/// (host-sdk.md 2.5, 9).
#[derive(Clone, Debug, Default)]
pub struct SdkRegistry;

impl Registry for SdkRegistry {
    fn is_block(&self, _id: &str) -> bool {
        false // TODO: data::registry_entries("minecraft:block") set (9)
    }
    fn is_item(&self, _id: &str) -> bool {
        false // TODO: data::registry_entries("minecraft:item") (9)
    }
    fn block_in_tag(&self, _tag: &str, _block: &str) -> bool {
        false // TODO: cached data::tag_entries("minecraft:block", tag) (2.5)
    }
    fn item_in_tag(&self, _tag: &str, _item: &str) -> bool {
        false // TODO: cached tag_entries("minecraft:item", tag) (3)
    }
    fn block_ids(&self) -> Vec<String> {
        Vec::new()
    }
    fn item_ids(&self) -> Vec<String> {
        Vec::new()
    }
    fn block_tags(&self) -> Vec<String> {
        Vec::new() // TODO: data::registry_tags("minecraft:block")
    }
    fn item_tags(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The world of one player. TODO: hold the `WorldHandle` and read with `ctx.world(h).block(pos)`,
/// `BlockState::NONE` = unloaded (2.1); cache `state -> id`.
#[derive(Clone, Debug, Default)]
pub struct SdkWorld;

impl World for SdkWorld {
    fn block_at(&self, _pos: Pos) -> Option<String> {
        None
    }
}

/// The host adapter.
#[derive(Clone, Debug, Default)]
pub struct SdkHost;

impl Host for SdkHost {
    fn now_tick(&self) -> u64 {
        0 // TODO: server::stats().tick (6)
    }
    fn mspt(&self) -> f64 {
        0.0 // TODO: server::stats().mspt (13)
    }
    fn is_online(&self, _player: PlayerId) -> bool {
        false // TODO: Player::info() (4)
    }
    fn is_sneaking(&self, _player: PlayerId) -> bool {
        false // TODO: per-player cache from PlayerToggleSneak, fallback state().flags & SNEAKING (4)
    }
    fn game_mode(&self, _player: PlayerId) -> GameMode {
        GameMode::Survival // TODO: Player::info()?.game_mode (4)
    }
    fn has_permission(&self, _player: PlayerId, _node: &str) -> bool {
        false // TODO: Player::has_permission (4)
    }
    fn held_tool(&self, _player: PlayerId) -> Tool {
        Tool::default() // TODO: slot("weapon.mainhand"), components damage/max_damage, marker (3)
    }
    fn break_block_as_player(&self, _player: PlayerId, _pos: Pos) -> BreakOutcome {
        BreakOutcome::Refused // TODO: BlockAction::break_as_player via block_entity_at(pos).act (2.3)
    }
    fn damage_tool(&self, _player: PlayerId, _amount: u32) -> bool {
        true // TODO: raw::items::damage_item then set_slot (2.3, 3)
    }
    fn add_exhaustion(&self, _player: PlayerId, _amount: f32) {
        // TODO: prop::PLAYER_EXHAUSTION (4)
    }
    fn spawn_item(&self, _player: PlayerId, _pos: Pos, _item: &str, _count: u32) {
        // TODO: WorldMut::spawn("minecraft:item", ..) (2.4)
    }
    fn spawn_xp(&self, _player: PlayerId, _pos: Pos, _amount: u32) {
        // TODO: spawn minecraft:experience_orb (2.4)
    }
}
