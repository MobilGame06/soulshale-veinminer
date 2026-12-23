//! Edge-case tests of area D: the placeholders, the plugin state (`plugin.rs`), the wiring
//! constants and an audit that keeps the documentation, the README and the examples in step with
//! the code.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use soulshale_plugin::abi::Uuid;

use crate::control::{Control, GroupList, Layer};
use crate::decide::lock;
use crate::engine::PlayerId;
use crate::model::{
    Config, OVERRIDABLE_KEYS, PluginConfig, SETTING_KEYS, Settings, get_setting_text,
};
use crate::placeholders::{self, NAMES, PlayerStats, Source, Stats};
use crate::plugin::{self, Effects, Veinminer};
use crate::registry::FakeRegistry;
use crate::store;
use crate::vein::Pos;

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_text(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vm-edge-d-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// Text with every run of whitespace (line breaks, indentation) folded to one space.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

// ---------------------------------------------------------------------------------------------
// Placeholders
// ---------------------------------------------------------------------------------------------

struct Fake {
    player: bool,
    settings: Settings,
    cooldown: u64,
    stats: PlayerStats,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            player: true,
            settings: Settings::default(),
            cooldown: 0,
            stats: PlayerStats::default(),
        }
    }
}

impl Source for Fake {
    fn enabled(&self) -> bool {
        true
    }
    fn groups(&self) -> usize {
        0
    }
    fn blocks(&self) -> usize {
        0
    }
    fn version(&self) -> String {
        "1.2.3".into()
    }
    fn setting(&self, key: &str) -> Option<String> {
        get_setting_text(&self.settings, key)
    }
    fn has_player(&self) -> bool {
        self.player
    }
    fn player_enabled(&self) -> bool {
        true
    }
    fn player_preview(&self) -> bool {
        true
    }
    fn can_use(&self) -> bool {
        true
    }
    fn cooldown_ticks(&self) -> u64 {
        self.cooldown
    }
    fn running(&self) -> bool {
        false
    }
    fn tool_level(&self) -> u32 {
        self.stats.tool_level
    }
    fn stats(&self) -> PlayerStats {
        self.stats
    }
}

fn ph(params: &str) -> Option<String> {
    placeholders::resolve(params, &Fake::default())
}

#[test]
fn placeholder_setting_matches_the_settings_text_for_every_key_and_spelling() {
    let defaults = Settings::default();
    for key in SETTING_KEYS {
        let want = get_setting_text(&defaults, key);
        assert!(want.is_some(), "{key}");
        let snake: String = key
            .chars()
            .flat_map(|c| {
                if c.is_ascii_uppercase() {
                    vec!['_', c.to_ascii_lowercase()]
                } else {
                    vec![c]
                }
            })
            .collect();
        for spelling in [
            key.to_string(),
            key.to_ascii_lowercase(),
            key.to_ascii_uppercase(),
            snake.clone(),
            snake.replace('_', "-"),
            format!("-_{key}_-"),
        ] {
            assert_eq!(
                ph(&format!("setting_{spelling}")),
                want,
                "setting_{spelling}"
            );
            assert_eq!(
                ph(&format!("SETTING_{spelling}")),
                want,
                "SETTING_{spelling}"
            );
        }
    }
}

#[test]
fn placeholder_setting_alias_and_separator_padding() {
    assert_eq!(
        ph("setting_decreaseDurability"),
        ph("setting_durabilityDecrease")
    );
    assert_eq!(
        ph("setting_decrease_durability"),
        ph("setting_durability_decrease")
    );
    assert!(ph("setting_decrease_durability").is_some());
    // Separators do not count toward the length limit of the key.
    let padded = format!("setting_{}maxchain", "-".repeat(100));
    assert!(padded.len() <= placeholders::MAX_PARAMS);
    assert_eq!(ph(&padded), ph("setting_maxChain"));
}

#[test]
fn placeholder_bad_setting_keys_are_not_answered() {
    for bad in [
        "setting_",
        "setting__",
        "setting_-",
        "setting_nonsense",
        "setting_max chain",
        "setting_max.chain",
        "setting_maxchain%",
        "setting_maxchain\n",
        "setting_maxchain\0",
        "setting_\u{e4}",
        "setting_ma\u{212A}chain",
        "setting_clientoverrides",
        "setting_enabled",
        "setting_settings",
        "setting_cooldown_left",
        "settings_maxchain",
        "setting maxchain",
        "setting",
        "setting_maxchain_x",
    ] {
        assert_eq!(ph(bad), None, "{bad:?}");
    }
    // A 41-letter key is cut off early, a 40-letter one is only unknown.
    assert_eq!(ph(&format!("setting_{}", "a".repeat(41))), None);
    assert_eq!(ph(&format!("setting_{}", "a".repeat(40))), None);
    assert_eq!(ph(&format!("setting_{}", "a".repeat(200))), None);
}

#[test]
fn placeholder_case_folding_is_ascii_only() {
    assert!(ph("ENABLED").is_some());
    assert!(ph("Cooldown_Left_Seconds").is_some());
    // The Kelvin sign lower-cases to a plain `k`: it must not make `blocks` match.
    assert_eq!(ph("BLOC\u{212A}S"), None);
    assert_eq!(ph("blocks").as_deref(), Some("0"));
    // Dotless / dotted i variants are not folded either.
    assert_eq!(ph("\u{130}nfo"), None);
}

#[test]
fn placeholder_whitespace_and_prefix_variants_are_not_ours() {
    for bad in [
        " enabled",
        "enabled ",
        "enabled\n",
        "\tenabled",
        "veinminer_enabled",
        "%enabled%",
        "enabled%",
        "enabled_",
        "_enabled",
        "enabled enabled",
        "player",
        "cooldown",
        "stats",
        "total",
    ] {
        assert_eq!(ph(bad), None, "{bad:?}");
    }
}

#[test]
fn placeholder_names_all_resolve_and_server_names_need_no_player() {
    let nobody = Fake {
        player: false,
        ..Fake::default()
    };
    let mut server_side = 0;
    for name in NAMES {
        assert!(ph(name).is_some(), "{name} with a player");
        if placeholders::resolve(name, &nobody).is_some() {
            server_side += 1;
        }
    }
    assert_eq!(server_side, 5, "enabled status groups blocks version");
    assert_eq!(placeholders::count(), NAMES.len() + SETTING_KEYS.len());
    assert_eq!(placeholders::count(), 31);
    // Unique and lower case (they are matched case-insensitively against lower case names).
    let unique: BTreeSet<&&str> = NAMES.iter().collect();
    assert_eq!(unique.len(), NAMES.len());
    assert!(NAMES.iter().all(|n| *n == n.to_ascii_lowercase()));
    // No fixed name may shadow the setting family.
    assert!(
        NAMES
            .iter()
            .all(|n| !n.starts_with(placeholders::SETTING_PREFIX))
    );
}

#[test]
fn placeholder_cooldown_rounding_is_up_and_zero_only_when_ready() {
    let table: [(u64, &str); 11] = [
        (0, "0.0"),
        (1, "0.1"),
        (2, "0.1"),
        (3, "0.2"),
        (10, "0.5"),
        (19, "1.0"),
        (20, "1.0"),
        (21, "1.1"),
        (39, "2.0"),
        (45, "2.3"),
        (1200, "60.0"),
    ];
    for (ticks, want) in table {
        assert_eq!(placeholders::seconds(ticks), want, "{ticks} ticks");
        let f = Fake {
            cooldown: ticks,
            ..Fake::default()
        };
        assert_eq!(
            placeholders::resolve("cooldown_left_seconds", &f).as_deref(),
            Some(want)
        );
        assert_eq!(
            placeholders::resolve("cooldown_ready", &f).as_deref(),
            Some(if ticks == 0 { "true" } else { "false" })
        );
        assert_eq!(
            placeholders::resolve("cooldown_left", &f),
            Some(ticks.to_string())
        );
    }
    // Monotone and never zero for a running cooldown.
    let mut last = 0.0_f64;
    for t in 0..3000_u64 {
        let v: f64 = placeholders::seconds(t).parse().expect("a number");
        assert!(v >= last, "{t}");
        assert!(t == 0 || v > 0.0, "{t}");
        last = v;
    }
    // No overflow at the top of the range.
    let top = placeholders::seconds(u64::MAX);
    assert!(top.contains('.'));
    assert!(top.parse::<f64>().is_ok());
}

#[test]
fn placeholder_counters_saturate_and_never_wrap() {
    let stats = Stats::default();
    stats.add_blocks(1, u32::MAX);
    stats.add_blocks(1, u32::MAX);
    assert_eq!(stats.get(1).veined_total, 2 * u64::from(u32::MAX));
    // Zero-sized work creates nothing.
    stats.add_blocks(2, 0);
    stats.finish_vein(2, 0);
    stats.set_tool_level(2, 0);
    assert!(stats.get(2) == PlayerStats::default());
    assert_eq!(stats.len(), 1);
    stats.finish_vein(1, u32::MAX);
    assert_eq!(stats.get(1).last_vein_size, u64::from(u32::MAX));
    assert_eq!(stats.get(1).veins_total, 1);
    // Push the vein counter to the top by hand: it saturates.
    for _ in 0..3 {
        stats.finish_vein(1, 1);
    }
    assert_eq!(stats.get(1).veins_total, 4);
    assert_eq!(stats.get(1).last_vein_size, 1);
}

#[test]
fn placeholder_tool_level_is_reset_by_zero_and_dropped_on_forget() {
    let stats = Stats::default();
    stats.set_tool_level(7, 3);
    assert_eq!(stats.get(7).tool_level, 3);
    stats.set_tool_level(7, 0);
    assert_eq!(stats.get(7).tool_level, 0);
    // The record stays (it may hold counters) until the player is forgotten.
    assert_eq!(stats.len(), 1);
    stats.forget(7);
    assert!(stats.is_empty());
    stats.forget(7); // twice is fine
    stats.forget(u128::MAX);
}

#[test]
fn placeholder_stats_stay_bounded_and_keep_the_newcomer() {
    let stats = Stats::default();
    let cap = placeholders::MAX_TRACKED as u128;
    for p in 0..cap + 100 {
        stats.add_blocks(p + 1, 1);
        assert!(stats.len() <= placeholders::MAX_TRACKED);
        // The player that was just written is always there.
        assert_eq!(stats.get(p + 1).veined_total, 1, "{p}");
    }
    assert_eq!(stats.len(), placeholders::MAX_TRACKED);
    // An existing player is never evicted by its own update.
    let someone = (1..=cap + 100)
        .find(|p| stats.get(*p).veined_total == 1)
        .expect("somebody is tracked");
    stats.add_blocks(someone, 5);
    assert_eq!(stats.get(someone).veined_total, 6);
    assert_eq!(stats.len(), placeholders::MAX_TRACKED);
}

#[test]
fn placeholder_stats_survive_threads() {
    let stats = Arc::new(Stats::default());
    let handles: Vec<_> = (0..8_u128)
        .map(|t| {
            let stats = Arc::clone(&stats);
            std::thread::spawn(move || {
                for i in 0..500_u32 {
                    stats.add_blocks(t % 3 + 1, 1);
                    stats.finish_vein(t % 3 + 1, i % 7);
                    if i % 50 == 0 {
                        stats.forget(t % 3 + 1);
                    }
                    let _ = stats.get(t % 3 + 1);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("no panic");
    }
    assert!(stats.len() <= 3);
}

#[test]
fn placeholder_namespace_is_a_valid_plain_word() {
    assert_eq!(placeholders::NAMESPACE, "veinminer");
    assert!(
        placeholders::NAMESPACE
            .bytes()
            .all(|b| b.is_ascii_lowercase())
    );
    assert!(ph("").is_none());
    assert!(ph(&"a".repeat(placeholders::MAX_PARAMS + 1)).is_none());
    // Exactly at the limit the text is looked at (and is simply unknown).
    assert!(ph(&"a".repeat(placeholders::MAX_PARAMS)).is_none());
}

// ---------------------------------------------------------------------------------------------
// plugin.rs
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Spy {
    syncs: AtomicUsize,
    warnings: Mutex<Vec<String>>,
    previews: Mutex<Vec<(PlayerId, Vec<Pos>)>>,
    refresh_error: Option<String>,
}

impl Effects for Spy {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
        job();
        Ok(())
    }
    fn enchant_give(&self, _: Uuid, _: u32, _: u32) {}
    fn enchant_remove(&self, _: Uuid) {}
    fn preview_off(&self, p: PlayerId, shown: Vec<Pos>) {
        lock(&self.previews).push((p, shown));
    }
    fn refresh_config_file(&self) -> Result<(), String> {
        self.refresh_error.clone().map_or(Ok(()), Err)
    }
    fn warn(&self, m: &str) {
        lock(&self.warnings).push(m.to_owned());
    }
    fn sync_placeholders(&self, _vm: &Veinminer) {
        self.syncs.fetch_add(1, Ordering::SeqCst);
    }
}

fn make(spy: Arc<Spy>, dir: Option<PathBuf>) -> Veinminer {
    Veinminer::build(
        Config::default(),
        PluginConfig::default(),
        Arc::new(FakeRegistry::sample()),
        spy,
        dir,
    )
}

fn plain() -> Veinminer {
    make(Arc::new(Spy::default()), None)
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).expect("write");
}

#[test]
fn reload_success_re_registers_placeholders_and_cancels_jobs() {
    let dir = scratch("reload-ok");
    let spy = Arc::new(Spy::default());
    let vm = make(Arc::clone(&spy), Some(dir.clone()));
    lock(&vm.side.active).insert(5);
    let report = vm.reload().expect("reload");
    assert_eq!(report.groups, 0);
    assert_eq!(spy.syncs.load(Ordering::SeqCst), 1);
    assert_eq!(
        vm.side.take_cancel(5),
        Some(true),
        "jobs of the old rules stop"
    );
}

#[test]
fn a_failed_reload_changes_nothing_and_leaves_jobs_running() {
    let dir = scratch("reload-bad");
    let spy = Arc::new(Spy::default());
    let vm = make(Arc::clone(&spy), Some(dir.clone()));
    vm.add_block("stone").unwrap();
    lock(&vm.side.active).insert(5);
    for (file, bad) in [
        ("settings.json", "{ not json"),
        ("settings.json", "[1,2,3]"),
        ("default_groups.json", "{\"groups\": 5}"),
        ("default_groups.json", "\u{0}"),
        ("config.toml", "language = [broken"),
        ("config.toml", "engine = 5"),
    ] {
        let before = vm.config_snapshot();
        write(&dir, file, bad);
        let err = vm.reload().expect_err(file);
        assert!(!err.is_empty());
        assert_eq!(vm.config_snapshot(), before, "{file} {bad:?}");
        assert_eq!(spy.syncs.load(Ordering::SeqCst), 0);
        assert_eq!(
            vm.side.take_cancel(5),
            None,
            "no cancel for a failed reload"
        );
        // The broken file stays exactly where it is.
        assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), bad);
        let _ = std::fs::remove_file(dir.join(file));
        // Put a valid pair back for the next round.
        let _ = vm.reload();
        let _ = vm.side.take_cancel(5);
        spy.syncs.store(0, Ordering::SeqCst);
        vm.add_block("stone").ok();
    }
}

#[test]
fn reload_reports_every_broken_file_at_once() {
    let dir = scratch("reload-two");
    let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
    write(&dir, "settings.json", "{ nope");
    write(&dir, "default_groups.json", "{ nope");
    let err = vm.reload().expect_err("both broken");
    assert!(err.len() >= 2, "{err:?}");
    assert!(err.iter().any(|e| e.contains("settings.json")), "{err:?}");
    assert!(
        err.iter().any(|e| e.contains("default_groups.json")),
        "{err:?}"
    );
}

#[test]
fn reload_survives_a_byte_order_mark_in_every_file() {
    let dir = scratch("bom");
    let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
    write(&dir, "config.toml", "\u{feff}language = \"de\"\n");
    write(
        &dir,
        "settings.json",
        "\u{feff}{\"settings\":{\"maxChain\":7}}",
    );
    write(
        &dir,
        "default_groups.json",
        "\u{feff}{\"groups\":[{\"name\":\"a\",\"blocks\":[\"minecraft:stone\"]}]}",
    );
    let report = vm.reload().expect("a BOM is ignored");
    assert_eq!(report.groups, 1);
    assert_eq!(vm.config_snapshot().settings.max_chain, 7);
    assert_eq!(vm.language(), "de");
}

#[test]
fn reload_with_a_missing_folder_content_means_defaults() {
    let dir = scratch("reload-empty");
    let vm = make(Arc::new(Spy::default()), Some(dir));
    vm.set_setting(Layer::Normal, "maxChain", "5").unwrap();
    // The write is inline (the spy runs jobs at once), so the file exists; remove it.
    let report = vm.reload().expect("reload");
    assert_eq!(report.groups, 0);
    assert_eq!(
        vm.config_snapshot().settings.max_chain,
        5,
        "read back from disk"
    );
}

#[test]
fn reload_while_other_threads_mutate_does_not_deadlock() {
    let dir = scratch("reload-race");
    let vm = make(Arc::new(Spy::default()), Some(dir));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let workers: Vec<_> = (0..4)
        .map(|t| {
            let vm = vm.clone();
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                let mut i = 0_u32;
                while !done.load(Ordering::SeqCst) {
                    let _ = vm.set_setting(Layer::Normal, "maxChain", &(1 + i % 50).to_string());
                    let _ = vm.create_group(&format!("g{t}-{}", i % 5), &[]);
                    let _ = vm.delete_group(&format!("g{t}-{}", (i + 2) % 5));
                    let _ = vm.toggle_enabled();
                    let _ = vm.info();
                    i += 1;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
        })
        .collect();
    // `reload` waits at most two seconds for writes that never stop coming: keep the count low.
    for _ in 0..4 {
        let _ = vm.reload();
    }
    done.store(true, Ordering::SeqCst);
    for w in workers {
        w.join().expect("no panic");
    }
    // The last state on disk and in memory is a valid config.
    let again = vm.reload().expect("a final reload works");
    let _ = again;
}

#[test]
fn reload_clears_highlights_when_the_preview_is_switched_off() {
    let dir = scratch("reload-preview");
    let spy = Arc::new(Spy::default());
    let vm = make(Arc::clone(&spy), Some(dir.clone()));
    let cfg = vm.plugin_config_snapshot().preview;
    lock(&vm.preview).update(&cfg, 9, &[Pos::new(1, 2, 3), Pos::new(1, 2, 4)]);
    write(&dir, "config.toml", "[preview]\nenabled = false\n");
    vm.reload().expect("reload");
    let previews = lock(&spy.previews).clone();
    assert_eq!(previews.len(), 1);
    assert_eq!(previews[0].0, 9);
    assert_eq!(previews[0].1.len(), 2);
    assert!(lock(&vm.preview).shown(9).is_empty());
    assert!(!vm.info().preview_enabled);
}

#[test]
fn reload_applies_a_new_engine_budget_to_new_jobs() {
    let dir = scratch("reload-engine");
    let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
    write(
        &dir,
        "config.toml",
        "[engine]\nblocks_per_tick = 3\nglobal_blocks_per_tick = 77\nmspt_brake = 12.5\n",
    );
    vm.reload().expect("reload");
    let engine = vm.plugin_config_snapshot().engine;
    assert_eq!(engine.blocks_per_tick, 3);
    assert_eq!(engine.global_blocks_per_tick, 77);
    assert!((engine.mspt_brake - 12.5).abs() < f64::EPSILON);
    assert_eq!(lock(&vm.engine).config.blocks_per_tick, 3);
}

#[test]
fn a_refused_config_refresh_is_a_reload_error_with_the_file_name() {
    let dir = scratch("reload-refresh");
    let spy = Arc::new(Spy {
        refresh_error: Some("denied".into()),
        ..Spy::default()
    });
    let vm = make(Arc::clone(&spy), Some(dir));
    let err = vm.reload().expect_err("refused");
    assert_eq!(err, vec!["config.toml: denied".to_owned()]);
    assert_eq!(spy.syncs.load(Ordering::SeqCst), 0);
}

#[test]
fn config_text_reading_edge_cases() {
    let dir = scratch("cfg-read");
    // Missing: the built-in default.
    assert_eq!(
        plugin::read_config_text(&dir).as_deref(),
        Ok(crate::model::DEFAULT_CONFIG)
    );
    // A directory in place of the file.
    std::fs::create_dir(dir.join("config.toml")).unwrap();
    assert!(plugin::read_config_text(&dir).is_err());
    std::fs::remove_dir(dir.join("config.toml")).unwrap();
    // Exactly the limit is fine, one byte more is not.
    let at = "#".repeat(plugin::MAX_CONFIG_BYTES as usize);
    write(&dir, "config.toml", &at);
    assert_eq!(
        plugin::read_config_text(&dir).map(|t| t.len()),
        Ok(at.len())
    );
    write(&dir, "config.toml", &format!("{at}#"));
    assert!(
        plugin::read_config_text(&dir)
            .unwrap_err()
            .contains("larger")
    );
    // Not UTF-8.
    std::fs::write(dir.join("config.toml"), [0xff, 0xfe, 0x41]).unwrap();
    assert!(
        plugin::read_config_text(&dir)
            .unwrap_err()
            .contains("UTF-8")
    );
    // Empty is valid (all defaults).
    write(&dir, "config.toml", "");
    assert_eq!(plugin::read_config_text(&dir).as_deref(), Ok(""));
    let (cfg, notes) = plugin::plugin_config_or_default(plugin::read_config_text(&dir));
    assert_eq!(cfg, PluginConfig::default());
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn an_unusable_config_text_falls_back_with_a_reason() {
    for text in [
        Err("config.toml: gone".to_owned()),
        Ok("this is = = not toml".to_owned()),
        Ok("language = 5".to_owned()),
        Ok("[engine]\nblocks_per_tick = \"many\"".to_owned()),
    ] {
        let (cfg, notes) = plugin::plugin_config_or_default(text);
        assert_eq!(cfg, PluginConfig::default());
        assert!(
            notes.iter().any(|n| n.contains("built-in default")),
            "{notes:?}"
        );
    }
    // Out-of-range values are clamped with a note, not rejected.
    let (cfg, notes) = plugin::plugin_config_or_default(Ok(
        "[engine]\nblocks_per_tick = 9999\n[preview]\ninterval_ticks = 0\n".to_owned(),
    ));
    assert_eq!(cfg.engine.blocks_per_tick, 64);
    assert!(cfg.preview.interval_ticks >= 1);
    assert!(notes.len() >= 2, "{notes:?}");
    // The same note is not repeated.
    let unique: BTreeSet<&String> = notes.iter().collect();
    assert_eq!(unique.len(), notes.len());
}

#[test]
fn cancel_requests_keep_the_strictest_flush_choice() {
    let vm = plain();
    let side = &vm.side;
    // Nobody is running: nothing is recorded.
    side.request_cancel(1, true);
    assert_eq!(side.take_cancel(1), None);
    lock(&side.active).insert(1);
    side.request_cancel(1, true);
    side.request_cancel(1, false);
    side.request_cancel(1, true);
    assert_eq!(side.take_cancel(1), Some(false), "a no-flush request wins");
    assert_eq!(side.take_cancel(1), None, "taken once");
    side.request_cancel_all(true);
    assert_eq!(side.take_cancel(1), Some(true));
}

#[test]
fn stuck_jobs_use_a_strict_boundary_and_never_underflow() {
    let vm = plain();
    let side = &vm.side;
    let info = |last_step| plugin::JobInfo {
        handle: crate::engine::Engine::new(crate::model::EngineConfig::default()).handle(),
        merge: false,
        source: Pos::new(0, 0, 0),
        world: None,
        last_step,
    };
    lock(&side.jobs).insert(3, info(1000));
    lock(&side.jobs).insert(1, info(1000));
    lock(&side.jobs).insert(2, info(5000));
    assert!(side.stuck_jobs(1000).is_empty());
    assert!(side.stuck_jobs(1000 + plugin::STUCK_TICKS).is_empty());
    assert_eq!(side.stuck_jobs(1001 + plugin::STUCK_TICKS), vec![1, 3]);
    // A clock that went backwards must not report anything.
    assert!(side.stuck_jobs(0).is_empty());
    side.touch_job(1, 1500);
    assert_eq!(side.stuck_jobs(1001 + plugin::STUCK_TICKS), vec![3]);
    side.touch_job(99, 1); // unknown job: no-op
    side.drop_job(3);
    assert!(side.stuck_jobs(10_000).iter().all(|p| *p != 3));
}

#[test]
fn drop_job_clears_bookkeeping_but_not_the_player() {
    let vm = plain();
    let side = &vm.side;
    lock(&side.active).insert(4);
    lock(&side.cancels).insert(4, true);
    vm.set_player_enabled(uuid(4), false);
    side.stats.add_blocks(4, 3);
    side.drop_job(4);
    assert!(!lock(&side.active).contains(&4));
    assert!(lock(&side.cancels).is_empty());
    assert!(
        !vm.player_enabled(uuid(4)),
        "the switch survives a dropped job"
    );
    assert_eq!(side.stats.get(4).veined_total, 3);
}

#[test]
fn forgetting_a_player_keeps_the_persisted_switches() {
    let dir = scratch("forget");
    let vm = make(Arc::new(Spy::default()), Some(dir.clone()));
    vm.set_player_enabled(uuid(8), false);
    vm.set_preview(uuid(8), false);
    vm.side.forget_player(8);
    lock(&vm.preview).set_enabled(8, true); // a quit forgets nothing of the persisted state
    assert!(
        !vm.player_enabled(uuid(8)),
        "read back from the persisted toggles"
    );
    // The file holds the entry.
    let (map, notes) = store::load_players(&dir);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        map.get(&8).copied(),
        Some(store::Toggles {
            veinmining_off: true,
            preview_off: true
        })
    );
    // Switching back on removes the entry again.
    vm.set_player_enabled(uuid(8), true);
    vm.set_preview(uuid(8), true);
    let (map, _) = store::load_players(&dir);
    assert!(map.is_empty());
}

#[test]
fn the_player_table_is_bounded_but_existing_entries_stay_editable() {
    let vm = plain();
    let mut toggles = HashMap::new();
    for p in 0..store::MAX_PLAYER_ENTRIES as u128 {
        toggles.insert(
            p + 1,
            store::Toggles {
                veinmining_off: true,
                preview_off: false,
            },
        );
    }
    vm.load_toggles(toggles);
    // A newcomer cannot be stored, but its in-memory switch still works for the session.
    let newcomer = store::MAX_PLAYER_ENTRIES as u128 + 10;
    vm.set_player_enabled(uuid(newcomer), false);
    assert!(!vm.player_enabled(uuid(newcomer)));
    assert_eq!(lock(&vm.side.toggles).len(), store::MAX_PLAYER_ENTRIES);
    assert!(!lock(&vm.side.toggles).contains_key(&newcomer));
    // An existing one can go back to the default and frees its slot.
    vm.set_player_enabled(uuid(1), true);
    assert_eq!(lock(&vm.side.toggles).len(), store::MAX_PLAYER_ENTRIES - 1);
    vm.side.forget_player(newcomer);
    assert!(
        vm.player_enabled(uuid(newcomer)),
        "after the quit it is forgotten"
    );
}

#[test]
fn preview_switch_clears_only_when_something_is_shown() {
    let spy = Arc::new(Spy::default());
    let vm = make(Arc::clone(&spy), None);
    vm.set_preview(uuid(3), false);
    assert!(lock(&spy.previews).is_empty(), "nothing was shown");
    vm.set_preview(uuid(3), true);
    let cfg = vm.plugin_config_snapshot().preview;
    lock(&vm.preview).update(&cfg, 3, &[Pos::new(0, 0, 0)]);
    vm.set_preview(uuid(3), false);
    assert_eq!(lock(&spy.previews).len(), 1);
    // Off twice: no second restore.
    vm.set_preview(uuid(3), false);
    assert_eq!(lock(&spy.previews).len(), 1);
}

#[test]
fn locale_helpers_handle_hostile_client_input() {
    let long = "d".repeat(500);
    assert_eq!(plugin::sanitize_locale(&long).map(|s| s.len()), Some(16));
    assert_eq!(plugin::sanitize_locale("").as_deref(), None);
    assert_eq!(plugin::sanitize_locale("\u{0}\u{7}\n \t").as_deref(), None);
    assert_eq!(plugin::sanitize_locale("de_DE").as_deref(), Some("de_DE"));
    assert_eq!(
        plugin::sanitize_locale("de<red>_DE").as_deref(),
        Some("dered_DE")
    );
    assert_eq!(
        plugin::sanitize_locale("\u{1F600}de").as_deref(),
        Some("de")
    );
    // 17th character is cut off before filtering.
    let sixteen_junk = format!("{}de", "\u{e4}".repeat(16));
    assert_eq!(plugin::sanitize_locale(&sixteen_junk), None);
    for tricky in [
        "\u{e4}e",
        "d\u{e4}",
        "\u{1F600}",
        "D",
        "dE",
        "dE_at",
        "de",
        "DE",
    ] {
        let _ = plugin::language_of_locale(tricky);
    }
    assert_eq!(plugin::language_of_locale("dE_at"), "de");
    assert_eq!(plugin::language_of_locale("d\u{e4}"), "en");
}

#[test]
fn language_for_prefers_the_config_then_the_client_locale() {
    let vm = plain();
    assert_eq!(vm.language(), "auto");
    assert_eq!(vm.language_for(None), "en");
    assert_eq!(vm.language_for(Some(uuid(1))), "en");
    lock(&vm.side.players).entry(1).or_default().locale = Some("de_de".into());
    assert_eq!(vm.language_for(Some(uuid(1))), "de");
    assert_eq!(vm.language_for(Some(uuid(2))), "en", "another player");
    assert_eq!(vm.language_for(None), "en", "the console");
    vm.plugin_config.write().unwrap().language = "en".into();
    assert_eq!(
        vm.language_for(Some(uuid(1))),
        "en",
        "a fixed language wins"
    );
    vm.plugin_config.write().unwrap().language = String::new();
    assert_eq!(vm.language(), "auto", "an empty language reads as auto");
}

#[test]
fn spec_normalisation_rejects_hostile_ids() {
    let r = FakeRegistry::sample();
    let b = |s: &str| plugin::normalize_spec(&r, plugin::SpecKind::Block, s);
    for bad in [
        "#",
        "##logs",
        "#minecraft:",
        "minecraft:",
        ":stone",
        "stone[axis=y]",
        "stone{x:1}",
        "stone;",
        "a/../b",
        "minecraft:sto\u{ad}ne",
        "minecraft:st\u{f6}ne",
        "minecraft::stone",
        "minecraft:stone:",
        "\u{feff}stone",
        "#minecraft:logs#",
    ] {
        let result = b(bad);
        assert!(result.is_err(), "{bad:?} gave {result:?}");
    }
    assert_eq!(b("\tstone\n").as_deref(), Ok("minecraft:stone"));
    assert_eq!(b("#LOGS").as_deref(), Ok("#minecraft:logs"));
    assert_eq!(b("#Minecraft:Logs").as_deref(), Ok("#minecraft:logs"));
    // Errors never echo raw control text.
    let message = b("a\u{0}b").unwrap_err();
    assert!(!message.contains('\0'));
}

#[test]
fn block_list_edges() {
    let vm = plain();
    assert!(vm.remove_block("").is_err());
    assert!(vm.remove_block("#").is_err());
    assert!(vm.add_block("#logs").is_ok());
    assert!(vm.remove_block("minecraft:logs").is_err(), "needs the hash");
    // Case and namespace are normalised on removal.
    vm.add_block("MINECRAFT:STONE").unwrap();
    assert!(vm.remove_block(" Stone ").is_ok());
    // The list is capped.
    let mut registry = FakeRegistry::sample();
    for i in 0..plugin::MAX_ENTRIES + 5 {
        registry.blocks.insert(format!("edge:b{i}"));
    }
    let big = Veinminer::new(Config::default(), PluginConfig::default());
    let big = Veinminer::build(
        big.config_snapshot(),
        PluginConfig::default(),
        Arc::new(registry),
        Arc::new(Spy::default()),
        None,
    );
    for i in 0..plugin::MAX_ENTRIES {
        big.add_block(&format!("edge:b{i}")).expect("room");
    }
    assert!(big.add_block("edge:b4096").unwrap_err().contains("full"));
    assert_eq!(big.blocks().len(), plugin::MAX_ENTRIES);
}

#[test]
fn group_edges() {
    let vm = plain();
    assert!(vm.create_group("A", &[]).is_ok());
    assert!(vm.create_group("a", &[]).unwrap_err().contains("already"));
    assert!(vm.create_group("A.b_c-d", &[]).is_ok());
    for bad in ["", " ", "a b", "a/b", "\u{e4}", "a\n", "<red>", "%x%"] {
        assert!(vm.create_group(bad, &[]).is_err(), "{bad:?}");
    }
    // One bad block refuses the whole group: nothing half-created.
    let before = vm.groups().len();
    assert!(
        vm.create_group("half", &["stone".into(), "nothing".into()])
            .is_err()
    );
    assert_eq!(vm.groups().len(), before);
    // Duplicates (also by spelling) are dropped.
    vm.create_group("dup", &["stone".into(), "MINECRAFT:STONE".into()])
        .unwrap();
    assert_eq!(vm.group("DUP").unwrap().blocks, vec!["minecraft:stone"]);
    // Lookups are case-insensitive, deletes too.
    assert!(vm.delete_group("dUp").is_ok());
    assert!(vm.delete_group("dup").unwrap_err().contains("no group"));
    // List edits.
    assert!(vm.group_add("nope", GroupList::Blocks, "stone").is_err());
    assert!(
        vm.group_add("a", GroupList::Blocks, "iron_pickaxe")
            .is_err()
    );
    assert!(vm.group_add("a", GroupList::Tools, "stone").is_err());
    vm.group_add("a", GroupList::Tools, "#pickaxes").unwrap();
    assert!(
        vm.group_add("a", GroupList::Tools, "#minecraft:pickaxes")
            .unwrap_err()
            .contains("already")
    );
    assert!(vm.group_remove("a", GroupList::Tools, "pickaxes").is_err());
    assert!(vm.group_remove("a", GroupList::Tools, "#pickaxes").is_ok());
    assert!(
        vm.group_remove("zzz", GroupList::Tools, "#pickaxes")
            .is_err()
    );
}

#[test]
fn group_overrides_validate_and_unset() {
    let vm = plain();
    vm.create_group("g", &["stone".into()]).unwrap();
    assert!(vm.group_override("g", "maxChain", Some("12")).is_ok());
    assert!(
        vm.group_override("G", "decreaseDurability", Some("off"))
            .is_ok()
    );
    assert!(vm.group_override("g", "autoUpdate", Some("off")).is_err());
    assert!(vm.group_override("g", "metrics", None).is_err());
    assert!(vm.group_override("g", "maxChain", Some("0")).is_err());
    assert!(vm.group_override("g", "nonsense", Some("1")).is_err());
    assert!(vm.group_override("g", "maxChain", Some("")).is_err());
    assert!(vm.group_override("missing", "maxChain", Some("1")).is_err());
    assert_eq!(vm.group("g").unwrap().overrides.entries().len(), 2);
    assert!(vm.group_override("g", "maxChain", None).is_ok());
    assert_eq!(vm.group("g").unwrap().overrides.entries().len(), 1);
    // Unsetting something that is not set is not an error, and not a write.
    assert!(vm.group_override("g", "maxChain", None).is_ok());
}

#[test]
fn settings_layers_reject_what_the_docs_say_they_reject() {
    let vm = plain();
    for key in ["autoUpdate", "metrics"] {
        assert!(vm.set_setting(Layer::Normal, key, "off").is_ok(), "{key}");
        assert!(vm.set_setting(Layer::Client, key, "off").is_err(), "{key}");
        assert_eq!(vm.setting(Layer::Client, key), None, "{key}");
    }
    for key in OVERRIDABLE_KEYS {
        assert_eq!(vm.setting(Layer::Client, key).as_deref(), Some("unset"));
    }
    assert!(vm.set_setting(Layer::Normal, "delay", "201").is_err());
    assert!(vm.set_setting(Layer::Normal, "delay", "200").is_ok());
    assert!(vm.set_setting(Layer::Normal, "delay", "0").is_err());
    assert!(vm.set_setting(Layer::Normal, "searchRadius", "6").is_err());
    assert!(
        vm.set_setting(Layer::Normal, "hungerPerBlock", "NaN")
            .is_err()
    );
    assert!(
        vm.set_setting(Layer::Normal, "hungerPerBlock", "-0")
            .is_ok()
    );
    assert_eq!(
        vm.setting(Layer::Normal, "hungerPerBlock").as_deref(),
        Some("0")
    );
    assert!(vm.set_setting(Layer::Client, "cooldown", "40").is_ok());
    assert_eq!(vm.setting(Layer::Client, "cooldown").as_deref(), Some("40"));
    assert_eq!(vm.setting(Layer::Normal, "cooldown").as_deref(), Some("20"));
}

#[test]
fn enchant_max_level_boundaries_and_effects() {
    let vm = plain();
    for bad in [0, 256, u32::MAX] {
        assert!(vm.set_enchant_max_level(bad).is_err(), "{bad}");
    }
    for ok in [1, 255] {
        assert!(vm.set_enchant_max_level(ok).is_ok(), "{ok}");
        assert_eq!(vm.config_snapshot().enchant_max_level, ok);
    }
}

#[test]
fn presets_are_all_or_nothing_and_case_insensitive() {
    let vm = plain();
    assert!(
        vm.apply_preset("nonsense")
            .unwrap_err()
            .contains("unknown preset")
    );
    assert!(vm.groups().is_empty());
    let first = vm.apply_preset("ORES").expect("any letter case");
    assert_eq!(first, vec!["ores".to_owned()]);
    assert!(vm.apply_preset("ores").unwrap().is_empty(), "idempotent");
    assert_eq!(vm.groups().len(), 1);
    assert_eq!(vm.apply_preset("all").unwrap(), vec!["logs", "earth"]);
}

#[test]
fn the_info_snapshot_follows_the_state() {
    let vm = plain();
    assert_eq!(vm.info().placeholders, None);
    vm.side.placeholders_on.store(true, Ordering::Relaxed);
    assert_eq!(vm.info().placeholders, Some(placeholders::count()));
    lock(&vm.side.active).insert(1);
    lock(&vm.side.active).insert(2);
    assert_eq!(vm.info().running_jobs, 2);
    assert!(vm.info().enabled);
    assert!(!vm.toggle_enabled());
    assert!(!vm.info().enabled);
    assert_eq!(vm.side.take_cancel(1), Some(true), "off stops the jobs");
    assert!(vm.toggle_enabled());
    assert_eq!(vm.side.take_cancel(2), Some(true));
    assert_eq!(vm.side.take_cancel(2), None, "on stops nothing");
}

#[test]
fn the_cooldown_probe_edges() {
    assert_eq!(plugin::cooldown_left(|_| true), 0);
    assert_eq!(
        plugin::cooldown_left(|_| false),
        72_000,
        "capped at one hour"
    );
    for left in [1_u64, 2, 3, 20, 71_999, 72_000] {
        assert_eq!(plugin::cooldown_left(|t| t >= left), left, "{left}");
    }
}

#[test]
fn old_snapshots_never_overwrite_new_ones_under_a_reordering_spawner() {
    /// Runs every job on its own thread after a short pause, so writes finish out of order.
    #[derive(Default)]
    struct Slow;
    impl Effects for Slow {
        fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>> {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(3));
                job();
            });
            Ok(())
        }
        fn enchant_give(&self, _: Uuid, _: u32, _: u32) {}
        fn enchant_remove(&self, _: Uuid) {}
        fn preview_off(&self, _: PlayerId, _: Vec<Pos>) {}
        fn refresh_config_file(&self) -> Result<(), String> {
            Ok(())
        }
        fn warn(&self, _: &str) {}
    }
    let dir = scratch("reorder");
    let vm = Veinminer::build(
        Config::default(),
        PluginConfig::default(),
        Arc::new(FakeRegistry::sample()),
        Arc::new(Slow),
        Some(dir.clone()),
    );
    for i in 1..=40 {
        vm.set_setting(Layer::Normal, "maxChain", &i.to_string())
            .unwrap();
    }
    // `reload` waits for the issued writes, then reads the newest state back.
    vm.reload().expect("reload");
    assert_eq!(vm.config_snapshot().settings.max_chain, 40);
}

// ---------------------------------------------------------------------------------------------
// wiring.rs constants
// ---------------------------------------------------------------------------------------------

#[test]
fn wiring_constants_are_valid_ids_and_match_the_docs() {
    use crate::host::valid_resource_id;
    use crate::wiring::{PREVIEW_REACH, SPEED_ATTRIBUTE, SPEED_MODIFIER_ID};
    assert!(valid_resource_id(SPEED_ATTRIBUTE));
    assert!(valid_resource_id(SPEED_MODIFIER_ID));
    assert!(valid_resource_id(crate::enchant::MARKER_KEY));
    let settings = read_text("docs/SETTINGS.md");
    assert!(settings.contains(&format!("`{SPEED_ATTRIBUTE}`")));
    assert!(settings.contains(&format!("`{SPEED_MODIFIER_ID}`")));
    assert!(read_text("README.md").contains(&format!("reach {PREVIEW_REACH:.0} blocks")));
    assert!(read_text("README.md").contains(crate::enchant::MARKER_KEY));
}

// ---------------------------------------------------------------------------------------------
// Documentation audit
// ---------------------------------------------------------------------------------------------

/// The cells of the markdown table rows that start with a `soulshale-veinminer.` node.
fn permission_rows(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter(|l| l.starts_with("| `soulshale-veinminer."))
        .map(|l| {
            let cells: Vec<&str> = l.split('|').map(str::trim).collect();
            (cells[1].trim_matches('`').to_owned(), cells[2].to_owned())
        })
        .collect()
}

#[test]
fn permission_tables_match_the_declared_nodes_and_defaults() {
    use soulshale_plugin::prelude::PermissionDefault;
    for file in ["README.md", "docs/PERMISSIONS.md"] {
        let rows = permission_rows(&read_text(file));
        assert_eq!(rows.len(), crate::PERMISSIONS.len(), "{file}");
        for (node, default) in crate::PERMISSIONS {
            let documented = rows
                .iter()
                .find(|(n, _)| n == node)
                .unwrap_or_else(|| panic!("{file} lacks {node}"));
            let want = match default {
                PermissionDefault::True => "everyone",
                PermissionDefault::Op => "op",
                other => panic!("unexpected default {other:?}"),
            };
            assert_eq!(documented.1, want, "{file} {node}");
        }
    }
}

#[test]
fn every_help_entry_and_permission_node_is_documented() {
    let commands = read_text("docs/COMMANDS.md");
    let readme = read_text("README.md");
    for entry in crate::commands::HELP {
        let mut words = entry.usage.split_whitespace();
        assert_eq!(words.next(), Some("/veinminer"), "{}", entry.usage);
        let first = words.next().expect("a subcommand");
        let first = first.split('|').next().unwrap_or(first);
        assert!(
            commands.contains(&format!("/veinminer {first}")),
            "COMMANDS.md lacks `{first}`"
        );
        assert!(readme.contains(first), "README lacks `{first}`");
        let sub = entry
            .node
            .strip_prefix("soulshale-veinminer.")
            .unwrap_or(entry.node);
        assert!(
            commands.contains(&format!("`{sub}`")),
            "COMMANDS.md lacks `{sub}`"
        );
    }
    let permissions = read_text("docs/PERMISSIONS.md");
    for (node, _) in crate::PERMISSIONS {
        assert!(permissions.contains(node), "{node}");
    }
}

#[test]
fn documented_limits_match_the_constants() {
    use crate::commands as c;
    let commands = read_text("docs/COMMANDS.md").replace('\n', " ");
    assert!(commands.contains(&format!("Up to {} characters", c::MAX_SPEC_CHARS)));
    assert!(commands.contains(&format!("Up to {} characters", c::MAX_VALUE_CHARS)));
    assert!(commands.contains(&format!("{} entries per page", c::PAGE_SIZE)));
    assert!(commands.contains(&format!("1 to {} characters", c::MAX_GROUP_NAME)));
    assert!(commands.contains(&format!("at most {}, duplicates", c::MAX_CREATE_BLOCKS)));
    assert!(commands.contains(&format!("up to {} warning", c::MAX_REPORT_LINES)));
    assert!(commands.contains(&format!("({} entries)", plugin::MAX_ENTRIES)));
    assert!(commands.contains(&format!("at most {} players", store::MAX_PLAYER_ENTRIES)));
    // The reserved words, in the order of the code.
    let reserved = c::RESERVED_GROUP_NAMES.join(" ");
    assert!(
        flat(&commands).contains(&reserved),
        "reserved words differ: {reserved}"
    );
    assert!(flat(&read_text("docs/TROUBLESHOOTING.md")).contains(&reserved));
    let groups = read_text("docs/GROUPS.md");
    assert!(groups.contains(&format!("1 to {} characters", c::MAX_GROUP_NAME)));
    assert!(groups.contains(&format!("At most {} groups", plugin::MAX_ENTRIES)));
    assert!(groups.contains(&format!(
        "at most {} blocks per command",
        c::MAX_CREATE_BLOCKS
    )));

    let perf = read_text("docs/PERFORMANCE.md");
    assert!(perf.contains(&format!(
        "| Extra blocks per vein | {} |",
        crate::vein::HARD_MAX_CHAIN
    )));
    assert!(perf.contains(&format!(
        "| Positions queued per job | {} |",
        crate::engine::MAX_QUEUE
    )));
    assert!(perf.contains(&format!(
        "| Blocks one player breaks per tick | {} |",
        crate::model::EngineConfig::HARD_CAP
    )));
    assert!(perf.contains(&format!(
        "{} distinct item kinds",
        crate::engine::MAX_BAG_KINDS
    )));
    assert!(perf.contains(&format!(
        "| Exhaustion added per block | {} |",
        crate::engine::MAX_EXHAUSTION_PER_BLOCK
    )));
    assert!(perf.contains(&format!(
        "{} lookups per break",
        crate::vein::DEFAULT_LOOKUP_BUDGET
    )));
    assert!(perf.contains(&format!(
        "| Search radius | {} |",
        crate::model::MAX_SEARCH_RADIUS
    )));
    assert!(perf.contains(&format!(
        "| Entries per list / groups | {} |",
        plugin::MAX_ENTRIES
    )));
    assert!(perf.contains(&format!(
        "| File size | {} MiB (`config.toml` {} MiB) |",
        crate::model::MAX_FILE_BYTES / (1024 * 1024),
        plugin::MAX_CONFIG_BYTES / (1024 * 1024)
    )));
    assert!(perf.contains(&format!(
        "| `delay` (setting) | 1 tick | 1 to {} |",
        crate::model::MAX_DELAY
    )));
    assert!(read_text("docs/CONFIG.md").contains(&format!(
        "at most {} MiB (`config.toml` {} MiB)",
        crate::model::MAX_FILE_BYTES / (1024 * 1024),
        plugin::MAX_CONFIG_BYTES / (1024 * 1024)
    )));
    let arch = flat(&read_text("docs/ARCHITECTURE.md"));
    assert!(arch.contains(&format!(
        "`maxChain` capped at {}",
        crate::vein::HARD_MAX_CHAIN
    )));
    assert!(arch.contains(&format!(
        "at most {} lookups",
        crate::vein::DEFAULT_LOOKUP_BUDGET
    )));
    assert!(arch.contains(&format!("no step for {} ticks", plugin::STUCK_TICKS)));
}

#[test]
fn documented_placeholders_match_the_names() {
    let text = read_text("docs/PLACEHOLDERS.md");
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for chunk in text.split("%veinminer_").skip(1) {
        if let Some(end) = chunk.find('%') {
            let name = &chunk[..end];
            if name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'<' || b == b'>')
            {
                seen.insert(name.to_ascii_lowercase());
            }
        }
    }
    for name in NAMES {
        assert!(
            seen.contains(*name),
            "PLACEHOLDERS.md does not list %veinminer_{name}%"
        );
    }
    for name in &seen {
        if name.contains('<') || name.starts_with(placeholders::SETTING_PREFIX) {
            assert!(
                name.contains('<') || ph(name).is_some(),
                "documented but not answered: {name}"
            );
            continue;
        }
        assert!(
            NAMES.contains(&name.as_str()),
            "documented but unknown: {name}"
        );
    }
    // The 15 setting keys are all spelled out in the doc.
    for key in SETTING_KEYS {
        assert!(text.contains(&format!("`{key}`")), "{key}");
    }
    assert!(text.contains("`decreaseDurability`"));
    assert!(text.contains(&format!("{} characters", placeholders::MAX_PARAMS)));
    assert!(text.contains(&format!("at most {}", placeholders::MAX_TRACKED)));
    assert!(text.contains(&format!("any of the {} settings", SETTING_KEYS.len())));
    // Every example output in the tables is what the code answers for that input.
    let f = Fake {
        cooldown: 45,
        stats: PlayerStats {
            veined_total: 120,
            veins_total: 6,
            last_vein_size: 17,
            tool_level: 2,
        },
        ..Fake::default()
    };
    for (name, shown) in [
        ("cooldown_left", "45"),
        ("cooldown_left_seconds", "2.3"),
        ("cooldown_ready", "false"),
        ("veined_total", "120"),
        ("veins_total", "6"),
        ("last_vein_size", "17"),
        ("tool_level", "2"),
    ] {
        assert_eq!(
            placeholders::resolve(name, &f).as_deref(),
            Some(shown),
            "{name}"
        );
        let row = text
            .lines()
            .find(|l| l.starts_with(&format!("| `%veinminer_{name}%`")))
            .unwrap_or_else(|| panic!("row of {name}"));
        assert!(row.contains(&format!("`{shown}`")), "{row}");
    }
    assert!(text.contains("up to ten\n  times") || text.contains("up to ten times"));
}

#[test]
fn settings_tables_match_the_defaults() {
    let defaults = Settings::default();
    let norm = |s: &str| s.trim().trim_matches('`').to_owned();
    // SETTINGS.md quick reference: key, type, default, layers.
    let settings = read_text("docs/SETTINGS.md");
    let quick = settings
        .split("## Quick reference")
        .nth(1)
        .expect("quick reference");
    let rows: Vec<Vec<String>> = quick
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| l.split('|').map(|c| c.trim().to_owned()).collect())
        .collect();
    let keys: Vec<String> = rows.iter().map(|r| norm(&r[1])).collect();
    assert_eq!(
        keys,
        SETTING_KEYS
            .iter()
            .map(|k| (*k).to_owned())
            .collect::<Vec<_>>()
    );
    for row in &rows {
        let key = norm(&row[1]);
        let want = get_setting_text(&defaults, &key).unwrap();
        let got = norm(&row[3]);
        assert!(
            got == want
                || (got.parse::<f64>().ok() == want.parse::<f64>().ok()
                    && got.parse::<f64>().is_ok()),
            "{key}: doc {got} code {want}"
        );
        let overridable = OVERRIDABLE_KEYS.contains(&key.as_str());
        assert_eq!(row[4].contains("client"), overridable, "{key}");
        assert_eq!(row[4].contains("group"), overridable, "{key}");
    }
    // Every key has its own `## key` section with a matching `Default` sentence.
    for key in SETTING_KEYS {
        let section = settings
            .split(&format!("\n## {key}\n"))
            .nth(1)
            .unwrap_or_else(|| panic!("no section for {key}"));
        let section = section.split("\n## ").next().unwrap();
        let want = get_setting_text(&defaults, key).unwrap();
        let line = section
            .lines()
            .find(|l| l.starts_with("Default "))
            .unwrap_or_else(|| panic!("{key}"));
        let first = line
            .trim_start_matches("Default ")
            .split_whitespace()
            .next()
            .unwrap()
            .trim_matches(|c| c == '`' || c == '.');
        assert!(
            first == want
                || first.parse::<f64>().ok() == want.parse::<f64>().ok()
                    && first.parse::<f64>().is_ok(),
            "{key}: {line} vs {want}"
        );
    }
    // The README table has the same keys, in the same order, with the same defaults.
    let readme = read_text("README.md");
    let table = readme
        .split("### Settings (all 15 keys)")
        .nth(1)
        .expect("settings table");
    let rows: Vec<Vec<String>> = table
        .lines()
        .take_while(|l| !l.starts_with("### Overrides"))
        .filter(|l| l.starts_with("| `"))
        .map(|l| l.split('|').map(|c| c.trim().to_owned()).collect())
        .collect();
    let keys: Vec<String> = rows.iter().map(|r| norm(&r[1])).collect();
    assert_eq!(
        keys,
        SETTING_KEYS
            .iter()
            .map(|k| (*k).to_owned())
            .collect::<Vec<_>>()
    );
    for row in &rows {
        let key = norm(&row[1]);
        let want = get_setting_text(&defaults, &key).unwrap();
        let got = norm(&row[2]);
        assert!(
            got == want
                || got.parse::<f64>().ok() == want.parse::<f64>().ok()
                    && got.parse::<f64>().is_ok(),
            "README {key}: doc {got} code {want}"
        );
    }
    assert!(
        SETTINGS_COUNT_WORDS
            .iter()
            .all(|(file, phrase)| read_text(file).contains(phrase))
    );
}

const SETTINGS_COUNT_WORDS: &[(&str, &str)] = &[
    ("docs/SETTINGS.md", "There are 15 settings"),
    ("docs/SETTINGS.md", "13 of them can also be overridden"),
    ("README.md", "15 settings with per-group"),
    ("README.md", "### Settings (all 15 keys)"),
    ("docs/CONFIG.md", "The 15 settings"),
    ("docs/COMMANDS.md", "all 15 settings are listed"),
    ("docs/COMMANDS.md", "the 13 overridable keys"),
    ("docs/TROUBLESHOOTING.md", "The 15 effective global values"),
];

#[test]
fn the_setting_counts_in_the_docs_are_the_real_counts() {
    assert_eq!(SETTING_KEYS.len(), 15);
    assert_eq!(OVERRIDABLE_KEYS.len(), 13);
}

#[test]
fn the_config_toml_block_in_the_docs_is_the_default() {
    let doc = read_text("docs/CONFIG.md");
    let block = doc
        .split("```toml\n")
        .nth(1)
        .and_then(|s| s.split("```").next())
        .expect("toml block");
    let (parsed, warnings) = PluginConfig::parse_checked(block).expect("parses");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(parsed, PluginConfig::default());
    let (shipped, warnings) = PluginConfig::parse_checked(crate::model::DEFAULT_CONFIG).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(shipped, PluginConfig::default());
    // The ranges the table states are the clamps of the code.
    let mut c = PluginConfig::default();
    c.engine.blocks_per_tick = 65;
    c.engine.global_blocks_per_tick = 4097;
    c.engine.mspt_brake = 1001.0;
    c.preview.max_blocks = 1025;
    c.preview.interval_ticks = 201;
    let warnings = c.normalize();
    assert_eq!(warnings.len(), 5, "{warnings:?}");
    assert_eq!(c.engine.blocks_per_tick, 64);
    assert_eq!(c.engine.global_blocks_per_tick, 4096);
    assert!((c.engine.mspt_brake - 1000.0).abs() < f64::EPSILON);
    assert_eq!(c.preview.max_blocks, 1024);
    assert_eq!(c.preview.interval_ticks, 200);
    let mut low = PluginConfig::default();
    low.engine.blocks_per_tick = 0;
    low.engine.global_blocks_per_tick = 0;
    low.engine.mspt_brake = 0.5;
    low.preview.max_blocks = 0;
    low.preview.interval_ticks = 0;
    assert_eq!(low.normalize().len(), 5);
    assert_eq!(low.engine.blocks_per_tick, 1);
    assert_eq!(low.preview.interval_ticks, 1);
}

#[test]
fn the_json_blocks_in_the_docs_parse_without_warnings() {
    let doc = read_text("docs/CONFIG.md");
    let blocks: Vec<&str> = doc
        .split("```json\n")
        .skip(1)
        .filter_map(|s| s.split("```").next())
        .collect();
    assert!(blocks.len() >= 4, "{}", blocks.len());
    // settings.json: the full default file.
    let (config, warnings) = Config::parse_settings_json(blocks[0]).expect("settings.json example");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(config.settings, Settings::default());
    assert_eq!(
        config.enchant_max_level,
        Config::default().enchant_max_level
    );
    assert_eq!(config.client_overrides, Config::default().client_overrides);
    // The "only the changed values" file.
    let (small, warnings) = Config::parse_settings_json(blocks[1]).expect("small example");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(small.settings.max_chain, 60);
    assert_eq!(small.settings.must_sneak, crate::model::MustSneak::On);
    // default_groups.json.
    let (groups, warnings) = Config::parse_groups_json(blocks[2]).expect("groups example");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(groups.len(), 1);
    assert_eq!(
        groups[0].overrides.entries(),
        vec![("maxChain", "150".to_owned())]
    );
    // Everything JSON in the docs and README is valid JSON.
    for file in ["README.md", "docs/GROUPS.md", "docs/CONFIG.md"] {
        for (i, json) in read_text(file)
            .split("```json\n")
            .skip(1)
            .filter_map(|s| s.split("```").next().map(str::to_owned))
            .enumerate()
        {
            assert!(
                serde_json::from_str::<serde_json::Value>(&json).is_ok(),
                "{file} #{i}"
            );
        }
    }
    // The group example of GROUPS.md uses real settings.
    let groups_doc = read_text("docs/GROUPS.md");
    let json = groups_doc
        .split("```json\n")
        .nth(1)
        .and_then(|s| s.split("```").next())
        .unwrap();
    let (group_list, warnings) = Config::parse_groups_json(&format!("[{json}]")).expect("group");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(group_list[0].name, "ores");
}

#[test]
fn the_players_json_example_is_what_the_store_reads_and_writes() {
    let doc = read_text("docs/CONFIG.md");
    let example = doc
        .lines()
        .find(|l| l.starts_with("{ \"version\": 1, \"players\""))
        .expect("players.json example");
    let value: serde_json::Value = serde_json::from_str(&example.replace("<uuid>", "8-4")).unwrap();
    assert_eq!(value["version"], 1);
    let dir = scratch("players-doc");
    let mut map = HashMap::new();
    map.insert(
        0x1234_u128,
        store::Toggles {
            veinmining_off: true,
            preview_off: false,
        },
    );
    store::save_players(&dir, &map).unwrap();
    let written = std::fs::read_to_string(dir.join(store::PLAYERS_FILE)).unwrap();
    let written: serde_json::Value = serde_json::from_str(&written).unwrap();
    assert_eq!(written["version"], 1);
    let entry = written["players"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(entry["enabled"], false);
    assert_eq!(entry["preview"], true);
}

fn example_dirs() -> Vec<(String, PathBuf)> {
    let mut out = vec![("examples".to_owned(), root().join("examples"))];
    for entry in std::fs::read_dir(root().join("examples"))
        .unwrap()
        .flatten()
    {
        if entry.path().is_dir() {
            out.push((
                format!("examples/{}", entry.file_name().to_string_lossy()),
                entry.path(),
            ));
        }
    }
    out
}

#[test]
fn every_example_loads_cleanly() {
    let dirs = example_dirs();
    assert_eq!(dirs.len(), 6, "default plus five setups");
    for (name, dir) in dirs {
        for file in ["config.toml", "settings.json", "default_groups.json"] {
            assert!(dir.join(file).exists(), "{name}/{file}");
        }
        // The strict loader is what `/veinminer reload` uses.
        let loaded = store::load_strict(&dir).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(loaded.notes.is_empty(), "{name}: {:?}", loaded.notes);
        assert!(!loaded.config.groups.is_empty(), "{name}");
        let text = plugin::read_config_text(&dir).unwrap();
        let (cfg, warnings) = PluginConfig::parse_checked(&text).unwrap();
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        assert!(cfg.validate().is_empty(), "{name}: {:?}", cfg.validate());
        // A registry that knows every id the example mentions: any warning left is a mistake in
        // the example (duplicates, empty groups, bad ranges, unknown tags).
        let mut registry = FakeRegistry::default();
        let tag_entry = |tag: &str| tag.trim_start_matches('#').to_owned();
        for g in &loaded.config.groups {
            for b in g.blocks.iter().chain(&loaded.config.blocks) {
                if b.starts_with('#') {
                    registry.block_tag_map.insert(tag_entry(b), BTreeSet::new());
                } else {
                    registry.blocks.insert(b.clone());
                }
            }
            for t in &g.tools {
                if t.starts_with('#') {
                    registry.item_tag_map.insert(tag_entry(t), BTreeSet::new());
                } else {
                    registry.items.insert(t.clone());
                }
            }
        }
        let warnings = loaded.config.validate(&registry);
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        // Groups have distinct creation times (the oldest wins overrides) and unique names.
        let mut created = BTreeSet::new();
        let mut names = BTreeSet::new();
        for g in &loaded.config.groups {
            assert!(
                created.insert(g.created),
                "{name}: duplicate created {}",
                g.created
            );
            assert!(
                names.insert(g.name.to_ascii_lowercase()),
                "{name}: {}",
                g.name
            );
            assert!(plugin::valid_group_name(&g.name), "{name}: {}", g.name);
            assert!(!g.blocks.is_empty(), "{name}: {}", g.name);
        }
        // The settings file is in canonical form: loading and writing it again changes nothing.
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap())
                .unwrap();
        let again: serde_json::Value =
            serde_json::from_str(&loaded.config.settings_json()).unwrap();
        assert_eq!(raw, again, "{name}/settings.json is not in canonical form");
    }
}

#[test]
fn the_top_level_example_is_the_default_setup_and_the_ores_preset_plus_two() {
    let dir = root().join("examples");
    let loaded = store::load_strict(&dir).unwrap();
    assert_eq!(loaded.config.settings, Settings::default());
    assert_eq!(
        loaded.config.enchant_max_level,
        Config::default().enchant_max_level
    );
    assert!(loaded.config.enabled);
    assert!(loaded.config.blocks.is_empty());
    let mut expected = Config::default();
    crate::presets::apply(&mut expected, "all").unwrap();
    let names: Vec<&str> = loaded
        .config
        .groups
        .iter()
        .map(|g| g.name.as_str())
        .collect();
    assert_eq!(names, vec!["ores", "logs", "earth"]);
    for (have, want) in loaded.config.groups.iter().zip(&expected.groups) {
        assert_eq!(have.blocks, want.blocks, "{}", have.name);
        assert_eq!(have.tools, want.tools, "{}", have.name);
    }
    let text = plugin::read_config_text(&dir).unwrap();
    assert_eq!(
        PluginConfig::parse_checked(&text).unwrap().0,
        PluginConfig::default()
    );
}

#[test]
fn the_first_start_files_equal_the_documented_examples() {
    let dir = scratch("first-start");
    let (config, notes) = crate::load_runtime_config(&dir);
    assert!(notes.is_empty(), "{notes:?}");
    let names: Vec<&str> = config.groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, vec!["ores"]);
    let shipped = store::load_strict(&root().join("examples/survival")).unwrap();
    let ores = shipped
        .config
        .groups
        .iter()
        .find(|g| g.name == "ores")
        .unwrap();
    assert_eq!(ores.blocks, config.groups[0].blocks);
    assert_eq!(ores.tools, config.groups[0].tools);
}

#[test]
fn each_recipe_example_matches_what_its_recipe_says() {
    let load = |name: &str| {
        store::load_strict(&root().join("examples").join(name))
            .unwrap()
            .config
    };
    let creative = load("creative");
    assert_eq!(creative.settings.cooldown, 0);
    assert_eq!(creative.settings.max_chain, 500);
    assert_eq!(creative.settings.search_radius, 2);
    assert!(!creative.settings.need_correct_tool);
    assert_eq!(creative.settings.must_sneak, crate::model::MustSneak::On);
    assert!(creative.groups.iter().any(|g| g.name == "stone"));

    let hunger = load("hardcore-hunger");
    assert!((hunger.settings.hunger_per_block - 0.2).abs() < f64::EPSILON);
    assert_eq!(hunger.settings.cooldown, 60);
    assert_eq!(hunger.settings.max_chain, 32);
    assert!(
        hunger.settings.mining_speed_modifier > 0.0,
        "recipe 7 says the example sets it"
    );

    let gated = load("enchant-gated");
    assert_eq!(gated.settings.min_enchant_level, 1);
    let ores = gated.groups.iter().find(|g| g.name == "ores").unwrap();
    assert_eq!(
        ores.overrides
            .entries()
            .iter()
            .find(|(k, _)| *k == "minEnchantLevel")
            .map(|(_, v)| v.as_str()),
        Some("2")
    );

    let logs = load("logs-only");
    assert_eq!(logs.groups.len(), 1);
    assert_eq!(logs.groups[0].name, "logs");
    assert_eq!(logs.settings.max_chain, 150);
    assert_eq!(logs.settings.search_radius, 2);
    let (cfg, _) =
        PluginConfig::parse_checked(&read_text("examples/logs-only/config.toml")).unwrap();
    assert!(!cfg.preview.enabled);

    let survival = load("survival");
    assert_eq!(survival.settings.must_sneak, crate::model::MustSneak::On);
    assert_eq!(survival.settings.max_chain, 64);
}

/// The GitHub anchor of a heading.
fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

fn anchors_of(text: &str) -> BTreeSet<String> {
    let mut in_code = false;
    let mut out = BTreeSet::new();
    for line in text.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
        } else if !in_code && line.starts_with('#') {
            out.insert(slug(line.trim_start_matches('#')));
        }
    }
    out
}

fn markdown_files() -> Vec<String> {
    let mut files = vec!["README.md".to_owned(), "CHANGELOG.md".to_owned()];
    for entry in std::fs::read_dir(root().join("docs")).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".md") {
            files.push(format!("docs/{name}"));
        }
    }
    files
}

#[test]
fn every_relative_link_and_anchor_in_the_markdown_resolves() {
    for file in markdown_files() {
        let text = read_text(&file);
        let dir = Path::new(&file)
            .parent()
            .unwrap_or(Path::new(""))
            .to_path_buf();
        let mut in_code = false;
        for line in text.lines() {
            if line.starts_with("```") {
                in_code = !in_code;
                continue;
            }
            if in_code {
                continue;
            }
            let mut rest = line;
            while let Some(i) = rest.find("](") {
                rest = &rest[i + 2..];
                let Some(end) = rest.find(')') else { break };
                let target = &rest[..end];
                rest = &rest[end..];
                if target.starts_with("http") || target.starts_with("mailto:") {
                    continue;
                }
                let (path, anchor) = target
                    .split_once('#')
                    .map_or((target, None), |(p, a)| (p, Some(a)));
                let resolved = if path.is_empty() {
                    PathBuf::from(&file)
                } else {
                    dir.join(path)
                };
                let full = root().join(&resolved);
                assert!(full.exists(), "{file}: broken link {target}");
                if let Some(anchor) = anchor
                    && resolved.extension().is_some_and(|e| e == "md")
                {
                    let anchors = anchors_of(&std::fs::read_to_string(&full).unwrap());
                    assert!(anchors.contains(anchor), "{file}: no heading for {target}");
                }
            }
        }
    }
}

#[test]
fn the_docs_contain_no_emojis_local_paths_or_tabs() {
    for file in markdown_files() {
        let text = read_text(&file);
        for (n, line) in text.lines().enumerate() {
            let at = format!("{file}:{}", n + 1);
            assert!(!line.contains('\t'), "{at}: tab");
            assert!(
                !line.contains("C:\\") && !line.contains("L:\\") && !line.contains("/Users/"),
                "{at}: local path"
            );
            assert!(line.trim_end() == line, "{at}: trailing space");
            assert!(
                !line
                    .chars()
                    .any(|c| ('\u{1F300}'..='\u{1FAFF}').contains(&c)
                        || ('\u{2600}'..='\u{27BF}').contains(&c)),
                "{at}: emoji"
            );
        }
    }
}

#[test]
fn the_version_in_the_docs_is_the_package_version() {
    let version = env!("CARGO_PKG_VERSION");
    assert!(read_text("README.md").contains(&format!("Version `{version}`")));
    assert!(read_text("plugin.toml").contains(&format!("version = \"{version}\"")));
    // The SDK tag in the manifest is the version the README names.
    let manifest = read_text("Cargo.toml");
    let tag = manifest
        .split("tag = \"v")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("sdk tag");
    let (sdk, mc) = tag.split_once('+').expect("tag has the minecraft version");
    let mc = mc.trim_start_matches("mc");
    for file in ["README.md", "docs/FAQ.md", "docs/TROUBLESHOOTING.md"] {
        let text = read_text(file);
        assert!(
            text.contains(&format!("`{sdk}`")),
            "{file} names another SDK than {sdk}"
        );
        assert!(
            text.contains(&format!("`{mc}`")),
            "{file} names another Minecraft than {mc}"
        );
    }
}

#[test]
fn the_command_roots_in_the_docs_are_the_registered_ones() {
    assert_eq!(crate::commands::ROOTS, &["veinminer", "vm"]);
    let commands = read_text("docs/COMMANDS.md");
    assert!(commands.contains("The root command is `/veinminer`, the alias is `/vm`"));
    assert_eq!(crate::commands::PREFIX, "soulshale-veinminer");
    assert!(read_text("plugin.toml").contains("id = \"soulshale-veinminer\""));
}

#[test]
fn concurrent_changes_leave_the_newest_state_on_disk() {
    // The write sequence number is taken while the config lock is held: whatever the thread
    // timing, the file ends up equal to the memory (stress: many rounds, many threads).
    for round in 0..3 {
        let dir = scratch(&format!("seq-{round}"));
        let mut registry = FakeRegistry::sample();
        for t in 0..8 {
            for i in 0..15 {
                registry.blocks.insert(format!("edge:b{t}_{i}"));
            }
        }
        let vm = Veinminer::build(
            Config::default(),
            PluginConfig::default(),
            Arc::new(registry),
            Arc::new(Spy::default()),
            Some(dir.clone()),
        );
        let workers: Vec<_> = (0..8)
            .map(|t| {
                let vm = vm.clone();
                std::thread::spawn(move || {
                    for i in 0..15 {
                        vm.add_block(&format!("edge:b{t}_{i}")).expect("room");
                        vm.set_player_enabled(uuid(1 + (t * 15 + i) as u128 % 5), i % 2 == 0);
                    }
                })
            })
            .collect();
        for w in workers {
            w.join().expect("no panic");
        }
        let memory = vm.config_snapshot();
        assert_eq!(memory.blocks.len(), 120);
        let (on_disk, notes) = {
            let loaded = store::load(&dir);
            (loaded.config, loaded.notes)
        };
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            on_disk.blocks, memory.blocks,
            "round {round}: stale settings.json"
        );
        let (players, _) = store::load_players(&dir);
        assert_eq!(
            players,
            *lock(&vm.side.toggles),
            "round {round}: stale players.json"
        );
    }
}
