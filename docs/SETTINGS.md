# Settings

There are 15 settings. All have a global value (`/veinminer settings <key> <value>`, stored in
`settings.json` under `"settings"`). 13 of them can also be overridden per layer, see
[Layers](#layers). `autoUpdate` and `metrics` are global only.

Order of checks for one break (the first failing rule stops the vein, silently):

1. server switch on (`toggle`), player switch on (`player`), game mode survival or creative
2. a rule matches the block and the held tool ([GROUPS.md](GROUPS.md))
3. `mustSneak`
4. `permissionRestricted`
5. `minEnchantLevel`
6. no vein of this player is already running
7. `cooldown` (unless the player has `soulshale-veinminer.bypass_cooldown`)
8. `needCorrectTool`
9. the vein search (`searchRadius`, `maxChain`); an empty vein does nothing

## Layers

Effective value = global value, then the **client** layer, then the **group** layer.

| Layer | Set with | Applies to |
|---|---|---|
| normal | `settings <key> <value>` | everything |
| client | `settings client override <key> <value>` | everything (it is a server-side layer, see below) |
| group | `groups edit <group> override <key> <value>` | breaks matched by that group |

The group layer is the **oldest matching group** only: among all groups that match the block and
the tool, the one with the smallest `created` time (ties: order in the file). Overrides of other
matching groups are ignored. If the block matches only through the global block list, no group
layer applies.

The client layer is an admin-set layer between normal and group. The original mod lets a client
send its own values; this plugin has no client mod, so nothing is ever received from players.
`allowClientGroups` is stored but changes nothing for that reason.

The two layers use the same parsing and ranges as the global value. Hand-edited out-of-range
values are clamped on load with a warning.

## mustSneak

Default `off`. Values `off`, `on` (alias `true`), `inverted` (and `false` for `off`).

- `off`: sneaking does not matter.
- `on`: veinmines only while the player sneaks. This is the usual "hotkey-like" setup, and it
  gives the mining preview a purpose.
- `inverted`: veinmines only while the player does NOT sneak. Handy to veinmine by default and to
  mine a single block by sneaking.

```text
/veinminer settings mustSneak on
/veinminer groups edit logs override mustSneak inverted
```

Interaction: the preview only runs while sneaking, so with `inverted` no preview is ever shown.
The sneak state is tracked from the game's sneak events. Verified live: with `on`, a break
without sneaking starts no vein.

## cooldown

Default `20` ticks (1 second). Whole number, `0` or more. After a vein starts, the player cannot
start another for this many ticks. Breaks during the cooldown are normal single breaks. `0`
disables it. Players with `soulshale-veinminer.bypass_cooldown` ignore it and do not even set one.
The cooldown starts only when a non-empty vein is queued, and it counts from the start, not the
end, of the vein. A player can have only one running vein at a time anyway.

The cooldown is checked with the effective value of the block you mined, so a group can have its
own cooldown:

```text
/veinminer groups edit ores override cooldown 100
```

## delay

Default `1` tick. Whole number, `1` to `200`. Ticks between two passes of one vein. In each pass,
a vein breaks up to `engine.blocks_per_tick` blocks (default 8). So the speed of a vein is
`blocks_per_tick / delay` blocks per tick, further limited by the global budget and the mspt brake
([PERFORMANCE.md](PERFORMANCE.md)). The first automated pass happens about `delay` ticks after the
block you broke yourself.

```text
/veinminer settings delay 4        # a slow, visible chew through the vein
```

## maxChain

Default `100`. Whole number, `1` or more. The most blocks broken **in addition** to the block you
broke yourself (that one is a normal vanilla break). So a vein is at most `maxChain + 1` blocks.
Whatever you set, one vein never exceeds 4096 extra blocks (hard cap). The nearest blocks are
taken first, so a capped vein is the part closest to the block you broke. Verified live: `maxChain`
caps the vein. The search also has a lookup budget (20000 block lookups per break, 5000 for the
preview and the mining speed estimate); a vein cut by it counts as capped and is reported in the
debug log.

## needCorrectTool

Default `on`. For blocks that need a tool to drop their items (stone, ores, ...), the held tool
must really drop them, **tier included**: a wooden pickaxe on diamond ore does nothing (verified
live). How the plugin decides, per block of the vein:

- A block that does not need a tool to drop (logs, sand, dirt, ...) always passes.
- A block that needs a tool is checked with the held item's own tool rules (its
  `minecraft:tool` component): the first rule whose block set holds the block and that has a
  `correct_for_drops` value decides, exactly like Vanilla's `isCorrectToolForDrops`. No such rule
  means no.
- When the server did not tell the tool's rules, the tags decide: the block must not be in
  `incorrect_for_<material>_tool` for the tool's material (wooden, golden, stone, copper, iron,
  diamond, netherite), must not need a higher tier (`needs_stone_tool`, `needs_iron_tool`,
  `needs_diamond_tool`), and must be in the `mineable/*` tag of the tool's family (pickaxe, axe,
  shovel, hoe; item tags `#minecraft:pickaxes` ...). A block in none of the `mineable/*` tags
  accepts any tool that the tier tags do not exclude.
- An empty hand never passes for a block that needs a tool.
- The check also decides which neighbours join the vein: a block the tool would not drop is left
  out, not only checked for the block you broke.

This is separate from the group tool list: a group with `tools` set requires one of them in any
case. `needCorrectTool` asks the game whether the tool drops the block, the tool list checks the
item against your own list.

```text
/veinminer settings needCorrectTool off     # any tool, even a hand, can veinmine stone
```

## searchRadius

Default `1`. Whole number `1` to `5`. Two blocks belong to the same vein when they are at most
this far apart in each of x, y and z (a cube, so diagonals count). With `1`, a vein follows
touching blocks including corner contacts. With `2` it also jumps over a one-block gap, and so
on. Larger radii find scattered veins (like ancient debris) but check more positions: per found
block up to `(2r+1)^3 - 1` neighbours (26, 124, 342, 728, 1330 for r = 1..5), each position is
looked up at most once per search, within the lookup budget described under `maxChain`. Unloaded
chunks are never entered.

## permissionRestricted

Default `off`. When on, only players with `soulshale-veinminer.use` veinmine. That node is true
for everybody by default, so this setting does nothing until you remove `use` from the default
group in your permission plugin and grant it to some group or player ([PERMISSIONS.md](PERMISSIONS.md)).
Note that the root command also needs `use`: a player without it cannot run any `/veinminer`
subcommand either, including `player` and `preview`.

A per-group override makes ranks possible: set it `on` globally and grant `use` to a rank, or set
it on for just one group of blocks.

## mergeItemDrops

Default `off`. Off: each extra block drops where it was. On: the drops and the experience of the
extra blocks are not dropped at their place. They are collected and spawned **once at the first
block you broke** when the vein ends: one item entity group per item kind (split at the item's max
stack size) and the experience as orbs. Fewer entities, one pile to pick up.

Notes:
- The first block (your own break) always drops as usual.
- The drops keep their full item data (components such as shulker contents, names or
  enchantments), so merging never strips an item. A stack that cannot be copied with its data is
  left alone and drops at its block.
- Merged drops are never lost. Whenever a vein ends or is cancelled (tool broke or changed, death,
  spectator, `toggle` off, `reload`, `player off`, world change, game mode change, world unload,
  quit, plugin disabled, a stuck job), what was collected is delivered at the first block when it
  is still loaded, otherwise given to the player or dropped at the player.
- Items another plugin adds to the drop event are merged like any other drop (the merge runs after
  the other plugins changed the drops).
- Verified live: 26 blocks gave one merged stack of 26 items and 22 xp.

## autoUpdate

Default `on`. Accepted for compatibility with the original mod's file. **It does nothing.** The
plugin has no network access, never checks for a new version and never downloads anything.
Global only.

## durabilityDecrease

Default `on` (alias `decreaseDurability`). On: every extra block is charged to the held tool
through the vanilla break path, per block: Unbreaking is rolled for each block, and the vein ends
when the tool breaks. The first block costs durability as in vanilla. Off: the extra blocks are
free (the damage of the internal break is undone). In creative mode there is no durability cost
whatever the setting says, and items without durability take none.

Verified live: 27 blocks with an iron pickaxe cost 27 durability. If tools lose twice as much or
nothing in your setup, please report it.

## miningSpeedModifier

Default `0.0` (off). A number `0` to `1000000`. Makes digging a block slower the bigger the vein
behind it is. When you start digging a block that would start a vein of `n` blocks (counting your
own block), your dig speed is multiplied by `1 / (1 + k * n)` where `k` is the setting. Examples:

| k | n = 10 | n = 50 | n = 100 |
|---|---|---|---|
| 0.01 | 91% | 67% | 50% |
| 0.05 | 67% | 29% | 17% |
| 0.1 | 50% | 17% | 9% |

It is implemented as an attribute modifier on `minecraft:block_break_speed` (id
`soulshale_veinminer:slow`), added when you start digging and removed when you stop, break the
block, change world or game mode, quit (also on join and respawn, in case one was left behind), or
the plugin is disabled or enabled. It only applies
when a vein would really start (cooldown over, tool and rules fine). Support level: the server
side is implemented; whether the client predicts the slower dig correctly is **not yet verified on
a live server**. If a block "pops back" or looks wrong, set it to `0`. In creative, blocks break
instantly, so it is meaningless there.

The check for "any layer asks for a modifier" is cheap: when no layer has a value above 0 the dig
handler returns immediately.

## hungerPerBlock

Default `0.0`. A number `0` to `1000000`, but at most 40 is added per block. Exhaustion points
added for every veinmined block on top of vanilla's mining exhaustion (0.005 per block, which is
kept; verified live). In Minecraft, 4.0 exhaustion
costs one point of saturation or hunger, so `hungerPerBlock = 0.2` makes 20 blocks cost 4.0, one
hunger point. Not applied in creative.

```text
/veinminer settings hungerPerBlock 0.2
```

Vanilla's own exhaustion of each break stays; `hungerPerBlock` is only the extra. Vanilla
exhaustion was verified live (0.005 per block); the extra amount follows the same code path.

## separateGroupMining

Default `off`. Off: blocks chain with every block of any matching group, so coal ore and
deepslate coal ore in one group are mined together. On: only blocks of the **exact same id** chain,
even inside one group. Worked examples are in [GROUPS.md](GROUPS.md#separategroupmining).

## minEnchantLevel

Default `0`. Whole number, `0` or more. The held tool needs an enchant marker of at least this
level. `0` (the default) disables the check, so any tool works. The marker is given with
`/veinminer enchant give` and capped to `enchantMaxLevel` (default 3) when written. Enchant gating
is opt-in: `/veinminer settings minEnchantLevel 1` makes veinmining need a marked tool. The lore
line of the marker on real items is not yet verified live.

Per group you can ask for more: the group `ores` with `minEnchantLevel 2` and the group `logs`
with `1` makes pickaxes need level 2 and axes level 1. See [RECIPES.md](RECIPES.md).

## metrics

Default `off`. Accepted for compatibility with the original mod's file. **It does nothing.** The
plugin sends no telemetry of any kind, whether `on` or `off`. Global only.

## Quick reference

| Key | Type | Default | Layers |
|---|---|---|---|
| `mustSneak` | `off`/`on`/`inverted` | `off` | normal, client, group |
| `cooldown` | ticks | `20` | normal, client, group |
| `delay` | ticks, 1..200 | `1` | normal, client, group |
| `maxChain` | blocks, >= 1 | `100` | normal, client, group |
| `needCorrectTool` | on/off | `on` | normal, client, group |
| `searchRadius` | 1..5 | `1` | normal, client, group |
| `permissionRestricted` | on/off | `off` | normal, client, group |
| `mergeItemDrops` | on/off | `off` | normal, client, group |
| `autoUpdate` | on/off | `on` | normal only (no-op) |
| `durabilityDecrease` | on/off | `on` | normal, client, group |
| `miningSpeedModifier` | number >= 0 | `0.0` | normal, client, group |
| `hungerPerBlock` | number >= 0 | `0.0` | normal, client, group |
| `separateGroupMining` | on/off | `off` | normal, client, group |
| `minEnchantLevel` | whole number >= 0 | `0` | normal, client, group |
| `metrics` | on/off | `off` | normal only (no-op) |
