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
//! veinminer blocks [add <block> | remove <block> | list [page]]
//! veinminer groups create <name> [blocks...] | delete <name> | list [page] | info <name>
//! veinminer groups edit <name> add-block|remove-block <block> | add-tool|remove-tool <tool>
//! veinminer groups edit <name> override <setting> <value> | unset
//! veinminer toggle | info | reload | presets [name]
//! veinminer settings [<key> [value]]
//! veinminer settings client override [<setting> [value]] | client allowClientGroups <bool>
//! veinminer enchant maxLevel <n> | give <player> [level] | remove <player>
//! veinminer player <on|off> | preview <on|off>
//! ```
//!
//! # Layers
//!
//! [`handle`] only reads the arguments from the host invocation. Everything else is pure and
//! unit tested without a server: [`execute`] runs an action against a [`Control`] and returns the
//! reply lines ([`Reply`]); the argument checks ([`normalize_spec`], [`check_group_name`],
//! [`check_value`], [`parse_blocks`]), the paging ([`page_of`]), the help table ([`visible_help`])
//! and the tab completion helpers ([`complete`], [`value_suggestions`]) are plain functions.
//!
//! Every reply goes through `lang::msg`, which escapes arguments for MiniMessage; user text is
//! also flattened and shortened so nothing can flood the chat.

use soulshale_plugin::abi::Uuid;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Invocation, Load, Sender};

use crate::control::{Control, DebugReq, GroupList, Layer};
use crate::lang::{Msg, msg};
use crate::model::{MAX_ENCHANT_LEVEL, OVERRIDABLE_KEYS, SETTING_KEYS, SettingError};

pub const ROOTS: &[&str] = &["veinminer", "vm"];
pub const PREFIX: &str = "soulshale-veinminer";

/// Entries per page of a list.
pub const PAGE_SIZE: usize = 10;
/// Most blocks `groups create` takes at once.
pub const MAX_CREATE_BLOCKS: usize = 64;
/// Longest id (block, item, tag) in characters.
pub const MAX_SPEC_CHARS: usize = 128;
/// Longest setting value in characters.
pub const MAX_VALUE_CHARS: usize = 32;
/// Longest group name in characters.
pub const MAX_GROUP_NAME: usize = 32;
/// Most lines a reload prints per kind (warnings, errors).
pub const MAX_REPORT_LINES: usize = 10;
/// Longest echoed piece of user or host text in characters.
pub const MAX_ECHO_CHARS: usize = 120;
/// Most tab suggestions.
pub const MAX_SUGGESTIONS: usize = 100;
/// Words that cannot be group names (they are command words).
pub const RESERVED_GROUP_NAMES: &[&str] = &[
    "list", "info", "create", "delete", "edit", "add", "remove", "override", "unset", "all",
    "none", "default", "global", "client",
];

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
    DebugBreak,
    DebugVein,
    DebugHold,
    DebugState,
}

impl Action {
    /// Every action, for tests.
    pub const ALL: &'static [Action] = &[
        Action::Help,
        Action::BlocksList,
        Action::BlocksAdd,
        Action::BlocksRemove,
        Action::GroupsCreate,
        Action::GroupsDelete,
        Action::GroupsList,
        Action::GroupsInfo,
        Action::GroupsAddBlock,
        Action::GroupsRemoveBlock,
        Action::GroupsAddTool,
        Action::GroupsRemoveTool,
        Action::GroupsOverride,
        Action::GroupsUnset,
        Action::Toggle,
        Action::Info,
        Action::Reload,
        Action::Presets,
        Action::PresetApply,
        Action::SettingGet,
        Action::SettingSet,
        Action::ClientOverrideGet,
        Action::ClientOverrideSet,
        Action::ClientAllowGroups,
        Action::EnchantMaxLevel,
        Action::EnchantGive,
        Action::EnchantRemove,
        Action::PlayerToggle,
        Action::PreviewToggle,
        Action::DebugBreak,
        Action::DebugVein,
        Action::DebugHold,
        Action::DebugState,
    ];

    /// The permission node an action needs (`soulshale-veinminer.use` for help).
    #[must_use]
    pub fn node(self) -> &'static str {
        match self {
            Action::Help => NODE_USE,
            Action::BlocksList | Action::BlocksAdd | Action::BlocksRemove => NODE_BLOCKS,
            Action::GroupsCreate
            | Action::GroupsDelete
            | Action::GroupsList
            | Action::GroupsInfo
            | Action::GroupsAddBlock
            | Action::GroupsRemoveBlock
            | Action::GroupsAddTool
            | Action::GroupsRemoveTool
            | Action::GroupsOverride
            | Action::GroupsUnset
            | Action::Presets
            | Action::PresetApply => NODE_GROUPS,
            Action::Toggle => NODE_TOGGLE,
            Action::Info => NODE_INFO,
            Action::Reload => NODE_RELOAD,
            Action::SettingGet
            | Action::SettingSet
            | Action::ClientOverrideGet
            | Action::ClientOverrideSet
            | Action::ClientAllowGroups
            | Action::EnchantMaxLevel => NODE_SETTINGS,
            Action::EnchantGive | Action::EnchantRemove => NODE_ENCHANT,
            Action::PlayerToggle => NODE_PLAYER,
            Action::PreviewToggle => NODE_PREVIEW,
            Action::DebugBreak | Action::DebugVein | Action::DebugHold | Action::DebugState => {
                NODE_DEBUG
            }
        }
    }
}

const NODE_USE: &str = "soulshale-veinminer.use";
const NODE_BLOCKS: &str = "soulshale-veinminer.blocks";
const NODE_GROUPS: &str = "soulshale-veinminer.groups";
const NODE_TOGGLE: &str = "soulshale-veinminer.toggle";
const NODE_SETTINGS: &str = "soulshale-veinminer.settings";
const NODE_INFO: &str = "soulshale-veinminer.info";
const NODE_RELOAD: &str = "soulshale-veinminer.reload";
const NODE_PREVIEW: &str = "soulshale-veinminer.preview";
const NODE_PLAYER: &str = "soulshale-veinminer.player";
const NODE_ENCHANT: &str = "soulshale-veinminer.enchant";
const NODE_DEBUG: &str = "soulshale-veinminer.debug";

// ---------------------------------------------------------------------------------------------
// Pure argument handling.
// ---------------------------------------------------------------------------------------------

/// A text of at most `max` characters with control characters turned into spaces; a longer one
/// ends in `...`.
#[must_use]
pub fn shorten(text: &str, max: usize) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if flat.chars().count() <= max {
        return flat;
    }
    let keep = max.saturating_sub(3);
    let mut out: String = flat.chars().take(keep).collect();
    out.push_str("...");
    out
}

/// At most `max_items` entries joined by `, `, cut at `max_chars`.
#[must_use]
pub fn join_capped(items: &[String], max_items: usize, max_chars: usize) -> String {
    let shown: Vec<&str> = items.iter().take(max_items).map(String::as_str).collect();
    let rest = if items.len() > max_items {
        format!(" ... (+{})", items.len() - max_items)
    } else {
        String::new()
    };
    let room = max_chars.saturating_sub(rest.chars().count());
    format!("{}{rest}", shorten(&shown.join(", "), room))
}

/// A refused argument (the caller knows which one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadInput;

/// Normalises a block, item or tag id: trims, lowercases, adds the `minecraft:` namespace, keeps
/// the `#` of a tag. Block states (`[...]`) and NBT (`{...}`) are refused.
///
/// # Errors
/// [`BadInput`] for anything that is not a plain id.
pub fn normalize_spec(input: &str) -> Result<String, BadInput> {
    let text = input.trim();
    if text.is_empty() || text.chars().count() > MAX_SPEC_CHARS {
        return Err(BadInput);
    }
    let (tag, id) = match text.strip_prefix('#') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let id = id.to_ascii_lowercase();
    let (ns, path) = match id.split_once(':') {
        Some((ns, path)) => (ns, path),
        None => ("minecraft", id.as_str()),
    };
    let ns_ok = !ns.is_empty()
        && ns
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'));
    // Every `/` separated segment must be non-empty (`a//b`, `/a` and `a/` are not ids).
    let path_ok = path.split('/').all(|segment| {
        !segment.is_empty()
            && segment.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.')
            })
    });
    if !ns_ok || !path_ok {
        return Err(BadInput);
    }
    Ok(format!("{}{ns}:{path}", if tag { "#" } else { "" }))
}

/// Why a group name is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Invalid,
    Reserved,
}

/// Checks a group name: 1 to 32 characters of `[A-Za-z0-9_.-]`, not a reserved word.
///
/// # Errors
/// [`NameError`].
pub fn check_group_name(name: &str) -> Result<&str, NameError> {
    let n = name.trim();
    if n.is_empty()
        || n.chars().count() > MAX_GROUP_NAME
        || !n
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return Err(NameError::Invalid);
    }
    if RESERVED_GROUP_NAMES
        .iter()
        .any(|r| r.eq_ignore_ascii_case(n))
    {
        return Err(NameError::Reserved);
    }
    Ok(n)
}

/// Checks a setting value text: 1 to 32 printable characters.
///
/// # Errors
/// [`BadInput`] when empty, too long or holding control characters.
pub fn check_value(value: &str) -> Result<&str, BadInput> {
    let v = value.trim();
    if v.is_empty() || v.chars().count() > MAX_VALUE_CHARS || v.chars().any(char::is_control) {
        return Err(BadInput);
    }
    Ok(v)
}

/// Why the block list of `groups create` is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlocksError {
    /// This entry is not a valid id.
    Invalid(String),
    TooMany,
}

/// Splits the greedy text of `groups create` at whitespace and commas, normalises every entry
/// and drops duplicates (first wins).
///
/// # Errors
/// [`BlocksError`].
pub fn parse_blocks(text: &str) -> Result<Vec<String>, BlocksError> {
    let mut out: Vec<String> = Vec::new();
    for word in text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
    {
        let spec =
            normalize_spec(word).map_err(|BadInput| BlocksError::Invalid(word.to_owned()))?;
        if !out.contains(&spec) {
            out.push(spec);
        }
        if out.len() > MAX_CREATE_BLOCKS {
            return Err(BlocksError::TooMany);
        }
    }
    Ok(out)
}

/// The canonical setting key for what was typed (any letter case, alias `decreaseDurability`).
#[must_use]
pub fn resolve_key(input: &str) -> Option<&'static str> {
    let t = input.trim();
    if t.eq_ignore_ascii_case("decreaseDurability") {
        return Some("durabilityDecrease");
    }
    SETTING_KEYS
        .iter()
        .copied()
        .find(|k| k.eq_ignore_ascii_case(t))
}

/// The slice of page `page` (1 based, 0 counts as 1) and `(page, pages)`; `Err(pages)` when the
/// page is past the end. An empty list has one page.
///
/// # Errors
/// The number of pages when `page` is too high.
pub fn page_of<T>(items: &[T], page: i64) -> Result<(&[T], usize, usize), usize> {
    let pages = items.len().div_ceil(PAGE_SIZE).max(1);
    let page = usize::try_from(page.max(1)).unwrap_or(usize::MAX);
    if page > pages {
        return Err(pages);
    }
    let from = (page - 1) * PAGE_SIZE;
    let to = (from + PAGE_SIZE).min(items.len());
    Ok((items.get(from..to).unwrap_or_default(), page, pages))
}

/// One help entry.
#[derive(Clone, Copy, Debug)]
pub struct HelpEntry {
    pub usage: &'static str,
    pub en: &'static str,
    pub de: &'static str,
    pub node: &'static str,
    /// Needs a player (hidden from the console).
    pub player_only: bool,
}

const fn entry(
    usage: &'static str,
    en: &'static str,
    de: &'static str,
    node: &'static str,
    player_only: bool,
) -> HelpEntry {
    HelpEntry {
        usage,
        en,
        de,
        node,
        player_only,
    }
}

/// All help lines.
pub const HELP: &[HelpEntry] = &[
    entry(
        "/veinminer blocks [list [page]]",
        "Lists the blocks that veinmine with every tool",
        "Listet die Blöcke, die mit jedem Werkzeug abgebaut werden",
        NODE_BLOCKS,
        false,
    ),
    entry(
        "/veinminer blocks add|remove <block>",
        "Adds or removes a block or #tag",
        "Fügt einen Block oder #Tag hinzu oder entfernt ihn",
        NODE_BLOCKS,
        false,
    ),
    entry(
        "/veinminer groups [list [page]] | info <name>",
        "Lists groups or shows one",
        "Listet Gruppen oder zeigt eine",
        NODE_GROUPS,
        false,
    ),
    entry(
        "/veinminer groups create <name> [blocks...] | delete <name>",
        "Creates or deletes a group",
        "Erstellt oder löscht eine Gruppe",
        NODE_GROUPS,
        false,
    ),
    entry(
        "/veinminer groups edit <name> add-block|remove-block|add-tool|remove-tool <id>",
        "Edits the blocks and tools of a group",
        "Bearbeitet Blöcke und Werkzeuge einer Gruppe",
        NODE_GROUPS,
        false,
    ),
    entry(
        "/veinminer groups edit <name> override <setting> <value>|unset",
        "Overrides a setting for one group",
        "Überschreibt eine Einstellung für eine Gruppe",
        NODE_GROUPS,
        false,
    ),
    entry(
        "/veinminer presets [name]",
        "Lists presets or applies one",
        "Listet Vorlagen oder wendet eine an",
        NODE_GROUPS,
        false,
    ),
    entry(
        "/veinminer toggle",
        "Turns Veinminer on or off for the whole server",
        "Schaltet Veinminer für den ganzen Server an oder aus",
        NODE_TOGGLE,
        false,
    ),
    entry(
        "/veinminer settings [key] [value]",
        "Shows or changes settings",
        "Zeigt oder ändert Einstellungen",
        NODE_SETTINGS,
        false,
    ),
    entry(
        "/veinminer settings client override [setting] [value]",
        "Shows or sets the client layer",
        "Zeigt oder setzt die Client-Ebene",
        NODE_SETTINGS,
        false,
    ),
    entry(
        "/veinminer settings client allowClientGroups <on|off>",
        "Lets the client layer bring its own groups",
        "Erlaubt der Client-Ebene eigene Gruppen",
        NODE_SETTINGS,
        false,
    ),
    entry(
        "/veinminer enchant maxLevel <n>",
        "Sets the highest enchant level",
        "Setzt die höchste Verzauberungsstufe",
        NODE_SETTINGS,
        false,
    ),
    entry(
        "/veinminer enchant give <player> [level] | remove <player>",
        "Marks or unmarks the tool in a player's hand",
        "Markiert oder entmarkiert das Werkzeug in der Hand",
        NODE_ENCHANT,
        false,
    ),
    entry(
        "/veinminer info",
        "Shows the state of the plugin",
        "Zeigt den Zustand des Plugins",
        NODE_INFO,
        false,
    ),
    entry(
        "/veinminer reload",
        "Reloads settings and groups from disk",
        "Lädt Einstellungen und Gruppen neu",
        NODE_RELOAD,
        false,
    ),
    entry(
        "/veinminer player <on|off>",
        "Turns veinmining on or off for you",
        "Schaltet Veinmining für dich an oder aus",
        NODE_PLAYER,
        true,
    ),
    entry(
        "/veinminer preview <on|off>",
        "Turns the mining preview on or off for you",
        "Schaltet die Abbau-Vorschau für dich an oder aus",
        NODE_PREVIEW,
        true,
    ),
];

/// The help entries a sender may use. A sender that is not a player (the console, or an entity an
/// operator runs commands as) sees the entries that need no player and whose node it holds.
#[must_use]
pub fn visible_help<'a>(
    entries: &'a [HelpEntry],
    console: bool,
    allowed: &dyn Fn(&str) -> bool,
) -> Vec<&'a HelpEntry> {
    entries
        .iter()
        .filter(|e| allowed(e.node) && !(console && e.player_only))
        .collect()
}

/// The help lines for `shown`.
#[must_use]
pub fn help_lines(lang: &str, shown: &[&HelpEntry]) -> Vec<String> {
    if shown.is_empty() {
        return vec![msg(lang, Msg::HelpNone, &[])];
    }
    let german = crate::lang::Lang::from_code(lang) == crate::lang::Lang::De;
    let mut out = vec![msg(lang, Msg::HelpTitle, &[])];
    for e in shown {
        let about = if german { e.de } else { e.en };
        out.push(msg(lang, Msg::HelpLine, &[e.usage, about]));
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Hidden diagnostics (`/veinminer debug`, OP only, never in `help`).
// ---------------------------------------------------------------------------------------------

/// Farthest a debug target block may be from the player (blocks).
pub const DEBUG_MAX_REACH: f64 = 128.0;
/// Most items `debug hold` gives.
pub const DEBUG_MAX_COUNT: i32 = 64;
/// Horizontal coordinate limit of the world.
const COORD_LIMIT: u64 = 30_000_000;
/// Vertical coordinate limit (generous).
const COORD_LIMIT_Y: u64 = 2048;

/// The three integers of a debug position (negative values are fine).
///
/// # Errors
/// [`BadInput`] when one is missing or outside the world.
pub fn parse_coords(
    x: Option<i64>,
    y: Option<i64>,
    z: Option<i64>,
) -> Result<(i32, i32, i32), BadInput> {
    let (Some(x), Some(y), Some(z)) = (x, y, z) else {
        return Err(BadInput);
    };
    if x.unsigned_abs() > COORD_LIMIT
        || z.unsigned_abs() > COORD_LIMIT
        || y.unsigned_abs() > COORD_LIMIT_Y
    {
        return Err(BadInput);
    }
    let int = |v: i64| i32::try_from(v).map_err(|_| BadInput);
    Ok((int(x)?, int(y)?, int(z)?))
}

/// The item id and count of `debug hold`: a plain item id (no tag), count 1 to 64 (default 1).
///
/// # Errors
/// [`BadInput`] for a bad id or count.
pub fn parse_hold(item: Option<&str>, count: Option<i64>) -> Result<(String, u32), BadInput> {
    let id = normalize_spec(item.unwrap_or(""))?;
    if id.starts_with('#') {
        return Err(BadInput);
    }
    let count = count.unwrap_or(1);
    if !(1..=i64::from(DEBUG_MAX_COUNT)).contains(&count) {
        return Err(BadInput);
    }
    Ok((id, u32::try_from(count).map_err(|_| BadInput)?))
}

/// Whether the block is within `max` blocks of the feet position `from`.
#[must_use]
pub fn within_reach(from: (f64, f64, f64), to: (i32, i32, i32), max: f64) -> bool {
    let d = |a: f64, b: i32| a - f64::from(b);
    let (dx, dy, dz) = (d(from.0, to.0), d(from.1, to.1), d(from.2, to.2));
    (dx * dx + dy * dy + dz * dz).sqrt() <= max
}

/// Why a debug target is refused (`None` = fine). The order is the order of the checks.
#[must_use]
pub fn refuse_reason(online: bool, in_reach: bool, loaded: bool) -> Option<&'static str> {
    if !online {
        Some("the player is not online")
    } else if !in_reach {
        Some("the position is too far from the player")
    } else if !loaded {
        Some("the position is not loaded")
    } else {
        None
    }
}

fn debug_cmd<T: Control>(t: &T, req: &Req<'_>, o: &mut Out, action: Action) -> i32 {
    let a = &req.args;
    let Some(&player) = a.players.first() else {
        let typed = a.player_text.as_deref().unwrap_or("");
        return o.no(Msg::PlayerNotFound, &[&shorten(typed, 40)]);
    };
    let pos = || {
        parse_coords(a.x, a.y, a.z).map_err(|BadInput| {
            let text: Vec<String> = [a.x, a.y, a.z]
                .iter()
                .map(|v| v.map_or_else(String::new, |v| v.to_string()))
                .collect();
            text.join(" ")
        })
    };
    let built = match action {
        Action::DebugBreak => pos().map(|pos| DebugReq::Break { player, pos }),
        Action::DebugVein => pos().map(|pos| DebugReq::Vein { player, pos }),
        Action::DebugHold => parse_hold(a.item.as_deref(), a.count)
            .map(|(item, count)| DebugReq::Hold {
                player,
                item,
                count,
            })
            .map_err(|BadInput| shorten(a.item.as_deref().unwrap_or(""), 40)),
        _ => Ok(DebugReq::State { player }),
    };
    match built {
        Ok(request) => match t.debug(request, req.sender) {
            Ok(()) => o.ok(Msg::ListEntry, &["debug: queued, the result follows"]),
            Err(why) => o.why(&why),
        },
        Err(typed) => o.no(Msg::InvalidValue, &[&shorten(&typed, 40)]),
    }
}

// ---------------------------------------------------------------------------------------------
// Tab completion helpers.
// ---------------------------------------------------------------------------------------------

/// Keeps the entries that start with `typed` (case-insensitive).
#[must_use]
pub fn filter(typed: &str, all: Vec<String>) -> Vec<String> {
    let t = typed.to_ascii_lowercase();
    all.into_iter()
        .filter(|s| s.to_ascii_lowercase().starts_with(&t))
        .collect()
}

/// Ids for tab completion: matches the typed text against the whole id, the part after the
/// namespace (`stone` finds `minecraft:stone`) and, for tags, `#` plus that part. No duplicates,
/// at most [`MAX_SUGGESTIONS`].
#[must_use]
pub fn complete(typed: &str, all: Vec<String>) -> Vec<String> {
    let t = typed.trim().to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    for s in all {
        let low = s.to_ascii_lowercase();
        let short = low.split_once(':').map_or(low.as_str(), |(_, p)| p);
        let tag_short = low.strip_prefix('#').map(|_| format!("#{short}"));
        let hit = low.starts_with(&t)
            || short.starts_with(&t)
            || tag_short.is_some_and(|s| s.starts_with(&t));
        if hit && !s.is_empty() && !out.contains(&s) {
            out.push(s);
            if out.len() >= MAX_SUGGESTIONS {
                break;
            }
        }
    }
    out
}

/// Value suggestions for a setting key (any letter case).
#[must_use]
pub fn value_suggestions(key: &str) -> Vec<String> {
    let list: &[&str] = match resolve_key(key) {
        Some("mustSneak") => &["off", "on", "inverted"],
        Some(
            "needCorrectTool"
            | "permissionRestricted"
            | "mergeItemDrops"
            | "autoUpdate"
            | "durabilityDecrease"
            | "separateGroupMining"
            | "metrics",
        ) => &["on", "off"],
        Some("cooldown") => &["0", "10", "20", "40", "100"],
        Some("delay") => &["1", "2", "5", "10"],
        Some("maxChain") => &["10", "50", "100", "250", "500"],
        Some("searchRadius") => &["1", "2", "3", "4", "5"],
        Some("miningSpeedModifier") => &["0", "0.5", "1"],
        Some("hungerPerBlock") => &["0", "0.005", "0.01"],
        Some("minEnchantLevel") => &["0", "1", "2", "3"],
        _ => &[],
    };
    list.iter().map(|s| (*s).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------------
// The testable executor.
// ---------------------------------------------------------------------------------------------

/// The arguments of one run, as typed (not yet validated).
#[derive(Clone, Debug, Default)]
pub struct Args {
    /// Group or preset name.
    pub name: Option<String>,
    pub block: Option<String>,
    pub tool: Option<String>,
    /// The greedy block list of `groups create`.
    pub blocks: Option<String>,
    pub setting: Option<String>,
    pub value: Option<String>,
    pub state: Option<bool>,
    pub level: Option<i64>,
    pub page: Option<i64>,
    /// The players a `player` argument resolved to.
    pub players: Vec<Uuid>,
    /// What was typed for the player (for the "not found" reply).
    pub player_text: Option<String>,
    /// `debug`: the block position, the item and the count.
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub z: Option<i64>,
    pub item: Option<String>,
    pub count: Option<i64>,
}

/// One command run.
pub struct Req<'a> {
    /// The player who runs it; `None` for the console and everything that is not a player.
    pub sender: Option<Uuid>,
    /// Whether the sender has a permission node (the console has all).
    pub allowed: &'a dyn Fn(&str) -> bool,
    /// The name of a player for replies.
    pub name_of: &'a dyn Fn(Uuid) -> String,
    pub args: Args,
}

/// What a run answers: MiniMessage lines and the command result (1 success, 0 refused).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub lines: Vec<String>,
    pub code: i32,
}

struct Out {
    lang: String,
    lines: Vec<String>,
}

impl Out {
    fn say(&mut self, m: Msg, args: &[&str]) {
        self.lines.push(msg(&self.lang, m, args));
    }

    fn ok(&mut self, m: Msg, args: &[&str]) -> i32 {
        self.say(m, args);
        1
    }

    fn no(&mut self, m: Msg, args: &[&str]) -> i32 {
        self.say(m, args);
        0
    }

    fn word(&self, on: bool) -> String {
        msg(&self.lang, if on { Msg::On } else { Msg::Off }, &[])
    }

    fn why(&mut self, why: &str) -> i32 {
        self.no(Msg::Failed, &[&shorten(why, MAX_ECHO_CHARS)])
    }

    fn bad_spec(&mut self, typed: &str) -> i32 {
        self.no(Msg::InvalidSpec, &[&shorten(typed, 40)])
    }

    fn setting_error(&mut self, e: &SettingError) -> i32 {
        match e {
            SettingError::UnknownKey(k) => self.no(Msg::UnknownSetting, &[&shorten(k, 40)]),
            SettingError::NotOverridable(k) => self.no(Msg::NotOverridable, &[&shorten(k, 40)]),
            SettingError::BadValue { key, reason } => self.no(
                Msg::BadValue,
                &[&shorten(key, 40), &shorten(reason, MAX_ECHO_CHARS)],
            ),
        }
    }
}

/// Runs one action: checks the permission node, validates the arguments, calls `t`, and returns
/// the reply.
pub fn execute<T: Control>(t: &T, req: &Req<'_>, action: Action) -> Reply {
    let mut o = Out {
        lang: t.language_for(req.sender),
        lines: Vec::new(),
    };
    let code = if action == Action::Help {
        run_help(&mut o, req)
    } else if !(req.allowed)(action.node()) {
        o.no(Msg::NoPermission, &[action.node()])
    } else {
        dispatch(t, req, action, &mut o)
    };
    Reply {
        lines: o.lines,
        code,
    }
}

fn dispatch<T: Control>(t: &T, req: &Req<'_>, action: Action, o: &mut Out) -> i32 {
    let a = &req.args;
    match action {
        Action::Help => run_help(o, req),
        Action::BlocksList => blocks_list(t, a, o),
        Action::BlocksAdd => with_spec(o, a.block.as_deref(), |o, spec| match t.add_block(spec) {
            Ok(()) => o.ok(Msg::BlockAdded, &[spec]),
            Err(why) => o.why(&why),
        }),
        Action::BlocksRemove => with_spec(o, a.block.as_deref(), |o, spec| {
            match t.remove_block(spec) {
                Ok(()) => o.ok(Msg::BlockRemoved, &[spec]),
                Err(why) => o.why(&why),
            }
        }),
        Action::GroupsList => groups_list(t, a, o),
        Action::GroupsCreate => groups_create(t, a, o),
        Action::GroupsDelete => with_group(t, o, a.name.as_deref(), |o, name| {
            match t.delete_group(name) {
                Ok(()) => o.ok(Msg::GroupDeleted, &[&shorten(name, 40)]),
                Err(why) => o.why(&why),
            }
        }),
        Action::GroupsInfo => with_group(t, o, a.name.as_deref(), |o, name| match t.group(name) {
            Some(g) => group_info(&g, o),
            None => o.no(Msg::GroupUnknown, &[&shorten(name, 40)]),
        }),
        Action::GroupsAddBlock => group_edit(t, a, o, GroupList::Blocks, true),
        Action::GroupsRemoveBlock => group_edit(t, a, o, GroupList::Blocks, false),
        Action::GroupsAddTool => group_edit(t, a, o, GroupList::Tools, true),
        Action::GroupsRemoveTool => group_edit(t, a, o, GroupList::Tools, false),
        Action::GroupsOverride => group_override(t, a, o, true),
        Action::GroupsUnset => group_override(t, a, o, false),
        Action::Toggle => {
            let on = t.toggle_enabled();
            let word = o.word(on);
            o.ok(Msg::Toggled, &[&word])
        }
        Action::Info => run_info(t, o),
        Action::Reload => run_reload(t, o),
        Action::Presets => presets_list(t, o),
        Action::PresetApply => preset_apply(t, a, o),
        Action::SettingGet => settings_get(t, a, o, Layer::Normal),
        Action::ClientOverrideGet => settings_get(t, a, o, Layer::Client),
        Action::SettingSet => settings_set(t, a, o, Layer::Normal),
        Action::ClientOverrideSet => settings_set(t, a, o, Layer::Client),
        Action::ClientAllowGroups => match a.state {
            Some(on) => {
                t.set_allow_client_groups(on);
                let word = o.word(on);
                o.ok(Msg::ClientGroupsSet, &[&word])
            }
            None => o.no(Msg::InvalidValue, &[""]),
        },
        Action::EnchantMaxLevel => match level_of(a.level) {
            Ok(level) => match t.set_enchant_max_level(level) {
                Ok(()) => o.ok(Msg::EnchantMaxLevelSet, &[&level.to_string()]),
                Err(why) => o.why(&why),
            },
            Err(typed) => o.no(Msg::BadNumber, &[&typed]),
        },
        Action::EnchantGive => enchant(t, req, o, true),
        Action::EnchantRemove => enchant(t, req, o, false),
        Action::PlayerToggle => switch(t, req, o, true),
        Action::PreviewToggle => switch(t, req, o, false),
        Action::DebugBreak | Action::DebugVein | Action::DebugHold | Action::DebugState => {
            debug_cmd(t, req, o, action)
        }
    }
}

fn run_help(o: &mut Out, req: &Req<'_>) -> i32 {
    let console = req.sender.is_none();
    let shown = visible_help(HELP, console, req.allowed);
    let lines = help_lines(&o.lang, &shown);
    o.lines.extend(lines);
    i32::from(!shown.is_empty())
}

fn with_spec(o: &mut Out, typed: Option<&str>, f: impl FnOnce(&mut Out, &str) -> i32) -> i32 {
    let typed = typed.unwrap_or("");
    match normalize_spec(typed) {
        Ok(spec) => f(o, &spec),
        Err(BadInput) => o.bad_spec(typed),
    }
}

/// Validates the name shape and that the group exists, then runs `f` with the typed name.
fn with_group<T: Control>(
    t: &T,
    o: &mut Out,
    typed: Option<&str>,
    f: impl FnOnce(&mut Out, &str) -> i32,
) -> i32 {
    let name = typed.unwrap_or("").trim();
    if name.is_empty() || name.chars().count() > MAX_GROUP_NAME || t.group(name).is_none() {
        return o.no(Msg::GroupUnknown, &[&shorten(name, 40)]);
    }
    f(o, name)
}

/// The footer line under a page when there is more than one page.
fn footer(o: &mut Out, page: usize, pages: usize, command: &str) {
    if pages > 1 {
        let next = if page < pages { page + 1 } else { 1 };
        o.say(
            Msg::PageFooter,
            &[
                &page.to_string(),
                &pages.to_string(),
                &format!("{command} {next}"),
            ],
        );
    }
}

fn blocks_list<T: Control>(t: &T, a: &Args, o: &mut Out) -> i32 {
    let all = t.blocks();
    let (slice, page, pages) = match page_of(&all, a.page.unwrap_or(1)) {
        Ok(p) => p,
        Err(pages) => return o.no(Msg::PageOutOfRange, &[&pages.to_string()]),
    };
    if all.is_empty() {
        return o.ok(Msg::BlocksEmpty, &[]);
    }
    o.say(Msg::BlocksTitle, &[&all.len().to_string()]);
    for b in slice {
        o.say(Msg::ListEntry, &[&shorten(b, MAX_SPEC_CHARS)]);
    }
    footer(o, page, pages, "/veinminer blocks list");
    1
}

fn groups_list<T: Control>(t: &T, a: &Args, o: &mut Out) -> i32 {
    let all = t.groups();
    let (slice, page, pages) = match page_of(&all, a.page.unwrap_or(1)) {
        Ok(p) => p,
        Err(pages) => return o.no(Msg::PageOutOfRange, &[&pages.to_string()]),
    };
    if all.is_empty() {
        return o.ok(Msg::GroupsEmpty, &[]);
    }
    o.say(Msg::GroupsTitle, &[&all.len().to_string()]);
    for g in slice {
        o.say(
            Msg::GroupLine,
            &[
                &shorten(&g.name, 40),
                &g.blocks.len().to_string(),
                &g.tools.len().to_string(),
                &g.overrides.entries().len().to_string(),
            ],
        );
    }
    footer(o, page, pages, "/veinminer groups list");
    1
}

fn group_info(g: &crate::model::Group, o: &mut Out) -> i32 {
    o.say(Msg::GroupInfoTitle, &[&shorten(&g.name, 40)]);
    o.say(
        Msg::GroupInfoBlocks,
        &[&g.blocks.len().to_string(), &join_capped(&g.blocks, 8, 200)],
    );
    if g.tools.is_empty() {
        o.say(Msg::GroupInfoAnyTool, &[]);
    } else {
        o.say(
            Msg::GroupInfoTools,
            &[&g.tools.len().to_string(), &join_capped(&g.tools, 8, 200)],
        );
    }
    let entries = g.overrides.entries();
    if entries.is_empty() {
        o.say(Msg::GroupInfoNoOverrides, &[]);
    } else {
        let texts: Vec<String> = entries.iter().map(|(k, v)| format!("{k}={v}")).collect();
        o.say(Msg::GroupInfoOverrides, &[&join_capped(&texts, 15, 300)]);
    }
    1
}

fn groups_create<T: Control>(t: &T, a: &Args, o: &mut Out) -> i32 {
    let typed = a.name.as_deref().unwrap_or("");
    let name = match check_group_name(typed) {
        Ok(n) => n,
        Err(NameError::Invalid) => return o.no(Msg::GroupNameInvalid, &[&shorten(typed, 40)]),
        Err(NameError::Reserved) => return o.no(Msg::GroupNameReserved, &[&shorten(typed, 40)]),
    };
    if t.group(name).is_some() {
        return o.no(Msg::GroupExists, &[name]);
    }
    let blocks = match parse_blocks(a.blocks.as_deref().unwrap_or("")) {
        Ok(b) => b,
        Err(BlocksError::Invalid(w)) => return o.bad_spec(&w),
        Err(BlocksError::TooMany) => {
            return o.no(Msg::TooManyBlocks, &[&MAX_CREATE_BLOCKS.to_string()]);
        }
    };
    match t.create_group(name, &blocks) {
        Ok(()) => o.ok(Msg::GroupCreated, &[name, &blocks.len().to_string()]),
        Err(why) => o.why(&why),
    }
}

fn group_edit<T: Control>(t: &T, a: &Args, o: &mut Out, list: GroupList, add: bool) -> i32 {
    let typed = match list {
        GroupList::Blocks => a.block.as_deref(),
        GroupList::Tools => a.tool.as_deref(),
    };
    with_group(t, o, a.name.as_deref(), |o, name| {
        with_spec(o, typed, |o, spec| {
            let done = if add {
                t.group_add(name, list, spec)
            } else {
                t.group_remove(name, list, spec)
            };
            let m = match (list, add) {
                (GroupList::Blocks, true) => Msg::GroupBlockAdded,
                (GroupList::Blocks, false) => Msg::GroupBlockRemoved,
                (GroupList::Tools, true) => Msg::GroupToolAdded,
                (GroupList::Tools, false) => Msg::GroupToolRemoved,
            };
            match done {
                Ok(()) => o.ok(m, &[spec, &shorten(name, 40)]),
                Err(why) => o.why(&why),
            }
        })
    })
}

/// A setting key that groups and the client may override.
fn overridable(o: &mut Out, typed: Option<&str>) -> Result<&'static str, i32> {
    let typed = typed.unwrap_or("");
    match resolve_key(typed) {
        None => Err(o.no(Msg::UnknownSetting, &[&shorten(typed, 40)])),
        Some(k) if !OVERRIDABLE_KEYS.contains(&k) => Err(o.no(Msg::NotOverridable, &[k])),
        Some(k) => Ok(k),
    }
}

fn group_override<T: Control>(t: &T, a: &Args, o: &mut Out, set: bool) -> i32 {
    with_group(t, o, a.name.as_deref(), |o, name| {
        let key = match overridable(o, a.setting.as_deref()) {
            Ok(k) => k,
            Err(code) => return code,
        };
        let shown = shorten(name, 40);
        if !set {
            return match t.group_override(name, key, None) {
                Ok(()) => o.ok(Msg::GroupOverrideUnset, &[&shown, key]),
                Err(e) => o.setting_error(&e),
            };
        }
        let typed = a.value.as_deref().unwrap_or("");
        let Ok(value) = check_value(typed) else {
            return o.no(Msg::InvalidValue, &[&shorten(typed, 40)]);
        };
        match t.group_override(name, key, Some(value)) {
            Ok(()) => o.ok(Msg::GroupOverrideSet, &[&shown, key, value]),
            Err(e) => o.setting_error(&e),
        }
    })
}

/// The key of a settings read or write on `layer`.
fn layer_key(o: &mut Out, layer: Layer, typed: &str) -> Result<&'static str, i32> {
    match layer {
        Layer::Normal => {
            resolve_key(typed).ok_or_else(|| o.no(Msg::UnknownSetting, &[&shorten(typed, 40)]))
        }
        Layer::Client => overridable(o, Some(typed)),
    }
}

fn settings_get<T: Control>(t: &T, a: &Args, o: &mut Out, layer: Layer) -> i32 {
    let Some(typed) = a.setting.as_deref() else {
        // No key: list every value of the layer.
        let (title, keys) = match layer {
            Layer::Normal => (Msg::SettingsTitle, SETTING_KEYS),
            Layer::Client => (Msg::ClientSettingsTitle, OVERRIDABLE_KEYS),
        };
        o.say(title, &[]);
        for key in keys {
            if let Some(v) = t.setting(layer, key) {
                o.say(Msg::SettingValue, &[key, &shorten(&v, 60)]);
            }
        }
        return 1;
    };
    let key = match layer_key(o, layer, typed) {
        Ok(k) => k,
        Err(code) => return code,
    };
    match t.setting(layer, key) {
        Some(v) => o.ok(Msg::SettingValue, &[key, &shorten(&v, 60)]),
        None => o.no(Msg::UnknownSetting, &[&shorten(typed, 40)]),
    }
}

fn settings_set<T: Control>(t: &T, a: &Args, o: &mut Out, layer: Layer) -> i32 {
    let typed = a.setting.as_deref().unwrap_or("");
    let key = match layer_key(o, layer, typed) {
        Ok(k) => k,
        Err(code) => return code,
    };
    let given = a.value.as_deref().unwrap_or("");
    let Ok(value) = check_value(given) else {
        return o.no(Msg::InvalidValue, &[&shorten(given, 40)]);
    };
    match t.set_setting(layer, key, value) {
        Ok(stored) => {
            let m = match layer {
                Layer::Normal => Msg::SettingSet,
                Layer::Client => Msg::ClientSettingSet,
            };
            o.ok(m, &[key, &shorten(&stored, 60)])
        }
        Err(e) => o.setting_error(&e),
    }
}

fn level_of(level: Option<i64>) -> Result<u32, String> {
    match level {
        Some(v) if (1..=i64::from(MAX_ENCHANT_LEVEL)).contains(&v) => {
            Ok(u32::try_from(v).unwrap_or(1))
        }
        Some(v) => Err(v.to_string()),
        None => Err(String::new()),
    }
}

fn enchant<T: Control>(t: &T, req: &Req<'_>, o: &mut Out, give: bool) -> i32 {
    let a = &req.args;
    if a.players.is_empty() {
        let typed = a.player_text.as_deref().unwrap_or("");
        return o.no(Msg::PlayerNotFound, &[&shorten(typed, 40)]);
    }
    let level = if give {
        match level_of(a.level.or(Some(1))) {
            Ok(l) => l,
            Err(typed) => return o.no(Msg::BadNumber, &[&typed]),
        }
    } else {
        0
    };
    let mut code = 1;
    for uuid in a.players.iter().take(PAGE_SIZE) {
        let name = shorten(&(req.name_of)(*uuid), 40);
        let done = if give {
            t.enchant_give(*uuid, level)
        } else {
            t.enchant_remove(*uuid)
        };
        match done {
            Ok(()) if give => o.say(Msg::EnchantGiven, &[&name, &level.to_string()]),
            Ok(()) => o.say(Msg::EnchantRemoved, &[&name]),
            Err(why) => {
                o.why(&why);
                code = 0;
            }
        }
    }
    code
}

/// `player on|off` (`own == true`) and `preview on|off`.
fn switch<T: Control>(t: &T, req: &Req<'_>, o: &mut Out, own: bool) -> i32 {
    let Some(player) = req.sender else {
        return o.no(Msg::PlayerOnly, &[]);
    };
    let Some(on) = req.args.state else {
        return o.no(Msg::InvalidValue, &[""]);
    };
    if own {
        t.set_player_enabled(player, on);
        let m = if on {
            Msg::PlayerEnabled
        } else {
            Msg::PlayerDisabled
        };
        o.ok(m, &[])
    } else {
        t.set_preview(player, on);
        let m = if on {
            Msg::PreviewEnabled
        } else {
            Msg::PreviewDisabled
        };
        o.ok(m, &[])
    }
}

fn run_info<T: Control>(t: &T, o: &mut Out) -> i32 {
    let i = t.info();
    let state = o.word(i.enabled);
    let preview = o.word(i.preview_enabled);
    o.say(Msg::InfoTitle, &[&shorten(&i.version, 40)]);
    o.say(
        Msg::InfoState,
        &[&state, &i.groups.to_string(), &i.blocks.to_string()],
    );
    o.say(
        Msg::InfoRuntime,
        &[
            &i.running_jobs.to_string(),
            &shorten(&i.language, 20),
            &preview,
        ],
    );
    match i.placeholders {
        Some(n) => o.say(Msg::InfoPlaceholdersOn, &[&n.to_string()]),
        None => o.say(Msg::InfoPlaceholdersOff, &[]),
    }
    1
}

fn run_reload<T: Control>(t: &T, o: &mut Out) -> i32 {
    match t.reload() {
        Ok(report) => {
            o.say(
                Msg::ReloadDone,
                &[&report.groups.to_string(), &report.blocks.to_string()],
            );
            for w in report.warnings.iter().take(MAX_REPORT_LINES) {
                o.say(Msg::ReloadWarning, &[&shorten(w, MAX_ECHO_CHARS)]);
            }
            if report.warnings.len() > MAX_REPORT_LINES {
                let more = report.warnings.len() - MAX_REPORT_LINES;
                o.say(Msg::MoreLines, &[&more.to_string()]);
            }
            1
        }
        Err(errors) => {
            o.say(Msg::ReloadFailed, &[]);
            for e in errors.iter().take(MAX_REPORT_LINES) {
                o.say(Msg::ReloadError, &[&shorten(e, MAX_ECHO_CHARS)]);
            }
            if errors.len() > MAX_REPORT_LINES {
                let more = errors.len() - MAX_REPORT_LINES;
                o.say(Msg::MoreLines, &[&more.to_string()]);
            }
            0
        }
    }
}

fn presets_list<T: Control>(t: &T, o: &mut Out) -> i32 {
    let all = t.presets();
    if all.is_empty() {
        return o.ok(Msg::PresetsNone, &[]);
    }
    o.say(Msg::PresetsTitle, &[]);
    for p in all.iter().take(MAX_REPORT_LINES * 2) {
        o.say(
            Msg::PresetLine,
            &[
                p.name,
                &shorten(p.description, 80),
                &p.groups.len().to_string(),
            ],
        );
    }
    1
}

fn preset_apply<T: Control>(t: &T, a: &Args, o: &mut Out) -> i32 {
    let typed = a.name.as_deref().unwrap_or("").trim();
    if typed.is_empty()
        || typed.chars().count() > MAX_GROUP_NAME
        || typed.chars().any(char::is_control)
    {
        return o.no(Msg::InvalidValue, &[&shorten(typed, 40)]);
    }
    match t.apply_preset(typed) {
        Ok(added) if added.is_empty() => o.ok(Msg::PresetNothingNew, &[&shorten(typed, 40)]),
        Ok(added) => o.ok(
            Msg::PresetApplied,
            &[&shorten(typed, 40), &join_capped(&added, 10, 200)],
        ),
        Err(why) => o.why(&why),
    }
}

// ---------------------------------------------------------------------------------------------
// Host glue.
// ---------------------------------------------------------------------------------------------

/// Whether the sender may use a node. The console and command blocks may do everything; a
/// player, and an entity an operator runs commands as (`/execute as <player>`), is asked on the
/// server (an entity that is not a player has no permissions).
fn sender_has(inv: &Invocation<'_>, node: &str) -> bool {
    match inv.sender() {
        Sender::Player(uuid) | Sender::Entity(uuid) => {
            Player::new(uuid).has_permission(node).unwrap_or(false)
        }
        _ => true,
    }
}

fn read_args(inv: &Invocation<'_>) -> Args {
    let text = |name: &str| inv.string(name).map(str::to_owned);
    Args {
        name: text("name"),
        block: text("block"),
        tool: text("tool"),
        blocks: text("blocks"),
        setting: text("setting"),
        value: text("value"),
        state: inv.bool("state"),
        level: inv.int("level"),
        page: inv.int("page"),
        players: inv.players("player"),
        player_text: text("player"),
        x: inv.int("x"),
        y: inv.int("y"),
        z: inv.int("z"),
        item: text("item"),
        count: inv.int("count"),
    }
}

/// Runs one action: reads the arguments from `inv`, calls [`execute`], prints the reply lines and
/// returns 1 on success and 0 on a refused input.
///
/// # Errors
/// Host errors while replying.
pub fn handle<T: Control>(t: &T, inv: &Invocation<'_>, action: Action) -> Result<i32> {
    let sender = match inv.sender() {
        Sender::Player(uuid) => Some(uuid),
        _ => None,
    };
    let allowed = |node: &str| sender_has(inv, node);
    let name_of = |uuid: Uuid| Player::new(uuid).name().unwrap_or_default();
    let req = Req {
        sender,
        allowed: &allowed,
        name_of: &name_of,
        args: read_args(inv),
    };
    let reply = execute(t, &req, action);
    for line in &reply.lines {
        inv.reply(&Text::mini(line))?;
    }
    Ok(reply.code)
}

// ---------------------------------------------------------------------------------------------
// The tree.
// ---------------------------------------------------------------------------------------------

type Cmd<T> = Command<T, Concurrent>;

fn sub<T: Control>(name: &str, node: &str) -> Cmd<T> {
    Cmd::<T>::literal(name).requires(&format!("{PREFIX}.{node}"))
}

fn leaf<T: Control>(cmd: Cmd<T>, action: Action) -> Cmd<T> {
    cmd.executes(move |t, _, inv| handle(t, inv, action))
}

fn arg<T: Control>(name: &str, ty: ArgType) -> Cmd<T> {
    Cmd::<T>::argument(name, ty)
}

fn page_arg<T: Control>(action: Action) -> Cmd<T> {
    leaf(
        arg(
            "page",
            ArgType::Integer {
                min: Some(1),
                max: Some(100_000),
            },
        ),
        action,
    )
}

fn block_arg<T: Control>() -> Cmd<T> {
    // BlockPredicate accepts ids and `#tags` as typed (host-sdk.md section 7).
    arg::<T>("block", ArgType::BlockPredicate)
        .suggests(|t, _, req| Ok(complete(req.remaining(), t.suggest_blocks())))
}

fn tool_arg<T: Control>() -> Cmd<T> {
    arg::<T>("tool", ArgType::ItemPredicate)
        .suggests(|t, _, req| Ok(complete(req.remaining(), t.suggest_items())))
}

fn group_arg<T: Control>() -> Cmd<T> {
    arg::<T>("name", ArgType::Word).suggests(|t, _, req| {
        let mut names = filter(req.remaining(), t.group_names());
        names.truncate(MAX_SUGGESTIONS);
        Ok(names)
    })
}

fn setting_arg<T: Control>(keys: &'static [&'static str]) -> Cmd<T> {
    arg::<T>("setting", ArgType::Word).suggests(move |_, _, req| {
        Ok(filter(
            req.remaining(),
            keys.iter().map(|k| (*k).to_owned()).collect(),
        ))
    })
}

fn value_arg<T: Control>() -> Cmd<T> {
    arg::<T>("value", ArgType::Word).suggests(|_, _, req| {
        let key = req.string("setting").unwrap_or("");
        Ok(filter(req.remaining(), value_suggestions(key)))
    })
}

fn preset_arg<T: Control>() -> Cmd<T> {
    arg::<T>("name", ArgType::Word).suggests(|t, _, req| {
        let names = t.presets().iter().map(|p| p.name.to_owned()).collect();
        Ok(filter(req.remaining(), names))
    })
}

fn on_off<T: Control>(action: Action) -> Cmd<T> {
    leaf(arg("state", ArgType::Bool), action)
}

fn coord<T: Control>(name: &str) -> Cmd<T> {
    arg(
        name,
        ArgType::Integer {
            min: None,
            max: None,
        },
    )
}

/// The hidden `debug` subtree: only senders with the node see it or can complete it.
fn debug_tree<T: Control>() -> Cmd<T> {
    let player = || arg::<T>("player", ArgType::Player);
    let at = |name: &str, action| {
        sub(name, "debug")
            .then(player().then(coord("x").then(coord("y").then(leaf(coord("z"), action)))))
    };
    // A namespaced id (`minecraft:diamond_pickaxe`) is not a single `Word` for the command
    // parser (it stops at `:`), so the item is a registry resource the client completes.
    let item = arg::<T>("item", ArgType::Resource("minecraft:item"))
        .suggests(|t, _, req| Ok(complete(req.remaining(), t.suggest_items())))
        .then(leaf(
            arg(
                "count",
                ArgType::Integer {
                    min: Some(1),
                    max: Some(DEBUG_MAX_COUNT),
                },
            ),
            Action::DebugHold,
        ));
    sub("debug", "debug")
        .then(at("break", Action::DebugBreak))
        .then(at("vein", Action::DebugVein))
        .then(sub("hold", "debug").then(player().then(leaf(item, Action::DebugHold))))
        .then(sub("state", "debug").then(leaf(player(), Action::DebugState)))
}

fn root<T: Control>(name: &str) -> Cmd<T> {
    let blocks = leaf(sub("blocks", "blocks"), Action::BlocksList)
        .then(leaf(sub("list", "blocks"), Action::BlocksList).then(page_arg(Action::BlocksList)))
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
                        .then(leaf(value_arg(), Action::GroupsOverride)),
                ),
            ),
    );
    let groups = leaf(sub("groups", "groups"), Action::GroupsList)
        .then(leaf(sub("list", "groups"), Action::GroupsList).then(page_arg(Action::GroupsList)))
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
            leaf(sub("override", "settings"), Action::ClientOverrideGet).then(leaf(
                setting_arg(OVERRIDABLE_KEYS).then(leaf(value_arg(), Action::ClientOverrideSet)),
                Action::ClientOverrideGet,
            )),
        )
        .then(sub("allowClientGroups", "settings").then(on_off(Action::ClientAllowGroups)));
    let settings = leaf(sub("settings", "settings"), Action::SettingGet)
        .then(client)
        .then(leaf(
            setting_arg(SETTING_KEYS).then(leaf(value_arg(), Action::SettingSet)),
            Action::SettingGet,
        ));
    let level = || {
        arg(
            "level",
            ArgType::Integer {
                min: Some(1),
                max: Some(255),
            },
        )
    };
    let enchant = sub("enchant", "enchant")
        .then(sub("maxLevel", "settings").then(leaf(level(), Action::EnchantMaxLevel)))
        .then(sub("give", "enchant").then(leaf(
            arg("player", ArgType::Player).then(leaf(level(), Action::EnchantGive)),
            Action::EnchantGive,
        )))
        .then(
            sub("remove", "enchant")
                .then(leaf(arg("player", ArgType::Player), Action::EnchantRemove)),
        );
    Cmd::<T>::literal(name)
        .requires(NODE_USE)
        .executes(|t, _, inv| handle(t, inv, Action::Help))
        .then(blocks)
        .then(groups)
        .then(leaf(sub("toggle", "toggle"), Action::Toggle))
        .then(settings)
        .then(
            leaf(sub("presets", "groups"), Action::Presets)
                .then(leaf(preset_arg(), Action::PresetApply)),
        )
        .then(enchant)
        .then(leaf(sub("info", "info"), Action::Info))
        .then(leaf(sub("reload", "reload"), Action::Reload))
        .then(sub("player", "player").then(on_off(Action::PlayerToggle)))
        .then(sub("preview", "preview").then(on_off(Action::PreviewToggle)))
        .then(debug_tree())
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
mod tests;
