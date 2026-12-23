//! The interface between the commands and the core. The plugin implements it; the commands only
//! use it, so both can be written and tested apart. Every mutation persists through `store`.
//! `Err(String)` carries a user-facing reason (English; the command layer wraps it).

use soulshale_plugin::abi::Uuid;

use crate::model::{Group, SettingError};
use crate::presets::Preset;
use crate::rules::Resolved;

/// What `/veinminer reload` found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReloadReport {
    pub groups: usize,
    pub blocks: usize,
    pub warnings: Vec<String>,
}

/// Snapshot for `/veinminer info`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub version: String,
    pub enabled: bool,
    pub groups: usize,
    pub blocks: usize,
    pub running_jobs: usize,
    pub language: String,
    pub preview_enabled: bool,
    /// Placeholders registered with the host: how many, `None` when not registered.
    pub placeholders: Option<usize>,
}

/// Which layer `/veinminer settings` edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Normal,
    Client,
}

/// An edit of a group's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupList {
    Blocks,
    Tools,
}

/// A request of the hidden `/veinminer debug` diagnostics (OP only). Positions are block
/// coordinates `(x, y, z)`.
#[derive(Clone, Debug)]
pub enum DebugReq {
    /// Break the block as the player (the real `BlockBreak` pipeline runs).
    Break { player: Uuid, pos: (i32, i32, i32) },
    /// Dry run: resolve the vein for the block and the held tool, break nothing.
    Vein { player: Uuid, pos: (i32, i32, i32) },
    /// Put an item in the main hand.
    Hold {
        player: Uuid,
        item: String,
        count: u32,
    },
    /// Print the per-player state.
    State { player: Uuid },
}

impl DebugReq {
    /// The player the request is about.
    #[must_use]
    pub fn player(&self) -> Uuid {
        match self {
            DebugReq::Break { player, .. }
            | DebugReq::Vein { player, .. }
            | DebugReq::Hold { player, .. }
            | DebugReq::State { player } => *player,
        }
    }
}

pub trait Control: Send + Sync + 'static {
    fn reload(&self) -> Result<ReloadReport, Vec<String>>;
    fn info(&self) -> Info;
    /// Server-wide on/off; returns the new state (`true` = on).
    fn toggle_enabled(&self) -> bool;
    /// Per-player veinmining on/off (`/veinminer player`).
    fn set_player_enabled(&self, player: Uuid, on: bool);
    fn player_enabled(&self, player: Uuid) -> bool;
    /// Per-player preview on/off (`/veinminer preview`).
    fn set_preview(&self, player: Uuid, on: bool);

    /// Reads a setting as text; `None` for an unknown key.
    fn setting(&self, layer: Layer, key: &str) -> Option<String>;
    /// Sets a setting; returns the stored value as text.
    fn set_setting(&self, layer: Layer, key: &str, value: &str) -> Result<String, SettingError>;
    /// `settings client allowClientGroups`.
    fn set_allow_client_groups(&self, on: bool);
    fn set_enchant_max_level(&self, level: u32) -> Result<(), String>;

    /// The "every tool" block list.
    fn blocks(&self) -> Vec<String>;
    fn add_block(&self, spec: &str) -> Result<(), String>;
    fn remove_block(&self, spec: &str) -> Result<(), String>;

    fn groups(&self) -> Vec<Group>;
    fn group(&self, name: &str) -> Option<Group>;
    fn create_group(&self, name: &str, blocks: &[String]) -> Result<(), String>;
    fn delete_group(&self, name: &str) -> Result<(), String>;
    fn group_add(&self, name: &str, list: GroupList, spec: &str) -> Result<(), String>;
    fn group_remove(&self, name: &str, list: GroupList, spec: &str) -> Result<(), String>;
    /// `value == None` means `unset`.
    fn group_override(
        &self,
        name: &str,
        key: &str,
        value: Option<&str>,
    ) -> Result<(), SettingError>;

    fn presets(&self) -> Vec<Preset>;
    /// Applies a preset; returns the names of the groups added.
    fn apply_preset(&self, name: &str) -> Result<Vec<String>, String>;

    /// Gives the tool in the hand of `player` the marker at `level`.
    fn enchant_give(&self, player: Uuid, level: u32) -> Result<(), String>;
    fn enchant_remove(&self, player: Uuid) -> Result<(), String>;

    /// Explains how `block` would resolve with the tool in the sender's hand (debug aid).
    fn explain(&self, block: &str, tool: Option<&str>) -> Option<Resolved>;

    /// Ids and tags for tab completion.
    fn suggest_blocks(&self) -> Vec<String>;
    fn suggest_items(&self) -> Vec<String>;
    fn group_names(&self) -> Vec<String> {
        self.groups().into_iter().map(|g| g.name).collect()
    }

    /// `en`, `de` or `auto`.
    fn language(&self) -> String;
    /// The language of the messages for one sender (`None` = console).
    fn language_for(&self, _player: Option<Uuid>) -> String {
        self.language()
    }

    /// Runs a diagnostics request. The result is reported to `sender` later (a player's chat or
    /// the log); `Err` is an immediate refusal.
    fn debug(&self, _req: DebugReq, _sender: Option<Uuid>) -> Result<(), String> {
        Err("diagnostics are not available".to_owned())
    }
}
