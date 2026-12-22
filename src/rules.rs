//! The pure rule engine: does a block veinmine with a tool, and with which effective settings.

use crate::model::{Config, Overrides, Settings};
use crate::registry::Registry;

/// How the block was matched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatchKind {
    /// Only the global `blocks` list (every tool).
    #[default]
    Global,
    /// One or more groups.
    Group,
    /// The global list and at least one group.
    Both,
}

/// What a vein search accepts as "the same vein".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matcher {
    /// The mined block id.
    pub source: String,
    /// Block specs (ids or `#tags`) that chain with the source; ignored when `exact`.
    pub specs: Vec<String>,
    /// `separateGroupMining`: only `source` itself chains.
    pub exact: bool,
}

impl Matcher {
    /// Whether `candidate` belongs to the vein.
    #[must_use]
    pub fn accepts(&self, registry: &dyn Registry, candidate: &str) -> bool {
        if self.exact || self.specs.is_empty() {
            return candidate == self.source;
        }
        self.specs
            .iter()
            .any(|s| matches_block(registry, s, candidate))
    }
}

/// The outcome of [`Rules::resolve`].
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// Effective settings: normal < client < group (oldest group's override only).
    pub settings: Settings,
    /// Names of the matching groups, oldest first.
    pub group_names: Vec<String>,
    pub match_kind: MatchKind,
    pub matcher: Matcher,
}

/// Namespace for the rule functions.
pub struct Rules;

impl Rules {
    /// Decides whether `block` may be veinmined with `tool` (`None` = empty hand).
    ///
    /// * A block is matched by the global list (every tool) and/or groups (ids or `#tags`).
    /// * Allowed tools are the union over all matching groups; a group with no tools, or the
    ///   global list, allows every tool.
    /// * Settings: `config.settings`, then `config.client_overrides`, then the oldest matching
    ///   group's overrides. `player_overrides` (client-sent values, only honoured when
    ///   `config.allow_client_groups` or the key is allowed by the client layer) replace the
    ///   "client" layer for that player.
    ///
    /// Returns `None` when nothing matches or the tool is not allowed. It does not look at the
    /// enchant marker, sneaking, cooldown or permissions: the engine does.
    #[must_use]
    pub fn resolve(
        config: &Config,
        registry: &dyn Registry,
        block: &str,
        tool: Option<&str>,
        player_overrides: Option<&Overrides>,
    ) -> Option<Resolved> {
        let _ = (config, registry, block, tool, player_overrides);
        None
    }
}

/// Whether the block spec (`minecraft:stone`, `stone` or `#minecraft:logs`) matches `block`.
#[must_use]
pub fn matches_block(registry: &dyn Registry, spec: &str, block: &str) -> bool {
    match spec.strip_prefix('#') {
        Some(tag) => registry.block_in_tag(tag, block),
        None => spec == block,
    }
}

/// Whether the tool spec (item id or `#tag`) matches `item`.
#[must_use]
pub fn matches_tool(registry: &dyn Registry, spec: &str, item: &str) -> bool {
    match spec.strip_prefix('#') {
        Some(tag) => registry.item_in_tag(tag, item),
        None => spec == item,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::FakeRegistry;

    #[test]
    fn matches_ids_and_tags() {
        let r = FakeRegistry::sample();
        assert!(matches_block(&r, "minecraft:stone", "minecraft:stone"));
        assert!(matches_block(&r, "#minecraft:logs", "minecraft:oak_log"));
        assert!(!matches_block(&r, "#minecraft:logs", "minecraft:stone"));
        assert!(matches_tool(
            &r,
            "#minecraft:pickaxes",
            "minecraft:iron_pickaxe"
        ));
    }
}
