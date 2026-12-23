//! Pure decision logic of the event wiring: no SDK, unit tested.
//!
//! * [`pre_check`] and [`should_veinmine`]: whether a block break starts a vein;
//! * [`tool_is_correct`]: the `needCorrectTool` check;
//! * [`Cooldowns`], [`Budget`]: small shared state the handlers and tasks use;
//! * [`modifier_amount`], [`view_direction`], [`eye_height`]: arithmetic helpers.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::enchant;
use crate::engine::{GameMode, PlayerId};
use crate::model::{Config, MustSneak, Overrides, Settings};
use crate::registry::{self, Registry};

/// Locks a mutex and ignores poisoning (a panicked handler must not disable the plugin).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why a break does not start a vein.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// A plugin-triggered break (our own guard is set).
    Guarded,
    /// `/veinminer toggle` is off.
    ServerOff,
    /// The player switched it off (`/veinminer player off`).
    PlayerOff,
    /// Adventure or spectator mode.
    GameMode,
    /// `mustSneak` wants the opposite sneak state.
    Sneak,
    /// `permissionRestricted` and no `soulshale-veinminer.use`.
    Permission,
    /// The tool has no (or a too low) marker level.
    Marker,
    /// The cooldown has not passed.
    Cooldown,
    /// A vein of this player is still running.
    Running,
    /// `needCorrectTool` and the tool is wrong for the block.
    WrongTool,
    /// The player is dead.
    Dead,
}

/// What is known before any rule is resolved (cheap checks first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Early {
    pub guarded: bool,
    pub server_enabled: bool,
    pub player_enabled: bool,
    pub game_mode: GameMode,
}

/// The checks that need no block and no rule: guard, switches and game mode. Creative and
/// survival may veinmine (the engine skips tool damage in creative).
///
/// # Errors
/// The first [`Skip`] reason.
pub fn pre_check(e: &Early) -> Result<(), Skip> {
    if e.guarded {
        return Err(Skip::Guarded);
    }
    if !e.server_enabled {
        return Err(Skip::ServerOff);
    }
    if !e.player_enabled {
        return Err(Skip::PlayerOff);
    }
    match e.game_mode {
        GameMode::Survival | GameMode::Creative => Ok(()),
        GameMode::Adventure | GameMode::Spectator => Err(Skip::GameMode),
    }
}

/// The facts the effective settings are checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    pub sneaking: bool,
    /// `soulshale-veinminer.use`.
    pub has_use_permission: bool,
    /// Level of the marker on the held tool (0 = none).
    pub marker_level: u32,
    pub enchant_max_level: u32,
    pub cooldown_ready: bool,
    /// `soulshale-veinminer.bypass_cooldown`.
    pub bypass_cooldown: bool,
    pub running: bool,
    /// Result of [`tool_is_correct`].
    pub tool_correct: bool,
}

/// Applies the effective `settings` to the facts: sneak mode, permission, marker, running job,
/// cooldown and `needCorrectTool`.
///
/// # Errors
/// The first [`Skip`] reason.
pub fn should_veinmine(settings: &Settings, f: &Facts) -> Result<(), Skip> {
    match settings.must_sneak {
        MustSneak::Off => {}
        MustSneak::On if f.sneaking => {}
        MustSneak::Inverted if !f.sneaking => {}
        _ => return Err(Skip::Sneak),
    }
    if settings.permission_restricted && !f.has_use_permission {
        return Err(Skip::Permission);
    }
    if !enchant::passes(
        f.marker_level,
        settings.min_enchant_level,
        f.enchant_max_level,
    ) {
        return Err(Skip::Marker);
    }
    if f.running {
        return Err(Skip::Running);
    }
    if !f.cooldown_ready && !f.bypass_cooldown {
        return Err(Skip::Cooldown);
    }
    if settings.need_correct_tool && !f.tool_correct {
        return Err(Skip::WrongTool);
    }
    Ok(())
}

/// The block tag and the item tag that belong together (tool families).
const FAMILIES: [(&str, &str); 4] = [
    ("minecraft:mineable/pickaxe", "minecraft:pickaxes"),
    ("minecraft:mineable/axe", "minecraft:axes"),
    ("minecraft:mineable/shovel", "minecraft:shovels"),
    ("minecraft:mineable/hoe", "minecraft:hoes"),
];

/// Tool materials of Vanilla with their tier (`needs_<tier>_tool` tags are relative to it).
const MATERIALS: [(&str, u8); 7] = [
    ("wooden", 0),
    ("golden", 0),
    ("copper", 1),
    ("stone", 1),
    ("iron", 2),
    ("diamond", 3),
    ("netherite", 4),
];

/// The block tags that demand a minimum tier, with that tier.
const NEEDS: [(&str, u8); 3] = [
    ("minecraft:needs_stone_tool", 1),
    ("minecraft:needs_iron_tool", 2),
    ("minecraft:needs_diamond_tool", 3),
];

/// The material of a tool id (`minecraft:iron_pickaxe` gives `iron`), `None` for any other id.
fn material_of(tool: &str) -> Option<(&'static str, u8)> {
    let name = tool.split_once(':').map_or(tool, |(_, n)| n);
    MATERIALS
        .iter()
        .find(|(m, _)| {
            name.strip_prefix(m)
                .is_some_and(|rest| rest.starts_with('_'))
        })
        .copied()
}

/// A tier-aware guess when the server did not tell the tool's rules: the block must be in the
/// `mineable/*` tag of the tool's family, must not be in `incorrect_for_<material>_tool` and must
/// not need a higher tier (`needs_stone_tool`, `needs_iron_tool`, `needs_diamond_tool`). Tools of
/// an unknown material are only checked against the family. A block that is in no `mineable/*`
/// tag accepts any tool that is not excluded by the tier tags.
fn tool_is_correct_by_tags(registry: &dyn Registry, block: &str, tool: &str) -> bool {
    if let Some((material, tier)) = material_of(tool) {
        let incorrect = format!("minecraft:incorrect_for_{material}_tool");
        if registry.block_in_tag(&incorrect, block) {
            return false;
        }
        if NEEDS
            .iter()
            .any(|(tag, needed)| *needed > tier && registry.block_in_tag(tag, block))
        {
            return false;
        }
    }
    let mut in_any = false;
    for (block_tag, item_tag) in FAMILIES {
        if registry.block_in_tag(block_tag, block) {
            in_any = true;
            if registry.item_in_tag(item_tag, tool) {
                return true;
            }
        }
    }
    !in_any
}

/// `needCorrectTool` without the server's tool rules: see [`tool_is_correct_with`].
#[must_use]
pub fn tool_is_correct(
    registry: &dyn Registry,
    block: &str,
    tool: Option<&str>,
    requires_tool: bool,
) -> bool {
    tool_is_correct_with(registry, block, tool, requires_tool, None)
}

/// `needCorrectTool`: a block that does not need a tool is always fine. A block that needs one
/// (`requires_tool`, Vanilla's `requiresCorrectToolForDrops`) is only fine when the held tool is
/// correct FOR DROPS, tier included:
///
/// * with the tool's own rules (`rules`, from its `minecraft:tool` component) the answer is
///   exactly Vanilla's `isCorrectToolForDrops`: the first rule whose block set holds the block
///   and that has a `correct_for_drops` value decides, no such rule means false;
/// * without them the tags decide ([`tool_is_correct_by_tags`]), so a wooden pickaxe is wrong
///   for diamond ore;
/// * an empty hand is never correct for a block that needs a tool.
#[must_use]
pub fn tool_is_correct_with(
    registry: &dyn Registry,
    block: &str,
    tool: Option<&str>,
    requires_tool: bool,
    rules: Option<&ToolRules>,
) -> bool {
    if !requires_tool {
        return true;
    }
    let Some(tool) = tool else {
        return false;
    };
    match rules {
        Some(rules) => rules.correct_for_drops(registry, block),
        None => tool_is_correct_by_tags(registry, block, tool),
    }
}

/// One rule of a `minecraft:tool` component.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ToolRule {
    /// Block ids and `#tags` (normalised, `#` kept for tags).
    blocks: Vec<String>,
    correct: Option<bool>,
}

/// The `rules` of a tool's `minecraft:tool` component, as far as `needCorrectTool` needs them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolRules {
    rules: Vec<ToolRule>,
}

impl ToolRules {
    /// Parses the SNBT of the component (`{rules:[{blocks:"#minecraft:mineable/pickaxe",
    /// correct_for_drops:true,speed:2.0}],default_mining_speed:1.0}`). `None` when the text has
    /// no `rules` list or is not SNBT. Never panics, whatever the text.
    #[must_use]
    pub fn parse(snbt: &str) -> Option<Self> {
        let root = Snbt::parse(snbt)?;
        let Snbt::List(list) = root.get("rules")? else {
            return None;
        };
        let mut rules = Vec::new();
        for item in list {
            let blocks = match item.get("blocks") {
                Some(Snbt::Str(s) | Snbt::Raw(s)) => vec![registry::normalize_spec(s)],
                Some(Snbt::List(l)) => l
                    .iter()
                    .filter_map(|e| match e {
                        Snbt::Str(s) | Snbt::Raw(s) => Some(registry::normalize_spec(s)),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let correct = match item.get("correct_for_drops") {
                Some(Snbt::Raw(v) | Snbt::Str(v)) => snbt_bool(v),
                _ => None,
            };
            rules.push(ToolRule { blocks, correct });
        }
        Some(Self { rules })
    }

    /// Vanilla's `isCorrectToolForDrops` for `block`.
    #[must_use]
    pub fn correct_for_drops(&self, registry: &dyn Registry, block: &str) -> bool {
        self.rules
            .iter()
            .find_map(|r| {
                let hit = r.blocks.iter().any(|b| match b.strip_prefix('#') {
                    Some(tag) => registry.block_in_tag(tag, block),
                    None => b == block,
                });
                if hit { r.correct } else { None }
            })
            .unwrap_or(false)
    }

    /// Number of rules.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }
}

fn snbt_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "1b" | "1" => Some(true),
        "false" | "0b" | "0" => Some(false),
        _ => None,
    }
}

/// A tiny SNBT reader: just enough structure for [`ToolRules`]. Numbers and `true`/`false` stay
/// as raw text.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Snbt {
    Str(String),
    Raw(String),
    List(Vec<Snbt>),
    Compound(Vec<(String, Snbt)>),
}

/// Deepest nesting the reader follows and longest text it reads.
const SNBT_MAX_DEPTH: usize = 12;
const SNBT_MAX_CHARS: usize = 64 * 1024;

impl Snbt {
    fn get(&self, key: &str) -> Option<&Snbt> {
        match self {
            Snbt::Compound(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn parse(text: &str) -> Option<Snbt> {
        let chars: Vec<char> = text.chars().take(SNBT_MAX_CHARS + 1).collect();
        if chars.len() > SNBT_MAX_CHARS {
            return None;
        }
        let mut r = SnbtReader { chars, at: 0 };
        let v = r.value(0)?;
        r.skip_ws();
        (r.at == r.chars.len()).then_some(v)
    }
}

struct SnbtReader {
    chars: Vec<char>,
    at: usize,
}

impl SnbtReader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip_ws();
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn quoted(&mut self) -> Option<String> {
        let quote = self.peek()?;
        self.at += 1;
        let mut out = String::new();
        loop {
            let c = self.peek()?;
            self.at += 1;
            if c == quote {
                return Some(out);
            }
            if c == '\\' {
                let next = self.peek()?;
                self.at += 1;
                out.push(next);
            } else {
                out.push(c);
            }
        }
    }

    fn unquoted(&mut self, stops: &[char]) -> Option<String> {
        let begin = self.at;
        while self.peek().is_some_and(|c| !stops.contains(&c)) {
            self.at += 1;
        }
        let text: String = self.chars.get(begin..self.at)?.iter().collect();
        let text = text.trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn value(&mut self, depth: usize) -> Option<Snbt> {
        if depth > SNBT_MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        match self.peek()? {
            '{' => {
                self.at += 1;
                let mut entries = Vec::new();
                if self.eat('}') {
                    return Some(Snbt::Compound(entries));
                }
                loop {
                    self.skip_ws();
                    let key = match self.peek()? {
                        '"' | '\'' => self.quoted()?,
                        _ => self.unquoted(&[':', ',', '}'])?,
                    };
                    if !self.eat(':') {
                        return None;
                    }
                    entries.push((key, self.value(depth + 1)?));
                    if self.eat(',') {
                        continue;
                    }
                    return self.eat('}').then_some(Snbt::Compound(entries));
                }
            }
            '[' => {
                self.at += 1;
                let mut items = Vec::new();
                if self.eat(']') {
                    return Some(Snbt::List(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    if self.eat(',') {
                        continue;
                    }
                    return self.eat(']').then_some(Snbt::List(items));
                }
            }
            '"' | '\'' => self.quoted().map(Snbt::Str),
            _ => self.unquoted(&[',', ']', '}']).map(Snbt::Raw),
        }
    }
}

/// Most players a [`SearchCache`] remembers.
pub const SEARCH_CACHE_MAX: usize = 1024;

/// A stored search: the tick, the block position and the result.
type CacheEntry<T> = (u64, (i32, i32, i32), T);

/// The last search result of each player, valid while the player aims at the same block and the
/// entry is young: the preview and `BlockDamage` repeat the same search every few ticks, this
/// answers the repeats without another search.
#[derive(Debug)]
pub struct SearchCache<T> {
    entries: Mutex<HashMap<PlayerId, CacheEntry<T>>>,
}

impl<T> Default for SearchCache<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl<T: Clone> SearchCache<T> {
    /// The cached result for `player` when it was stored for `at` at most `max_age` ticks ago.
    #[must_use]
    pub fn get(&self, player: PlayerId, now: u64, at: (i32, i32, i32), max_age: u64) -> Option<T> {
        let map = lock(&self.entries);
        let (stored, pos, value) = map.get(&player)?;
        (*pos == at && now.saturating_sub(*stored) <= max_age).then(|| value.clone())
    }

    /// Stores the result (the map never holds more than [`SEARCH_CACHE_MAX`] players: a new
    /// player is not remembered while it is full).
    pub fn put(&self, player: PlayerId, now: u64, at: (i32, i32, i32), value: T) {
        let mut map = lock(&self.entries);
        if map.len() >= SEARCH_CACHE_MAX && !map.contains_key(&player) {
            return;
        }
        map.insert(player, (now, at, value));
    }

    pub fn forget(&self, player: PlayerId) {
        lock(&self.entries).remove(&player);
    }

    /// Drops entries older than `max_age` ticks.
    pub fn sweep(&self, now: u64, max_age: u64) {
        lock(&self.entries).retain(|_, (stored, _, _)| now.saturating_sub(*stored) <= max_age);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.entries).len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A mirror of the cooldowns, so the break handler does not need the engine of a running job
/// (each job owns a short-lived engine). The engine keeps its own copy for its lifetime.
#[derive(Debug, Default)]
pub struct Cooldowns {
    until: Mutex<HashMap<PlayerId, u64>>,
}

impl Cooldowns {
    #[must_use]
    pub fn ready(&self, player: PlayerId, now: u64) -> bool {
        lock(&self.until).get(&player).is_none_or(|u| *u <= now)
    }

    /// Ticks until the cooldown of `player` ends (0 = ready).
    #[must_use]
    pub fn left(&self, player: PlayerId, now: u64) -> u64 {
        lock(&self.until)
            .get(&player)
            .map_or(0, |u| u.saturating_sub(now))
    }

    pub fn set(&self, player: PlayerId, now: u64, ticks: u32) {
        let mut map = lock(&self.until);
        if ticks == 0 {
            map.remove(&player);
        } else {
            map.insert(player, now.saturating_add(u64::from(ticks)));
        }
    }

    /// Forgets finished cooldowns so the map cannot grow without bound.
    pub fn sweep(&self, now: u64) {
        lock(&self.until).retain(|_, u| *u > now);
    }

    pub fn forget(&self, player: PlayerId) {
        lock(&self.until).remove(&player);
    }

    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.until).len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The global break budget of one server tick, shared by the per-player engines (each running
/// job owns its own engine, so `global_blocks_per_tick` is enforced here).
#[derive(Debug, Default)]
pub struct Budget {
    state: Mutex<(u64, usize)>,
}

impl Budget {
    /// What is left of `cap` at tick `now`.
    #[must_use]
    pub fn remaining(&self, now: u64, cap: usize) -> usize {
        let s = lock(&self.state);
        if s.0 == now {
            cap.saturating_sub(s.1)
        } else {
            cap
        }
    }

    /// Records `n` break attempts at tick `now`.
    pub fn spend(&self, now: u64, n: usize) {
        let mut s = lock(&self.state);
        if s.0 != now {
            *s = (now, 0);
        }
        s.1 = s.1.saturating_add(n);
    }
}

/// Whether any layer (normal, client, a group) asks for a mining speed modifier above 0. When
/// none does, the `BlockDamage` handler returns at once.
#[must_use]
pub fn any_speed_modifier(config: &Config) -> bool {
    let on = |v: f64| v.is_finite() && v > 0.0;
    let over = |o: &Overrides| o.mining_speed_modifier.is_some_and(on);
    on(config.settings.mining_speed_modifier)
        || over(&config.client_overrides)
        || config.groups.iter().any(|g| over(&g.overrides))
}

/// The attribute modifier amount (`AddMultipliedTotal`) that slows digging by vein size:
/// `1 / (1 + k * n) - 1`, in `(-1, 0]`. `k <= 0`, a NaN or `n == 0` give 0 (no change).
#[must_use]
pub fn modifier_amount(k: f64, blocks: u32) -> f64 {
    if !k.is_finite() || k <= 0.0 || blocks == 0 {
        return 0.0;
    }
    1.0 / (1.0 + k * f64::from(blocks)) - 1.0
}

/// The unit view direction of a player (Minecraft yaw: 0 = +z, 90 = -x; pitch: positive = down).
#[must_use]
pub fn view_direction(yaw_deg: f32, pitch_deg: f32) -> (f64, f64, f64) {
    let yaw = f64::from(yaw_deg).to_radians();
    let pitch = f64::from(pitch_deg).to_radians();
    let horizontal = pitch.cos();
    (
        -yaw.sin() * horizontal,
        -pitch.sin(),
        yaw.cos() * horizontal,
    )
}

/// Eye height of a standing or sneaking player.
#[must_use]
pub fn eye_height(sneaking: bool) -> f64 {
    if sneaking { 1.27 } else { 1.62 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::FakeRegistry;

    /// A tiny deterministic PRNG (xorshift) for the property style loops.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn flag(&mut self) -> bool {
            self.below(2) == 1
        }
    }

    fn early() -> Early {
        Early {
            guarded: false,
            server_enabled: true,
            player_enabled: true,
            game_mode: GameMode::Survival,
        }
    }

    fn facts() -> Facts {
        Facts {
            sneaking: false,
            has_use_permission: true,
            marker_level: 1,
            enchant_max_level: 3,
            cooldown_ready: true,
            bypass_cooldown: false,
            running: false,
            tool_correct: true,
        }
    }

    #[test]
    fn a_plain_survival_break_passes() {
        assert_eq!(pre_check(&early()), Ok(()));
        assert_eq!(should_veinmine(&Settings::default(), &facts()), Ok(()));
    }

    #[test]
    fn guard_comes_first() {
        let mut e = early();
        e.guarded = true;
        e.server_enabled = false;
        e.game_mode = GameMode::Spectator;
        assert_eq!(pre_check(&e), Err(Skip::Guarded));
    }

    #[test]
    fn pre_check_order_and_game_modes() {
        let mut e = early();
        e.server_enabled = false;
        e.player_enabled = false;
        assert_eq!(pre_check(&e), Err(Skip::ServerOff));
        e.server_enabled = true;
        assert_eq!(pre_check(&e), Err(Skip::PlayerOff));
        e.player_enabled = true;
        for (mode, ok) in [
            (GameMode::Survival, true),
            (GameMode::Creative, true),
            (GameMode::Adventure, false),
            (GameMode::Spectator, false),
        ] {
            e.game_mode = mode;
            assert_eq!(pre_check(&e).is_ok(), ok, "{mode:?}");
        }
    }

    #[test]
    fn must_sneak_modes() {
        for (mode, sneaking, ok) in [
            (MustSneak::Off, false, true),
            (MustSneak::Off, true, true),
            (MustSneak::On, true, true),
            (MustSneak::On, false, false),
            (MustSneak::Inverted, false, true),
            (MustSneak::Inverted, true, false),
        ] {
            let s = Settings {
                must_sneak: mode,
                ..Settings::default()
            };
            let f = Facts {
                sneaking,
                ..facts()
            };
            let want = if ok { Ok(()) } else { Err(Skip::Sneak) };
            assert_eq!(
                should_veinmine(&s, &f),
                want,
                "{mode:?} sneaking={sneaking}"
            );
        }
    }

    #[test]
    fn permission_only_matters_when_restricted() {
        let f = Facts {
            has_use_permission: false,
            ..facts()
        };
        assert_eq!(should_veinmine(&Settings::default(), &f), Ok(()));
        let s = Settings {
            permission_restricted: true,
            ..Settings::default()
        };
        assert_eq!(should_veinmine(&s, &f), Err(Skip::Permission));
        assert_eq!(should_veinmine(&s, &facts()), Ok(()));
    }

    #[test]
    fn marker_levels() {
        let s = Settings {
            min_enchant_level: 2,
            ..Settings::default()
        };
        for (level, ok) in [(0, false), (1, false), (2, true), (3, true)] {
            let f = Facts {
                marker_level: level,
                ..facts()
            };
            assert_eq!(should_veinmine(&s, &f).is_ok(), ok, "level {level}");
        }
        let off = Settings {
            min_enchant_level: 0,
            ..Settings::default()
        };
        let f = Facts {
            marker_level: 0,
            ..facts()
        };
        assert_eq!(should_veinmine(&off, &f), Ok(()));
    }

    #[test]
    fn cooldown_and_running() {
        let f = Facts {
            cooldown_ready: false,
            ..facts()
        };
        assert_eq!(
            should_veinmine(&Settings::default(), &f),
            Err(Skip::Cooldown)
        );
        let bypass = Facts {
            bypass_cooldown: true,
            ..f
        };
        assert_eq!(should_veinmine(&Settings::default(), &bypass), Ok(()));
        let running = Facts {
            running: true,
            bypass_cooldown: true,
            ..facts()
        };
        assert_eq!(
            should_veinmine(&Settings::default(), &running),
            Err(Skip::Running)
        );
    }

    #[test]
    fn correct_tool_only_matters_when_asked_for() {
        let f = Facts {
            tool_correct: false,
            ..facts()
        };
        assert_eq!(
            should_veinmine(&Settings::default(), &f),
            Err(Skip::WrongTool)
        );
        let s = Settings {
            need_correct_tool: false,
            ..Settings::default()
        };
        assert_eq!(should_veinmine(&s, &f), Ok(()));
    }

    #[test]
    fn random_facts_report_the_first_failing_rule() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..4000 {
            let s = Settings {
                must_sneak: [MustSneak::Off, MustSneak::On, MustSneak::Inverted]
                    [rng.below(3) as usize],
                permission_restricted: rng.flag(),
                min_enchant_level: rng.below(4) as u32,
                need_correct_tool: rng.flag(),
                ..Settings::default()
            };
            let f = Facts {
                sneaking: rng.flag(),
                has_use_permission: rng.flag(),
                marker_level: rng.below(4) as u32,
                enchant_max_level: 3,
                cooldown_ready: rng.flag(),
                bypass_cooldown: rng.flag(),
                running: rng.flag(),
                tool_correct: rng.flag(),
            };
            let sneak_ok = match s.must_sneak {
                MustSneak::Off => true,
                MustSneak::On => f.sneaking,
                MustSneak::Inverted => !f.sneaking,
            };
            let want = if !sneak_ok {
                Err(Skip::Sneak)
            } else if s.permission_restricted && !f.has_use_permission {
                Err(Skip::Permission)
            } else if s.min_enchant_level != 0 && f.marker_level < s.min_enchant_level {
                Err(Skip::Marker)
            } else if f.running {
                Err(Skip::Running)
            } else if !f.cooldown_ready && !f.bypass_cooldown {
                Err(Skip::Cooldown)
            } else if s.need_correct_tool && !f.tool_correct {
                Err(Skip::WrongTool)
            } else {
                Ok(())
            };
            assert_eq!(should_veinmine(&s, &f), want, "{s:?} {f:?}");
        }
    }

    #[test]
    fn correct_tool_families() {
        let mut r = FakeRegistry::sample();
        r.block_tag_map.insert(
            "minecraft:mineable/pickaxe".to_owned(),
            ["minecraft:iron_ore", "minecraft:stone"]
                .map(str::to_owned)
                .into(),
        );
        r.block_tag_map.insert(
            "minecraft:mineable/axe".to_owned(),
            ["minecraft:oak_log"].map(str::to_owned).into(),
        );
        assert!(tool_is_correct(&r, "minecraft:iron_ore", None, false));
        assert!(tool_is_correct(
            &r,
            "minecraft:iron_ore",
            Some("minecraft:iron_pickaxe"),
            true
        ));
        assert!(!tool_is_correct(
            &r,
            "minecraft:iron_ore",
            Some("minecraft:iron_axe"),
            true
        ));
        assert!(!tool_is_correct(&r, "minecraft:iron_ore", None, true));
        assert!(tool_is_correct(
            &r,
            "minecraft:oak_log",
            Some("minecraft:iron_axe"),
            true
        ));
        assert!(!tool_is_correct(
            &r,
            "minecraft:oak_log",
            Some("minecraft:iron_pickaxe"),
            true
        ));
        // In no mineable tag: any tool, but an empty hand is never correct for a block that needs one.
        assert!(tool_is_correct(
            &r,
            "minecraft:sand",
            Some("minecraft:stick"),
            true
        ));
        assert!(!tool_is_correct(&r, "minecraft:sand", None, true));
        // Odd ids never panic.
        assert!(tool_is_correct(&r, "", Some(""), true));
    }

    #[test]
    fn cooldown_mirror() {
        let c = Cooldowns::default();
        assert!(c.ready(1, 0));
        c.set(1, 100, 20);
        assert!(!c.ready(1, 100));
        assert!(!c.ready(1, 119));
        assert!(c.ready(1, 120));
        assert!(c.ready(2, 100));
        c.set(2, 100, 0);
        assert!(c.ready(2, 100));
        assert_eq!(c.len(), 1);
        c.sweep(120);
        assert!(c.is_empty());
        c.set(3, u64::MAX - 1, 50);
        assert!(!c.ready(3, u64::MAX - 1));
        c.forget(3);
        assert!(c.ready(3, 0));
    }

    #[test]
    fn budget_resets_every_tick_and_never_underflows() {
        let b = Budget::default();
        assert_eq!(b.remaining(5, 100), 100);
        b.spend(5, 30);
        b.spend(5, 30);
        assert_eq!(b.remaining(5, 100), 40);
        assert_eq!(b.remaining(6, 100), 100, "a new tick starts fresh");
        b.spend(6, 7);
        assert_eq!(b.remaining(6, 100), 93);
        b.spend(6, usize::MAX);
        assert_eq!(b.remaining(6, 100), 0);
        assert_eq!(b.remaining(6, 0), 0);
        let mut rng = Rng(3);
        for t in 0..200u64 {
            let mut spent = 0usize;
            for _ in 0..rng.below(6) {
                let n = rng.below(80) as usize;
                b.spend(t, n);
                spent += n;
            }
            assert_eq!(b.remaining(t, 256), 256usize.saturating_sub(spent));
        }
    }

    #[test]
    fn speed_modifier_is_found_in_every_layer() {
        let mut c = Config::default();
        assert!(!any_speed_modifier(&c));
        c.settings.mining_speed_modifier = 0.5;
        assert!(any_speed_modifier(&c));
        c.settings.mining_speed_modifier = f64::NAN;
        assert!(!any_speed_modifier(&c));
        c.settings.mining_speed_modifier = 0.0;
        c.client_overrides.mining_speed_modifier = Some(1.0);
        assert!(any_speed_modifier(&c));
        c.client_overrides.mining_speed_modifier = Some(-1.0);
        assert!(!any_speed_modifier(&c));
        c.groups.push(crate::model::Group {
            name: "g".into(),
            overrides: Overrides {
                mining_speed_modifier: Some(0.1),
                ..Overrides::default()
            },
            ..crate::model::Group::default()
        });
        assert!(any_speed_modifier(&c));
    }

    #[test]
    fn modifier_amount_is_bounded() {
        assert_eq!(modifier_amount(0.0, 10), 0.0);
        assert_eq!(modifier_amount(-1.0, 10), 0.0);
        assert_eq!(modifier_amount(f64::NAN, 10), 0.0);
        assert_eq!(modifier_amount(f64::INFINITY, 10), 0.0);
        assert_eq!(modifier_amount(0.5, 0), 0.0);
        assert!((modifier_amount(1.0, 1) + 0.5).abs() < 1e-12);
        let mut last = 0.0;
        for n in 1..200u32 {
            let a = modifier_amount(0.25, n);
            assert!(a < 0.0 && a > -1.0);
            assert!(a <= last + 1e-12, "monotone in n");
            last = a;
        }
        let mut rng = Rng(7);
        for _ in 0..500 {
            let k = (rng.below(1000) as f64) / 100.0;
            let n = rng.below(10_000) as u32;
            assert!((-1.0..=0.0).contains(&modifier_amount(k, n)));
        }
    }

    #[test]
    fn view_direction_is_a_unit_vector_with_minecraft_axes() {
        let (x, y, z) = view_direction(0.0, 0.0);
        assert!(x.abs() < 1e-9 && y.abs() < 1e-9 && (z - 1.0).abs() < 1e-9);
        let (x, _, z) = view_direction(90.0, 0.0);
        assert!((x + 1.0).abs() < 1e-9 && z.abs() < 1e-9);
        let (_, y, _) = view_direction(0.0, 90.0);
        assert!((y + 1.0).abs() < 1e-9, "positive pitch looks down");
        let mut rng = Rng(99);
        for _ in 0..300 {
            let yaw = rng.below(720) as f32 - 360.0;
            let pitch = rng.below(181) as f32 - 90.0;
            let (x, y, z) = view_direction(yaw, pitch);
            assert!(((x * x + y * y + z * z) - 1.0).abs() < 1e-9);
        }
        assert!(view_direction(f32::NAN, 0.0).0.is_nan());
    }

    #[test]
    fn eye_heights() {
        assert!(eye_height(false) > eye_height(true));
    }

    #[test]
    fn a_poisoned_lock_is_still_usable() {
        let m = std::sync::Arc::new(Mutex::new(1));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _g = m2.lock().unwrap();
            panic!("poison");
        })
        .join();
        assert_eq!(*lock(&m), 1);
    }
}
