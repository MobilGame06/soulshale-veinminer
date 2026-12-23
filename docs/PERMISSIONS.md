# Permissions

All nodes start with `soulshale-veinminer.`. They are declared when the plugin loads, so a
permission plugin can list them. Operators have everything. The console may run every command
that does not need a player.

| Node | Default | Gives |
|---|---|---|
| `soulshale-veinminer.use` | everyone | The root command `/veinminer` (`/vm`) and its help. Veinmining itself when `permissionRestricted` is on. |
| `soulshale-veinminer.blocks` | op | `blocks`, `blocks list`, `blocks add`, `blocks remove` |
| `soulshale-veinminer.groups` | op | everything under `groups` and `presets` |
| `soulshale-veinminer.toggle` | op | `toggle` |
| `soulshale-veinminer.settings` | op | `settings`, `settings client ...`, `enchant maxLevel` |
| `soulshale-veinminer.info` | op | `info` |
| `soulshale-veinminer.reload` | op | `reload` |
| `soulshale-veinminer.preview` | everyone | `preview on|off` (for yourself) |
| `soulshale-veinminer.player` | everyone | `player on|off` (for yourself) |
| `soulshale-veinminer.enchant` | op | `enchant give`, `enchant remove` |
| `soulshale-veinminer.bypass_cooldown` | op | Skips the `cooldown` setting (no cooldown is checked or set) |
| `soulshale-veinminer.debug` | op | The hidden `debug` commands for live tests ([DEBUG.md](DEBUG.md)) |

Two things to know:

- **Veinmining itself needs no permission** by default. Every player can veinmine anything a rule
  allows. To gate it, turn on `permissionRestricted` and manage `use` (see below).
- The root command requires `use`. A player without `use` cannot run any `/veinminer` subcommand,
  including `player off` and `preview off`.

A denied command answers "You do not have permission to do that (<node>)." and shows the node.

## With soulshale-perms

The examples use the group command of the `soulshale-perms` plugin
(`/perms group <group> permission set <node> true|false`). Group names are examples. See the
`soulshale-perms` documentation for users, tracks and inheritance.

### Everybody veinmines (default)

Nothing to do. Optionally keep the staff commands for the staff group:

```text
/perms group moderator permission set soulshale-veinminer.info true
/perms group moderator permission set soulshale-veinminer.reload true
/perms group admin permission set soulshale-veinminer.blocks true
/perms group admin permission set soulshale-veinminer.groups true
/perms group admin permission set soulshale-veinminer.settings true
/perms group admin permission set soulshale-veinminer.toggle true
/perms group admin permission set soulshale-veinminer.enchant true
```

### Veinmining only for a rank (a "VIP" feature)

```text
/veinminer settings permissionRestricted on
/perms group default permission set soulshale-veinminer.use false
/perms group vip permission set soulshale-veinminer.use true
```

`vip` has both. This setup cannot keep the commands for the default group while removing
veinmining, because both hang on the same node. An alternative that keeps the commands for everyone:
leave `permissionRestricted` off and gate veinmining by the enchant marker instead
([RECIPES.md](RECIPES.md#8-enchant-gated-veinmining)).

### Restricted only for one block family

`permissionRestricted` can be overridden per group, so only ores need the permission:

```text
/veinminer groups edit ores override permissionRestricted on
```

Once `use` is removed from the default group, trees keep working for everybody and ores need
`soulshale-veinminer.use` (they also lose the root command, see above).

### No cooldown for donors

```text
/perms group donor permission set soulshale-veinminer.bypass_cooldown true
```

They can start veins back to back; a player still has only one running vein at a time.

### Let moderators manage groups but not the server switch

```text
/perms group moderator permission set soulshale-veinminer.groups true
/perms group moderator permission set soulshale-veinminer.blocks true
/perms group moderator permission set soulshale-veinminer.info true
```

### Taking it away from one rank

```text
/perms group guest permission set soulshale-veinminer.player false
```

Players can switch their own veinmining off with `/veinminer player off`, which needs
`soulshale-veinminer.player` (default true). Setting it to false removes only that command; the
root command is not affected.

## Console and command blocks

The console passes every permission check. `player` and `preview` need a player and answer "Only
players can use this command." to the console.
