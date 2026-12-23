# Commands

The root command is `/veinminer`, the alias is `/vm`. Both have the same tree. Everything is
tab completed: block ids and `#tags` (`stone` finds `minecraft:stone`), item ids and tags, group
names, setting keys, and typical values for each setting.

The console may run everything that does not need a player. A player needs the permission node
shown with each command, see [PERMISSIONS.md](PERMISSIONS.md). The root command itself needs
`soulshale-veinminer.use`.

How replies are shown: every reply is a short coloured line in the player's language
(`language = "auto"` uses German for game languages starting with `de`, English otherwise; the
console always gets English unless `language` is set). Texts below are given generically, with
`<x>` for a value the plugin fills in. User text in a reply is shortened and cannot inject
formatting.

A command returns 1 when it worked and 0 when it refused the input.

## Common rules

- **Ids** (blocks, tools): `minecraft:stone`, `stone` (the namespace `minecraft:` is added),
  `#minecraft:logs` or `#logs` for a tag. Upper case is lowered. Block states (`[...]`) and NBT
  (`{...}`) are refused. Up to 128 characters.
- **Unknown ids** are refused when you add them by command (`unknown block minecraft:foo`,
  `unknown item tag #minecraft:foo`). Hand-edited files accept anything and only warn on reload.
- **Group names** are 1 to 32 characters of `A-Z a-z 0-9 _ . -`, case-insensitive, not one of the
  reserved words `list info create delete edit add remove override unset all none default global
  client`.
- **Setting keys** are case-insensitive. `decreaseDurability` is accepted for
  `durabilityDecrease`.
- **Setting values**: booleans `on off true false`; `mustSneak` also `inverted`; numbers as plain
  digits; the two float settings accept decimals. Up to 32 characters.
- **Lists** show 10 entries per page; the footer tells the next page command.
- **Changes persist**: every command that changes data writes `settings.json` or
  `default_groups.json` right away. Per-player switches go to `players.json`.

## Help

`/veinminer` or `/vm`

Permission: `use`. Prints the help lines for the commands your permissions allow, each as
`usage - description`. The console sees every command that does not need a player. When nothing
is allowed: "You may not use any Veinminer command."

## Blocks

The global block list: blocks that veinmine with every tool.

| Command | Permission |
|---|---|
| `/veinminer blocks` | `blocks` |
| `/veinminer blocks list [page]` | `blocks` |
| `/veinminer blocks add <block>` | `blocks` |
| `/veinminer blocks remove <block>` | `blocks` |

```text
/veinminer blocks add minecraft:netherrack
/veinminer blocks add #minecraft:leaves
/veinminer blocks remove #minecraft:leaves
/veinminer blocks list 2
```

Replies: "Added <id> to the block list." / "Removed <id> from the block list." / list title
"Blocks for every tool (<n>):" with one `- <id>` line each, or "No blocks are set for every tool."
Errors: `<id> is already in the list`, `<id> is not in the list`, `the list is full` (4096
entries), `unknown block <id>`, "<x> is not a valid id. Use e.g. minecraft:stone or
#minecraft:logs."

`remove` matches the tag marker: removing `#minecraft:logs` does not remove `minecraft:logs`.

## Groups

Groups are described in [GROUPS.md](GROUPS.md).

| Command | Permission |
|---|---|
| `/veinminer groups` , `groups list [page]` | `groups` |
| `/veinminer groups info <name>` | `groups` |
| `/veinminer groups create <name> [blocks...]` | `groups` |
| `/veinminer groups delete <name>` | `groups` |
| `/veinminer groups edit <name> add-block <block>` | `groups` |
| `/veinminer groups edit <name> remove-block <block>` | `groups` |
| `/veinminer groups edit <name> add-tool <tool>` | `groups` |
| `/veinminer groups edit <name> remove-tool <tool>` | `groups` |
| `/veinminer groups edit <name> override <setting> <value>` | `groups` |
| `/veinminer groups edit <name> override <setting> unset` | `groups` |

`groups create` takes the blocks as one text split at spaces and commas, at most 64, duplicates
dropped. A new group has **no tools** (so it allows every tool) and no overrides; its creation
time is "now". Add tools with `add-tool` to restrict it.

```text
/veinminer groups create stones stone, deepslate, granite
/veinminer groups create woods #minecraft:logs
/veinminer groups edit woods add-tool #minecraft:axes
/veinminer groups edit woods override maxChain 150
/veinminer groups edit woods override maxChain unset
/veinminer groups info woods
/veinminer groups delete stones
```

Replies: "Created group <name> with <n> block(s)." / "Deleted group <name>." / list title
"Groups (<n>):" with lines `<name> (<b> blocks, <t> tools, <o> overrides)` / "There are no
groups. Try /veinminer presets." / info as four lines: title, `Blocks (<n>): <first 8>`, `Tools
(<n>): ...` or `Tools: every tool`, `Overrides: k=v, ...` or `none`. Edit replies: "Added
<id> to group <name>." / "Removed ... from group ..." (and the same with "tool").
Override replies: "Group <name>: <key> is now <value>." / "Group <name>: override <key> removed."

Errors: "A group named <name> already exists.", "There is no group named <name>.", "Invalid group
name <name>: use 1 to 32 letters, digits, _ . -.", "<name> is a reserved word and cannot be a
group name.", "Too many blocks (at most 64 at once).", `<id> is already in the group`, `<id> is not
in the group`, "The setting <key> cannot be overridden." (for `autoUpdate`, `metrics`), "Unknown
setting <key>.", "Bad value for <key>: <reason>".

`override <setting> unset` removes the override; the group then follows the layer below it.

## Presets

| Command | Permission |
|---|---|
| `/veinminer presets` | `groups` |
| `/veinminer presets <name>` | `groups` |

```text
/veinminer presets
/veinminer presets all
```

Lists "Presets (apply with /veinminer presets [name]):" with `name description (<n> groups)`.
Applying adds the groups that do not exist yet and answers "Preset <name> applied. Added groups:
<names>", or "Preset <name> is already applied, nothing was added." An existing group of the same
name is never changed, so your edits are safe. Unknown name: `unknown preset <name>`.
The presets are `ores`, `logs`, `earth`, `crops`, `stone`, `all`, see the
[README](../README.md#presets).

## Toggle

`/veinminer toggle` (permission `toggle`). Switches Veinminer on or off for the whole server and
keeps all settings. Reply: "Veinminer is now on." / "... off." Switching off stops every running
vein at its next step and still delivers the merged drops collected so far. The state is saved in
`settings.json` (`"enabled"`).

## Settings

| Command | Permission |
|---|---|
| `/veinminer settings` | `settings` |
| `/veinminer settings <key>` | `settings` |
| `/veinminer settings <key> <value>` | `settings` |
| `/veinminer settings client override` | `settings` |
| `/veinminer settings client override <setting>` | `settings` |
| `/veinminer settings client override <setting> <value>` | `settings` |
| `/veinminer settings client allowClientGroups <on|off>` | `settings` |

```text
/veinminer settings
/veinminer settings maxChain
/veinminer settings maxChain 200
/veinminer settings mustSneak inverted
/veinminer settings client override cooldown 40
/veinminer settings client override cooldown
```

Without a key, all 15 settings are listed as `<key>: <value>`. With a key, one line. Setting a value
answers "<key> is now <value>." (the stored value, e.g. `on`, `20`, `0.5`). Client layer: a list
"Client overrides:" with the 13 overridable keys and `unset` for those not overridden; setting one
answers "Client override <key> is now <value>." `allowClientGroups` answers "allowClientGroups is
now on." (it has no effect without a client, see [CONFIG.md](CONFIG.md#settingsjson)).

There is **no command to remove a client override**. Edit `clientOverrides` in `settings.json`
(delete the key) and run `/veinminer reload`.

Errors: "Unknown setting <key>.", "The setting autoUpdate cannot be overridden." (client layer),
"Bad value for <key>: <reason>" with the reasons `expected on, off or inverted`, `expected on or
off`, `expected a whole number`, `must not be negative`, `number too large`, `must be at least 1`
(`delay`, `maxChain`), `must be at most 200` (`delay`), `must be between 1 and 5` (`searchRadius`),
`expected a number`, `must be a finite number`, `too large (at most 1000000)`. A rejected value changes nothing.

## Enchant marker

| Command | Permission |
|---|---|
| `/veinminer enchant maxLevel <n>` | `settings` |
| `/veinminer enchant give <player> [level]` | `enchant` |
| `/veinminer enchant remove <player>` | `enchant` |

```text
/veinminer enchant maxLevel 5
/veinminer enchant give Alex
/veinminer enchant give Alex 3
/veinminer enchant remove Alex
```

`maxLevel` takes 1 to 255 and answers "The highest enchant level is now <n>." `give` marks the
item in the target's **main hand** with the level (default 1, clamped to `1..maxLevel`) and adds
the lore line `Veinminer <roman>`. A player selector that matches several players is accepted and
handled for up to 10 of them. Replies to you: "Marked the tool of <player> with level <n>." /
"Removed the marker from the tool of <player>." The reply appears when the request is accepted;
the change itself happens right after on the target's own thread, and the **target** gets a
"Done." or an error message (always in English). If the hand is empty or holds something that
cannot take item data, the target sees the failure, not you. Errors for you: "Player <x> was not
found.", "<x> is not a number between 1 and 255."

## Info and reload

`/veinminer info` (permission `info`): four lines: title with version; `Status: on|off | Groups:
<n> | Blocks: <n>`; `Running jobs: <n> | Language: <code> | Preview: on|off`; `Placeholders:
registered (<n>)` or `Placeholders: not available` (see [PLACEHOLDERS.md](PLACEHOLDERS.md)).

`/veinminer reload` (permission `reload`): re-reads `config.toml`, `settings.json` and
`default_groups.json`, validates them and swaps them in, and stops all running veins (merged drops
so far are delivered). Reply: "Reloaded: <g> group(s), <b> block(s)." followed by up to 10 warning
lines `Warning: ...` (and "... and <n> more."). If `config.toml`, `settings.json` or
`default_groups.json` does not parse: "Reload failed, the old data stays active:" with the
reasons. Nothing is changed in that case: the live config stays, running veins keep running and
the file is left where it is (only a file that is broken at server start is renamed to
`<name>.corrupt-<unix time>`). See [CONFIG.md](CONFIG.md#validation-and-warnings) for the warnings.

## Per-player switches

| Command | Permission |
|---|---|
| `/veinminer player <on|off>` | `player` |
| `/veinminer preview <on|off>` | `preview` |

Players only (the console gets "Only players can use this command."). Replies: "Veinmining is on
for you." / "Veinmining is off for you." and "The mining preview is on." / "... off." These
switches are saved in `players.json` (only values that differ from the default, at most 5000
players), so they survive relogs and restarts. `player off` also stops your running vein.

## Debug

`/veinminer debug break|vein|hold|state ...` (permission `debug`, op) is a hidden diagnostics
command for live tests. It is not shown in `help`, not tab completed without the node, and answers
in English only. See [DEBUG.md](DEBUG.md).
