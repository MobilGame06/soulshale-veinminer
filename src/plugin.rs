//! The plugin type: shared state and the [`Control`] implementation (stubs).

use std::sync::{Mutex, RwLock};

use soulshale_plugin::abi::Uuid;

use crate::control::{Control, GroupList, Info, Layer, ReloadReport};
use crate::engine::Engine;
use crate::model::{Config, Group, PluginConfig, SettingError};
use crate::presets::{self, Preset};
use crate::preview::Preview;
use crate::rules::Resolved;

/// The plugin. Handlers get `&Veinminer` (concurrent threading), so state sits behind locks.
pub struct Veinminer {
    pub config: RwLock<Config>,
    pub plugin_config: RwLock<PluginConfig>,
    pub engine: Mutex<Engine>,
    pub preview: Mutex<Preview>,
}

impl Veinminer {
    #[must_use]
    pub fn new(config: Config, plugin_config: PluginConfig) -> Self {
        let engine = Engine::new(plugin_config.engine.clone());
        Self {
            config: RwLock::new(config),
            plugin_config: RwLock::new(plugin_config),
            engine: Mutex::new(engine),
            preview: Mutex::new(Preview::default()),
        }
    }
}

// TODO(plugin.rs): every method below must mutate `config`, validate through the Registry, persist
// through `store::save` (on `scheduler::run_async`) and return the reasons the trait documents.
impl Control for Veinminer {
    fn reload(&self) -> Result<ReloadReport, Vec<String>> {
        Ok(ReloadReport::default())
    }
    fn info(&self) -> Info {
        Info {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ..Info::default()
        }
    }
    fn toggle_enabled(&self) -> bool {
        true
    }
    fn set_player_enabled(&self, _player: Uuid, _on: bool) {}
    fn player_enabled(&self, _player: Uuid) -> bool {
        true
    }
    fn set_preview(&self, _player: Uuid, _on: bool) {}
    fn setting(&self, _layer: Layer, _key: &str) -> Option<String> {
        None
    }
    fn set_setting(&self, _layer: Layer, key: &str, _value: &str) -> Result<String, SettingError> {
        Err(SettingError::UnknownKey(key.to_owned()))
    }
    fn set_allow_client_groups(&self, _on: bool) {}
    fn set_enchant_max_level(&self, _level: u32) -> Result<(), String> {
        Ok(())
    }
    fn blocks(&self) -> Vec<String> {
        Vec::new()
    }
    fn add_block(&self, _spec: &str) -> Result<(), String> {
        Ok(())
    }
    fn remove_block(&self, _spec: &str) -> Result<(), String> {
        Ok(())
    }
    fn groups(&self) -> Vec<Group> {
        Vec::new()
    }
    fn group(&self, _name: &str) -> Option<Group> {
        None
    }
    fn create_group(&self, _name: &str, _blocks: &[String]) -> Result<(), String> {
        Ok(())
    }
    fn delete_group(&self, _name: &str) -> Result<(), String> {
        Ok(())
    }
    fn group_add(&self, _name: &str, _list: GroupList, _spec: &str) -> Result<(), String> {
        Ok(())
    }
    fn group_remove(&self, _name: &str, _list: GroupList, _spec: &str) -> Result<(), String> {
        Ok(())
    }
    fn group_override(
        &self,
        _name: &str,
        key: &str,
        _value: Option<&str>,
    ) -> Result<(), SettingError> {
        Err(SettingError::UnknownKey(key.to_owned()))
    }
    fn presets(&self) -> Vec<Preset> {
        presets::presets()
    }
    fn apply_preset(&self, name: &str) -> Result<Vec<String>, String> {
        Err(name.to_owned())
    }
    fn enchant_give(&self, _player: Uuid, _level: u32) -> Result<(), String> {
        Ok(())
    }
    fn enchant_remove(&self, _player: Uuid) -> Result<(), String> {
        Ok(())
    }
    fn explain(&self, _block: &str, _tool: Option<&str>) -> Option<Resolved> {
        None
    }
    fn suggest_blocks(&self) -> Vec<String> {
        Vec::new()
    }
    fn suggest_items(&self) -> Vec<String> {
        Vec::new()
    }
    fn language(&self) -> String {
        "en".to_owned()
    }
}
