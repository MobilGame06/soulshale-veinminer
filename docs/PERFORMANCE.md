# Performance

A veinmine is many block breaks in a short time. Every break updates neighbours, light, block
entities, drops item entities and sends packets. The plugin therefore never breaks a whole vein
inside one event. It finds the vein once (a read-only search), queues the positions nearest first,
and a per-player task breaks them over the following ticks within budgets.

## Where the cost is

| Step | Cost | Controlled by |
|---|---|---|
| Vein search at the break | One lookup per examined position, each position at most once; up to `(2r+1)^3 - 1` neighbours per found block; at most 20000 lookups per break (5000 for preview and speed sizing), a cut vein counts as capped | `searchRadius`, `maxChain` |
| Breaking blocks | The expensive part: block updates, drops, packets | `engine.blocks_per_tick`, `delay`, `maxChain` |
| Item entities | One entity per dropped stack | `mergeItemDrops` |
| Preview | A raytrace and a block-diff per sneaking player every `interval_ticks` | `preview.*` |
| Mining speed modifier | An attribute modifier add and remove per dig, only when a layer sets a value above 0 | `miningSpeedModifier` |

## The budgets

| Knob | Default | Range | Effect |
|---|---|---|---|
| `engine.blocks_per_tick` | 8 | 1 to 64 (hard cap 64) | Most blocks one player's vein breaks in one pass |
| `engine.global_blocks_per_tick` | 256 | 1 to 4096 | Most blocks all veins together break in one tick |
| `delay` (setting) | 1 tick | 1 to 200 | Ticks between two passes of one vein |
| `maxChain` (setting) | 100 | 1 and up (hard cap 4096) | Extra blocks per vein |
| `engine.mspt_brake` | 40.0 ms | 1 to 1000 | No pass runs while the server's average tick time is above this |
| `cooldown` (setting) | 20 ticks | 0 and up | One vein per player at a time anyway; the cooldown spaces them out |

Every attempt costs budget, whether the block broke, was refused (another plugin cancelled it) or
was in an unloaded chunk. When the global budget of a tick is used up, the remaining veins wait
for the next tick; nothing is lost.

### How long does a vein take

`passes = ceil(blocks / blocks_per_tick)`, `ticks = passes * delay` (plus about `delay` ticks
before the first pass). At 20 ticks per second:

| Extra blocks | blocks_per_tick 8, delay 1 | blocks_per_tick 8, delay 4 | blocks_per_tick 32, delay 1 |
|---|---|---|---|
| 20 | 3 ticks (0.15 s) | 12 ticks (0.6 s) | 1 tick |
| 100 | 13 ticks (0.65 s) | 52 ticks (2.6 s) | 4 ticks |
| 500 | 63 ticks (3.2 s) | 252 ticks (12.6 s) | 16 ticks |
| 4096 | 512 ticks (25.6 s) | 2048 ticks (102 s) | 128 ticks |

Several players at once share the global budget: with the default 256 and 8 per player, 32
players can chew at full speed in the same tick.

## The mspt brake

At the start of each pass the engine reads the server's average milliseconds per tick (`mspt`).
If it is above `engine.mspt_brake` (default 40, a tick budget is 50), **every** pass is skipped
for that tick. Veins are not dropped and do not catch up in a burst afterwards; they continue with
the normal budgets once the server recovers. Players see a vein pause, not break.

The brake looks at an average, so it reacts to sustained load, not to the spike a single pass
might cause. If you see tick spikes from veins, lower `blocks_per_tick`, do not rely on the brake.

## The lag warning

Large veins can cause lag, and the first thing to notice is a rising `mspt` while somebody mines a
big tree or ore field. Concrete advice, cheapest first:

1. **Keep `maxChain` modest.** 100 is the default. 30 to 64 is plenty for ores; trees rarely need
   more than 150. Use per-group overrides so only the block types that need a high value get one:
   `/veinminer groups edit logs override maxChain 150`.
2. **Lower `engine.blocks_per_tick`** (for example 4) or raise `delay` (2 to 4). This makes veins
   slower but flattens the load. Stretching a 100-block vein over 2.6 s is usually fine.
3. **Turn on `mergeItemDrops`.** Hundreds of single item entities are a common cost; merged drops
   are one pile per kind.
4. **Keep `searchRadius` at 1** unless you need scattered veins. Radius 3 and above examine
   hundreds of neighbours per block.
5. **Lower the global budget** on small machines: `global_blocks_per_tick = 64`.
6. **Lower `mspt_brake`** (30 to 35) if you want veins to yield earlier under load.
7. **Add a cooldown** (`cooldown 40` to `100`) so one player cannot chain veins.
8. **Avoid the biggest veins in the big blocks**: do not put `#minecraft:leaves`, `stone` or
   `dirt` in a group with a large `maxChain` and radius, because those fill a large connected area.
9. **Preview cost** is per sneaking player; lower `preview.max_blocks` (32) or raise
   `interval_ticks` (10), or disable it with `preview.enabled = false` on a loaded server.

A sensible profile for a busy survival server:

```toml
[engine]
blocks_per_tick = 4
global_blocks_per_tick = 96
mspt_brake = 35.0

[preview]
max_blocks = 32
interval_ticks = 10
```

with `maxChain 64`, `delay 2`, `mergeItemDrops on`, `searchRadius 1`.

## Hard caps

Whatever the config says:

| Cap | Value |
|---|---|
| Blocks one player breaks per tick | 64 |
| Extra blocks per vein | 4096 |
| Positions queued per job | 4096 |
| Search radius | 5 |
| Search positions per vein | each position looked up at most once; at most 20000 lookups per break, 5000 for the preview and the mining speed estimate |
| Merged-drop kinds per vein | 512 distinct item kinds (more are dropped from the merge) |
| Exhaustion added per block | 40 |
| Preview blocks per player | 1024 |
| Entries per list / groups | 4096 |
| File size | 4 MiB (`config.toml` 1 MiB) |

## What stops a running vein

A vein ends early when the player goes offline or dies, switches to spectator, **changes the item
in the main hand** (a different item id; swapping to another item of the same kind does not stop
it), the main hand becomes empty, the tool breaks, the player is more than 128 blocks away from a
planned block, the player changes world or game mode, a world unloads, `toggle` turns the plugin
off, `reload` runs, the player runs `player off`, or the plugin is disabled. A job that has not
stepped for 400 ticks is timed out by a sweep (it runs every 100 ticks). Blocks already broken stay
broken, and merged drops are delivered (at the source, else to the player), never discarded.

## Measuring

`/veinminer info` shows the number of running jobs. Watch `mspt` while somebody mines a big vein
(for example with the server's own tick report). If the brake engages often, lower
`blocks_per_tick` first.

The numbers above are budgets of the engine. They were tested with fake hosts and a live test
with fake players (a 27-block vein in one go); the real per-block cost depends on your world,
entities and other plugins, and no load test with real clients has been done.
