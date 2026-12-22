# soulshale-veinminer

A [Soulshale](https://github.com/hthoene/soulshale) plugin that reimplements the Veinminer mod
(Modrinth, 2.x): break a vein of connected ores, logs, sand and more in one go.

Status: skeleton. See `docs/TASKS.md` for what is planned and `docs/ARCHITECTURE.md` for the design.

## Planned features

- Groups of blocks (ids or `#tags`) and tools, presets, per-group setting overrides.
- Settings: `mustSneak`, `cooldown`, `delay`, `maxChain`, `needCorrectTool`, `searchRadius`,
  `permissionRestricted`, `mergeItemDrops`, `autoUpdate`, `durabilityDecrease`,
  `miningSpeedModifier`, `hungerPerBlock`, `separateGroupMining`, `minEnchantLevel`, `metrics`.
- An enchantment-like marker on tools (persistent item data) and a server-side mining preview.
- Commands: `/veinminer` (alias `/vm`).

Notes: `autoUpdate` only checks and notifies, it never downloads. `metrics` is accepted but a no-op:
this plugin sends no telemetry. Large veins can cause lag; keep `maxChain` modest.

## Build

```
cargo build --release
```

License: Apache-2.0.
