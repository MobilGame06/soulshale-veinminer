//! The pure rule engine: does a block veinmine with a tool, and with which effective settings.
//!
//! Boundary: the rules only decide *match* and *effective settings*. Whether the held tool is
//! the "correct" tool for the block (`needCorrectTool`), the enchant marker, sneaking, cooldown
//! and permissions are decided by the engine. "Wrong tool" here only means: the tool is not in
//! the allowed set of any matching group (and the block is not in the global list).
//!
//! Normalisation: ids and tags are trimmed and compared case-insensitively; a missing namespace
//! means `minecraft:` (`stone` is `minecraft:stone`, `#logs` is `#minecraft:logs`). Blank specs
//! are ignored.

use crate::model::{Config, Group, Overrides, Settings};
use crate::registry::{Registry, normalize_id, normalize_spec};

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
    ///
    /// * The source id itself always chains with itself (case/namespace-insensitive).
    /// * `exact` (`separateGroupMining`) or no specs (matched only by the global list): nothing
    ///   else chains. The global `blocks` list never merges its entries: each block there chains
    ///   with itself only.
    /// * Otherwise `specs` holds the block specs of every matched group (union, no matter which
    ///   group), so a candidate chains when ANY matched group contains it. Mining `coal_ore`
    ///   also takes `deepslate_coal_ore` only when a group containing `coal_ore` (and so
    ///   matched) also contains `deepslate_coal_ore` (directly or through a tag).
    #[must_use]
    pub fn accepts(&self, registry: &dyn Registry, candidate: &str) -> bool {
        let candidate = normalize_id(candidate);
        if candidate.is_empty() {
            return false;
        }
        if candidate == normalize_id(&self.source) {
            return true;
        }
        if self.exact {
            return false;
        }
        self.specs
            .iter()
            .any(|s| matches_block(registry, s, &candidate))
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
        // `config.enabled` is checked by the engine, not here.
        let block = normalize_id(block);
        if block.is_empty() {
            return None;
        }
        let tool = tool.map(normalize_id).filter(|t| !t.is_empty());

        let in_global = config
            .blocks
            .iter()
            .any(|s| matches_block(registry, s, &block));

        // Matching groups, oldest first; equal `created` keeps file order (stable sort).
        let mut groups: Vec<&Group> = config
            .groups
            .iter()
            .filter(|g| group_matches(registry, g, &block, tool.as_deref()))
            .collect();
        groups.sort_by_key(|g| g.created);

        if !in_global && groups.is_empty() {
            return None;
        }

        let mut settings = config.settings.clone();
        let client = match player_overrides {
            Some(p) if config.allow_client_groups => p,
            _ => &config.client_overrides,
        };
        apply_overrides(client, &mut settings);
        if let Some(oldest) = groups.first() {
            apply_overrides(&oldest.overrides, &mut settings);
        }

        let match_kind = match (in_global, groups.is_empty()) {
            (true, true) => MatchKind::Global,
            (false, _) => MatchKind::Group,
            (true, false) => MatchKind::Both,
        };
        let mut specs: Vec<String> = Vec::new();
        for g in &groups {
            for s in &g.blocks {
                let s = normalize_spec(s);
                if !s.is_empty() && !specs.contains(&s) {
                    specs.push(s);
                }
            }
        }
        let exact = settings.separate_group_mining;
        Some(Resolved {
            settings,
            group_names: groups.iter().map(|g| g.name.clone()).collect(),
            match_kind,
            matcher: Matcher {
                source: block,
                specs,
                exact,
            },
        })
    }
}

/// A group matches when it contains the block and allows the tool (no tools = every tool).
fn group_matches(registry: &dyn Registry, group: &Group, block: &str, tool: Option<&str>) -> bool {
    if !group
        .blocks
        .iter()
        .any(|s| matches_block(registry, s, block))
    {
        return false;
    }
    let mut specs = group.tools.iter().filter(|s| !normalize_spec(s).is_empty());
    match specs.next() {
        // A group whose tool list only holds blank entries counts as tool-less.
        None => true,
        Some(first) => tool.is_some_and(|t| {
            std::iter::once(first)
                .chain(specs)
                .any(|s| matches_tool(registry, s, t))
        }),
    }
}

/// Writes every `Some` field of `o` over `s` (kept local so the rules do not depend on the
/// model's helper).
fn apply_overrides(o: &Overrides, s: &mut Settings) {
    if let Some(v) = o.must_sneak {
        s.must_sneak = v;
    }
    if let Some(v) = o.cooldown {
        s.cooldown = v;
    }
    if let Some(v) = o.delay {
        s.delay = v;
    }
    if let Some(v) = o.max_chain {
        s.max_chain = v;
    }
    if let Some(v) = o.need_correct_tool {
        s.need_correct_tool = v;
    }
    if let Some(v) = o.search_radius {
        s.search_radius = v;
    }
    if let Some(v) = o.permission_restricted {
        s.permission_restricted = v;
    }
    if let Some(v) = o.merge_item_drops {
        s.merge_item_drops = v;
    }
    if let Some(v) = o.durability_decrease {
        s.durability_decrease = v;
    }
    if let Some(v) = o.mining_speed_modifier {
        s.mining_speed_modifier = v;
    }
    if let Some(v) = o.hunger_per_block {
        s.hunger_per_block = v;
    }
    if let Some(v) = o.separate_group_mining {
        s.separate_group_mining = v;
    }
    if let Some(v) = o.min_enchant_level {
        s.min_enchant_level = v;
    }
}

/// Whether the block spec (`minecraft:stone`, `stone` or `#minecraft:logs`) matches `block`.
/// Both sides are normalised (trim, case, `minecraft:` namespace); blank specs never match.
#[must_use]
pub fn matches_block(registry: &dyn Registry, spec: &str, block: &str) -> bool {
    let spec = normalize_spec(spec);
    let block = normalize_id(block);
    match spec.strip_prefix('#') {
        Some(tag) => registry.block_in_tag(tag, &block),
        None => !spec.is_empty() && spec == block,
    }
}

/// Whether the tool spec (item id or `#tag`) matches `item`; normalised like [`matches_block`].
#[must_use]
pub fn matches_tool(registry: &dyn Registry, spec: &str, item: &str) -> bool {
    let spec = normalize_spec(spec);
    let item = normalize_id(item);
    match spec.strip_prefix('#') {
        Some(tag) => registry.item_in_tag(tag, &item),
        None => !spec.is_empty() && spec == item,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::MustSneak;
    use crate::registry::FakeRegistry;

    fn reg() -> FakeRegistry {
        FakeRegistry::sample()
            .with_block("minecraft:deepslate_coal_ore")
            .with_block("minecraft:diamond_ore")
    }

    fn group(name: &str, blocks: &[&str], tools: &[&str], created: u64) -> Group {
        Group {
            name: name.to_owned(),
            blocks: blocks.iter().map(|s| (*s).to_owned()).collect(),
            tools: tools.iter().map(|s| (*s).to_owned()).collect(),
            overrides: Overrides::default(),
            created,
        }
    }

    fn cfg(blocks: &[&str], groups: Vec<Group>) -> Config {
        Config {
            blocks: blocks.iter().map(|s| (*s).to_owned()).collect(),
            groups,
            ..Config::default()
        }
    }

    fn resolve(c: &Config, block: &str, tool: Option<&str>) -> Option<Resolved> {
        Rules::resolve(c, &reg(), block, tool, None)
    }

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

    #[test]
    fn matching_is_normalised() {
        let r = FakeRegistry::sample();
        assert!(matches_block(&r, "stone", "minecraft:stone"));
        assert!(matches_block(&r, " STONE ", "Minecraft:Stone"));
        assert!(matches_block(&r, "minecraft:stone", "stone"));
        assert!(matches_block(&r, "#logs", "oak_log"));
        assert!(matches_block(&r, "# Minecraft:LOGS", "MINECRAFT:OAK_LOG"));
        assert!(matches_tool(&r, "#pickaxes", "iron_pickaxe"));
        assert!(matches_tool(&r, "IRON_AXE", "minecraft:iron_axe"));
        assert!(!matches_block(&r, "", ""));
        assert!(!matches_block(&r, "  ", "  "));
        assert!(!matches_block(&r, "#", "minecraft:stone"));
        assert!(!matches_block(&r, "#unknown_tag", "minecraft:stone"));
        assert!(!matches_block(&r, "other:stone", "minecraft:stone"));
        assert!(!matches_tool(&r, "", ""));
    }

    #[test]
    fn nothing_configured_matches_nothing() {
        let c = cfg(&[], vec![]);
        assert_eq!(resolve(&c, "minecraft:stone", None), None);
        assert_eq!(resolve(&c, "", None), None);
        assert_eq!(resolve(&c, "  ", Some("minecraft:iron_pickaxe")), None);
    }

    #[test]
    fn global_list_allows_every_tool() {
        let c = cfg(&["coal_ore", "#minecraft:logs"], vec![]);
        for tool in [
            None,
            Some("minecraft:iron_pickaxe"),
            Some("minecraft:stick"),
            Some(""),
        ] {
            let r = resolve(&c, "minecraft:coal_ore", tool).unwrap();
            assert_eq!(r.match_kind, MatchKind::Global);
            assert!(r.group_names.is_empty());
            assert!(resolve(&c, "minecraft:birch_log", tool).is_some());
        }
        assert_eq!(resolve(&c, "minecraft:iron_ore", None), None);
        assert_eq!(resolve(&c, "minecraft:sand", None), None);
    }

    #[test]
    fn global_match_is_exact_matcher_without_chaining() {
        let c = cfg(&["coal_ore", "deepslate_coal_ore"], vec![]);
        let r = resolve(&c, "minecraft:coal_ore", None).unwrap();
        assert!(r.matcher.specs.is_empty());
        assert!(r.matcher.accepts(&reg(), "minecraft:coal_ore"));
        assert!(!r.matcher.accepts(&reg(), "minecraft:deepslate_coal_ore"));
    }

    #[test]
    fn group_tools_union_and_wrong_tool() {
        let c = cfg(
            &[],
            vec![
                group("a", &["coal_ore"], &["#minecraft:pickaxes"], 1),
                group("b", &["coal_ore"], &["minecraft:iron_axe"], 2),
            ],
        );
        let pick = resolve(&c, "minecraft:coal_ore", Some("minecraft:iron_pickaxe")).unwrap();
        assert_eq!(pick.group_names, ["a"]);
        let axe = resolve(&c, "minecraft:coal_ore", Some("minecraft:iron_axe")).unwrap();
        assert_eq!(axe.group_names, ["b"]);
        assert_eq!(
            resolve(&c, "minecraft:coal_ore", Some("minecraft:iron_shovel")),
            None
        );
        assert_eq!(resolve(&c, "minecraft:coal_ore", None), None);
        assert_eq!(resolve(&c, "minecraft:coal_ore", Some("")), None);
        assert_eq!(
            resolve(&c, "minecraft:stone", Some("minecraft:iron_axe")),
            None
        );
    }

    #[test]
    fn tool_less_group_is_unlimited() {
        let c = cfg(
            &[],
            vec![
                group("limited", &["coal_ore"], &["#minecraft:pickaxes"], 1),
                group("free", &["coal_ore"], &[], 2),
            ],
        );
        for tool in [
            None,
            Some("minecraft:stick"),
            Some("minecraft:iron_pickaxe"),
        ] {
            let r = resolve(&c, "minecraft:coal_ore", tool).unwrap();
            assert!(r.group_names.contains(&"free".to_owned()));
        }
        // the limited group only counts with its tool
        let r = resolve(&c, "minecraft:coal_ore", Some("minecraft:stick")).unwrap();
        assert_eq!(r.group_names, ["free"]);
        let r = resolve(&c, "minecraft:coal_ore", Some("minecraft:iron_pickaxe")).unwrap();
        assert_eq!(r.group_names, ["limited", "free"]);
    }

    #[test]
    fn blank_tool_entries_count_as_unlimited() {
        let c = cfg(&[], vec![group("g", &["coal_ore"], &["", "  "], 1)]);
        assert!(resolve(&c, "minecraft:coal_ore", None).is_some());
    }

    #[test]
    fn global_plus_group_is_both() {
        let c = cfg(
            &["coal_ore"],
            vec![group(
                "g",
                &["coal_ore", "deepslate_coal_ore"],
                &["#pickaxes"],
                1,
            )],
        );
        let r = resolve(&c, "minecraft:coal_ore", Some("minecraft:iron_pickaxe")).unwrap();
        assert_eq!(r.match_kind, MatchKind::Both);
        assert_eq!(r.group_names, ["g"]);
        // wrong tool: still matches through the global list, but the group does not count
        let r = resolve(&c, "minecraft:coal_ore", Some("minecraft:stick")).unwrap();
        assert_eq!(r.match_kind, MatchKind::Global);
        assert!(r.group_names.is_empty());
        assert!(!r.matcher.accepts(&reg(), "minecraft:deepslate_coal_ore"));
    }

    #[test]
    fn group_only_is_group_kind() {
        let c = cfg(&[], vec![group("g", &["#logs"], &[], 1)]);
        let r = resolve(&c, "OAK_LOG", None).unwrap();
        assert_eq!(r.match_kind, MatchKind::Group);
        assert_eq!(r.matcher.source, "minecraft:oak_log");
    }

    #[test]
    fn precedence_normal_client_group() {
        let mut c = cfg(&["coal_ore"], vec![]);
        c.settings.max_chain = 100;
        c.settings.cooldown = 20;
        c.settings.delay = 3;
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert_eq!(r.settings, c.settings);

        c.client_overrides.max_chain = Some(50);
        c.client_overrides.cooldown = Some(5);
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert_eq!((r.settings.max_chain, r.settings.cooldown), (50, 5));
        assert_eq!(r.settings.delay, 3);

        let mut g = group("g", &["coal_ore"], &[], 1);
        g.overrides.max_chain = Some(7);
        g.overrides.must_sneak = Some(MustSneak::Inverted);
        c.groups.push(g);
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert_eq!(r.settings.max_chain, 7);
        assert_eq!(r.settings.cooldown, 5);
        assert_eq!(r.settings.must_sneak, MustSneak::Inverted);
        assert_eq!(r.settings.delay, 3);
    }

    #[test]
    fn every_override_field_is_applied() {
        let mut c = cfg(&[], vec![]);
        let mut g = group("g", &["coal_ore"], &[], 1);
        g.overrides = Overrides {
            must_sneak: Some(MustSneak::On),
            cooldown: Some(1),
            delay: Some(2),
            max_chain: Some(3),
            need_correct_tool: Some(true),
            search_radius: Some(4),
            permission_restricted: Some(true),
            merge_item_drops: Some(true),
            durability_decrease: Some(true),
            mining_speed_modifier: Some(0.5),
            hunger_per_block: Some(0.25),
            separate_group_mining: Some(true),
            min_enchant_level: Some(9),
        };
        let o = g.overrides.clone();
        c.groups.push(g);
        let s = resolve(&c, "coal_ore", None).unwrap().settings;
        assert_eq!(s.must_sneak, MustSneak::On);
        assert_eq!(
            (s.cooldown, s.delay, s.max_chain, s.search_radius),
            (1, 2, 3, 4)
        );
        assert!(s.need_correct_tool && s.permission_restricted && s.merge_item_drops);
        assert!(s.durability_decrease && s.separate_group_mining);
        assert!((s.mining_speed_modifier - 0.5).abs() < f64::EPSILON);
        assert!((s.hunger_per_block - 0.25).abs() < f64::EPSILON);
        assert_eq!(s.min_enchant_level, 9);
        // non-overridable keys stay untouched
        assert_eq!(s.auto_update, c.settings.auto_update);
        assert_eq!(s.metrics, c.settings.metrics);
        assert!(!o.is_empty());
    }

    #[test]
    fn oldest_group_override_wins_not_file_order() {
        let mut young = group("young", &["coal_ore"], &[], 200);
        young.overrides.max_chain = Some(11);
        young.overrides.delay = Some(9);
        let mut old = group("old", &["coal_ore"], &[], 100);
        old.overrides.max_chain = Some(22);
        let mut mid = group("mid", &["coal_ore"], &[], 150);
        mid.overrides.max_chain = Some(33);
        let c = cfg(&[], vec![young, mid, old]);
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert_eq!(r.group_names, ["old", "mid", "young"]);
        assert_eq!(r.settings.max_chain, 22);
        // only the oldest group's overrides count: young's delay is NOT applied
        assert_eq!(r.settings.delay, c.settings.delay);
    }

    #[test]
    fn deletion_promotes_next_oldest() {
        let mut a = group("a", &["coal_ore"], &[], 1);
        a.overrides.max_chain = Some(1);
        let mut b = group("b", &["coal_ore"], &[], 2);
        b.overrides.max_chain = Some(2);
        let mut c = cfg(&[], vec![a, b]);
        assert_eq!(resolve(&c, "coal_ore", None).unwrap().settings.max_chain, 1);
        c.groups.remove(0);
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert_eq!(r.group_names, ["b"]);
        assert_eq!(r.settings.max_chain, 2);
        c.groups.clear();
        assert_eq!(resolve(&c, "coal_ore", None), None);
    }

    #[test]
    fn equal_created_keeps_file_order() {
        let mut a = group("a", &["coal_ore"], &[], 5);
        a.overrides.max_chain = Some(1);
        let mut b = group("b", &["coal_ore"], &[], 5);
        b.overrides.max_chain = Some(2);
        let r = resolve(&cfg(&[], vec![a.clone(), b.clone()]), "coal_ore", None).unwrap();
        assert_eq!(r.group_names, ["a", "b"]);
        assert_eq!(r.settings.max_chain, 1);
        let r = resolve(&cfg(&[], vec![b, a]), "coal_ore", None).unwrap();
        assert_eq!(r.group_names, ["b", "a"]);
        assert_eq!(r.settings.max_chain, 2);
    }

    #[test]
    fn oldest_group_must_match_to_count() {
        // the oldest group exists but does not contain the block / tool: it is ignored
        let mut old = group("old", &["iron_ore"], &[], 1);
        old.overrides.max_chain = Some(1);
        let mut old_tool = group("old_tool", &["coal_ore"], &["#axes"], 2);
        old_tool.overrides.max_chain = Some(2);
        let mut new = group("new", &["coal_ore"], &[], 3);
        new.overrides.max_chain = Some(3);
        let c = cfg(&[], vec![old, old_tool, new]);
        let r = resolve(&c, "coal_ore", Some("minecraft:iron_pickaxe")).unwrap();
        assert_eq!(r.group_names, ["new"]);
        assert_eq!(r.settings.max_chain, 3);
    }

    #[test]
    fn group_without_overrides_does_not_reset_client_layer() {
        let mut c = cfg(&[], vec![group("g", &["coal_ore"], &[], 1)]);
        c.client_overrides.max_chain = Some(42);
        assert_eq!(
            resolve(&c, "coal_ore", None).unwrap().settings.max_chain,
            42
        );
    }

    #[test]
    fn player_overrides_replace_client_layer_only_when_allowed() {
        let mut c = cfg(&["coal_ore"], vec![]);
        c.client_overrides.max_chain = Some(50);
        c.client_overrides.cooldown = Some(9);
        let player = Overrides {
            max_chain: Some(5),
            ..Overrides::default()
        };
        // not allowed: the player's values are ignored
        let r = Rules::resolve(&c, &reg(), "coal_ore", None, Some(&player)).unwrap();
        assert_eq!(r.settings.max_chain, 50);
        c.allow_client_groups = true;
        let r = Rules::resolve(&c, &reg(), "coal_ore", None, Some(&player)).unwrap();
        assert_eq!(r.settings.max_chain, 5);
        // replaces the layer: the server-wide client cooldown is not mixed in
        assert_eq!(r.settings.cooldown, c.settings.cooldown);
        // None: the server's client layer
        let r = Rules::resolve(&c, &reg(), "coal_ore", None, None).unwrap();
        assert_eq!(r.settings.max_chain, 50);
        // a group still beats the player
        let mut g = group("g", &["coal_ore"], &[], 1);
        g.overrides.max_chain = Some(3);
        c.groups.push(g);
        let r = Rules::resolve(&c, &reg(), "coal_ore", None, Some(&player)).unwrap();
        assert_eq!(r.settings.max_chain, 3);
    }

    #[test]
    fn matcher_same_group_chains() {
        let c = cfg(
            &[],
            vec![group("ores", &["coal_ore", "deepslate_coal_ore"], &[], 1)],
        );
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert!(!r.matcher.exact);
        let reg = reg();
        assert!(r.matcher.accepts(&reg, "minecraft:coal_ore"));
        assert!(r.matcher.accepts(&reg, "minecraft:deepslate_coal_ore"));
        assert!(r.matcher.accepts(&reg, "DEEPSLATE_COAL_ORE"));
        assert!(!r.matcher.accepts(&reg, "minecraft:iron_ore"));
        assert!(!r.matcher.accepts(&reg, ""));
    }

    #[test]
    fn matcher_separate_groups_do_not_chain() {
        let c = cfg(
            &[],
            vec![
                group("a", &["coal_ore"], &[], 1),
                group("b", &["deepslate_coal_ore"], &[], 2),
            ],
        );
        let r = resolve(&c, "coal_ore", None).unwrap();
        assert!(r.matcher.accepts(&reg(), "minecraft:coal_ore"));
        assert!(!r.matcher.accepts(&reg(), "minecraft:deepslate_coal_ore"));
    }

    #[test]
    fn matcher_union_of_overlapping_groups() {
        // coal_ore is in a (with iron_ore) and b (with diamond_ore): both chain with coal_ore,
        // but iron and diamond never chain with each other from a coal source (only the source
        // is mined here).
        let c = cfg(
            &[],
            vec![
                group("a", &["coal_ore", "iron_ore"], &[], 1),
                group("b", &["coal_ore", "diamond_ore"], &[], 2),
            ],
        );
        let r = resolve(&c, "coal_ore", None).unwrap();
        let reg = reg();
        assert!(r.matcher.accepts(&reg, "minecraft:iron_ore"));
        assert!(r.matcher.accepts(&reg, "minecraft:diamond_ore"));
        let r = resolve(&c, "iron_ore", None).unwrap();
        assert_eq!(r.group_names, ["a"]);
        assert!(r.matcher.accepts(&reg, "minecraft:coal_ore"));
        assert!(!r.matcher.accepts(&reg, "minecraft:diamond_ore"));
    }

    #[test]
    fn matcher_tag_group_chains_members() {
        let c = cfg(&[], vec![group("wood", &["#minecraft:logs"], &[], 1)]);
        let r = resolve(&c, "oak_log", None).unwrap();
        assert!(r.matcher.accepts(&reg(), "minecraft:birch_log"));
        assert!(!r.matcher.accepts(&reg(), "minecraft:stone"));
    }

    #[test]
    fn matcher_group_with_wrong_tool_does_not_chain() {
        let c = cfg(
            &["coal_ore"],
            vec![group("g", &["coal_ore", "iron_ore"], &["#axes"], 1)],
        );
        let r = resolve(&c, "coal_ore", Some("minecraft:iron_pickaxe")).unwrap();
        assert!(!r.matcher.accepts(&reg(), "minecraft:iron_ore"));
    }

    #[test]
    fn separate_group_mining_is_exact_but_keeps_tools_and_overrides() {
        let mut g = group("g", &["coal_ore", "deepslate_coal_ore"], &["#pickaxes"], 1);
        g.overrides.max_chain = Some(8);
        let mut c = cfg(&[], vec![g]);
        c.settings.separate_group_mining = true;
        let r = resolve(&c, "coal_ore", Some("minecraft:iron_pickaxe")).unwrap();
        assert!(r.matcher.exact);
        assert_eq!(r.settings.max_chain, 8);
        assert_eq!(r.group_names, ["g"]);
        assert!(r.matcher.accepts(&reg(), "minecraft:coal_ore"));
        assert!(!r.matcher.accepts(&reg(), "minecraft:deepslate_coal_ore"));
        // tools still apply
        assert_eq!(resolve(&c, "coal_ore", Some("minecraft:iron_axe")), None);
        assert_eq!(resolve(&c, "coal_ore", None), None);
    }

    #[test]
    fn separate_group_mining_via_group_override() {
        let mut g = group("g", &["coal_ore", "deepslate_coal_ore"], &[], 1);
        g.overrides.separate_group_mining = Some(true);
        let c = cfg(&[], vec![g]);
        assert!(resolve(&c, "coal_ore", None).unwrap().matcher.exact);

        let mut g = group("g", &["coal_ore", "deepslate_coal_ore"], &[], 1);
        g.overrides.separate_group_mining = Some(false);
        let mut c = cfg(&[], vec![g]);
        c.settings.separate_group_mining = true;
        assert!(!resolve(&c, "coal_ore", None).unwrap().matcher.exact);
    }

    #[test]
    fn exact_matcher_default_and_empty_specs() {
        let m = Matcher {
            source: "minecraft:stone".to_owned(),
            specs: vec![],
            exact: false,
        };
        assert!(m.accepts(&reg(), "minecraft:stone"));
        assert!(m.accepts(&reg(), "STONE"));
        assert!(!m.accepts(&reg(), "minecraft:sand"));
        let m = Matcher::default();
        assert!(!m.accepts(&reg(), ""));
        assert!(!m.accepts(&reg(), "minecraft:stone"));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let weird = [
            "",
            " ",
            "#",
            "##",
            "# ",
            ":",
            "::",
            "#:",
            "a:b:c",
            "\u{0}",
            "ÄÖÜ",
            "minecraft:",
            "#minecraft:",
            "\n\t",
        ];
        let c = cfg(&weird, vec![group("w", &weird, &weird, 0)]);
        for b in weird {
            for t in weird {
                let _ = Rules::resolve(&c, &reg(), b, Some(t), None);
            }
            let _ = Rules::resolve(&c, &reg(), b, None, None);
        }
    }

    #[test]
    fn property_group_matching_is_order_independent() {
        // deterministic PRNG; shuffling the group list never changes the matched set or the
        // winning overrides as long as `created` values are distinct.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let blocks = ["coal_ore", "iron_ore", "stone", "sand", "#logs"];
        let tools = ["#pickaxes", "iron_axe", "iron_shovel"];
        for _ in 0..200 {
            let n = (next() % 5 + 1) as usize;
            let mut groups = Vec::new();
            for i in 0..n {
                let mut g = group(
                    &format!("g{i}"),
                    &[blocks[(next() % 5) as usize], blocks[(next() % 5) as usize]],
                    if next() % 2 == 0 {
                        &[]
                    } else {
                        std::slice::from_ref(&tools[(next() % 3) as usize])
                    },
                    i as u64 * 10 + 1,
                );
                g.overrides.max_chain = Some(u32::try_from(i).unwrap() + 1);
                groups.push(g);
            }
            let mut shuffled = groups.clone();
            for i in (1..shuffled.len()).rev() {
                shuffled.swap(i, (next() % (i as u64 + 1)) as usize);
            }
            let a = cfg(&[], groups);
            let b = cfg(&[], shuffled);
            let probe_blocks = ["coal_ore", "iron_ore", "stone", "sand", "oak_log"];
            let probe_tools = [
                None,
                Some("iron_pickaxe"),
                Some("iron_axe"),
                Some("iron_shovel"),
            ];
            for pb in probe_blocks {
                for pt in probe_tools {
                    assert_eq!(resolve(&a, pb, pt), resolve(&b, pb, pt));
                }
            }
        }
    }
}
