//! Soulshale Veinminer: break a whole vein at once.
//!
//! Pure logic (unit tested, no server): [`model`], [`registry`], [`rules`], [`vein`], [`engine`],
//! [`presets`], [`preview`], [`enchant`], [`store`], [`lang`], [`decide`], [`placeholders`]. Server wiring:
//! [`host`], [`plugin`], [`wiring`], [`commands`], [`control`].

#![forbid(unsafe_code)]

pub mod commands;
pub mod control;
pub mod decide;
pub mod enchant;
pub mod engine;
pub mod host;
pub mod lang;
pub mod model;
pub mod placeholders;
pub mod plugin;
pub mod presets;
pub mod preview;
pub mod registry;
pub mod rules;
pub mod store;
pub mod vein;
pub mod wiring;

use std::path::Path;
use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, ConcurrentPlugin, data_dir};

use crate::host::SdkRegistry;
use crate::model::Config;
use crate::plugin::{Veinminer, plugin_config_or_default, read_config_text};
use crate::wiring::SdkEffects;

/// The preset a first start writes into `default_groups.json`.
pub const FIRST_START_PRESET: &str = "ores";

/// Permission nodes and their defaults.
pub const PERMISSIONS: [(&str, PermissionDefault); 12] = [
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
    ("soulshale-veinminer.debug", PermissionDefault::Op),
];

/// Loads `settings.json` and `default_groups.json` and writes the defaults of a missing file
/// (first start), so admins find them to edit. When `default_groups.json` does not exist yet it
/// starts with the `ores` preset (the original mod is preconfigured for ores and pickaxes); an
/// existing file is never changed. Returns the config and the notes to log.
#[must_use]
pub fn load_runtime_config(dir: &Path) -> (Config, Vec<String>) {
    let groups_existed = store::path_of(dir, store::GROUPS_FILE).exists();
    let mut loaded = store::load(dir);
    if !groups_existed && let Err(e) = presets::apply(&mut loaded.config, FIRST_START_PRESET) {
        loaded
            .notes
            .push(format!("could not add the `{e}` preset on the first start"));
    }
    let mut notes = loaded.notes;
    let missing = !store::path_of(dir, store::SETTINGS_FILE).exists()
        || !store::path_of(dir, store::GROUPS_FILE).exists();
    if missing && let Err(e) = store::save(dir, &loaded.config) {
        notes.push(format!("could not write the default files: {e}"));
    }
    (loaded.config, notes)
}

impl ConcurrentPlugin for Veinminer {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        // Writes the default config.toml when it does not exist yet. A file the host refuses must
        // not stop the plugin: it runs on the built-in default until the file is fixed
        // (`/veinminer reload` reads it again).
        if let Err(error) = load.config(model::DEFAULT_CONFIG) {
            soulshale_plugin::warn!(
                "config.toml was refused by the server ({error}); using the built-in default"
            );
        }
        let dir = data_dir().ok();
        let (plugin_config, config_notes) = match &dir {
            Some(d) => plugin_config_or_default(read_config_text(d)),
            None => plugin_config_or_default(Err("config.toml: no data folder".to_owned())),
        };
        let (config, store_notes) = match &dir {
            Some(d) => load_runtime_config(d),
            None => (
                Config::default(),
                vec!["no data folder: settings are not saved".to_owned()],
            ),
        };
        for note in config_notes.iter().chain(&store_notes) {
            soulshale_plugin::warn!("{note}");
        }
        for (node, default) in PERMISSIONS {
            load.permission(node, default)?;
        }
        let registry = SdkRegistry::new();
        let effects = Arc::new(SdkEffects::default());
        let vm = Veinminer::build(
            config,
            plugin_config,
            Arc::new(registry.clone()),
            effects.clone(),
            dir.clone(),
        );
        effects.attach(&vm);
        if let Some(d) = &dir {
            let (toggles, notes) = store::load_players(d);
            for note in notes {
                soulshale_plugin::warn!("{note}");
            }
            vm.load_toggles(toggles);
        }
        commands::register(load)?;
        wiring::register(load, &vm, &registry)?;
        Ok(vm)
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        wiring::enable(self)
    }

    fn disable(&self, ctx: &Ctx<'_>) -> Result<()> {
        wiring::disable(self, ctx);
        Ok(())
    }
}

soulshale_plugin::export_plugin!(concurrent Veinminer);

#[cfg(test)]
mod review_tests;

#[cfg(test)]
mod edge_a_tests;

#[cfg(test)]
mod edge_b_tests;

#[cfg(test)]
mod edge_c_tests;

#[cfg(test)]
mod edge_d_tests;

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn permission_nodes_are_unique_and_prefixed() {
        let mut seen = std::collections::HashSet::new();
        for (node, _) in PERMISSIONS {
            assert!(node.starts_with("soulshale-veinminer."), "{node}");
            assert!(seen.insert(node), "duplicate {node}");
        }
    }

    #[test]
    fn every_node_the_code_uses_is_declared() {
        let declared: Vec<&str> = PERMISSIONS.iter().map(|(n, _)| *n).collect();
        for sub in [
            "use", "blocks", "groups", "toggle", "settings", "info", "reload", "preview", "player",
            "enchant", "debug",
        ] {
            let node = format!("{}.{sub}", commands::PREFIX);
            assert!(declared.contains(&node.as_str()), "{node}");
        }
        assert!(declared.contains(&engine::PERM_BYPASS_COOLDOWN));
    }

    #[test]
    fn who_gets_what_by_default() {
        let get = |n: &str| PERMISSIONS.iter().find(|(k, _)| *k == n).map(|(_, d)| *d);
        assert!(matches!(
            get("soulshale-veinminer.use"),
            Some(PermissionDefault::True)
        ));
        assert!(matches!(
            get("soulshale-veinminer.reload"),
            Some(PermissionDefault::Op)
        ));
        assert!(matches!(
            get("soulshale-veinminer.bypass_cooldown"),
            Some(PermissionDefault::Op)
        ));
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("vm-lib-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn first_start_writes_the_default_files() {
        let dir = scratch("first");
        let (config, notes) = load_runtime_config(&dir);
        assert_eq!(config.settings, Config::default().settings);
        assert!(notes.is_empty(), "{notes:?}");
        assert!(dir.join(store::SETTINGS_FILE).exists());
        assert!(dir.join(store::GROUPS_FILE).exists());
        // A second start reads them back unchanged.
        let (again, notes) = load_runtime_config(&dir);
        assert_eq!(again, config);
        assert!(notes.is_empty());
    }

    #[test]
    fn existing_files_are_not_overwritten() {
        let dir = scratch("keep");
        let mut c = Config::default();
        c.blocks = vec!["minecraft:stone".into()];
        store::save(&dir, &c).unwrap();
        let before = std::fs::read_to_string(dir.join(store::SETTINGS_FILE)).unwrap();
        let (loaded, _) = load_runtime_config(&dir);
        assert_eq!(loaded.blocks, c.blocks);
        assert_eq!(
            std::fs::read_to_string(dir.join(store::SETTINGS_FILE)).unwrap(),
            before
        );
    }

    #[test]
    fn a_missing_data_folder_does_not_panic() {
        let dir = scratch("gone").join("not").join("there");
        let (config, notes) = load_runtime_config(&dir);
        assert_eq!(config.settings, Config::default().settings);
        let _ = notes; // whether the store creates the folders is its business
    }
}
