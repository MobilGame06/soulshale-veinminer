# Architecture

Pure logic is separated from the host so it can be unit tested without a server.

| Module | Role | Needs the server |
|---|---|---|
| `model` | `Settings`, `Overrides`, `Group`, `Config`, `PluginConfig`, JSON (de)serialisation, validation, clamping | no |
| `registry` | `Registry` trait (block/item ids and tags) and `FakeRegistry` | no |
| `rules` | `Rules::resolve`: which group(s) match, tool union, effective settings, the chain `Matcher` | no |
| `vein` | `World` trait, `Pos`, `find_vein` read-only best-first search (nearest first, capped, never into unloaded chunks) | no |
| `decide` | Pure decisions: `pre_check`, `should_veinmine`, `tool_is_correct`, cooldown mirror, global `Budget`, speed modifier maths | no |
| `placeholders` | Name to value mapping over a `Source`, param rules, seconds, bounded session counters | no |
| `engine` | `Host` trait, `Engine`: guards, job queue, per-tick budget, mspt brake, durability and hunger, drop merge | no |
| `store` | atomic load/save of `settings.json`, `default_groups.json` and `players.json`, corruption quarantine, strict loading for reload | files only |
| `enchant`, `preview`, `presets`, `lang` | marker item data, preview planning and drawing, preset groups, en/de messages | enchant and preview drawing: yes |
| `commands`, `control` | command tree (with the hidden `debug` subtree), the `Control` trait it talks to, pure `execute` | tree: yes |
| `plugin` | `Veinminer` state and the `Control` implementation (locks, persistence, reload) | no (effects are injected) |
| `host` | SDK adapter implementing `Registry`, `World`, `Host` | yes |
| `wiring` | Event handlers, per-job tasks, preview task, mining speed modifier, real `Effects` | yes |
| `lib` | plugin entry, permission nodes, first-start files (the `ores` preset in `default_groups.json`) | yes |

## Files

- `config.toml` (plugin level, written by the host on first start): `language`, `[engine]` budget,
  `[preview]`, `[enchant]` (validated, not yet read), and a tolerated `metrics` root key (no-op).
- `settings.json` (runtime, changed by commands): all settings, `enabled`, enchant max level, client
  overrides, `allowClientGroups`, the global block list.
- `default_groups.json`: the groups, as in the original mod. The first start writes the `ores`
  preset into it.
- `players.json`: the per-player `player` and `preview` switches that differ from the default (at
  most 5000), written by the plugin.

The JSON files are written atomically (temp file and rename), in sequence-numbered writes on a
background task so an older snapshot never overwrites a newer one. A file that fails to parse at
startup is moved to `<name>.corrupt-<unix>` and defaults are used. On `reload` the files are
loaded strictly: a broken one is an error and the live config stays.

## Flow

1. `BlockBreak` handler (player breaks only; priority `MONITOR` with `ignore_cancelled`, so
   protection plugins that cancel have spoken): return at once if the player's own engine guard is
   set (our own breaks), then `pre_check` (server on, player on, game mode), `Rules::resolve` with
   the held tool, then `should_veinmine` (sneak, permission, marker, running job, cooldown,
   `needCorrectTool` for the source block). The same decision (`process_break`) runs for
   `debug break`.
2. `find_vein_budget` runs the read-only search (nearest first, `maxChain` capped at 4096, at
   most 20000 lookups, 5000 for preview and speed sizing, never into unloaded chunks). A block
   joins only when the matcher accepts it and, with `needCorrectTool`, the held tool is correct
   for it (tier included, via the item's tool rules with a tag fallback).
3. The cooldown is set and a task on the player's own thread (`Owner::Entity`) is queued. Each job
   owns a short-lived `Engine` (one engine per player keeps every host call on the right owner).
   Every pass takes up to `blocks_per_tick` positions (hard cap 64, further limited by the shared
   global `Budget`; the whole pass is skipped while mspt is above the brake) and breaks them via
   `Host::break_block_as_player` with the guard set. The break is the vanilla path: tool damage
   (Unbreaking per block, none in creative) and vanilla exhaustion stay; the host only undoes the
   tool damage when `durabilityDecrease` is off, and the engine adds `hungerPerBlock` as extra
   exhaustion. Before each break the target is re-checked (same block, loaded, within 128 blocks,
   player alive). Merged drops are collected in `BlockDrop` (`HIGHEST`, nested, with full item
   data) and delivered once at the source.
4. Nothing is broken inside the handler itself; the first block is the vanilla break.
5. `BlockDamage` adds the mining speed modifier (an attribute modifier) when any layer asks for it;
   it is removed again on `BlockDamageAbort`, break, world or game mode change, quit (also join
   and respawn) and disable.
6. Sneaking starts a repeating preview task per player (raytrace, `evaluate` with `preview`, diff,
   fake block changes or particles); it stops when sneaking stops.

## Stops and cleanup

A job ends when its queue is empty, the player goes offline, dies or goes into spectator mode,
the main-hand item changes or becomes empty, or the tool breaks. Quit, world change, game mode
change, world unload, disable, `toggle` off, `reload`, `player off` and a stuck job (no step for
400 ticks, swept every 100 ticks) cancel it. Every one of these paths delivers the merged drops
collected so far: at the source when it is loaded, else to the player. `ResourcesReloaded`
rebuilds the id and tag caches and revalidates.

## Precedence

Settings: normal < client < group. With several matching groups only the oldest group's override
counts (`created`, then file order). Tools: union over all groups that contain the block; an
unlimited group (no tools) allows every tool. Chain: the source id plus the blocks of every
matching group; the global block list only chains an id with itself; `separateGroupMining` allows
only the source id.

## What is not implemented

No client mod (so no hotkey and no client-sent settings: `allowClientGroups` is stored only), no
telemetry (`metrics`), no update check (`autoUpdate`), no vanilla enchantment (the marker is item
data), and `enchant.data_key` / `enchant.lore` are not read.
