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
    /// Whether the block drops only with the correct tool (`requiresCorrectToolForDrops`, of its
    /// default state). Unknown blocks: false.
    fn block_requires_tool(&self, _block: &str) -> bool {
        false
    }
}

/// Normalises an id or tag name: trims, lower-cases and adds the `minecraft:` namespace when
/// none is given (`" Stone "` becomes `minecraft:stone`). An empty input stays empty.
#[must_use]
pub fn normalize_id(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s.contains(':') {
        s
    } else {
        format!("minecraft:{s}")
    }
}

/// Normalises a block or tool spec: `#tag` keeps its `#` (and the tag name is normalised like an
/// id), plain ids are normalised by [`normalize_id`]. Whitespace after `#` is tolerated. Returns
/// an empty string for blank specs and for a lone `#`.
#[must_use]
pub fn normalize_spec(raw: &str) -> String {
    let s = raw.trim();
    match s.strip_prefix('#') {
        Some(tag) => {
            let tag = normalize_id(tag);
            if tag.is_empty() {
                tag
            } else {
                format!("#{tag}")
            }
        }
        None => normalize_id(s),
    }
}

/// An in-memory registry for tests.
#[derive(Clone, Debug, Default)]
pub struct FakeRegistry {
    pub blocks: BTreeSet<String>,
    pub items: BTreeSet<String>,
    pub block_tag_map: BTreeMap<String, BTreeSet<String>>,
    pub item_tag_map: BTreeMap<String, BTreeSet<String>>,
    /// Blocks that drop only with the correct tool.
    pub requires_tool: BTreeSet<String>,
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

impl FakeRegistry {
    /// Marks blocks as "drops only with the correct tool" (also registering them as blocks).
    #[must_use]
    pub fn with_requires_tool(mut self, blocks: &[&str]) -> Self {
        for b in blocks {
            self.blocks.insert((*b).to_owned());
            self.requires_tool.insert((*b).to_owned());
        }
        self
    }

    /// Adds a block id (builder style).
    #[must_use]
    pub fn with_block(mut self, id: &str) -> Self {
        self.blocks.insert(id.to_owned());
        self
    }

    /// Adds an item id (builder style).
    #[must_use]
    pub fn with_item(mut self, id: &str) -> Self {
        self.items.insert(id.to_owned());
        self
    }

    /// Adds `members` to the block tag `tag` (no `#`), also registering them as blocks.
    #[must_use]
    pub fn with_block_tag(mut self, tag: &str, members: &[&str]) -> Self {
        let set = self.block_tag_map.entry(tag.to_owned()).or_default();
        for m in members {
            set.insert((*m).to_owned());
            self.blocks.insert((*m).to_owned());
        }
        self
    }

    /// Adds `members` to the item tag `tag` (no `#`), also registering them as items.
    #[must_use]
    pub fn with_item_tag(mut self, tag: &str, members: &[&str]) -> Self {
        let set = self.item_tag_map.entry(tag.to_owned()).or_default();
        for m in members {
            set.insert((*m).to_owned());
            self.items.insert((*m).to_owned());
        }
        self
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
    fn block_requires_tool(&self, block: &str) -> bool {
        self.requires_tool.contains(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_ids_and_specs() {
        assert_eq!(normalize_id("stone"), "minecraft:stone");
        assert_eq!(normalize_id("  Minecraft:Stone "), "minecraft:stone");
        assert_eq!(normalize_id("mod:Ore"), "mod:ore");
        assert_eq!(normalize_id("   "), "");
        assert_eq!(normalize_spec("#logs"), "#minecraft:logs");
        assert_eq!(normalize_spec(" # Minecraft:Logs "), "#minecraft:logs");
        assert_eq!(normalize_spec("#"), "");
        assert_eq!(normalize_spec("# "), "");
        assert_eq!(normalize_spec(""), "");
        assert_eq!(normalize_spec("Coal_Ore"), "minecraft:coal_ore");
        // idempotent
        for s in ["#logs", "stone", "a:b", " X ", "#a:B"] {
            let n = normalize_spec(s);
            assert_eq!(normalize_spec(&n), n);
        }
    }

    #[test]
    fn builders_register_members() {
        let r = FakeRegistry::default()
            .with_block("minecraft:dirt")
            .with_item("minecraft:iron_hoe")
            .with_block_tag(
                "minecraft:soil",
                &["minecraft:dirt", "minecraft:grass_block"],
            )
            .with_item_tag(
                "minecraft:hoes",
                &["minecraft:iron_hoe", "minecraft:stone_hoe"],
            );
        assert!(r.is_block("minecraft:grass_block"));
        assert!(r.block_in_tag("minecraft:soil", "minecraft:dirt"));
        assert!(r.is_item("minecraft:stone_hoe"));
        assert!(r.item_in_tag("minecraft:hoes", "minecraft:stone_hoe"));
        assert!(!r.item_in_tag("minecraft:hoes", "minecraft:dirt"));
        assert_eq!(r.block_tags(), vec!["minecraft:soil".to_owned()]);
        assert_eq!(r.item_tags(), vec!["minecraft:hoes".to_owned()]);
        assert_eq!(r.block_ids().len(), 2);
        assert_eq!(r.item_ids().len(), 2);
    }

    #[test]
    fn sample_answers_tags() {
        let r = FakeRegistry::sample();
        assert!(r.block_in_tag("minecraft:logs", "minecraft:oak_log"));
        assert!(!r.block_in_tag("minecraft:logs", "minecraft:stone"));
        assert!(r.is_item("minecraft:iron_axe"));
    }
}
