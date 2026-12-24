# Troubleshooting

Each entry: symptom, cause, fix. Start with these checks:

| Command | Tells you |
|---|---|
| `/veinminer info` | Version, on/off, number of groups and blocks, running jobs, language, preview |
| `/veinminer settings` | The 15 effective global values |
| `/veinminer groups info <name>` | Blocks, tools and overrides of a group |
| `/veinminer reload` | Re-reads all files and prints the warnings |

The server log has a startup line (`N group(s), N global block rule(s), on|off`), warnings for
every config problem, and debug lines such as `no vein: Sneak` when debug logging is on. The
reason names in those debug lines are `ServerOff`, `PlayerOff`, `GameMode`, `Sneak`, `Permission`,
`Marker`, `Cooldown`, `Running`, `WrongTool` and `Dead`. Other debug lines are `no group matches
this block and tool` and `the vein is only the source block`.

Verified live (fake players, Soulshale `0.1.0-beta.36` and, for version 1.0.1, `0.1.0-beta.37`): the
vein itself, tool damage, vanilla exhaustion, `maxChain`, `mustSneak`, creative mode, the tier
check and merged drops. On beta.37 a `veinminer debug break` of a 27-block coal vein with merged
drops on (`maxChain 10`, survival) gave 10 blocks, 10 merged items, 11 experience and 11 tool damage;
in creative mode a 26-block vein broke with no tool damage. **Not yet
verified live:** real client digging (the `BlockBreak` event registration), preview drawing, the
mining speed modifier, the marker lore on items and tab completion in the real client; entries
about them say what to look at.

## Nothing veinmines

### 1. Nothing happens on a fresh install

Cause: the first start writes `default_groups.json` with the `ores` preset (ores and pickaxes)
and `minEnchantLevel` is `0`, so ores veinmine with a pickaxe out of the box. If nothing happens,
you mined something that is not an ore, held no pickaxe, `default_groups.json` already existed
without groups (an existing file is never changed on the first start), or one of entries 2 to 12
applies. Logs and earth need their presets.
Fix: `/veinminer presets ores` (or `all` for logs and earth too), then check `/veinminer info`.

### 2. `/veinminer info` says Status off

Cause: `/veinminer toggle` switched it off (saved in `settings.json`).
Fix: `/veinminer toggle`.

### 3. It works for others but not for me

Cause: you ran `/veinminer player off` (saved in `players.json`, it survives relogs and
restarts), or you lack `soulshale-veinminer.use` while
`permissionRestricted` is on.
Fix: `/veinminer player on`; or grant `use` ([PERMISSIONS.md](PERMISSIONS.md)).

### 4. I am in adventure or spectator mode

Cause: only survival and creative veinmine.
Fix: change game mode. There is no setting for this.

### 5. The block is not in any group

Cause: no rule lists the block. `/veinminer groups info <name>` shows what the group has.
Fix: add it: `/veinminer groups edit <name> add-block <block>` or `/veinminer blocks add <block>`.

### 6. The block is in a group but with a tool list that excludes my tool

Cause: the group has `tools` and the held item is not in them, or you hold nothing.
Fix: `/veinminer groups edit <name> add-tool <tool>`, or hold an allowed tool. A group with no
`tools` allows everything ([GROUPS.md](GROUPS.md#when-does-a-group-match)).

### 7. It needs sneaking

Cause: `mustSneak on` globally, by the client layer, or by the group.
Fix: sneak, or set `mustSneak off`. Check the layers: `settings mustSneak`, `settings client
override mustSneak`, `groups info <group>`.

### 8. It only works when I do NOT sneak

Cause: `mustSneak inverted`.
Fix: set it to `off` or `on`.

### 9. My tool is not marked

Cause: `minEnchantLevel` is 1 or higher (it defaults to 0, so someone set it, or a group
overrides it) and the tool has no (or a lower) marker.
Fix: `/veinminer enchant give <player> [level]`, or `/veinminer settings minEnchantLevel 0`, and
check the group override in `groups info`.

### 10. Wrong tool for the block

Cause: `needCorrectTool on`. For blocks that need a tool to drop, the held tool must really drop
them, tier included: a wooden pickaxe does nothing on diamond ore. Hands never count for such
blocks. The check runs per block, so blocks of the vein the tool would not drop are left out.
Fix: use a good enough tool or set `needCorrectTool off`.

### 11. It stops working for some seconds after each vein

Cause: the `cooldown` (default 20 ticks).
Fix: lower it, or give players `soulshale-veinminer.bypass_cooldown`.

### 12. Only a single block breaks even though ores touch

Cause: the touching ore is not in the same chain. Possible reasons: it is a different id (for
example `deepslate_iron_ore` next to `iron_ore`) and no matching group lists both,
`separateGroupMining` is on, or a gap of one block or more separates them while `searchRadius`
is 1 (diagonal contacts do count).
Fix: put both ids (or the tag) into one group, turn off `separateGroupMining`, or raise
`searchRadius`.

### 13. The vein is smaller than expected

Cause: `maxChain` (the extra blocks, plus the one you broke) or unloaded chunks. The search never
enters unloaded chunks.
Fix: raise `maxChain` (the hard cap is 4096), or move closer so the chunks are loaded.

### 14. A different group's overrides are ignored

Cause: with several matching groups only the oldest group's overrides apply.
Fix: see [GROUPS.md](GROUPS.md#oldest-group-wins-for-settings); change `created` in
`default_groups.json` and `/veinminer reload`, or move the setting to the oldest group.

### 15. The first block breaks, then nothing

Cause: any of: the vein was empty, a cooldown, a rule that failed only for the extra blocks, the
mspt brake, or another plugin cancelled the breaks.
Fix: enable debug logging and look for `no vein: ...`; check `/veinminer info` running jobs; see
entries 24 and 25.

## Breaking behaviour

### 16. The tool breaks too fast, or not at all

Cause: `durabilityDecrease` on. Each extra block is charged through the vanilla break path, so
Unbreaking is rolled per block; there is no cost in creative or for items without durability.
Verified live: 27 damage for 27 blocks with an iron pickaxe.
Fix: `/veinminer settings durabilityDecrease off` to stop wear on extra blocks. If wear looks
doubled or missing, please report it with the item and the vein size.

### 17. The vein stops after I swap tools

Cause: the vein is tied to the item in the main hand when it started. A different item id or an
empty hand stops it; so do death, quitting, changing world or game mode, and spectator mode.
Fix: keep the tool in hand until the vein ends.

### 18. It stops when the tool breaks

Cause: expected: a broken tool ends the vein.
Fix: use a repaired tool or turn off `durabilityDecrease`.

### 19. Hunger drops faster than expected

Cause: every block costs vanilla's mining exhaustion (0.005, verified live), and
`hungerPerBlock` above 0 adds more per block.
Fix: `/veinminer settings hungerPerBlock 0`.

### 20. Drops are missing with `mergeItemDrops on`

Cause: merged drops are spawned at the end of the vein, at the first block, as one stack per
item kind (with full item data). They are not discarded when the vein is cut short: on a world
change, game mode change, world unload, quit, disable, reload or a stuck job they are delivered at
the source block, or given or dropped at the player when the source is gone. Check the player's
inventory and the feet of the player. Items another plugin removed from the drop event are gone.
Fix: wait for the vein to finish; turn `mergeItemDrops` off if it is a problem, and report a loss
with the vein size.

### 21. Drops appear in one pile

Cause: that is `mergeItemDrops on`.
Fix: turn it off for separate drops.

### 22. The block "pops back" while digging

Cause: `miningSpeedModifier` above 0; the client may predict the dig speed differently from the
server. Not yet verified on a live server.
Fix: `/veinminer settings miningSpeedModifier 0` (also in groups and the client layer).

### 23. Other plugins protect blocks, but veinmining breaks them

Cause: the first block is handled at the end of the event order (`MONITOR`, cancelled events are
skipped), so a protection plugin that cancels it stops the vein. The extra blocks are broken as the
player through the game's break path, so a plugin that cancels those breaks stops them one by one;
a refused block is skipped and the vein continues with the rest.
Fix: use a protection plugin that cancels block break events, and test on a plot border. Not yet
verified with the real client.

### 24. The vein is very slow

Cause: `delay`, `engine.blocks_per_tick`, a large vein, or the mspt brake. (A job that has not
stepped for 400 ticks is timed out and ended.)
Fix: see [PERFORMANCE.md](PERFORMANCE.md#how-long-does-a-vein-take); lower `delay`, raise
`blocks_per_tick`, check the server's mspt.

### 25. Veins pause when the server is busy

Cause: the mspt brake (`engine.mspt_brake`, default 40 ms).
Fix: expected. Reduce load, or raise the brake if you accept lag.

### 26. The server lags during big veins

Cause: see the lag warning.
Fix: [PERFORMANCE.md](PERFORMANCE.md#the-lag-warning): lower `maxChain`, `blocks_per_tick`, turn on
`mergeItemDrops`.

## Preview

### 27. No preview shows

Cause: not sneaking (the preview runs only while sneaking), `preview.enabled = false`,
`/veinminer preview off`, `mustSneak inverted` (a sneaking player never satisfies it), the block
would not veinmine (any rule fails), or the block is more than 6 blocks away.
Fix: sneak and look at a block within 6 blocks, check `/veinminer info` (`Preview: on`), run
`/veinminer preview on`.

### 28. The preview shows glass I do not like

Cause: `preview.highlight_block` defaults to `minecraft:glass`.
Fix: set another block id, or `""` for particles, then `/veinminer reload`.

### 29. The preview lingers after I stop sneaking

Cause: normally cleared when sneaking stops, you switch world, quit or the plugin is disabled.
If something went wrong, the real blocks are only wrong on your client.
Fix: re-enter the chunk, or relog. Please report it.

## Commands and files

### 30. `Unknown block` or `Unknown item` when adding

Cause: the id is not in the game's registries (typo, missing namespace for modded blocks).
Fix: tab-complete the id; use `namespace:id` for non-vanilla blocks.

### 31. `unknown block tag`

Cause: the tag does not exist in the loaded data (typo, missing data pack).
Fix: check the tag name with tab completion (`#` then a few letters).

### 32. `A group named x already exists` / `reserved word`

Cause: names are case-insensitive and unique; `list info create delete edit add remove override
unset all none default global client` are taken.
Fix: pick another name.

### 33. `The setting autoUpdate cannot be overridden`

Cause: `autoUpdate` and `metrics` are global only.
Fix: use `/veinminer settings autoUpdate ...` (it does nothing anyway).

### 34. `Bad value for delay: must be at least 1`

Cause: `delay` and `maxChain` start at 1 (`delay` ends at 200); `searchRadius` is 1 to 5.
Fix: use a legal value ([SETTINGS.md](SETTINGS.md#quick-reference)).

### 35. I cannot remove a client override

Cause: there is no command for it.
Fix: remove the key from `clientOverrides` in `settings.json`, then `/veinminer reload`.

### 36. My hand edits to `settings.json` disappeared

Cause: a command wrote the in-memory copy over your edit before you reloaded.
Fix: edit, `/veinminer reload`, then use commands. Make backups of the files.

### 36a. A vein stops at a round number

Cause: `maxChain`, or the search budget: one break looks at most 20000 blocks (5000 for the
preview and the speed estimate), so a huge area with a large `searchRadius` is cut. The debug log
says `the vein was cut at N block(s) by a cap` or `vein search stopped at its lookup budget`.
Fix: lower `searchRadius`, or accept the cap.

### 37. `settings.json.corrupt-1767225600` appeared

Cause: at server start the file did not parse (a typo in the JSON, or a file too large or not
UTF-8). The plugin renamed it and used defaults.
Fix: open the renamed copy, fix the JSON (a validator helps), put it back as `settings.json`,
and `/veinminer reload`. Until then you are running on defaults. (A broken file on `reload`
is different: nothing is renamed and the live config stays, see entry 39.)

### 38. `default_groups.json` lost all groups after a reload

Cause: same as above: at server start the file was unusable and moved aside. If it happened on
a reload instead, the groups did not disappear: the reload failed and kept the live config.
Fix: restore from the `.corrupt-*` copy or a backup.

### 39. `Reload failed, the old data stays active`

Cause: `config.toml`, `settings.json` or `default_groups.json` does not parse (TOML or JSON
syntax) or is not a regular UTF-8 file. Nothing is changed: the live config stays, running veins
keep running and the file is left where it is.
Fix: the lines below the message say why; fix the file and reload.

### 40. `unknown field ... ignored`

Cause: a typo in a key (`maxChains`), or a key from another version.
Fix: correct the name; the value had no effect.

### 41. A setting I set in the file has a different value after loading

Cause: it was out of range and clamped (`setting <key> is out of range ...`).
Fix: use a legal value.

### 42. `enchant.data_key` / `enchant.lore` have no effect

Cause: they are accepted and validated but currently not read: the marker key is fixed and the
lore line is always written.
Fix: none needed; leave them at their defaults.

### 43. `metrics` / `autoUpdate` do nothing

Cause: by design: no telemetry exists, and the plugin has no network access to check for updates.
Fix: none. Watch the releases page for new versions.

### 44. Messages are in the wrong language

Cause: `language = "auto"` follows the game language of each player (`de...` gives German,
everything else English; the console is English). A fixed `language` overrides it.
Fix: set `language = "en"` or `"de"` in `config.toml` and `/veinminer reload`.

### 45. The target of `enchant give` sees an error, I saw success

Cause: the success message to you is sent when the request is accepted; the change runs
right after on the target's thread and can fail (empty hand, an item that takes no data).
Fix: have the player hold the tool in the main hand; the target sees "Done." on success.

### 46. The plugin did not load

Cause: wrong API version or Soulshale build; a missing `.soul` file.
Fix: check the server log at startup for the plugin id `soulshale-veinminer`; this version needs
plugin API `1.0` and Soulshale for Minecraft `26.4.1` (built against SDK `0.1.0-beta.38`, tested
live on `0.1.0-beta.37` and `0.1.0-beta.38`). A server older than beta.38 refuses the plugin at startup with `load
failed (status 2)`; update the server.
