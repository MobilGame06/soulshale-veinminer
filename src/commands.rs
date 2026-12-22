//! The `/veinminer` command tree (alias `/vm`).
//!
//! # Permission nodes
//!
//! `soulshale-veinminer.<sub>` where `<sub>` is `blocks`, `groups` (also `presets`), `toggle`,
//! `settings` (also `enchant maxLevel` and `settings client`), `info`, `reload`, `preview`,
//! `player`, `enchant` (give/remove). `soulshale-veinminer.use` gates veining when
//! `permissionRestricted` is on. Operators have everything.
//!
//! Tree (`[x]` optional):
//!
//! ```text
//! veinminer blocks [add <block> | remove <block> | list]
//! veinminer groups create <name> [blocks...] | delete <name> | list | info <name>
//! veinminer groups edit <name> add-block|remove-block <block> | add-tool|remove-tool <tool>
//! veinminer groups edit <name> override <setting> <value> | unset
//! veinminer toggle | info | reload | presets [name]
//! veinminer settings <key> [value]
//! veinminer settings client override <setting> [value] | client allowClientGroups <bool>
//! veinminer enchant maxLevel <n> | give <player> [level] | remove <player>
//! veinminer player <on|off> | preview <on|off>
//! ```
//!
//! All handlers go through [`handle`]; the tree itself is complete so that tab completion and
//! permissions can be tested now.

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Invocation, Load};

use crate::control::Control;

pub const ROOTS: &[&str] = &["veinminer", "vm"];
pub const PREFIX: &str = "soulshale-veinminer";

/// The leaf a command line ended on. `handle` dispatches on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Help,
    BlocksList,
    BlocksAdd,
    BlocksRemove,
    GroupsCreate,
    GroupsDelete,
    GroupsList,
    GroupsInfo,
    GroupsAddBlock,
    GroupsRemoveBlock,
    GroupsAddTool,
    GroupsRemoveTool,
    GroupsOverride,
    GroupsUnset,
    Toggle,
    Info,
    Reload,
    Presets,
    PresetApply,
    SettingGet,
    SettingSet,
    ClientOverrideGet,
    ClientOverrideSet,
    ClientAllowGroups,
    EnchantMaxLevel,
    EnchantGive,
    EnchantRemove,
    PlayerToggle,
    PreviewToggle,
}

type Cmd<T> = Command<T, Concurrent>;

/// Runs one action. TODO(commands.rs): read the arguments from `inv` (`inv.string("name")`,
/// `inv.int`, `inv.bool`, `inv.players`), call `t`, reply with `lang::msg`, return 1 on success
/// and 0 on a refused input.
///
/// # Errors
/// Host errors while replying.
pub fn handle<T: Control>(t: &T, inv: &Invocation<'_>, action: Action) -> Result<i32> {
    let _ = (t, inv, action);
    Ok(1)
}

fn sub<T: Control>(name: &str, node: &str) -> Cmd<T> {
    Cmd::<T>::literal(name).requires(&format!("{PREFIX}.{node}"))
}

fn leaf<T: Control>(cmd: Cmd<T>, action: Action) -> Cmd<T> {
    cmd.executes(move |t, _, inv| handle(t, inv, action))
}

fn arg<T: Control>(name: &str, ty: ArgType) -> Cmd<T> {
    Cmd::<T>::argument(name, ty)
}

fn block_arg<T: Control>() -> Cmd<T> {
    // BlockPredicate accepts ids and `#tags` as typed (host-sdk.md section 7).
    arg::<T>("block", ArgType::BlockPredicate)
        .suggests(|t, _, req| Ok(filter(req.remaining(), t.suggest_blocks())))
}

fn tool_arg<T: Control>() -> Cmd<T> {
    arg::<T>("tool", ArgType::ItemPredicate)
        .suggests(|t, _, req| Ok(filter(req.remaining(), t.suggest_items())))
}

fn group_arg<T: Control>() -> Cmd<T> {
    arg::<T>("name", ArgType::Word)
        .suggests(|t, _, req| Ok(filter(req.remaining(), t.group_names())))
}

fn setting_arg<T: Control>(keys: &'static [&'static str]) -> Cmd<T> {
    arg::<T>("setting", ArgType::Word).suggests(move |_, _, req| {
        Ok(filter(
            req.remaining(),
            keys.iter().map(|k| (*k).to_owned()).collect(),
        ))
    })
}

fn on_off<T: Control>(action: Action) -> Cmd<T> {
    leaf(arg("state", ArgType::Bool), action)
}

/// Keeps the entries that start with `typed` (case-insensitive).
#[must_use]
pub fn filter(typed: &str, all: Vec<String>) -> Vec<String> {
    let t = typed.to_ascii_lowercase();
    all.into_iter()
        .filter(|s| s.to_ascii_lowercase().starts_with(&t))
        .collect()
}

fn root<T: Control>(name: &str) -> Cmd<T> {
    use crate::model::{OVERRIDABLE_KEYS, SETTING_KEYS};
    let blocks = leaf(sub("blocks", "blocks"), Action::BlocksList)
        .then(leaf(sub("list", "blocks"), Action::BlocksList))
        .then(sub("add", "blocks").then(leaf(block_arg(), Action::BlocksAdd)))
        .then(sub("remove", "blocks").then(leaf(block_arg(), Action::BlocksRemove)));
    let edit = sub("edit", "groups").then(
        group_arg()
            .then(sub("add-block", "groups").then(leaf(block_arg(), Action::GroupsAddBlock)))
            .then(sub("remove-block", "groups").then(leaf(block_arg(), Action::GroupsRemoveBlock)))
            .then(sub("add-tool", "groups").then(leaf(tool_arg(), Action::GroupsAddTool)))
            .then(sub("remove-tool", "groups").then(leaf(tool_arg(), Action::GroupsRemoveTool)))
            .then(
                sub("override", "groups").then(
                    setting_arg(OVERRIDABLE_KEYS)
                        .then(leaf(sub("unset", "groups"), Action::GroupsUnset))
                        .then(leaf(arg("value", ArgType::Word), Action::GroupsOverride)),
                ),
            ),
    );
    let groups = sub("groups", "groups")
        .then(leaf(sub("list", "groups"), Action::GroupsList))
        .then(sub("info", "groups").then(leaf(group_arg(), Action::GroupsInfo)))
        .then(sub("delete", "groups").then(leaf(group_arg(), Action::GroupsDelete)))
        .then(sub("create", "groups").then(leaf(
            arg("name", ArgType::Word).then(leaf(
                arg("blocks", ArgType::GreedyString),
                Action::GroupsCreate,
            )),
            Action::GroupsCreate,
        )))
        .then(edit);
    let client = sub("client", "settings")
        .then(
            sub("override", "settings").then(leaf(
                setting_arg(OVERRIDABLE_KEYS)
                    .then(leaf(arg("value", ArgType::Word), Action::ClientOverrideSet)),
                Action::ClientOverrideGet,
            )),
        )
        .then(sub("allowClientGroups", "settings").then(on_off(Action::ClientAllowGroups)));
    let settings = sub("settings", "settings").then(client).then(leaf(
        setting_arg(SETTING_KEYS).then(leaf(arg("value", ArgType::Word), Action::SettingSet)),
        Action::SettingGet,
    ));
    let enchant = sub("enchant", "enchant")
        .then(sub("maxLevel", "settings").then(leaf(
            arg(
                "level",
                ArgType::Integer {
                    min: Some(1),
                    max: Some(255),
                },
            ),
            Action::EnchantMaxLevel,
        )))
        .then(sub("give", "enchant").then(leaf(
            arg("player", ArgType::Player).then(leaf(
                arg(
                    "level",
                    ArgType::Integer {
                        min: Some(1),
                        max: Some(255),
                    },
                ),
                Action::EnchantGive,
            )),
            Action::EnchantGive,
        )))
        .then(
            sub("remove", "enchant")
                .then(leaf(arg("player", ArgType::Player), Action::EnchantRemove)),
        );
    Cmd::<T>::literal(name)
        .requires(&format!("{PREFIX}.use"))
        .executes(|t, _, inv| handle(t, inv, Action::Help))
        .then(blocks)
        .then(groups)
        .then(leaf(sub("toggle", "toggle"), Action::Toggle))
        .then(settings)
        .then(
            leaf(sub("presets", "groups"), Action::Presets)
                .then(leaf(arg("name", ArgType::Word), Action::PresetApply)),
        )
        .then(enchant)
        .then(leaf(sub("info", "info"), Action::Info))
        .then(leaf(sub("reload", "reload"), Action::Reload))
        .then(sub("player", "player").then(on_off(Action::PlayerToggle)))
        .then(sub("preview", "preview").then(on_off(Action::PreviewToggle)))
}

/// Registers `/veinminer` and `/vm`.
///
/// # Errors
/// When the host refuses a command.
pub fn register<T: Control>(load: &mut Load<T, Concurrent>) -> Result<()> {
    for name in ROOTS {
        load.command(root::<T>(name))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_is_a_case_insensitive_prefix_match() {
        let all = vec!["minecraft:stone".to_owned(), "Other".to_owned()];
        assert_eq!(filter("MINE", all), vec!["minecraft:stone".to_owned()]);
    }
}
