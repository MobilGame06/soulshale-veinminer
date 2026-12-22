//! Preset groups and the `/veinminer presets` command logic.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{Config, Group};

/// A named preset: a set of groups plus optional setting changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    pub description: &'static str,
    /// Groups to add (existing groups of the same name are kept).
    pub groups: Vec<Group>,
}

/// What [`apply_report`] changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    /// Groups that were added.
    pub added: Vec<String>,
    /// Groups of the preset that already existed (by name, any letter case) and were left alone.
    pub kept: Vec<String>,
}

fn group(name: &str, blocks: &[&str], tools: &[&str]) -> Group {
    Group {
        name: name.to_owned(),
        blocks: dedup(blocks),
        tools: dedup(tools),
        ..Group::default()
    }
}

/// The entries in order without repeats.
fn dedup(entries: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in entries {
        if !out.iter().any(|x| x == e) {
            out.push((*e).to_owned());
        }
    }
    out
}

fn ores() -> Group {
    group(
        "ores",
        &[
            "#minecraft:coal_ores",
            "#minecraft:iron_ores",
            "#minecraft:copper_ores",
            "#minecraft:gold_ores",
            "#minecraft:redstone_ores",
            "#minecraft:lapis_ores",
            "#minecraft:diamond_ores",
            "#minecraft:emerald_ores",
            "minecraft:nether_gold_ore",
            "minecraft:nether_quartz_ore",
            "minecraft:ancient_debris",
            "minecraft:amethyst_block",
        ],
        &["#minecraft:pickaxes"],
    )
}

fn logs() -> Group {
    group("logs", &["#minecraft:logs"], &["#minecraft:axes"])
}

fn earth() -> Group {
    group(
        "earth",
        &[
            "minecraft:sand",
            "minecraft:red_sand",
            "minecraft:gravel",
            "minecraft:dirt",
            "minecraft:coarse_dirt",
            "minecraft:grass_block",
            "minecraft:podzol",
            "minecraft:mycelium",
            "minecraft:rooted_dirt",
            "minecraft:mud",
            "minecraft:clay",
            "minecraft:soul_sand",
            "minecraft:soul_soil",
            "minecraft:snow_block",
        ],
        &["#minecraft:shovels"],
    )
}

fn crops() -> Group {
    // No tools: crops break by hand, so every tool may veinmine them.
    group(
        "crops",
        &[
            "#minecraft:crops",
            "minecraft:nether_wart",
            "minecraft:melon",
            "minecraft:pumpkin",
            "minecraft:sugar_cane",
            "minecraft:cactus",
        ],
        &[],
    )
}

fn stone() -> Group {
    group(
        "stone",
        &[
            "minecraft:stone",
            "minecraft:deepslate",
            "minecraft:granite",
            "minecraft:diorite",
            "minecraft:andesite",
            "minecraft:tuff",
            "minecraft:netherrack",
            "minecraft:cobblestone",
            "minecraft:cobbled_deepslate",
        ],
        &["#minecraft:pickaxes"],
    )
}

/// The shipped presets: `ores` (ores, pickaxes), `logs` (`#minecraft:logs`, axes), `earth` (sand,
/// gravel, dirt and similar, shovels), `crops` (optional, off by default), `stone` (stone and
/// deepslate, optional, off by default), `all` (the first three).
///
/// "Off by default" means: not part of `all`, only applied when asked for by name.
#[must_use]
pub fn presets() -> Vec<Preset> {
    vec![
        Preset {
            name: "ores",
            description: "All ores, mined with pickaxes",
            groups: vec![ores()],
        },
        Preset {
            name: "logs",
            description: "Every log and stem (#minecraft:logs), cut with axes",
            groups: vec![logs()],
        },
        Preset {
            name: "earth",
            description: "Sand, gravel, dirt and similar, dug with shovels",
            groups: vec![earth()],
        },
        Preset {
            name: "crops",
            description: "Crops, melons and pumpkins, with any tool (optional, not in all)",
            groups: vec![crops()],
        },
        Preset {
            name: "stone",
            description: "Stone, deepslate and similar, with pickaxes (optional, not in all)",
            groups: vec![stone()],
        },
        Preset {
            name: "all",
            description: "ores, logs and earth together",
            groups: vec![ores(), logs(), earth()],
        },
    ]
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Applies the preset `name` (any letter case) to `config`, stamping new groups with `now`
/// (unix seconds). A group whose name already exists is left untouched, so applying twice
/// changes nothing the second time.
///
/// # Errors
/// The unknown preset name, as given.
pub fn apply_report(config: &mut Config, name: &str, now: u64) -> Result<ApplyReport, String> {
    let preset = presets()
        .into_iter()
        .find(|p| p.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| name.to_owned())?;
    let mut report = ApplyReport::default();
    for mut g in preset.groups {
        if config.group(&g.name).is_some() {
            report.kept.push(g.name);
        } else {
            g.created = now;
            report.added.push(g.name.clone());
            config.groups.push(g);
        }
    }
    Ok(report)
}

/// Applies the preset `name` to `config`. Returns the names of the groups added, or an error
/// text for an unknown preset.
///
/// # Errors
/// The unknown preset name.
pub fn apply(config: &mut Config, name: &str) -> Result<Vec<String>, String> {
    apply_report(config, name, unix_now()).map(|r| r.added)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::registry::FakeRegistry;

    fn by_name(n: &str) -> Preset {
        presets().into_iter().find(|p| p.name == n).unwrap()
    }

    fn id_shape(s: &str) -> bool {
        let s = s.strip_prefix('#').unwrap_or(s);
        s.split_once(':').is_some_and(|(ns, p)| {
            !ns.is_empty()
                && !p.is_empty()
                && (ns.to_string() + p)
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-./".contains(c))
        })
    }

    #[test]
    fn preset_names_are_unique_and_complete() {
        let names: Vec<_> = presets().iter().map(|p| p.name).collect();
        assert_eq!(names, ["ores", "logs", "earth", "crops", "stone", "all"]);
        assert!(presets().iter().all(|p| !p.description.is_empty()));
    }

    #[test]
    fn all_is_the_first_three() {
        let all = by_name("all");
        let mut expect = by_name("ores").groups;
        expect.extend(by_name("logs").groups);
        expect.extend(by_name("earth").groups);
        assert_eq!(all.groups, expect);
    }

    #[test]
    fn optional_groups_are_not_in_all() {
        let all = by_name("all");
        assert!(
            all.groups
                .iter()
                .all(|g| g.name != "crops" && g.name != "stone")
        );
    }

    #[test]
    fn logs_use_the_vanilla_tags() {
        let g = &by_name("logs").groups[0];
        assert_eq!(g.blocks, ["#minecraft:logs"]);
        assert_eq!(g.tools, ["#minecraft:axes"]);
    }

    #[test]
    fn tool_groups_use_tool_tags_and_crops_are_unlimited() {
        assert_eq!(by_name("ores").groups[0].tools, ["#minecraft:pickaxes"]);
        assert_eq!(by_name("earth").groups[0].tools, ["#minecraft:shovels"]);
        assert_eq!(by_name("stone").groups[0].tools, ["#minecraft:pickaxes"]);
        assert!(by_name("crops").groups[0].tools.is_empty());
    }

    #[test]
    fn earth_has_sand_gravel_dirt() {
        let b = &by_name("earth").groups[0].blocks;
        for want in ["minecraft:sand", "minecraft:gravel", "minecraft:dirt"] {
            assert!(b.iter().any(|x| x == want), "{want}");
        }
    }

    #[test]
    fn every_entry_has_the_shape_of_an_id_and_no_group_has_repeats() {
        for p in presets() {
            for g in &p.groups {
                assert!(!g.name.is_empty() && !g.name.contains(char::is_whitespace));
                assert!(!g.blocks.is_empty(), "{}", g.name);
                for e in g.blocks.iter().chain(&g.tools) {
                    assert!(id_shape(e), "{e}");
                }
                for list in [&g.blocks, &g.tools] {
                    let mut seen = std::collections::BTreeSet::new();
                    assert!(list.iter().all(|e| seen.insert(e)), "repeat in {}", g.name);
                }
                assert!(g.overrides.is_empty());
            }
        }
    }

    #[test]
    fn tags_are_only_used_where_they_exist() {
        // Item tags only for tools, block tags only for blocks.
        for p in presets() {
            for g in &p.groups {
                for t in g.tools.iter().filter_map(|t| t.strip_prefix('#')) {
                    assert!(
                        ["minecraft:pickaxes", "minecraft:axes", "minecraft:shovels"].contains(&t),
                        "{t}"
                    );
                }
            }
        }
    }

    #[test]
    fn presets_validate_against_the_sample_registry_without_shape_problems() {
        let reg = FakeRegistry::sample();
        let mut c = Config::default();
        apply(&mut c, "all").unwrap();
        // The sample registry is tiny, so unknown ids are expected, but nothing else is.
        for w in c.validate(&reg) {
            assert!(w.contains("unknown"), "{w}");
        }
    }

    #[test]
    fn apply_adds_groups_with_the_timestamp() {
        let mut c = Config::default();
        let r = apply_report(&mut c, "ores", 1234).unwrap();
        assert_eq!(r.added, ["ores"]);
        assert!(r.kept.is_empty());
        assert_eq!(c.groups.len(), 1);
        assert_eq!(c.groups[0].created, 1234);
    }

    #[test]
    fn apply_is_idempotent() {
        for name in ["ores", "logs", "earth", "crops", "stone", "all"] {
            let mut c = Config::default();
            let first = apply_report(&mut c, name, 10).unwrap();
            let snapshot = c.clone();
            let second = apply_report(&mut c, name, 99).unwrap();
            assert_eq!(c, snapshot, "{name}");
            assert!(second.added.is_empty(), "{name}");
            assert_eq!(second.kept, first.added, "{name}");
        }
    }

    #[test]
    fn apply_never_touches_an_edited_group() {
        let mut c = Config::default();
        apply(&mut c, "logs").unwrap();
        c.groups[0].blocks = vec!["minecraft:oak_log".to_owned()];
        c.groups[0].tools.clear();
        let edited = c.groups[0].clone();
        assert!(apply(&mut c, "logs").unwrap().is_empty());
        assert_eq!(c.groups, [edited]);
    }

    #[test]
    fn apply_matches_existing_names_case_insensitively() {
        let mut c = Config::default();
        c.groups.push(Group {
            name: "ORES".to_owned(),
            blocks: vec!["minecraft:stone".to_owned()],
            ..Group::default()
        });
        let r = apply_report(&mut c, "all", 5).unwrap();
        assert_eq!(r.added, ["logs", "earth"]);
        assert_eq!(r.kept, ["ores"]);
        assert_eq!(c.groups.len(), 3);
    }

    #[test]
    fn all_then_single_presets_add_nothing_new() {
        let mut c = Config::default();
        apply(&mut c, "all").unwrap();
        for n in ["ores", "logs", "earth"] {
            assert!(apply(&mut c, n).unwrap().is_empty());
        }
        assert_eq!(c.groups.len(), 3);
        assert_eq!(apply(&mut c, "crops").unwrap(), ["crops"]);
        assert_eq!(c.groups.len(), 4);
    }

    #[test]
    fn apply_leaves_other_config_alone() {
        let mut c = Config::default();
        c.blocks = vec!["minecraft:stone".to_owned()];
        let before = c.clone();
        apply(&mut c, "all").unwrap();
        assert_eq!(c.blocks, before.blocks);
        assert_eq!(c.settings, before.settings);
        assert_eq!(c.client_overrides, before.client_overrides);
    }

    #[test]
    fn unknown_preset_returns_the_name_and_changes_nothing() {
        let mut c = Config::default();
        for bad in ["", " ", "nope", "ore", "ores2", "\u{0}", "all all", "ÖRES"] {
            assert_eq!(apply(&mut c, bad), Err(bad.to_owned()));
        }
        assert_eq!(c, Config::default());
    }

    #[test]
    fn preset_name_is_case_and_space_tolerant() {
        let mut c = Config::default();
        assert_eq!(apply(&mut c, "  Logs ").unwrap(), ["logs"]);
        assert_eq!(apply(&mut c, "EARTH").unwrap(), ["earth"]);
    }

    #[test]
    fn applied_groups_survive_a_json_round_trip() {
        let mut c = Config::default();
        apply(&mut c, "all").unwrap();
        apply(&mut c, "stone").unwrap();
        let back = Config::groups_from_json(&c.groups_json()).unwrap();
        assert_eq!(back, c.groups);
    }
}
