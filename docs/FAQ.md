# FAQ

**Nothing happens when I mine an ore. Why?**
The first start writes the `ores` preset (ores and pickaxes) and `minEnchantLevel` is 0, so ores
veinmine with a pickaxe out of the box. If it does not, check the toggle, sneak mode, the tool and
`default_groups.json`: see [TROUBLESHOOTING.md](TROUBLESHOOTING.md). Logs and earth need
`/veinminer presets all`.

**Do players need a client mod?**
No. This is a server-only plugin. There is no hotkey; use `mustSneak on` and the sneak preview.

**Is it the same as the original Veinminer mod?**
It reimplements the server side of the 2.x mod: blocks, groups, tools, the 15 settings, presets,
overrides and an enchantment-like marker. Differences (no client mod, no telemetry, `autoUpdate`
does nothing, a data-based marker instead of a real enchantment, an approximate
`miningSpeedModifier`, merged drops) are listed in the
[README](../README.md#comparison-with-the-original-mod).

**Why is the enchantment not a real enchantment?**
The plugin API can only use enchantments that exist in the game's registries, and a new one would
need a data pack. So the plugin marks the tool with persistent item data and a lore line
(`Veinminer II`). It does not appear in enchanting tables, books or the anvil. Operators hand it
out with `/veinminer enchant give`.

**What does `metrics` do?**
Nothing. The plugin sends no telemetry. The key exists so files of the original mod load.

**What does `autoUpdate` do?**
Nothing. The plugin has no network access and never checks or downloads updates.

**Can I use my own groups from the original mod?**
`settings.json` and `default_groups.json` use the same shapes. Copy the files into
`plugins/soulshale-veinminer/` and run `/veinminer reload`; read the warnings.

**How big can a vein be?**
`maxChain` extra blocks, at most 4096 (plus the block you broke). The default is 100.

**Does it check the tool tier?**
Yes. With `needCorrectTool` on, a block that needs a tool only veinmines with a tool that drops it:
a wooden pickaxe does nothing on diamond ore (verified live).

**Does it work with diagonal blocks?**
Yes. With `searchRadius 1` blocks touching at a corner count as connected. Larger radii also jump
gaps.

**Why did only one kind of ore break when the vein has two?**
Only blocks listed by a matching group (or of the same id) join. Put both in one group or use a
tag. See [GROUPS.md](GROUPS.md#which-blocks-join-a-vein).

**What happens with several groups containing the same block?**
Their blocks and tools are combined; only the oldest group's setting overrides apply.

**Does it damage my tool?**
Yes, the vanilla amount per block (Unbreaking is rolled per block) while `durabilityDecrease` is
on. Never in creative, never for items without durability, and the vein ends when the tool breaks.
Verified live: 27 damage for 27 blocks.

**Does it cost hunger?**
Only the vanilla mining exhaustion for each block (0.005, verified live), plus `hungerPerBlock`
if you set it. Not in creative.

**Can a player turn it off for themselves?**
Yes: `/veinminer player off` (saved in `players.json`, it survives relogs and restarts). To make it opt-in with a permission, use
`permissionRestricted` and `soulshale-veinminer.use` ([PERMISSIONS.md](PERMISSIONS.md)).

**Can I use it for crops, sand or dirt?**
Yes. Presets `earth` and `crops` do that. Crops have no tool restriction.

**Does it work with protection plugins?**
The first block is handled late (`MONITOR`, cancelled events are skipped), so a protection plugin
that cancels it stops the vein. The extra blocks are broken as the player through the normal
break path and a refused block is skipped. Test it with your protection plugin before opening the
server; the real client break path is not yet verified live.

**Will it lag my server?**
Large veins can. The work is spread over ticks with budgets and an mspt brake. Keep `maxChain`
modest and read [PERFORMANCE.md](PERFORMANCE.md).

**Are there languages?**
English and German replies; `language = "auto"` follows the player's game language.

**Where are the files?**
`plugins/soulshale-veinminer/`: `config.toml`, `settings.json`, `default_groups.json`
([CONFIG.md](CONFIG.md)).

**What if I break a JSON file?**
At startup it is renamed to `<name>.corrupt-<unix time>` and defaults are used; nothing is
deleted. On `/veinminer reload` a broken file changes nothing: the live config stays, the file
stays in place, and the reply says why. Fix the file and reload.

**Which versions are supported?**
Built against the Soulshale plugin SDK `0.1.0-beta.38` for Minecraft `26.4.1`, plugin API `1.0`;
it needs beta.38 or newer (plugins built on the beta.38 SDK do not load on older servers). Tested
live on Soulshale `0.1.0-beta.36` (version 1.0.0), `0.1.0-beta.37` and `0.1.0-beta.38` (version 1.0.1; beta.38 load check only).
