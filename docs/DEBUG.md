# Debug

`/veinminer debug <sub>` is a hidden diagnostics command for live tests, for example with the
server's fake TestBot players that cannot mine. It needs `soulshale-veinminer.debug` (Op by
default), is not listed in `help` and is not offered in tab completion without the node. The
replies are English only. `break <player> <x> <y> <z>` breaks the block as that online player
through the SDK's break-as-player action, so the normal `BlockBreak` pipeline runs and a summary
line (blocks, merged drops, ticks, tool damage and exhaustion before and after) goes to the plugin
log when the job ends; `vein <player> <x> <y> <z>` is a dry run (vein size, effective settings,
first 5 positions); `hold <player> <item> [count]` puts the item in the main hand; `state <player>`
prints toggles, cooldown, job, guard flag and held tool.
