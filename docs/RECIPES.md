# Recipes

Each recipe is a set of commands you can paste in the console or as an operator. They assume a
fresh install. Files for several of them are in [`examples/`](../examples/). Run
`/veinminer settings` after a recipe to see the result.

A fresh install already has the `ores` group (written on the first start) and `minEnchantLevel`
is `0`, so no marker is needed and ores veinmine with a pickaxe. The recipes add to that. Commands
like `/veinminer presets ores` are harmless when the group exists (an existing group is never
changed).

## 1. Logs with axes only

Trees fall in one swing, nothing else veinmines.

```text
/veinminer presets logs
/veinminer groups edit logs override maxChain 150
/veinminer groups edit logs override searchRadius 2
```

Radius 2 follows branches that touch only through a gap. Needs an axe in hand. Ready files:
[`examples/logs-only/`](../examples/logs-only/).

## 2. Ore-only pickaxes

```text
/veinminer presets ores
/veinminer settings maxChain 60
```

Only the listed ores, only with a pickaxe, up to 60 extra blocks. Stone, dirt and logs are
untouched because no group lists them.

## 3. Sneak required

```text
/veinminer presets all
/veinminer settings mustSneak on
```

Walking and mining breaks one block as usual; sneaking and mining breaks the vein.

## 4. A hotkey-like setup

The original mod has a client key. The closest server-side equivalent is sneak plus the preview:

```text
/veinminer settings mustSneak on
/veinminer settings cooldown 10
```

Make sure `preview.enabled = true` (the default). Hold sneak, look at a block: the vein that would
break is shown in glass only to you. Release sneak to mine one block, or keep sneaking and break
to veinmine. Players who do not like the preview run `/veinminer preview off`.

## 5. Veinmine by default, single block when sneaking

```text
/veinminer settings mustSneak inverted
```

Sneak while mining to take just one block. (No preview in this mode, because the preview needs
sneaking.)

## 6. Creative server

Building servers want fast and large veins without durability:

```text
/veinminer presets all
/veinminer presets stone
/veinminer settings cooldown 0
/veinminer settings maxChain 500
/veinminer settings searchRadius 2
/veinminer settings needCorrectTool off
/veinminer settings mustSneak on
```

In creative there is no tool damage and no hunger whatever the settings. Raise
`engine.blocks_per_tick` (for example 32) and `global_blocks_per_tick` in `config.toml` for
speed, see [PERFORMANCE.md](PERFORMANCE.md). Files: [`examples/creative/`](../examples/creative/).

## 7. Survival with a hunger cost

```text
/veinminer presets ores
/veinminer presets logs
/veinminer settings hungerPerBlock 0.2
/veinminer settings cooldown 60
/veinminer settings maxChain 32
```

Each extra block adds 0.2 exhaustion on top of vanilla's 0.005; a 32-block vein costs 6.4, a bit
more than one and a half hunger points. With `durabilityDecrease on` (the default) the tool also
wears per block. Files: [`examples/hardcore-hunger/`](../examples/hardcore-hunger/). The vanilla
parts (wear, 0.005 exhaustion) are verified live; the example also sets `miningSpeedModifier`,
which is not.

## 8. Enchant-gated veinmining

Veinmining only with a tool an operator has marked, like an enchantment players earn. Gating is
opt-in because `minEnchantLevel` defaults to `0`:

```text
/veinminer presets all
/veinminer settings minEnchantLevel 1
/veinminer enchant maxLevel 3
/veinminer enchant give Alex 1
```

Alex's main-hand tool now carries `Veinminer I`. Everyone else mines normally. Make pickaxes need
a higher level than axes:

```text
/veinminer groups edit ores override minEnchantLevel 2
```

An axe marked level 1 veinmines logs; a pickaxe needs level 2 or 3 for ores. Remove with
`/veinminer enchant remove Alex`. Players cannot enchant at a table or anvil because the marker is
not a vanilla enchantment; hand it out from a quest, shop or command-block system. Files:
[`examples/enchant-gated/`](../examples/enchant-gated/).

## 9. Per-group overrides

Different rules for different blocks:

```text
/veinminer groups edit logs override maxChain 150
/veinminer groups edit logs override mustSneak off
/veinminer groups edit ores override maxChain 40
/veinminer groups edit ores override mustSneak on
/veinminer groups edit earth override mergeItemDrops on
/veinminer groups edit earth override cooldown 100
```

Logs: no sneaking, big. Ores: sneak and small. Earth: merged drops and a long cooldown. Remember
that with several matching groups only the oldest group's overrides count
([GROUPS.md](GROUPS.md#oldest-group-wins-for-settings)).

## 10. Vein size limits

Global cap plus bigger caps where it is cheap:

```text
/veinminer settings maxChain 40
/veinminer groups edit logs override maxChain 120
/veinminer groups edit crops override maxChain 200
```

Remember the hard cap of 4096 and the lag advice. A client-layer cap that sits between the global
value and group overrides:

```text
/veinminer settings client override maxChain 80
```

Now everything is capped at 80 except groups that override it.

## 11. Turning it off for one player

A player opts out for themselves:

```text
/veinminer player off
```

(saved in `players.json`: it stays off after relogging and restarts, until the player runs
`player on`.) To stop one player by an admin decision, remove `soulshale-veinminer.use` with your permission plugin; with `permissionRestricted on` that
also stops their veinmining ([PERMISSIONS.md](PERMISSIONS.md)).

## 12. Turning it off for everybody, temporarily

```text
/veinminer toggle
```

Settings and groups stay. Run it again to switch back. A running vein finishes its collected
drops and stops.

## 13. Low-lag profile

For busy servers, see [PERFORMANCE.md](PERFORMANCE.md#the-lag-warning):

```text
/veinminer settings maxChain 48
/veinminer settings delay 2
/veinminer settings mergeItemDrops on
/veinminer settings searchRadius 1
```

and in `config.toml`: `blocks_per_tick = 4`, `global_blocks_per_tick = 96`, `mspt_brake = 35.0`.

## 14. Tier-aware tools

`needCorrectTool` already compares tiers (a wooden pickaxe does nothing on diamond ore). To limit
a group to specific tools regardless of the game's rules, for example only iron and better, list
item ids:

```text
/veinminer groups create metals #minecraft:iron_ores #minecraft:gold_ores #minecraft:diamond_ores
/veinminer groups edit metals add-tool minecraft:iron_pickaxe
/veinminer groups edit metals add-tool minecraft:diamond_pickaxe
/veinminer groups edit metals add-tool minecraft:netherite_pickaxe
```

Wooden and stone pickaxes break one block as usual. (With `needCorrectTool` on, which is the
default, they could not drop diamond ore anyway.)

## 15. Scattered ancient debris

```text
/veinminer groups create debris minecraft:ancient_debris
/veinminer groups edit debris add-tool #minecraft:pickaxes
/veinminer groups edit debris override searchRadius 4
/veinminer groups edit debris override maxChain 12
```

Radius 4 links debris pieces up to 3 blocks apart (a gap of up to 3 blocks); the small `maxChain`
keeps the cost low.

## 16. Slow digging for big veins

```text
/veinminer settings miningSpeedModifier 0.05
```

A vein of 20 blocks digs at about 50% speed, 100 blocks at 17%. Experimental: not yet verified on a
live server (the modifier is removed again on quit). Set it back to `0` if blocks pop back.

## 17. Same-block veins only

```text
/veinminer settings separateGroupMining on
```

Even inside a group, only the exact block you mined joins (coal ore with coal ore, deepslate coal
ore with deepslate coal ore).
