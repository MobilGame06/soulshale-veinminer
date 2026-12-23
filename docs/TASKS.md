# Tasks

Each module has one owner file; interfaces are fixed by the code (do not change a public signature
without updating this file). Every task ships unit tests; pure modules must not import the SDK.
This table is the module checklist the project was built from; the current design is in
[ARCHITECTURE.md](ARCHITECTURE.md).

| # | Owner file | Task | Acceptance |
|---|---|---|---|
| 1 | `src/model.rs` | `canonical_key` (case-insensitive, alias `decreaseDurability`), `parse_settings_value`, `get_setting_text`, `Overrides::{set,unset,apply_to,entries}`, `Config::validate`, `PluginConfig::validate` | All 15 keys parse and print (`on/off/true/false`, `mustSneak off/on/inverted`); `searchRadius` 1..=5, `delay` 1..=200, `maxChain` >= 1 else `BadValue`; a failed set leaves data unchanged; `metrics`/`autoUpdate` not overridable; validate warns on unknown ids/tags, duplicate or empty groups, bad ranges; JSON round trip of both files incl. alias key |
| 2 | `src/registry.rs` | Keep `FakeRegistry`, add helpers if needed | Tests use `FakeRegistry::sample()` |
| 3 | `src/rules.rs` | `Rules::resolve` | Global blocks allow every tool; groups: union of tools, a tool-less group makes it unlimited; `#tag` blocks/tools; precedence normal < client < oldest group; `separateGroupMining` yields `Matcher.exact` but keeps tools/overrides; no match or wrong tool is `None`; `player_overrides` only when `allow_client_groups`/client layer allows |
| 4 | `src/vein.rs` | `find_vein` | BFS with Chebyshev radius, nearest first then y,x,z, cap `max_chain`, excludes source, treats `None` as a wall, deterministic; tests on a fake grid world incl. diagonal links with radius 1 and gaps with radius 2 |
| 5 | `src/engine.rs` | `start`, `tick`, `record_drops`, guard handling | Cooldown, one job per player, `delay` spacing, per-tick budget `min(blocks_per_tick, 64)` and global cap, mspt brake, guard set around every break, stop on offline/spectator/tool broken (durability stop), creative: no tool damage, `hungerPerBlock` via `add_exhaustion`, merged drops spawned once at the source at the end; all with a fake `Host` |
| 6 | `src/store.rs` | `load`, `save` | Atomic write (temp + rename), corrupt file renamed to `.corrupt-<unix>` with a note and defaults used, missing file silent; tempdir tests |
| 7 | `src/enchant.rs` | marker rules and lore text | `min 0` disables; levels clamped 1..=max; lore roman numerals |
| 8 | `src/preview.rs` | `Preview::update` | Diff is minimal, truncated to `max_blocks`, honours `enabled` and per-player switch |
| 9 | `src/presets.rs` | `presets`, `apply` | ores+pickaxes, logs (`#minecraft:logs`)+axes, earth (sand, gravel, dirt ...)+shovels, crops and stone optional and not part of `all`; apply is idempotent; every id validates against the sample registry shape |
| 10 | `src/lang.rs` | all `Msg` variants en/de | Parity test stays green; no raw user text without `{}` escaping |
| 11 | `src/commands.rs`, `src/control.rs` | `handle` for every `Action` | Argument parsing, permission check for the console/players, replies via `lang`, `settings` without a value shows the current one |
| 12 | `src/plugin.rs` | `Control` implementation | Mutations validate via the registry, persist via `store` on `run_async`, return documented errors |
| 13 | `src/host.rs` | SDK adapter | Behaviour per `docs/research/host-sdk.md`; tag sets cached; break through `BREAK_AS_PLAYER`; world access on the owner thread |
| 14 | `src/wiring.rs`, `src/lib.rs` | events and tasks | `BlockBreak` (ignore_cancelled, guard first), `BlockDrop` nested for merge, sneak cache, quit/world-change cleanup, `ResourcesReloaded` cache rebuild, mining speed modifier on `BlockDamage`; `autoUpdate` is a documented no-op |
| 15 | docs | README features, command reference, lag warning, update/metrics notes | Matches behaviour (checked by `src/edge_d_tests.rs`) |

Always: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.
