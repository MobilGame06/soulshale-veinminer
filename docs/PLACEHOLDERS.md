# Placeholders

soulshale-veinminer registers the placeholder namespace `veinminer` with the Soulshale host. Any
plugin that resolves placeholders through the host can then use `%veinminer_<name>%`, for example
the tab list of `soulshale-simpletablist`.

## Requirements

- Nothing is required. The plugin works exactly as before without any placeholder plugin.
- The host keeps the registration, so it does not matter whether `soulshale-placeholders` loads
  before or after this plugin. To resolve `%...%` in a text you need a consumer that asks the host
  (the tab list, `soulshale-placeholders`, any plugin calling the host placeholder service).
- `plugin.toml` needs no extra entry: registering a service is not a capability (`uses` only names
  `files`, `network` and `admin`, and is shown to the admin, not enforced).
- If the host refuses the registration at start, the plugin tries again once a minute, up to ten
  times, and on every `/veinminer reload`. `/veinminer info` shows `Placeholders: registered (n)`
  or `not available`.

## Rules

- Names are case-insensitive: `%veinminer_Status%` works.
- An unknown name, an empty name or a name longer than 128 characters is not answered, so the text
  stays as written. A player placeholder without a player is not answered either.
- Values are plain text: `true` / `false`, whole numbers, `on` / `off`, or the setting text.
- All values are cheap and never block. They are read from short-lived snapshots and counters.
- The counters are session counters: kept in memory, one small record per player (at most 2048),
  dropped when the player quits and reset when the plugin loads.

## Server placeholders

| Placeholder | Example output | Meaning |
|---|---|---|
| `%veinminer_enabled%` | `true` | Veinmining is switched on for the whole server |
| `%veinminer_status%` | `on` | The same as text: `on` or `off` |
| `%veinminer_groups%` | `3` | Number of groups |
| `%veinminer_blocks%` | `12` | Entries in the global block list |
| `%veinminer_version%` | `0.1.0` | Plugin version |
| `%veinminer_setting_<key>%` | `64` | The global value of a setting, as `/veinminer settings` shows it |

`<key>` is any of the 15 settings: `mustSneak`, `cooldown`, `delay`, `maxChain`, `needCorrectTool`,
`searchRadius`, `permissionRestricted`, `mergeItemDrops`, `autoUpdate`, `durabilityDecrease`
(alias `decreaseDurability`), `miningSpeedModifier`, `hungerPerBlock`, `separateGroupMining`,
`minEnchantLevel`, `metrics`. The key is case-insensitive and `_` and `-` are ignored, so
`%veinminer_setting_max_chain%` is the same as `%veinminer_setting_maxChain%`. These are the
global values, not group or client overrides.

## Player placeholders

These need a player. Without one they are not answered.

| Placeholder | Example output | Meaning |
|---|---|---|
| `%veinminer_player_enabled%` | `true` | The player's own veinmining switch (`/veinminer player`) |
| `%veinminer_player_preview%` | `false` | The player's own preview switch |
| `%veinminer_can_use%` | `true` | `true` when `permissionRestricted` is off or the player has `soulshale-veinminer.use` |
| `%veinminer_cooldown_left%` | `45` | Ticks until the cooldown ends, `0` when ready |
| `%veinminer_cooldown_left_seconds%` | `2.3` | The same in seconds with one decimal, rounded up |
| `%veinminer_cooldown_ready%` | `false` | `true` when the cooldown is over |
| `%veinminer_running%` | `true` | A vein of the player is queued or running |
| `%veinminer_tool_level%` | `2` | Marker level of the tool veinminer looked at last, `0` if none |
| `%veinminer_veined_total%` | `120` | Blocks broken for the player's veins (session) |
| `%veinminer_veins_total%` | `6` | Veins that broke at least one block (session) |
| `%veinminer_last_vein_size%` | `17` | Blocks broken in the last such vein (session) |

Notes:

- The first block of a vein is the player's own vanilla break. `veined_total` and
  `last_vein_size` count only the blocks the engine broke after it.
- `tool_level` is refreshed whenever veinminer looks at the held tool (a break, the mining speed
  check, the preview). Right after `enchant give` it can be stale until the next such check.
- `can_use` reads the global `permissionRestricted` setting; a group override is not considered.

## Use in the tab list

In `config.toml` of `soulshale-simpletablist` set `general.placeholders = true` and use the
placeholders in any text:

```toml
[[tab]]
name = "default"
header = ["<gray>Veinminer: <white>%veinminer_status%"]
footer = ["<gray>Veined <white>%veinminer_veined_total% <gray>blocks | cooldown <white>%veinminer_cooldown_left_seconds%s"]
```

## Use in prefixes of soulshale-perms

`soulshale-perms` stores a prefix as text and does not resolve placeholders itself. A prefix may
contain a `%veinminer_...%` placeholder only where the consumer that shows it resolves
placeholders. Check this on your server before relying on it. The reliable way is to put the
placeholder in the tab list text next to `{prefix}`.

## Not offered

A "would this tool veinmine this block" placeholder is not offered: it needs the world and the
held item, which cannot be read safely from the thread that asks.
