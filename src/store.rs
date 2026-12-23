//! Loading and saving `settings.json` and `default_groups.json` in the plugin data dir.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{Config, MAX_FILE_BYTES, clip};

pub const SETTINGS_FILE: &str = "settings.json";
pub const GROUPS_FILE: &str = "default_groups.json";

/// What a load found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub config: Config,
    /// Warnings and "moved a broken file to ..." notes.
    pub notes: Vec<String>,
}

/// What reading one file gave.
enum Read_ {
    Missing,
    Text(String),
    /// Unusable content (too large, not UTF-8): quarantine it.
    Broken(String),
    /// The file could not be read at all (permissions ...): keep it where it is.
    Unreadable(String),
}

fn read_bounded(path: &Path) -> Read_ {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Read_::Missing,
        Err(e) => return Read_::Unreadable(e.to_string()),
    };
    // One byte more than allowed tells "too large" apart without reading a huge file.
    let mut bytes = Vec::new();
    if let Err(e) = file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes) {
        return Read_::Unreadable(e.to_string());
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Read_::Broken(format!("file too large (more than {MAX_FILE_BYTES} bytes)"));
    }
    match String::from_utf8(bytes) {
        Ok(s) => Read_::Text(s),
        Err(_) => Read_::Broken("not valid UTF-8".to_owned()),
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Renames a broken file to `<name>.corrupt-<unix>` (`-2`, `-3` ... if that exists) and returns
/// the note to show.
fn quarantine(dir: &Path, file: &str, why: &str) -> String {
    let from = dir.join(file);
    let now = unix_now();
    for attempt in 1..=1000u32 {
        let name = if attempt == 1 {
            format!("{file}.corrupt-{now}")
        } else {
            format!("{file}.corrupt-{now}-{attempt}")
        };
        let to = dir.join(&name);
        if to.exists() {
            continue;
        }
        return match fs::rename(&from, &to) {
            Ok(()) => format!(
                "{file} is unusable ({}); moved it to {name} and using defaults",
                clip(why)
            ),
            Err(e) => format!(
                "{file} is unusable ({}) and could not be moved aside ({e}); using defaults",
                clip(why)
            ),
        };
    }
    format!("{file} is unusable ({}); using defaults", clip(why))
}

/// Loads both files from `dir`. A missing file gives defaults silently. A file that fails to
/// parse is renamed to `<name>.corrupt-<unix seconds>` (quarantine), a note is added and the
/// default is used; this never fails.
#[must_use]
pub fn load(dir: &Path) -> Loaded {
    let mut loaded = Loaded::default();

    let settings_path = path_of(dir, SETTINGS_FILE);
    match read_bounded(&settings_path) {
        Read_::Missing => {}
        Read_::Text(text) => match Config::parse_settings_json(&text) {
            Ok((config, warnings)) => {
                loaded.config = config;
                loaded.notes.extend(
                    warnings
                        .into_iter()
                        .map(|w| format!("{SETTINGS_FILE}: {w}")),
                );
            }
            Err(e) => loaded.notes.push(quarantine(dir, SETTINGS_FILE, &e)),
        },
        Read_::Broken(why) => loaded.notes.push(quarantine(dir, SETTINGS_FILE, &why)),
        Read_::Unreadable(e) => loaded.notes.push(format!(
            "{SETTINGS_FILE} could not be read ({}); using defaults",
            clip(&e)
        )),
    }

    let groups_path = path_of(dir, GROUPS_FILE);
    match read_bounded(&groups_path) {
        Read_::Missing => {}
        Read_::Text(text) => match Config::parse_groups_json(&text) {
            Ok((groups, warnings)) => {
                loaded.config.groups = groups;
                loaded
                    .notes
                    .extend(warnings.into_iter().map(|w| format!("{GROUPS_FILE}: {w}")));
            }
            Err(e) => loaded.notes.push(quarantine(dir, GROUPS_FILE, &e)),
        },
        Read_::Broken(why) => loaded.notes.push(quarantine(dir, GROUPS_FILE, &why)),
        Read_::Unreadable(e) => loaded.notes.push(format!(
            "{GROUPS_FILE} could not be read ({}); using defaults",
            clip(&e)
        )),
    }
    loaded
}

/// Loads both files like [`load`] but never changes anything on disk and never falls back to
/// defaults for a broken file: for `/veinminer reload`, where a typo must keep the running
/// config. A missing file still means defaults.
///
/// # Errors
/// One text per unusable file.
pub fn load_strict(dir: &Path) -> Result<Loaded, Vec<String>> {
    let mut loaded = Loaded::default();
    let mut errors = Vec::new();
    match read_bounded(&path_of(dir, SETTINGS_FILE)) {
        Read_::Missing => {}
        Read_::Text(text) => match Config::parse_settings_json(&text) {
            Ok((config, warnings)) => {
                loaded.config = config;
                loaded.notes.extend(
                    warnings
                        .into_iter()
                        .map(|w| format!("{SETTINGS_FILE}: {w}")),
                );
            }
            Err(e) => errors.push(format!("{SETTINGS_FILE}: {}", clip(&e))),
        },
        Read_::Broken(why) | Read_::Unreadable(why) => {
            errors.push(format!("{SETTINGS_FILE}: {}", clip(&why)));
        }
    }
    match read_bounded(&path_of(dir, GROUPS_FILE)) {
        Read_::Missing => {}
        Read_::Text(text) => match Config::parse_groups_json(&text) {
            Ok((groups, warnings)) => {
                loaded.config.groups = groups;
                loaded
                    .notes
                    .extend(warnings.into_iter().map(|w| format!("{GROUPS_FILE}: {w}")));
            }
            Err(e) => errors.push(format!("{GROUPS_FILE}: {}", clip(&e))),
        },
        Read_::Broken(why) | Read_::Unreadable(why) => {
            errors.push(format!("{GROUPS_FILE}: {}", clip(&why)));
        }
    }
    if errors.is_empty() {
        Ok(loaded)
    } else {
        Err(errors)
    }
}

/// The file of the per-player toggles.
pub const PLAYERS_FILE: &str = "players.json";
/// Most players `players.json` holds (only players that differ from the defaults are stored).
pub const MAX_PLAYER_ENTRIES: usize = 5000;

/// What one player switched off. Only the non-default values are stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Toggles {
    /// `/veinminer player off`.
    pub veinmining_off: bool,
    /// `/veinminer preview off`.
    pub preview_off: bool,
}

impl Toggles {
    /// Both switches are at their defaults (nothing to store).
    #[must_use]
    pub fn is_default(&self) -> bool {
        !self.veinmining_off && !self.preview_off
    }
}

/// `players.json`: `{"version":1,"players":{"<uuid>":{"enabled":false,"preview":false}}}`.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct PlayersFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    players: std::collections::BTreeMap<String, PlayerEntry>,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct PlayerEntry {
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default = "yes")]
    preview: bool,
}

fn yes() -> bool {
    true
}

/// A player id as the dashed UUID text (`8-4-4-4-12` lower-case hex).
#[must_use]
pub fn uuid_text(id: u128) -> String {
    let h = format!("{id:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        h.get(0..8).unwrap_or_default(),
        h.get(8..12).unwrap_or_default(),
        h.get(12..16).unwrap_or_default(),
        h.get(16..20).unwrap_or_default(),
        h.get(20..32).unwrap_or_default()
    )
}

/// Parses a UUID text (dashes optional, any letter case) into a player id.
#[must_use]
pub fn parse_uuid(text: &str) -> Option<u128> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

/// Loads `players.json`: a missing file is empty, an unusable file is moved aside (like the
/// other files) and the toggles start empty. Entries with defaults, bad ids and everything beyond
/// [`MAX_PLAYER_ENTRIES`] are dropped. Never fails.
#[must_use]
pub fn load_players(dir: &Path) -> (std::collections::HashMap<u128, Toggles>, Vec<String>) {
    let mut out = std::collections::HashMap::new();
    let mut notes = Vec::new();
    let path = path_of(dir, PLAYERS_FILE);
    let text = match read_bounded(&path) {
        Read_::Missing => return (out, notes),
        Read_::Text(t) => t,
        Read_::Broken(why) => {
            notes.push(quarantine(dir, PLAYERS_FILE, &why));
            return (out, notes);
        }
        Read_::Unreadable(e) => {
            notes.push(format!(
                "{PLAYERS_FILE} could not be read ({}); toggles start empty",
                clip(&e)
            ));
            return (out, notes);
        }
    };
    let file: PlayersFile =
        match serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)) {
            Ok(f) => f,
            Err(e) => {
                notes.push(quarantine(dir, PLAYERS_FILE, &e.to_string()));
                return (out, notes);
            }
        };
    let mut skipped = 0usize;
    for (key, entry) in file.players {
        let Some(id) = parse_uuid(&key) else {
            skipped += 1;
            continue;
        };
        let toggles = Toggles {
            veinmining_off: !entry.enabled,
            preview_off: !entry.preview,
        };
        if toggles.is_default() {
            continue;
        }
        if out.len() >= MAX_PLAYER_ENTRIES {
            skipped += 1;
            continue;
        }
        out.insert(id, toggles);
    }
    if skipped > 0 {
        notes.push(format!(
            "{PLAYERS_FILE}: ignored {skipped} entr{} (bad id or more than {MAX_PLAYER_ENTRIES})",
            if skipped == 1 { "y" } else { "ies" }
        ));
    }
    (out, notes)
}

/// Writes `players.json` atomically (only the non-default toggles, at most
/// [`MAX_PLAYER_ENTRIES`], sorted by id so the file is stable).
///
/// # Errors
/// The I/O error text.
pub fn save_players(
    dir: &Path,
    toggles: &std::collections::HashMap<u128, Toggles>,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create the data directory: {e}"))?;
    let mut ids: Vec<u128> = toggles
        .iter()
        .filter(|(_, t)| !t.is_default())
        .map(|(id, _)| *id)
        .collect();
    ids.sort_unstable();
    ids.truncate(MAX_PLAYER_ENTRIES);
    let mut file = PlayersFile {
        version: 1,
        players: std::collections::BTreeMap::new(),
    };
    for id in ids {
        if let Some(t) = toggles.get(&id) {
            file.players.insert(
                uuid_text(id),
                PlayerEntry {
                    enabled: !t.veinmining_off,
                    preview: !t.preview_off,
                },
            );
        }
    }
    let text = serde_json::to_string_pretty(&file).map_err(|e| format!("{PLAYERS_FILE}: {e}"))?;
    write_atomic(dir, PLAYERS_FILE, &text)
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `content` to `dir/file` via a temp file in the same directory and a rename.
fn write_atomic(dir: &Path, file: &str, content: &str) -> Result<(), String> {
    if content.is_empty() {
        return Err(format!("{file}: refusing to write empty content"));
    }
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{file}.tmp-{}-{n}", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, dir.join(file))
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{file}: {e}"));
    }
    Ok(())
}

/// Writes both files atomically (temp file in the same dir, then rename).
///
/// # Errors
/// The I/O error text.
pub fn save(dir: &Path, config: &Config) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create the data directory: {e}"))?;
    write_atomic(dir, GROUPS_FILE, &config.groups_json())?;
    write_atomic(dir, SETTINGS_FILE, &config.settings_json())
}

/// The path of a file in `dir`.
#[must_use]
pub fn path_of(dir: &Path, file: &str) -> PathBuf {
    dir.join(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, MustSneak};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let p = std::env::temp_dir().join(format!(
                "vein-store-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn sample() -> Config {
        let mut c = Config::default();
        c.settings.max_chain = 250;
        c.settings.must_sneak = MustSneak::Inverted;
        c.settings.hunger_per_block = 0.25;
        c.blocks = vec!["#minecraft:logs".to_owned()];
        c.enchant_max_level = 5;
        c.client_overrides.search_radius = Some(2);
        c.groups = vec![Group {
            name: "ores".to_owned(),
            blocks: vec!["minecraft:coal_ore".to_owned()],
            tools: vec!["#minecraft:pickaxes".to_owned()],
            created: 1_700_000_000,
            ..Group::default()
        }];
        c
    }

    #[test]
    fn missing_files_give_defaults_silently() {
        let d = TempDir::new("missing");
        let l = load(&d.0);
        assert_eq!(l, Loaded::default());
        assert!(names(&d.0).is_empty());
    }

    #[test]
    fn missing_directory_is_silent_too() {
        let d = TempDir::new("nodir");
        let l = load(&d.0.join("nope"));
        assert_eq!(l, Loaded::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let d = TempDir::new("rt");
        let c = sample();
        save(&d.0, &c).unwrap();
        assert_eq!(names(&d.0), [GROUPS_FILE, SETTINGS_FILE]);
        let l = load(&d.0);
        assert_eq!(l.config, c);
        assert!(l.notes.is_empty(), "{:?}", l.notes);
    }

    #[test]
    fn save_creates_the_directory_and_leaves_no_temp_files() {
        let d = TempDir::new("mk");
        let sub = d.0.join("a").join("b");
        save(&sub, &sample()).unwrap();
        assert_eq!(names(&sub), [GROUPS_FILE, SETTINGS_FILE]);
        save(&sub, &sample()).unwrap();
        assert_eq!(names(&sub), [GROUPS_FILE, SETTINGS_FILE]);
    }

    #[test]
    fn save_overwrites_and_keeps_the_last_state() {
        let d = TempDir::new("over");
        let mut c = sample();
        save(&d.0, &c).unwrap();
        c.groups.clear();
        c.settings.cooldown = 7;
        save(&d.0, &c).unwrap();
        assert_eq!(load(&d.0).config, c);
    }

    #[test]
    fn save_fails_when_the_directory_is_a_file() {
        let d = TempDir::new("file");
        let f = d.0.join("blocker");
        fs::write(&f, "x").unwrap();
        assert!(save(&f, &sample()).is_err());
        assert!(save(&f.join("child"), &sample()).is_err());
    }

    #[test]
    fn corrupt_settings_are_quarantined_and_groups_survive() {
        let d = TempDir::new("corrupt");
        save(&d.0, &sample()).unwrap();
        fs::write(d.0.join(SETTINGS_FILE), "{ not json").unwrap();
        let l = load(&d.0);
        assert_eq!(l.config.settings, crate::model::Settings::default());
        assert_eq!(l.config.groups.len(), 1);
        assert_eq!(l.notes.len(), 1);
        assert!(
            l.notes[0].contains("settings.json.corrupt-"),
            "{:?}",
            l.notes
        );
        let n = names(&d.0);
        assert!(!n.contains(&SETTINGS_FILE.to_owned()));
        let q: Vec<_> = n
            .iter()
            .filter(|x| x.starts_with("settings.json.corrupt-"))
            .collect();
        assert_eq!(q.len(), 1);
        assert_eq!(fs::read_to_string(d.0.join(q[0])).unwrap(), "{ not json");
    }

    #[test]
    fn corrupt_groups_are_quarantined() {
        let d = TempDir::new("corrupt-groups");
        save(&d.0, &sample()).unwrap();
        fs::write(d.0.join(GROUPS_FILE), "[1,2,").unwrap();
        let l = load(&d.0);
        assert!(l.config.groups.is_empty());
        assert_eq!(l.config.settings.max_chain, 250);
        assert!(l.notes[0].contains("default_groups.json.corrupt-"));
    }

    #[test]
    fn repeated_corruption_never_overwrites_a_quarantined_file() {
        let d = TempDir::new("repeat");
        for i in 0..5 {
            fs::write(d.0.join(SETTINGS_FILE), format!("broken {i}")).unwrap();
            let _ = load(&d.0);
        }
        let n = names(&d.0);
        assert_eq!(n.len(), 5, "{n:?}");
        assert!(n.iter().all(|x| x.starts_with("settings.json.corrupt-")));
    }

    #[test]
    fn wrong_json_shapes_are_quarantined() {
        for (i, text) in ["", "   ", "null", "42", "\"x\"", "[1]", "{\"settings\": 5}"]
            .into_iter()
            .enumerate()
        {
            let d = TempDir::new(&format!("shape{i}"));
            fs::write(d.0.join(SETTINGS_FILE), text).unwrap();
            let l = load(&d.0);
            assert_eq!(l.config, Config::default(), "{text}");
            assert_eq!(l.notes.len(), 1, "{text}");
            assert!(!d.0.join(SETTINGS_FILE).exists(), "{text}");
        }
    }

    #[test]
    fn non_utf8_is_quarantined() {
        let d = TempDir::new("utf8");
        fs::write(d.0.join(SETTINGS_FILE), [0xff, 0xfe, 0x00, 0x7b]).unwrap();
        let l = load(&d.0);
        assert_eq!(l.config, Config::default());
        assert!(l.notes[0].contains("UTF-8"));
    }

    #[test]
    fn oversized_files_are_quarantined_without_parsing() {
        let d = TempDir::new("huge");
        let big = vec![b' '; MAX_FILE_BYTES + 10];
        fs::write(d.0.join(GROUPS_FILE), &big).unwrap();
        let l = load(&d.0);
        assert!(l.config.groups.is_empty());
        assert!(l.notes[0].contains("too large"), "{:?}", l.notes);
        assert!(!d.0.join(GROUPS_FILE).exists());
    }

    #[test]
    fn file_at_the_limit_is_still_read() {
        let d = TempDir::new("limit");
        let mut text = String::from("{\"blocks\":[]}");
        while text.len() < MAX_FILE_BYTES {
            text.push(' ');
        }
        assert_eq!(text.len(), MAX_FILE_BYTES);
        fs::write(d.0.join(SETTINGS_FILE), &text).unwrap();
        let l = load(&d.0);
        assert!(l.notes.is_empty(), "{:?}", l.notes);
        assert!(d.0.join(SETTINGS_FILE).exists());
    }

    #[test]
    fn bom_files_load() {
        let d = TempDir::new("bom");
        let c = sample();
        fs::write(
            d.0.join(SETTINGS_FILE),
            format!("\u{feff}{}", c.settings_json()),
        )
        .unwrap();
        fs::write(
            d.0.join(GROUPS_FILE),
            format!("\u{feff}{}", c.groups_json()),
        )
        .unwrap();
        let l = load(&d.0);
        assert_eq!(l.config, c);
        assert!(l.notes.is_empty());
    }

    #[test]
    fn unknown_fields_and_clamping_produce_notes_but_load() {
        let d = TempDir::new("notes");
        fs::write(
            d.0.join(SETTINGS_FILE),
            r#"{"settings":{"searchRadius":9,"decreaseDurability":false,"bogus":1},"extra":true}"#,
        )
        .unwrap();
        let l = load(&d.0);
        assert_eq!(l.config.settings.search_radius, 5);
        assert!(!l.config.settings.durability_decrease);
        assert!(l.notes.iter().any(|n| n.contains("bogus")));
        assert!(l.notes.iter().any(|n| n.contains("extra")));
        assert!(l.notes.iter().any(|n| n.contains("searchRadius")));
        assert!(l.notes.iter().all(|n| n.starts_with("settings.json: ")));
        assert!(d.0.join(SETTINGS_FILE).exists());
    }

    #[test]
    fn path_of_joins() {
        assert_eq!(path_of(Path::new("x"), "y"), Path::new("x").join("y"));
    }

    #[test]
    fn concurrent_saves_stay_consistent() {
        let d = TempDir::new("conc");
        let dir = d.0.clone();
        let handles: Vec<_> = (0..4u32)
            .map(|t| {
                let dir = dir.clone();
                std::thread::spawn(move || {
                    for i in 0..10u32 {
                        let mut c = sample();
                        c.settings.cooldown = t * 100 + i;
                        // A rename can lose against another writer on Windows; that is fine,
                        // the point is that no reader ever sees a torn file.
                        let _ = save(&dir, &c);
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let l = load(&d.0);
        assert!(l.notes.is_empty(), "{:?}", l.notes);
        assert_eq!(l.config.groups.len(), 1);
    }
}
