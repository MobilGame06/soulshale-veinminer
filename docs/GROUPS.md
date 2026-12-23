# Groups

A veinmine needs a **rule**: something that says "this block may veinmine with this tool". There
are two kinds of rules, and a block is veinmineable when at least one of them matches.

1. The **global block list** (`/veinminer blocks ...`): the block veinmines with **every tool**,
   including the empty hand.
2. **Groups** (`/veinminer groups ...`): the block is listed in the group and the held tool is
   allowed by the group.

A fresh install has no global blocks, but the first start writes `default_groups.json` with the
`ores` [preset](../README.md#presets) (a group `ores`: ores and ancient debris, with
`#minecraft:pickaxes`), so ores veinmine with a pickaxe out of the box. Logs and earth need
`/veinminer presets all`; for anything else create groups or add blocks.

## What a group holds

```json
{
  "name": "ores",
  "blocks": ["#minecraft:coal_ores", "minecraft:ancient_debris"],
  "tools": ["#minecraft:pickaxes"],
  "overrides": { "maxChain": 60 },
  "created": 1767225600
}
```

| Field | Meaning |
|---|---|
| `name` | 1 to 32 characters of `A-Z a-z 0-9 _ . -` when created by command. Case-insensitive. Must be unique. No whitespace (it could not be typed in a command). |
| `blocks` | Block ids or `#tags`. At least one, else the reload warns "has no blocks". |
| `tools` | Item ids or `#tags`. **Empty means every tool**, including the empty hand. |
| `overrides` | Any of the 13 overridable [settings](SETTINGS.md), absent keys are not overridden. |
| `created` | Unix seconds. Decides which group wins conflicts (see [below](#oldest-group-wins-for-settings)). Missing counts as `0`. |

## Ids and tags

- `minecraft:stone`, `stone`, `STONE` and ` minecraft:Stone ` are the same id.
- A tag starts with `#`: `#minecraft:logs`, `#logs`. Tags come from the loaded game data (including
  data packs) and are re-read when resources are reloaded. A tag that does not exist never matches
  and shows up as a warning on `reload`.
- A block entry is matched against the id of the block that was mined. Block states are not
  supported (`oak_log[axis=y]` is refused).
- Blank entries are ignored.

## When does a group match?

A group matches a break when **both** hold:

1. the mined block is in the group's `blocks` (id or tag), and
2. the group has no `tools`, or the held item is in the group's `tools` (id or tag).

A group that lists tools never matches an empty hand. A group without tools matches anything,
even with an empty hand.

## Tool rules and the union

The allowed tools for a block are the **union** over all groups that contain it: if group `a`
allows the wooden pickaxe and group `b` allows the iron pickaxe for the same block, both pickaxes
work and no other tool does. The global block list allows every tool. A group without `tools`
also allows every tool, so one tool-less group containing the block opens it for everybody.

Group tools are your own item list. They are independent of `needCorrectTool`, which asks the game
whether the tool drops the block, tier included ([SETTINGS.md](SETTINGS.md#needcorrecttool)).
Both must pass.

## Which blocks join a vein

Starting from the block you broke, the vein grows through connected blocks (see `searchRadius`).
A neighbour joins when it is

- the **same id** as the block you broke (always), or
- matched by the `blocks` of **any group that matched your break** (union of their blocks).

So mining `coal_ore` takes `deepslate_coal_ore` only when a group that matched the coal ore break
also lists `deepslate_coal_ore` (directly or through a tag). Blocks of groups that did not match
(for example because you hold the wrong tool) do not join.

Blocks that match only through the **global block list** never join with anything else: each of
them chains with its own id only. If a block is in the global list and also matches a group, the
group's blocks are used for chaining.

## Oldest group wins for settings

Several groups can match one break. Their tools and blocks are unioned as above, but their
**setting overrides are not merged**: only the override table of the **oldest** matching group is
applied (smallest `created`; if two have the same `created`, the one earlier in `default_groups.json`).
Overrides of the other groups are ignored for that break, even for keys the oldest group does not
set.

Groups created by `groups create` and presets get the current time as `created`, so the order is
the order of creation. To change who wins, edit `created` in the file and run `/veinminer
reload`. The layers are `normal < client < group`, so the oldest group's override beats the client
layer and the global value ([SETTINGS.md](SETTINGS.md#layers)).

## separateGroupMining

With `separateGroupMining` on, a vein only contains blocks with the exact id you broke, even when
the group lists more. The setting is resolved with all layers before the vein search, so a group
can turn it on only for itself.

## Worked examples

All examples assume `maxChain 100`, `searchRadius 1`, `needCorrectTool on` and an iron pickaxe
unless stated.

### 1. Related blocks in one group

```text
/veinminer groups create coal coal_ore deepslate_coal_ore
/veinminer groups edit coal add-tool #minecraft:pickaxes
```

Mining `coal_ore` where a `deepslate_coal_ore` touches it breaks both kinds. With
`/veinminer groups edit coal override separateGroupMining on` only `coal_ore` blocks break; the
deepslate ones stay.

### 2. The same block in two groups, oldest wins

```text
/veinminer groups create ores #minecraft:coal_ores #minecraft:iron_ores
/veinminer groups edit ores add-tool #minecraft:pickaxes
/veinminer groups edit ores override maxChain 50
/veinminer groups create lucky minecraft:iron_ore
/veinminer groups edit lucky add-tool minecraft:diamond_pickaxe
/veinminer groups edit lucky override maxChain 200
```

`ores` is older than `lucky`.

| You mine | With | Matching groups | Max extra blocks | Blocks that join |
|---|---|---|---|---|
| `iron_ore` | iron pickaxe | `ores` | 50 | coal and iron ores of the `ores` group |
| `iron_ore` | diamond pickaxe | `ores`, `lucky` | **50** (oldest is `ores`) | union: the `ores` blocks plus iron ore |
| `coal_ore` | diamond pickaxe | `ores` | 50 | `ores` blocks |
| `iron_ore` | stone shovel | none | - | normal single break |

To let `lucky` win, make it older: edit its `created` to a smaller number than `ores` and reload.

### 3. Union of tools

```text
/veinminer groups create stone-a stone
/veinminer groups edit stone-a add-tool minecraft:wooden_pickaxe
/veinminer groups create stone-b stone
/veinminer groups edit stone-b add-tool minecraft:iron_pickaxe
```

Stone veinmines with the wooden and the iron pickaxe, not with the diamond pickaxe and not by
hand.

### 4. Global list and groups together

```text
/veinminer blocks add netherrack
/veinminer groups create stoneish stone cobblestone tuff netherrack
/veinminer groups edit stoneish add-tool #minecraft:pickaxes
```

- Netherrack by hand: matches the global list (every tool). No group matches (a pickaxe is
  required), so only netherrack joins the vein.
- Netherrack with a pickaxe: the global list and `stoneish` match; the group's blocks are used, so
  stone, cobblestone and tuff touching the netherrack join as well.
- Stone by hand: no rule, normal break.

### 5. Group without tools

```text
/veinminer groups create crops #minecraft:crops
```

No tools were added, so every tool and an empty hand veinmine crops. (That is what the `crops`
preset does.)

### 6. Per-group settings

```text
/veinminer groups edit logs override maxChain 150
/veinminer groups edit logs override mustSneak off
/veinminer groups edit ores override hungerPerBlock 0.1
/veinminer groups edit ores override minEnchantLevel 2
```

Logs break up to 150 extra blocks and need no sneaking, ores cost hunger and need a level 2
marker, regardless of the global settings.

## Limits

At most 4096 groups, at most 4096 block entries per list (global, group blocks, group tools).
`groups create` takes at most 64 blocks per command; add more with `edit ... add-block`.
