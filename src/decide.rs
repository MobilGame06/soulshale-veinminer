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
use crate::registry::Registry;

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

/// `needCorrectTool`: a block that does not need a tool is always fine; a block that needs one
/// (`requires_tool`, Vanilla's `requiresCorrectToolForDrops`) needs a tool of the family of its
/// `mineable/*` tag. A block that needs a tool but is in no `mineable/*` tag accepts any tool.
/// Tool tiers (stone, iron ...) are not compared.
#[must_use]
pub fn tool_is_correct(
    registry: &dyn Registry,
    block: &str,
    tool: Option<&str>,
    requires_tool: bool,
) -> bool {
    if !requires_tool {
        return true;
    }
    let mut in_any = false;
    for (block_tag, item_tag) in FAMILIES {
        if registry.block_in_tag(block_tag, block) {
            in_any = true;
            if tool.is_some_and(|t| registry.item_in_tag(item_tag, t)) {
                return true;
            }
        }
    }
    !in_any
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
        // In no mineable tag: any tool, even none.
        assert!(tool_is_correct(&r, "minecraft:sand", None, true));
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
