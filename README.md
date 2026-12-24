# soulshale-veinminer

Break a whole vein of connected ores, logs, sand and more with one swing. A native
[Soulshale](https://github.com/hthoene/soulshale) plugin written in Rust that reimplements the
server side of the Veinminer mod (Modrinth, 2.x): groups, tool rules, 15 settings with per-group
overrides, presets, an enchantment-like marker, a sneak mode with a mining preview, and a
budgeted engine that spreads big veins over several ticks.

It needs no other plugin. `soulshale-perms` is optional and only used for permission examples. It
registers `%veinminer_...%` placeholders with the host (see [docs/PLACEHOLDERS.md](docs/PLACEHOLDERS.md)),
which works with or without `soulshale-placeholders`.

Version `1.0.1` (see the [changelog](CHANGELOG.md)), built against the Soulshale plugin SDK
`0.1.0-beta.38` for Minecraft `26.4.1`, plugin API `1.0`. It needs Soulshale beta.38 or newer:
plugins built on the beta.38 SDK do not load on older servers. Live tests ran on Soulshale
`0.1.0-beta.36` (version 1.0.0), `0.1.0-beta.37` and `0.1.0-beta.38` (version 1.0.1; beta.38 load and `veinminer info` only).

The plugin list entry (name, description, category and the icon in `assets/icon.png`) is described by `soulshale-plugin.toml`.

This is an independent project. It is not affiliated with or endorsed by the authors of the
Veinminer mod. The feature set of the mod was used as the guide for what to build.

## Status

The pure logic (settings, rules, vein search, engine, commands, stores) is covered by unit tests
with fake hosts. The server integration was then tested on a live server (Soulshale
`0.1.0-beta.36`, repeated on `0.1.0-beta.37` for version 1.0.1) with fake players and the hidden
debug commands.

**Verified live:**

- A 27-block coal vein breaks in one go with an iron pickaxe; tool damage is 27 for 27 blocks and
  vanilla mining exhaustion is 0.005 per block.
- `maxChain` caps the vein; `mustSneak on` skips the vein when the player does not sneak.
- Creative mode takes no tool damage and drops nothing.
- A wooden pickaxe is rejected on diamond ore (`needCorrectTool`, tier included).
- `mergeItemDrops on` produces one merged stack (26 items and 22 xp for 26 blocks).
- The debug commands work.

**Not yet verified:**

- Real client digging. The debug command runs the same decision pipeline, but not the `BlockBreak`
  event registration itself.
- The mining preview drawing (fake blocks or particles).
- The mining speed modifier (`miningSpeedModifier`).
- The enchant marker lore on real items.
- Tab completion in the real client.

Where this matters it is called out in the text below. Please report anything that looks doubled,
missing or wrong.

## Documentation

| Page | What is in it |
|---|---|
| [docs/SETTINGS.md](docs/SETTINGS.md) | All 15 settings, defaults, ranges, examples, interactions |
| [docs/GROUPS.md](docs/GROUPS.md) | Groups, `#tags`, tool rules, union rules, oldest-group rule, `separateGroupMining` with worked examples |
| [docs/COMMANDS.md](docs/COMMANDS.md) | Every `/veinminer` command with permission, arguments, examples and replies |
| [docs/CONFIG.md](docs/CONFIG.md) | `config.toml`, `settings.json`, `default_groups.json`, validation and clamping |
| [docs/PLACEHOLDERS.md](docs/PLACEHOLDERS.md) | The `%veinminer_...%` placeholders, examples, requirements |
| [docs/PERMISSIONS.md](docs/PERMISSIONS.md) | Every permission node, defaults, `soulshale-perms` examples |
| [docs/DEBUG.md](docs/DEBUG.md) | The hidden `debug` diagnostics commands |
| [docs/PERFORMANCE.md](docs/PERFORMANCE.md) | Budgets, delay, hard caps, the mspt brake, the lag warning |
| [docs/RECIPES.md](docs/RECIPES.md) | Complete setups: logs only, ore-only pickaxes, hunger cost, enchant-gated, ... |
| [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) | Symptom, cause, fix |
| [docs/FAQ.md](docs/FAQ.md) | Short answers |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Modules, data flow, precedence |
| [examples/](examples/) | Ready to copy files: default, survival, creative, hardcore-hunger, enchant-gated, logs-only |

## Installation

1. Put `soulshale-veinminer-<version>.soul` into the server's `plugins/` folder.
2. Start the server. The folder `plugins/soulshale-veinminer/` is created with `config.toml`,
   `settings.json` (defaults) and `default_groups.json` (the `ores` preset).
3. Mine an ore with a pickaxe, or pick another setup (see Quick start) and run
   `/veinminer reload`.

## Quick start

The first start writes `default_groups.json` with the `ores` preset (all ores and ancient debris,
for pickaxes), and `minEnchantLevel` is `0`, so no marked tool is needed. Mining an ore with a
pickaxe breaks the whole vein out of the box.

For logs and earth add the other presets (the existing `ores` group stays as it is):

```text
/veinminer presets all          # adds the groups logs and earth (ores is already there)
```

To require sneaking (the closest thing to the hotkey of the original mod):

```text
/veinminer settings mustSneak on
```

To make veinmining opt-in per tool with the enchant marker, see [Enchant marker](#enchant-marker):
`/veinminer settings minEnchantLevel 1`.

Or copy one of the ready setups from [examples/](examples/) into `plugins/soulshale-veinminer/`
and run `/veinminer reload`. The top-level files of `examples/` hold all three presets. Stop the
server or reload before hand-editing the JSON files, see [docs/CONFIG.md](docs/CONFIG.md).

## Testing

`/veinminer debug break|vein|hold|state` are hidden diagnostics for live tests (for example with
fake players). They need the node `soulshale-veinminer.debug` (op), are not shown in `help` and
are not tab completed without the node. See [docs/DEBUG.md](docs/DEBUG.md).

## Features, mapped to the original Veinminer

### Blocks

The global block list (`/veinminer blocks add|remove|list`) holds block ids or `#tags`. A block in
this list veinmines with **every tool, including the empty hand**. Entries of this list never
merge with each other: mining `minecraft:coal_ore` takes only more `minecraft:coal_ore`.

### Groups

A group (`/veinminer groups ...`) has a name, blocks (ids or `#tags`), optional tools (ids or
`#tags`), optional setting overrides and a creation time. Blocks of one group chain with each
other: with `coal_ore` and `deepslate_coal_ore` in one group, mining one takes the other too. A
group with no tools allows every tool. Details and worked examples: [docs/GROUPS.md](docs/GROUPS.md).

### Tools

Tools are item ids or `#tags` (`#minecraft:pickaxes`). A block of a group only veinmines with a
tool the group lists. The tool rules (group tools) are separate from `needCorrectTool`, which asks
the game whether the tool is the right kind of tool for the block.

### Settings (all 15 keys)

Change with `/veinminer settings <key> <value>`. Full reference: [docs/SETTINGS.md](docs/SETTINGS.md).

| Key | Default | Range / values | What it does |
|---|---|---|---|
| `mustSneak` | `off` | `off`, `on`, `inverted` | `on`: only while sneaking. `inverted`: only while NOT sneaking. |
| `cooldown` | `20` | `0` and up (ticks) | Ticks a player must wait after a vein started before the next one. `0` disables. |
| `delay` | `1` | `1` to `200` (ticks) | Ticks between two automated passes of one vein. |
| `maxChain` | `100` | `1` to `4096` effective | Most blocks broken in addition to the one you broke yourself. |
| `needCorrectTool` | `on` | `on`, `off` | For blocks that need a tool to drop, the held tool must really drop them, tier included (a wooden pickaxe does nothing on diamond ore). Checked per block of the vein. |
| `searchRadius` | `1` | `1` to `5` | How far apart (in each direction, diagonals included) two blocks may be and still count as connected. |
| `permissionRestricted` | `off` | `on`, `off` | Only players with `soulshale-veinminer.use` veinmine. |
| `mergeItemDrops` | `off` | `on`, `off` | Collect the drops (with their full item data) and experience of the extra blocks and spawn them once at the first block. |
| `autoUpdate` | `on` | `on`, `off` | Accepted for compatibility. Does nothing (see the comparison). |
| `durabilityDecrease` | `on` | `on`, `off` | Every extra block costs tool durability as in vanilla (Unbreaking applies per block). Alias `decreaseDurability` is accepted. |
| `miningSpeedModifier` | `0` | `0` to `1000000` | Slows digging down with the vein size. `0` = off. |
| `hungerPerBlock` | `0` | `0` to `1000000` (capped at 40 per block) | Extra exhaustion per veinmined block, on top of vanilla's mining exhaustion (0.005 per block, which is kept). |
| `separateGroupMining` | `off` | `on`, `off` | Only blocks of the exact same id chain, even inside one group. |
| `minEnchantLevel` | `0` | `0` and up | Lowest marker level the tool needs. `0` (default) disables the check; `1` makes veinmining opt-in per marked tool. |
| `metrics` | `off` | `on`, `off` | Accepted for compatibility. Does nothing: the plugin sends no telemetry. |

### Overrides: normal < client < group

Every setting except `autoUpdate` and `metrics` can be overridden in two more layers. The
effective value for a break is resolved as:

1. the normal value (`/veinminer settings <key> <value>`), then
2. the **client** layer on top (`/veinminer settings client override <key> <value>`), then
3. the override of the **oldest matching group** on top
   (`/veinminer groups edit <group> override <key> <value>`).

The group layer wins. Example:

```text
/veinminer settings maxChain 100
/veinminer settings client override maxChain 60
/veinminer groups edit logs override maxChain 150
```

Mining a log (group `logs`) breaks up to 150 extra blocks. Mining an ore breaks up to 60 (client
layer beats normal). With several matching groups only the oldest group's overrides count, see
[docs/GROUPS.md](docs/GROUPS.md).

### Enchant marker

`/veinminer enchant give <player> [level]` marks the tool in the player's main hand with a level
(1 to `enchantMaxLevel`, default max 3). The marker is persistent item data
(`soulshale_veinminer:level`) plus a lore line such as `Veinminer II`. `minEnchantLevel` defaults
to `0`, so the check is off and any tool works. Enchant gating is opt-in: with
`/veinminer settings minEnchantLevel 1` (or more, globally or per group) a tool needs a marker at
least that high. The lore line on real items is not yet verified live.

**It is not a vanilla enchantment.** The plugin API can only use enchantments that already exist
in the game's registries, and adding a new one means shipping a data pack. The plugin therefore
does not register one. Consequences: it does not show up in enchanting tables or enchanted books,
cannot be combined in an anvil, and is not part of the vanilla enchantment glint. Operators hand
it out with the command (or from another plugin that writes the same item data). `/veinminer
enchant remove <player>` takes it off. The `[enchant]` section of `config.toml` is accepted but
currently not read (the data key is fixed and the lore line is always written).

### Sneak mode and preview

`mustSneak = on` makes veinmining work only while sneaking, the server-side stand-in for the
mod's client hotkey. While a player sneaks, a **mining preview** highlights the blocks that would
break if they mined the block they look at (reach 6 blocks): fake blocks that only the viewer
sees (`minecraft:glass` by default; empty `highlight_block` uses particles). The preview runs
only while sneaking, regardless of `mustSneak`, and ignores cooldown and a running vein. Its vein
search is budgeted (5000 block lookups). Switch it off for yourself with `/veinminer preview off`
(remembered across restarts), or for everyone with `preview.enabled = false`. The drawing itself
is not yet verified live.
`mustSneak = inverted` never shows a preview, because the preview needs sneaking and `inverted`
forbids it.

### Running veins and protection plugins

`BlockBreak` is handled late (`MONITOR`, cancelled events skipped), so a protection plugin that
cancels the source block is honoured: no vein starts. The extra blocks go through the vanilla
break path as the player, and a refused block is skipped. Vanilla tool damage (Unbreaking per
block, none in creative or for items without durability) and vanilla mining exhaustion stay;
`hungerPerBlock` is extra exhaustion on top.

A vein stops when the main hand is empty, holds a different item or the tool breaks, when the
player dies, quits, changes world or game mode or goes to spectator, and when the plugin is
disabled. A job that has not stepped for 400 ticks is timed out. Blocks already broken stay
broken, and merged drops are never lost: they are delivered at the source block, or given or
dropped at the player when the source is gone. The vein search is budgeted (20000 block lookups,
5000 for preview and speed sizing) and reports a vein cut by a cap as capped in the debug log.

### Presets

`/veinminer presets` lists them; `/veinminer presets <name>` adds the groups that do not exist
yet (an existing group of the same name is never changed). The first start writes the `ores`
preset into `default_groups.json`.

| Preset | Groups | Content |
|---|---|---|
| `ores` | `ores` | ore tags, nether gold and quartz ore, ancient debris, amethyst block; `#minecraft:pickaxes` |
| `logs` | `logs` | `#minecraft:logs`; `#minecraft:axes` |
| `earth` | `earth` | sand, red sand, gravel, dirt types, grass block, podzol, mycelium, mud, clay, soul sand/soil, snow block; `#minecraft:shovels` |
| `crops` | `crops` | `#minecraft:crops`, nether wart, melon, pumpkin, sugar cane, cactus; any tool (not part of `all`) |
| `stone` | `stone` | stone, deepslate, granite, diorite, andesite, tuff, netherrack, cobblestone, cobbled deepslate; `#minecraft:pickaxes` (not part of `all`) |
| `all` | `ores`, `logs`, `earth` | the first three together |

### Permissions

| Node | Default | Allows |
|---|---|---|
| `soulshale-veinminer.use` | everyone | Root command and help; veinmining when `permissionRestricted` is on |
| `soulshale-veinminer.blocks` | op | `blocks ...` |
| `soulshale-veinminer.groups` | op | `groups ...`, `presets ...` |
| `soulshale-veinminer.toggle` | op | `toggle` |
| `soulshale-veinminer.settings` | op | `settings ...`, `settings client ...`, `enchant maxLevel` |
| `soulshale-veinminer.info` | op | `info` |
| `soulshale-veinminer.reload` | op | `reload` |
| `soulshale-veinminer.preview` | everyone | `preview on|off` |
| `soulshale-veinminer.player` | everyone | `player on|off` |
| `soulshale-veinminer.enchant` | op | `enchant give`, `enchant remove` |
| `soulshale-veinminer.bypass_cooldown` | op | Ignores the cooldown |
| `soulshale-veinminer.debug` | op | The hidden `debug` commands |

More in [docs/PERMISSIONS.md](docs/PERMISSIONS.md).

### Commands

Root `/veinminer`, alias `/vm`. Tab completion for ids, tags, groups, settings and values.

| Command | Permission |
|---|---|
| `/veinminer` | `use` (shows the help for what you may do) |
| `blocks [list [page]]`, `blocks add <block>`, `blocks remove <block>` | `blocks` |
| `groups [list [page]]`, `groups info <name>`, `groups create <name> [blocks...]`, `groups delete <name>` | `groups` |
| `groups edit <name> add-block|remove-block <block>`, `add-tool|remove-tool <tool>` | `groups` |
| `groups edit <name> override <setting> <value|unset>` | `groups` |
| `presets [name]` | `groups` |
| `toggle` | `toggle` |
| `settings [key] [value]` | `settings` |
| `settings client override [setting] [value]`, `settings client allowClientGroups <on|off>` | `settings` |
| `enchant maxLevel <n>` | `settings` |
| `enchant give <player> [level]`, `enchant remove <player>` | `enchant` |
| `info` | `info` |
| `reload` | `reload` |
| `player <on|off>` | `player` (players only) |
| `preview <on|off>` | `preview` (players only) |
| `debug break|vein|hold|state ...` | `debug` (hidden, see Testing) |

Full reference: [docs/COMMANDS.md](docs/COMMANDS.md). Replies are in English or German
(`language = "auto"` follows the player's game language).

## Files

All in `plugins/soulshale-veinminer/`.

| File | Written by | Holds |
|---|---|---|
| `config.toml` | the host on first start | `language`, `[engine]` budget, `[preview]`, `[enchant]` |
| `settings.json` | the plugin (every command that changes something) | the 15 settings, the global `blocks`, `enabled`, `enchantMaxLevel`, `clientOverrides`, `allowClientGroups` |
| `default_groups.json` | the plugin (first start: the `ores` preset) | `{"groups": [...]}` with name, blocks, tools, overrides, created |
| `players.json` | the plugin (when a player uses `player` or `preview`) | per-player switches that differ from the default (at most 5000 entries) |

JSON files are written atomically. A file that does not parse at startup is renamed to
`<name>.corrupt-<unix time>` and defaults are used. On `/veinminer reload` a broken file changes
nothing: the running config stays and the file is left where it is. See
[docs/CONFIG.md](docs/CONFIG.md).

## Comparison with the original mod

| Topic | Original Veinminer 2.x | soulshale-veinminer |
|---|---|---|
| Where it runs | Server data pack/plugin with an optional client mod | Server only. There is **no client mod** |
| Hotkey | Client key | `mustSneak` (sneak) instead. No key is read from the client |
| Client settings from the player | Client can send its own overrides | The "client" layer is a server-side layer set by admins. `allowClientGroups` is stored but has no effect, because no client sends anything |
| Blocks, groups, tools, presets | Yes | Yes, same model and the same JSON shapes (`settings.json`, `default_groups.json`) |
| Settings | 15 keys | All 15 keys are accepted with the same names and defaults; `metrics` and `autoUpdate` are no-ops |
| Telemetry | `metrics` option | **None.** `metrics` is accepted and does nothing |
| Update check | `autoUpdate` | **No-op.** The plugin has no network access and never checks or downloads anything |
| Enchantment | Real enchantment | **Item data plus lore**, not a vanilla enchantment (see above) |
| `miningSpeedModifier` | Mining time grows with the vein | Approximation: an attribute modifier on `minecraft:block_break_speed` scales digging speed by `1 / (1 + k * n)` for a vein of `n` blocks. The server side is implemented; the modifier is removed again on quit. How the client predicts the dig is **not yet verified on a live server** |
| `needCorrectTool` | Game rules for correct tool | Vanilla's rule per block: for blocks that need a tool, the held item's own tool rules (`minecraft:tool`, `correct_for_drops`) decide, tier included; without them, the `mineable/*` and `incorrect_for_*_tool` tags decide. Verified live: a wooden pickaxe is rejected on diamond ore |
| Drops | Each block drops where it was | With `mergeItemDrops` the drops (with their full item data) and experience of the extra blocks are **merged**: one entity group per item kind at the first block. Verified live: 26 items and 22 xp for 26 blocks as one stack |
| Performance | Mod side limits | Per-player and global per-tick budgets, an mspt brake and hard caps, see [docs/PERFORMANCE.md](docs/PERFORMANCE.md) |

Statements about the original describe what the project set out to match; check the mod page for
its current behaviour.

## Lag warning

A big vein is a lot of work for the server: block updates, drops, item entities, light and
neighbour updates for every block. The engine spreads the work over ticks and brakes itself when
the server is slow, but a very large `maxChain` with a large `searchRadius` on a busy server can
still cause lag. Keep `maxChain` modest (the default is 100, the hard cap 4096). Concrete advice:
[docs/PERFORMANCE.md](docs/PERFORMANCE.md).

## Build

```text
cargo build --release
cargo test
```

License: Apache-2.0.
