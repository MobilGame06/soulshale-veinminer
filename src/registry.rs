//! Block and item registries and tags, behind a trait so the rules can be tested without a server.
//!
//! Ids are full (`minecraft:stone`); tags are given WITHOUT the leading `#`.

use std::collections::{BTreeMap, BTreeSet};

/// What the plugin needs to know about the game's registries.
pub trait Registry {
    /// Whether `id` is a registered block.
    fn is_block(&self, id: &str) -> bool;
    /// Whether `id` is a registered item.
    fn is_item(&self, id: &str) -> bool;
    /// Whether `block` is in the block tag `tag` (no `#`).
    fn block_in_tag(&self, tag: &str, block: &str) -> bool;
    /// Whether `item` is in the item tag `tag` (no `#`).
    fn item_in_tag(&self, tag: &str, item: &str) -> bool;
    /// All block ids (for suggestions).
    fn block_ids(&self) -> Vec<String>;
    /// All item ids.
    fn item_ids(&self) -> Vec<String>;
    /// All block tag names (no `#`).
    fn block_tags(&self) -> Vec<String>;
    /// All item tag names (no `#`).
    fn item_tags(&self) -> Vec<String>;
}

/// An in-memory registry for tests.
#[derive(Clone, Debug, Default)]
pub struct FakeRegistry {
    pub blocks: BTreeSet<String>,
    pub items: BTreeSet<String>,
    pub block_tag_map: BTreeMap<String, BTreeSet<String>>,
    pub item_tag_map: BTreeMap<String, BTreeSet<String>>,
}

impl FakeRegistry {
    /// A small registry: a few ores, logs, tools and the tags `minecraft:logs`,
    /// `minecraft:pickaxes`, `minecraft:axes`.
    #[must_use]
    pub fn sample() -> Self {
        let mut r = Self::default();
        for b in [
            "minecraft:stone",
            "minecraft:coal_ore",
            "minecraft:iron_ore",
            "minecraft:oak_log",
            "minecraft:birch_log",
            "minecraft:sand",
            "minecraft:gravel",
        ] {
            r.blocks.insert(b.to_owned());
        }
        for i in [
            "minecraft:wooden_pickaxe",
            "minecraft:iron_pickaxe",
            "minecraft:iron_axe",
            "minecraft:iron_shovel",
        ] {
            r.items.insert(i.to_owned());
        }
        r.block_tag_map.insert(
            "minecraft:logs".to_owned(),
            ["minecraft:oak_log", "minecraft:birch_log"]
                .map(str::to_owned)
                .into(),
        );
        r.item_tag_map.insert(
            "minecraft:pickaxes".to_owned(),
            ["minecraft:wooden_pickaxe", "minecraft:iron_pickaxe"]
                .map(str::to_owned)
                .into(),
        );
        r.item_tag_map.insert(
            "minecraft:axes".to_owned(),
            ["minecraft:iron_axe"].map(str::to_owned).into(),
        );
        r
    }
}

impl Registry for FakeRegistry {
    fn is_block(&self, id: &str) -> bool {
        self.blocks.contains(id)
    }
    fn is_item(&self, id: &str) -> bool {
        self.items.contains(id)
    }
    fn block_in_tag(&self, tag: &str, block: &str) -> bool {
        self.block_tag_map
            .get(tag)
            .is_some_and(|s| s.contains(block))
    }
    fn item_in_tag(&self, tag: &str, item: &str) -> bool {
        self.item_tag_map.get(tag).is_some_and(|s| s.contains(item))
    }
    fn block_ids(&self) -> Vec<String> {
        self.blocks.iter().cloned().collect()
    }
    fn item_ids(&self) -> Vec<String> {
        self.items.iter().cloned().collect()
    }
    fn block_tags(&self) -> Vec<String> {
        self.block_tag_map.keys().cloned().collect()
    }
    fn item_tags(&self) -> Vec<String> {
        self.item_tag_map.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_answers_tags() {
        let r = FakeRegistry::sample();
        assert!(r.block_in_tag("minecraft:logs", "minecraft:oak_log"));
        assert!(!r.block_in_tag("minecraft:logs", "minecraft:stone"));
        assert!(r.is_item("minecraft:iron_axe"));
    }
}
