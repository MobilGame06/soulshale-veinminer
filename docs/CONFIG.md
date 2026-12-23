# Configuration files

The plugin folder is `plugins/soulshale-veinminer/`. It holds three files you may edit, plus
`players.json` (see below):

| File | Edited by | Changed at runtime by commands |
|---|---|---|
| `config.toml` | you | no |
| `settings.json` | you or commands | yes |
| `default_groups.json` | you or commands | yes |
| `players.json` | the plugin only | yes (`player`, `preview`) |

Ready examples for all three are in [`examples/`](../examples/).

**Editing rules.** Commands that change data write the JSON files immediately, from the plugin's
memory. If you hand-edit a JSON file and then run a changing command before `/veinminer reload`,
the command writes its in-memory copy back and your edit is lost. So: edit, `/veinminer reload`,
check the warnings, and only then use change commands. `reload` also stops all running veins.

All files: UTF-8, a leading byte order mark is ignored, at most 4 MiB (`config.toml` 1 MiB).

## config.toml

Plugin-level options. Written with defaults on the first start (the host manages the file). Sizes are only read at
startup and on `reload`.
Unknown keys are ignored with a warning in the log and in the `reload` reply. Out-of-range values
are clamped with a warning.

```toml
language = "auto"

[engine]
blocks_per_tick = 8
global_blocks_per_tick = 256
mspt_brake = 40.0

[preview]
enabled = true
interval_ticks = 5
max_blocks = 64
highlight_block = "minecraft:glass"

[enchant]
data_key = "soulshale_veinminer:level"
lore = true
```

| Key | Default | Range | Meaning |
|---|---|---|---|
| `language` | `"auto"` | `en`, `de`, `auto` | Language of command replies. `auto`: German for players whose game language starts with `de`, otherwise English; the console gets English. Anything else falls back to `auto` with a warning. |
| `engine.blocks_per_tick` | `8` | 1 to 64 | Most blocks one player's vein breaks per tick. |
| `engine.global_blocks_per_tick` | `256` | 1 to 4096 | Most blocks all veins together break per tick. |
| `engine.mspt_brake` | `40.0` | 1 to 1000 | A pass is skipped while the server's average tick time in ms is above this. |
| `preview.enabled` | `true` | | Master switch of the mining preview. |
| `preview.interval_ticks` | `5` | 1 to 200 (use 1 to 100) | Preview update period in ticks. The repeating task never runs less often than every 100 ticks. |
| `preview.max_blocks` | `64` | 1 to 1024 | Most blocks highlighted per player. Nearest first. |
| `preview.highlight_block` | `"minecraft:glass"` | block id or `""` | Block shown in place of the real block (only to the viewer). `""` or an id that is not a block uses particles. A text that is not shaped like an id is replaced with the default with a warning. |
| `enchant.data_key` | `"soulshale_veinminer:level"` | `namespace:path` | Currently **not read**: the marker key is fixed. Validated only. |
| `enchant.lore` | `true` | | Currently **not read**: the lore line is always written. |

A root key `metrics` is tolerated and ignored (no telemetry exists).

If `config.toml` cannot be parsed at startup, the plugin runs on the built-in defaults and logs
the reason until the file is fixed. On `reload`, a broken `config.toml`, `settings.json` or
`default_groups.json` is an error and the live config stays active.

## settings.json

```json
{
  "settings": {
    "mustSneak": "off",
    "cooldown": 20,
    "delay": 1,
    "maxChain": 100,
    "needCorrectTool": true,
    "searchRadius": 1,
    "permissionRestricted": false,
    "mergeItemDrops": false,
    "autoUpdate": true,
    "durabilityDecrease": true,
    "miningSpeedModifier": 0.0,
    "hungerPerBlock": 0.0,
    "separateGroupMining": false,
    "minEnchantLevel": 0,
    "metrics": false
  },
  "blocks": [],
  "enabled": true,
  "enchantMaxLevel": 3,
  "clientOverrides": {},
  "allowClientGroups": false
}
```

| Field | Meaning |
|---|---|
| `settings` | The 15 settings with their names as in the original mod ([SETTINGS.md](SETTINGS.md)). In JSON `mustSneak` is the string `"off"`, `"on"` or `"inverted"`, the numbers are numbers and the flags are booleans. The alias `decreaseDurability` is read, but written as `durabilityDecrease`. |
| `blocks` | The global block list (ids or `#tags`), veinminable with every tool. |
| `enabled` | The server switch (`/veinminer toggle`). |
| `enchantMaxLevel` | Highest marker level `enchant give` writes (1 to 255, default 3). |
| `clientOverrides` | The client layer: any of the 13 overridable settings. |
| `allowClientGroups` | Stored for compatibility. The original lets a connected client bring its own settings; this plugin has no client mod, so nothing ever arrives and this has no effect. |

Missing fields take their defaults, so a file with only the changed values works:

```json
{ "settings": { "maxChain": 60, "mustSneak": "on" } }
```

## default_groups.json

An object with a `groups` array (a bare array is accepted too). Each group:

```json
{
  "groups": [
    {
      "name": "logs",
      "blocks": ["#minecraft:logs"],
      "tools": ["#minecraft:axes"],
      "overrides": { "maxChain": 150 },
      "created": 1767225601
    }
  ]
}
```

`tools` may be omitted or empty (every tool). `overrides` may be omitted. `created` is Unix
seconds and decides which group's overrides win ([GROUPS.md](GROUPS.md)); when it is missing it
is `0`, so such a group is the oldest. Hand-written files should give every group a different
`created`.

## players.json

Written by the plugin, not meant to be edited. It stores the per-player switches that differ from
the default: `/veinminer player off` and `/veinminer preview off`. They survive relogs and
restarts. Only the non-default switches are stored, at most 5000 entries (more are ignored with a
note), and a file that does not parse at startup is moved aside like the other files.

```json
{ "version": 1, "players": { "<uuid>": { "enabled": false, "preview": true } } }
```

## Validation and warnings

On start and on `/veinminer reload` the files are checked. Problems never stop the plugin; they
are warnings in the log and (up to 10, then "and N more") in the reload reply. Values are
corrected as shown.

| Warning | Meaning | Correction |
|---|---|---|
| `unknown field <path> ignored` | A key the plugin does not know (typo). | The key is ignored. |
| `setting <key> is out of range (<v>), using <w>` | A number outside its range (`delay`/`maxChain` below 1, `searchRadius` outside 1 to 5, negative or non-finite floats, floats above 1000000). | Clamped. |
| `group '<name>': override <key> is out of range ...` | Same, in a group. | Clamped. |
| `client: override <key> is out of range ...` | Same, in `clientOverrides`. | Clamped. |
| `enchantMaxLevel <n> is out of range, using <m>` | Outside 1 to 255. | Clamped. |
| `<scope>: unknown block <id>` / `unknown item <id>` | The id is not in the game's registry. | Kept, never matches. |
| `<scope>: unknown block tag #<tag>` / `unknown item tag` | The tag does not exist. | Kept, never matches. |
| `<scope>: duplicate entry <x>` | An id listed twice. | Kept. |
| `<scope>: empty entry` | A blank entry or just `#`. | Ignored when matching. |
| `group #<n> has an empty name` | | The group still works but cannot be edited by command. |
| `group '<name>': the name contains whitespace and cannot be typed in a command` | | Kept. Rename it in the file. |
| `group '<name>': duplicate group name` | Two groups with the same name (case-insensitive). | Both kept; commands find the first. |
| `group '<name>' has no blocks` | | The group never matches. |
| `language <x> is not en, de or auto, using auto` | | Falls back. |
| `engine.blocks_per_tick = <n> is out of range (1..=64), using <m>` and the same for `global_blocks_per_tick`, `preview.interval_ticks`, `preview.max_blocks`, `engine.mspt_brake` | | Clamped. |
| `preview.highlight_block <x> is not a block id, using minecraft:glass` | | Falls back. |
| `enchant.data_key <x> is not a namespaced key, using the default` | | Falls back. |
| `<file> is unusable (<why>); moved it to <file>.corrupt-<unix> and using defaults` | At **startup**: the JSON did not parse, is not an object, is too large or not UTF-8. | The broken file is **renamed** and defaults are used for that file. Fix or delete the copy. |
| `<file> ... (kept the running settings)` | On **reload**: the same problem. | Nothing is changed: the live config stays and the file stays where it is. |

Unknown ids are warnings because another plugin or a data pack may add them later. After the game
resources are reloaded, the same checks run again and are logged as `after the reload of the
resources: ...`.

## Writing and recovery

JSON files are written to a temp file in the same folder and renamed over the target, so a crash
cannot leave half a file. A write that fails is logged as `could not save the settings: ...` and
retried with the next change. A broken file is never deleted. At server start a broken file is
moved to `settings.json.corrupt-<unix>` or `default_groups.json.corrupt-<unix>` and defaults are
used (they are written when the file is missing); fix the quarantined copy and move it back before
changing anything. A broken file found by `/veinminer reload` changes nothing: the live config
(including groups and settings) stays active and the file is left in place, so just fix it and
reload again.

On the very first start, when `default_groups.json` does not exist, it is written with the `ores`
preset (ores and pickaxes), so ores veinmine out of the box. An existing file is never changed.
