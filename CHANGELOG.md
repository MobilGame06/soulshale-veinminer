# Changelog

## [Unreleased]

Initial release (version `0.1.0`).

### Fixed

- Turning the mining preview off (per player or in the config) removes the highlights immediately; a respawn clears stale highlights, and a preview switched off by a reload stops its task.
- A huge `miningSpeedModifier` no longer gives no slowdown when the product with the vein size overflows; it gives the maximum.
- Delivering merged drops of an item with a hostile count is capped at 1024 stacks per item kind. Merged drops of a job whose next step could not be scheduled are delivered instead of dropped.
- `players.json` with a UTF-8 BOM is read instead of being moved aside as corrupt.
- Block, item and tag ids with empty path segments (`minecraft:/`, `a//b`) and `##logs` are refused.
- `/veinminer help` for a sender that is not a player but has no permissions no longer lists commands it may not use.
- Bad `debug` coordinates and item arguments no longer report a "1 to 255" range error; `presets <name>` refuses control characters.
- Concurrent changes could leave an older `settings.json` or `players.json` on disk; the write order now follows the change order.
- Placeholder names are matched with ASCII case folding only; a rejoining player no longer sees counters from a previous session.
- Documentation: `delay` range (1 to 200), a broken link, a stale `TASKS.md`; a test keeps docs, README and examples in step with the code.

### Added

- Placeholders for the `veinminer` namespace, registered with the host (works with or without
  `soulshale-placeholders`): server state, the 15 settings, the player's switches, cooldown, running
  job, tool marker level and session counters. `/veinminer info` shows the registration. See
  `docs/PLACEHOLDERS.md`.
- Vein mining for Soulshale: breaking a block that a rule matches also breaks the connected vein,
  nearest blocks first, spread over several ticks.
- Global block list (`/veinminer blocks`) for blocks that veinmine with every tool.
- Groups with blocks and tools (ids and `#tags`), per-group setting overrides and a creation time;
  union of tools, oldest-group override rule (`/veinminer groups`).
- All 15 settings of the original: `mustSneak`, `cooldown`, `delay`, `maxChain`,
  `needCorrectTool`, `searchRadius`, `permissionRestricted`, `mergeItemDrops`, `autoUpdate`,
  `durabilityDecrease` (alias `decreaseDurability`), `miningSpeedModifier`, `hungerPerBlock`,
  `separateGroupMining`, `minEnchantLevel`, `metrics`.
- Override layers normal, client and group; `settings client override` and `allowClientGroups`.
- Enchantment-like marker on tools (persistent item data and a lore line), `enchant give`,
  `enchant remove`, `enchant maxLevel`.
- Sneak mode (`mustSneak` on or inverted) and a per-player mining preview that highlights the vein
  with fake blocks or particles.
- Presets `ores`, `logs`, `earth`, `crops`, `stone`, `all`.
- Merged item and experience drops (`mergeItemDrops`), with full item data (components) kept.
- Hunger cost per block (`hungerPerBlock`, extra exhaustion on top of vanilla's) and a mining
  speed modifier by vein size (`miningSpeedModifier`).
- A budgeted engine: per-player and global per-tick budgets, `delay`, an mspt brake and hard caps
  (64 blocks per tick per player, 4096 blocks per vein).
- `/veinminer` command with alias `/vm`, tab completion, paging, and English and German replies.
- Hidden diagnostics `/veinminer debug break|vein|hold|state` (node `soulshale-veinminer.debug`,
  op), see `docs/DEBUG.md`.
- Per-player switches (`player`, `preview`) are saved in `players.json` (at most 5000 entries).
- Permission nodes `use`, `blocks`, `groups`, `toggle`, `settings`, `info`, `reload`, `preview`,
  `player`, `enchant`, `bypass_cooldown`, `debug`.
- `config.toml`, `settings.json` and `default_groups.json` with validation, clamping, warnings,
  atomic writes and quarantine of broken files at startup.
- Full documentation and ready-to-use examples (`default`, `survival`, `creative`,
  `hardcore-hunger`, `enchant-gated`, `logs-only`).

### Behaviour

- `minEnchantLevel` defaults to `0` (check off). Enchant gating is opt-in with
  `/veinminer settings minEnchantLevel 1`.
- The first start writes `default_groups.json` with the `ores` preset (ores and pickaxes), so
  veinmining works for ores out of the box. An existing file is never changed;
  `/veinminer presets all` adds logs and earth.
- `needCorrectTool` checks the real tool tier per block, through the held item's tool rules with
  a tier-tag fallback: a wooden pickaxe on diamond ore does nothing. Blocks of the vein the tool
  would not drop are left out.
- Jobs stop on an empty hand, a changed or broken tool, death and quit. A job that has not
  stepped for 400 ticks is timed out.
- Merged drops keep full item data and are flushed on every cancel path (world change, game mode
  change, world unload, quit, disable, reload): delivered at the source, else given or dropped at
  the player.
- `BlockBreak` runs late (`MONITOR`, `ignore_cancelled`), so protection plugins that cancel are
  honoured.
- The mining speed modifier is removed on quit (and on join and respawn).
- A broken `settings.json`, `default_groups.json` or `config.toml` on `/veinminer reload` keeps
  the live config and leaves the file in place; only a broken file at startup is renamed to
  `<name>.corrupt-<unix time>`.
- Vein searches are budgeted (20000 lookups, 5000 for preview and speed sizing) and a cut vein is
  reported as capped in the debug log.
- Durability is charged per block through the vanilla path (Unbreaking per block, none in
  creative or for items without durability). Vanilla mining exhaustion stays;
  `hungerPerBlock` is extra.

### Verified live

On a test server with fake players (Soulshale `0.1.0-beta.36`): a 27-block coal vein breaks in one
go with an iron pickaxe, tool damage 27 for 27 blocks, vanilla exhaustion 0.005 per block;
`maxChain` caps the vein; `mustSneak on` skips without sneaking; creative takes no tool damage and
drops nothing; a wooden pickaxe is rejected on diamond ore; `mergeItemDrops on` gives one merged
stack (26 items and 22 xp for 26 blocks); the debug commands work.

### Notes

- No client mod and no hotkey; no telemetry (`metrics` is accepted and does nothing); `autoUpdate`
  is accepted and does nothing.
- The marker is item data, not a vanilla enchantment.
- `enchant.data_key` and `enchant.lore` in `config.toml` are validated but not yet read.
- Not yet verified live: real client digging (the debug command runs the same decision pipeline
  but not the `BlockBreak` event registration), the preview drawing, the mining speed modifier,
  the enchant marker lore and tab completion in the real client.
