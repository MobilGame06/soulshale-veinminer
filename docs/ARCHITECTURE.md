# Architecture

Pure logic is separated from the host so it can be unit tested without a server.

| Module | Role | Needs the server |
|---|---|---|
| `model` | `Settings`, `Overrides`, `Group`, `Config`, `PluginConfig`, JSON (de)serialisation, validation | no |
| `registry` | `Registry` trait (block/item ids and tags) and `FakeRegistry` | no |
| `rules` | `Rules::resolve`: which group(s) match, merged tools, effective settings | no |
| `vein` | `World` trait, `Pos`, `find_vein` read-only BFS | no |
| `engine` | `Host` trait, `Engine`: cooldowns, guards, job queue, per-tick budget, mspt brake, drop merge | no |
| `store` | atomic load/save of `settings.json` and `default_groups.json`, corruption quarantine | files only |
| `enchant`, `preview`, `presets`, `lang` | marker items, preview planning, preset groups, en/de messages | no |
| `commands`, `control` | command tree and the `Control` trait it talks to | tree: yes |
| `host` | SDK adapter implementing `Registry`, `World`, `Host` | yes |
| `lib` | plugin entry, permissions, wiring | yes |

## Files

- `config.toml` (plugin level, SDK managed): `language`, `preview.*`, `engine.*` budget, `enchant.*`,
  and a `metrics` note (no-op, no telemetry).
- `settings.json` (runtime, changed by commands): all settings, `enabled`, enchant max level, client
  overrides, `allowClientGroups`, the "every tool" block list.
- `default_groups.json`: the groups, as in the original mod.

Both JSON files are written atomically (temp file and rename). A file that fails to parse is moved to
`<name>.corrupt-<unix>` and defaults are used.

## Flow

1. `BlockBreak` handler (player breaks only; `ignore_cancelled`): skip if the per-player guard is set, check
   enabled, permission, cooldown, sneak mode, enchant marker, then `Rules::resolve` with the held tool.
2. `find_vein` runs a read-only BFS (nearest first, capped, never into unloaded chunks).
3. The job is queued in `Engine`; a task per player takes up to `budget` positions per pass every `delay` ticks
   (hard cap 64, skipped while mspt is above the brake) and breaks them via `Host::break_block_as_player`
   with the guard set. Merged drops are collected in `BlockDrop` (nested) and spawned once at the source.
4. Nothing is broken inside the handler itself; the first block is the vanilla break.

## Precedence

Settings: normal < client < group. With several matching groups only the oldest group's override counts.
Tools: union over all matching groups; an unlimited group (no tools) allows every tool.
