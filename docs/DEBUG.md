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

The first `debug break` after a server start logs a host warning once: `Plugin soulshale-veinminer was
called again while in a call (an event handler); the call is dropped (logged once)`. It is expected.
The command runs on the player's own task and breaks the first block through the SDK; the host then
raises `BlockBreak` inside that call and drops the plugin's nested handler call, which is why the
command starts the vein job itself. The warning is harmless and cannot be avoided from the plugin.
