//! Soulshale Veinminer: break a whole vein at once.
//!
//! Pure logic (unit tested, no server): [`model`], [`registry`], [`rules`], [`vein`], [`engine`],
//! [`presets`], [`preview`], [`enchant`], [`store`], [`lang`]. Server wiring: [`host`],
//! [`plugin`], [`commands`], [`control`].

#![forbid(unsafe_code)]

pub mod commands;
pub mod control;
pub mod enchant;
pub mod engine;
pub mod host;
pub mod lang;
pub mod model;
pub mod plugin;
pub mod presets;
pub mod preview;
pub mod registry;
pub mod rules;
pub mod store;
pub mod vein;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, ConcurrentPlugin};

use crate::model::{Config, PluginConfig};
use crate::plugin::Veinminer;

/// Permission nodes and their defaults.
pub const PERMISSIONS: [(&str, PermissionDefault); 11] = [
    ("soulshale-veinminer.use", PermissionDefault::True),
    ("soulshale-veinminer.blocks", PermissionDefault::Op),
    ("soulshale-veinminer.groups", PermissionDefault::Op),
    ("soulshale-veinminer.toggle", PermissionDefault::Op),
    ("soulshale-veinminer.settings", PermissionDefault::Op),
    ("soulshale-veinminer.info", PermissionDefault::Op),
    ("soulshale-veinminer.reload", PermissionDefault::Op),
    ("soulshale-veinminer.preview", PermissionDefault::True),
    ("soulshale-veinminer.player", PermissionDefault::True),
    ("soulshale-veinminer.enchant", PermissionDefault::Op),
    ("soulshale-veinminer.bypass_cooldown", PermissionDefault::Op),
];

impl ConcurrentPlugin for Veinminer {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        if let Err(error) = load.config(model::DEFAULT_CONFIG) {
            soulshale_plugin::warn!(
                "config.toml was refused ({error}); using the built-in default"
            );
        }
        // TODO(lib.rs): read config.toml and the store files (`store::load(data_dir)`), log notes.
        for (node, default) in PERMISSIONS {
            load.permission(node, default)?;
        }
        commands::register(load)?;
        // TODO(lib.rs): event handlers (BlockBreak, BlockDrop nested, PlayerToggleSneak, PlayerLeave,
        // PlayerChangeWorld, ResourcesReloaded, BlockDamage/Abort) and the engine task.
        Ok(Veinminer::new(Config::default(), PluginConfig::default()))
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        Ok(())
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        Ok(())
    }
}

soulshale_plugin::export_plugin!(concurrent Veinminer);
