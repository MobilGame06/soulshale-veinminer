# Soulshale host SDK: what a veinminer plugin can use

Research notes (read-only). SDK tag `v0.1.0-beta.35+mc26.4.1`, commit `aacfa73`. Nothing here was run on a live server;
every claim cites the SDK or says "unverified".

Path shorthand: `P/` = `crates/soulshale-plugin/src` (safe Rust SDK), `A/` = `crates/soulshale-abi/src` (C ABI,
doc comments are the contract), `G/` = `crates/soulshale-game/src` (game logic), `docs/` = SDK docs.
Style and thread rules are as in the tab list notes: `[global]`/`[host]` calls work from any thread, `[read(x)]`/`[write(x)]`
need the `Ctx` of the owner of `x` (a world or an entity), see `A/macros.rs`, `docs/plugins-host.md` "Owners, contexts and threads".

The raw ABI is reachable as `soulshale_plugin::raw::<interface>::<fn>` (generated wrappers, `P/raw/generate.rs`), so a
function that has no safe wrapper is still callable.

## Summary table

| # | Item | Status |
|---|---|---|
| 1 | Block break event (cancelable, tool, xp, drop flag, player-only) | AVAILABLE |
| 1b | Change drops of a break | AVAILABLE (separate `BlockDrop` event) |
| 2 | Read block, state, id, properties | AVAILABLE |
| 2 | Break a block as a player (tool damage, drops, xp, hunger) | AVAILABLE (`BREAK_AS_PLAYER`), threading unverified |
| 2 | Recursion guard for plugin-triggered breaks | PARTIAL (host skips nested handlers; own guard needed) |
| 2 | Hardness, requires-correct-tool, loot for a tool | AVAILABLE |
| 2 | Block tag membership | AVAILABLE (`data::in_tag`, slow: build a set) |
| 2 | Chunk loaded checks | AVAILABLE |
| 3 | Held item, item id, durability, enchantments | AVAILABLE (no safe getter for damage: use component SNBT) |
| 3 | Item tags (`#minecraft:pickaxes`) | AVAILABLE |
| 3 | Custom enchantment / mark an item | PARTIAL (persistent item data works; custom enchantments need a data pack entry) |
| 3 | Spawn item entities, xp orbs | AVAILABLE |
| 4 | Sneaking, game mode, hunger/exhaustion, permissions | AVAILABLE |
| 5 | Change mining speed per vein size | PARTIAL (attribute modifier, works on the server side; client prediction unverified) |
| 6 | Scheduler (`run_on`, `every`), delay between breaks | AVAILABLE |
| 7 | Command tree, arg types, suggestions | AVAILABLE (no dedicated "block or tag" arg: use `BlockPredicate`/`Resource`/`Word`) |
| 8 | Config file in the data dir | AVAILABLE |
| 9 | Registries, tags, id validation | AVAILABLE |
| 10 | Messages, action bar, particles, sound, per-player storage | AVAILABLE |
| 11 | Other hooks (quit, world unload, explosions not firing the break event) | AVAILABLE |
| 12 | Server-drawn mining preview | AVAILABLE (fake display entities, `send_block_changes`, particles) |
| - | Max safe breaks per tick | no hard limit in the SDK; inferred 16 to 32, see section 13 |

## 1. Block break events

AVAILABLE. Marker `event::BlockBreak` (`P/event/kinds_world.rs:109`, kind `BLOCK_BREAK = 0x501`, `A/events/kinds.rs:384`),
record `PlayerBlockEvent` (`A/events/player.rs:446-470`, wrapper `P/event/records/player.rs:1011`).

- **Before the removal and cancelable.** Doc: "A player is about to break a block; cancellable." The game fires it from
  `destroy_block` before `remove_block` (`G/player/play/breaking.rs:519-545`), and re-reads the state after the handlers.
- **Fields:** `world()` (`WorldHandle`), `player()` (`Uuid`), `pos()` (`BlockPos`), `state()` (`abi::BlockState`, the
  state being broken), `experience()` / `set_experience(i32)` and `drop_items()` / `set_drop_items(bool)` (both since
  events 1.34). `item()` is only filled for `BLOCK_PLACE`, so the tool is NOT in the event: read it with
  `ctx.player(uuid).slot("weapon.mainhand")` (`P/entity.rs:207`, `docs/plugins-items.md` "Inventories").
- **Player breaks only.** The event is fired by the player's dig path (`G/player/play/breaking.rs`). Other sources use
  other kinds: `BlockBreakBlock` (fluid or piston, `A/events/block.rs:502`), `EntityExplode` (`A/events/kinds.rs:181`),
  `LeavesDecay`, `BlockBurn`, `BlockPhysics`. So breaks by TNT, creepers, pistons and fluids never reach a `BlockBreak`
  handler and cannot trigger veinmining by construction.
- **Creative mode** also fires it; xp default is 0 there (`breaking.rs:527-531`).
- **Handler is cancelable and the `cancelled` flag is pre-set** when the held item is a debug stick or creative may not
  destroy with that tool (`breaking.rs:512-517`): use `.ignore_cancelled()`.
- **Drops:** a separate event `event::BlockDrop` (`BlockDropEvent`, `A/events/block.rs:72`): `player()`, `pos()`, `state()`,
  `drops() -> Vec<ItemRef>`, `set_drops(&[abi::ItemStack])`, `experience()` / `set_experience`, `block_entity()` (SNBT
  since 1.34); cancelling drops nothing. It fires after the block is removed, only when `drop_items` stayed true
  (`breaking.rs:577-632`). Subscribe with `.nested()` to see drops of breaks the plugin itself caused (see 2.3).
- **Mining progress:** `event::BlockDamage` (start, cancelable, `insta_break` changeable, has `item`, `A/events/block.rs:341`),
  `event::BlockDamageAbort` (same record, since 1.7) and `event::BlockBreakProgress` (`progress` 0..1, read-only).
- **Threading:** runs on the owner of the player's world. `threading = "concurrent"` handlers get `&Self`.

Plan if you need a "breaks" hook for more sources: none needed; the rule "player digging only" is what Veinmine wants.

## 2. Block API

### 2.1 Reading blocks
AVAILABLE.
- `ctx.world(handle).block(pos) -> Result<BlockState>` (`P/world.rs:235`), `[read(world, pos)]`, `BlockState::NONE`
  outside loaded chunks (`A/blocks.rs` "get"). Bulk: `blocks(BlockBox)` / raw `get_box` (up to `MAX_BOX_VOLUME` 2^24).
- `BlockState` (`P/world.rs:130`): `text()` (`minecraft:oak_log[axis=y]`), `kind() -> Key`, `properties()`,
  `property(name)`, `with_property`, `BlockState::parse(text)`. These are `[global]` (any thread). `text()` is a string
  round trip, so cache per state number: states are numeric ids stable for the server run.
- A type's states have consecutive ids `first_state..first_state+state_count` (`A/data.rs` `BlockTypeInfo`, since data 1.8).
  Cheap "same block type" test: compare `block_type(kind).first_state` ranges, or cache `state -> Key`.
- Chunk loaded: `WorldMut::is_chunk_loaded(cx, cz)`, `chunk_state` (`P/world.rs:439-444`); `get` returns `NOT_LOADED`/NONE
  for unloaded chunks anyway, so the flood fill can simply stop at `NONE`.

### 2.2 Static facts, tool rules, loot
AVAILABLE.
- `data::block_type(Key) -> BlockTypeInfo` (`P/data.rs:109`): `hardness` (`-1` = unbreakable), `blast_resistance`, flags
  (`block_type_flag`: `AIR`, `LIQUID`, `BLOCK_ENTITY`, `REPLACEABLE`, ...), `default_state`, `first_state`, `state_count`.
- `raw::data::block_state_info(state) -> BlockStateInfo` (`A/data.rs`, data 1.1): `flags & block_state_flag::REQUIRES_TOOL`
  is Vanilla's `requiresCorrectToolForDrops`; `destroy_speed`, break sound.
- Loot for a given tool: `raw::blocks::drops(ctx, world, pos, tool, breaker) -> Each<ItemStack>` (blocks 1.1,
  `[read]`, rolled once, nothing changes). It does not decide whether the tool is "correct": check
  `REQUIRES_TOOL` plus the tool tag (`#minecraft:mineable/pickaxe` etc.) yourself, or let `destroy` do it with
  `destroy_flag::CHECK_TOOL`.
- "Is this tool correct for this block": no direct call. Use block tags `#minecraft:mineable/{pickaxe,axe,shovel,hoe}`
  (via `data::in_tag`) plus `REQUIRES_TOOL`, and `needs_stone_tool` style tags for tiers. The game itself decides in
  `tools.is_correct_for_drops` (`breaking.rs`), which is what `break_as_player` uses, so if you only break through
  `break_as_player` you do not have to re-implement it, only your own `needCorrectTool` pre-check.
- `raw::blocks::destroy_progress(ctx, world, pos, player) -> f32` (since 1.5): the fraction broken per tick for that
  player and block: gives the break time, `1/progress` ticks.

### 2.3 Breaking blocks
AVAILABLE, with two caveats.

Three ways, from most to least vanilla:
1. **`BlockAction::break_as_player()`** (`blocks.act`, `block_action::BREAK_AS_PLAYER`, since blocks 1.12,
   `P/props/block_actions.rs:35`, `P/block_entity.rs:142`): `ctx.world(w).block_entity_at(pos).act(&BlockAction::break_as_player()...)`
   (the spec's `target` is the player UUID; check the exact constructor signature in the generated file, unverified).
   Server side it runs the same `destroy_block` as a real dig for that player (`soulshale-server/src/frame/plugins.rs:251`
   -> `walk.dig(level, id, Some(pos))`): fires `BlockBreak` (so protection plugins can cancel), applies Vanilla loot with the
   player's tool, `Digging::mine_block` (tool durability including Unbreaking, `breaking.rs:292-317`), `ctx.exhaust(.., 0.005)`
   (hunger, `breaking.rs:640`), statistics, xp, `BlockDrop`, and respects creative (no drops, no durability).
   Returns whether the block was removed. "Requires exclusive access to both the player and the loaded block" (`A/blocks.rs:115`),
   i.e. call it from a task or handler on an owner that holds both (same world as the player).
   Hard guard: `destroy_block` returns false for a position currently in `self.active` (the block of the event in progress)
   and for unloaded chunks (`breaking.rs:493-499`).
2. **`raw::blocks::destroy(ctx, world, pos, tool, breaker, flags)`** (since 1.1): Vanilla `destroyBlock`. Flags
   `DROP_ITEMS | DROP_XP | EFFECTS | CHECK_TOOL`. Loot rolled with `tool`/`breaker`, "without a drop event" and
   without durability or hunger. Use it only if you want to do your own drop merge and tool damage.
3. **`WorldMut::set_block(pos, air)`** / `set_block_quietly`: no loot. Not suitable.

Tool damage by hand when using way 2: `raw::items::damage_item(stack, amount, infinite) -> ItemStack`
(items 1.1, Unbreaking applied, empty stack when it breaks), then `set_slot("weapon.mainhand", ..)`.

**Does a plugin-triggered break fire the break event again?** Yes, `BlockBreak` (and `BlockDrop`) fire for every
`break_as_player`. Recursion guard:
- The host's rule: "a handler does not run for an event the plugin's own call caused on the same thread; `nested()` lets it"
  (`docs/plugins-events.md:30-31`). So a veinmine run triggered synchronously inside our own `BlockBreak` handler does not
  re-enter that handler.
- But a break done from a scheduled task is not "caused inside a handler call" and does reach the handler normally. So
  keep an own guard: a per-player flag (`OwnerLocal`/atomic set of `Uuid`) set around each `act(break_as_player)` call
  and checked first thing in the handler. Same for the `BlockDrop` handler if you merge drops.
- Other plugins (protection, logging) still see these breaks as ordinary player breaks, which is what you want.

Whether `break_as_player` may be called directly inside the `BlockBreak` handler (the player is lent to the event):
unverified. Safe design: in the handler only validate and queue, then run the vein on a following tick via
`scheduler::run_on(Owner::Entity(player), 0|1, ..)` (the first block is already breaking, the rest follows).

### 2.4 Drop merging (all drops at the source block)
AVAILABLE (plan A) via `BlockDrop`: for a veinmine break (own guard active), subscribe with `.nested()`, copy the
`drops()` (`ItemRef::to_owned`), `set_drops(&[])` or cancel, set `experience` to 0, and add to an accumulator; after the
last block spawn the merged stacks and the xp once at the source position. Plan B: `blocks::destroy` without `DROP_ITEMS`
plus `blocks::drops` (rolled once, random) and own tool damage.

Spawning: `WorldMut::spawn(kind, at, yaw, pitch, nbt) -> Uuid` (`P/world.rs:370`, entities 1.x `[write(world)]`) with
`minecraft:item` and `{Item:{id:"minecraft:diamond",count:3}}` (exact NBT shape unverified), or `minecraft:experience_orb`
with `Value:<xp>`. Or `PlayerMut::give(&stack)` (`P/player.rs:320`, "dropped when the inventory is full") for
"drops go to inventory" style options.

### 2.5 Tags
AVAILABLE. `data::tag_entries("minecraft:block", "minecraft:logs") -> Vec<String>` (`P/data.rs:98`, resolved, `NotFound`
for unknown), `data::in_tag(registry, tag, Key)` (`P/data.rs:104`; it fetches the whole tag each call, so build a
`HashSet<Key>` per tag at config load / on `ResourcesReloaded` and test against that), `data::registry_tags(registry)`.
The tag arg is the name without `#`. Data pack tags are included (loaded from the packs, `A/data.rs:306`).

## 3. Item API

- **Held item:** `ctx.player(uuid).slot("weapon.mainhand") -> ItemStack` (`P/entity.rs:207`), owned handle, dropped
  releases it. `PLAYER_SELECTED_SLOT` prop for the hotbar index (`A/entities.rs:75`). `BlockDamage` also carries the item.
  AVAILABLE.
- **Item id:** `ItemStack::kind() -> Key`, `Key::name()`. AVAILABLE.
- **Item tags:** `data::in_tag("minecraft:item", "minecraft:pickaxes", key)` and the same for `axes`, `shovels`, `hoes`
  (tag names as in the loaded packs; list with `data::registry_tags("minecraft:item")`). AVAILABLE.
- **Durability:** no safe getter. Read components as SNBT: `stack.component("minecraft:damage")`,
  `"minecraft:max_damage"` (defaults included, `A/items.rs`), static `data::item_type(key).max_damage`. Write with
  `set_component("minecraft:damage", "12")` or `ItemMeta::damage/max_damage` (`P/item/meta.rs:203-209`). Unbreaking-aware
  damage: `raw::items::damage_item` (above). When using `break_as_player` the server already damages the tool and removes
  it when broken (`Digging::mine_block`), so a durability stop rule is "stop before damage + 1 >= max_damage" (Veinminer's
  "do not break the tool" option) computed from those two components. AVAILABLE/PARTIAL (parsing needed).
- **Enchantments:** read `component("minecraft:enchantments")` (SNBT `{levels:{"minecraft:fortune":3}}` form, unverified
  exact shape); write `ItemMeta::enchant(id, level)` (`P/item/meta.rs:97`). Any registered enchantment id works, custom
  ones only if added through a data pack or `raw::data::modify_registry` (data 1.7, `load` only, replaces data-driven
  registry entries). PARTIAL for "add a custom enchantment": plan B, do not add an enchantment, mark the item with
  persistent data instead.
- **Marking an item as veinmining-enabled:** `ItemStack::put_data("soulshale_veinminer:enabled", 1)` via the `DataHolder`
  trait (`P/data_holder.rs`, saved in `minecraft:custom_data`), plus lore through `ItemMeta::lore`. AVAILABLE.
- **Cooldown storage on items/players:** `Player::cooldown/set_cooldown` per item group (`docs/plugins-items.md` "What one
  player sees") for a visible item cooldown.
- **Experience orbs and item entities:** see 2.4. Pickup rules are the vanilla ones.

## 4. Player API

- **Sneaking:** `PlayerMut::state() -> PlayerState` (`P/player.rs:275`, `A/players.rs:276`), `flags & player_flag::SNEAKING`;
  also `Player::info()` for `[global]` reads of game mode. Events: `event::PlayerToggleSneak` (`PLAYER_TOGGLE_SNEAK`,
  `A/events/kinds.rs:43`) and `event::PlayerInput` (since 1.3, key bits `input_key::SHIFT`). "Detailed" fields are not
  filled inside packet-driven events; `flags` itself is. AVAILABLE. Use a per-player cache from the toggle event
  because `BlockBreak` runs from the dig packet.
- **Game mode:** `Player::info()?.game_mode` (`[global]`) or `prop::PLAYER_GAME_MODE` (`A/entities.rs`),
  constants `abi::game_mode::{SURVIVAL, CREATIVE, ADVENTURE, SPECTATOR}`. Creative has no drops and no durability inside
  `break_as_player`; for Veinminer's own behaviour decide whether creative may veinmine (config). AVAILABLE.
- **Hunger / saturation / exhaustion:** `ctx.entity(uuid).get/set(prop::PLAYER_FOOD | PLAYER_SATURATION | PLAYER_EXHAUSTION)`
  (`A/entities.rs:173-178`, `[write(entity)]`). `break_as_player` adds Vanilla's 0.005 exhaustion per block; for
  `hungerPerBlock` add the extra on top with `PLAYER_EXHAUSTION` (0..40; 4.0 exhaustion = one saturation/food point).
  `event::PlayerExhaustion`-style hook for blocking hunger at zero food: unverified. AVAILABLE.
- **Permissions:** `Player::has_permission(node)` (`P/player.rs:183`, `[host]`, any thread), `load.permission(node,
  PermissionDefault::{True, False, Op, NotOp})` (`P/load.rs:62`). The host expands no wildcards (provider decides).
  Suggested nodes: `soulshale-veinminer.use`, `.admin`, `.reload`, per-group `.group.<name>`, `.bypass.*`. AVAILABLE.
  Declared permissions in `plugin.toml`: the SDK registers them in `load`, not in the toml (see tab list notes sec 5).
- **Attributes:** `EntityMut::attribute/set_attribute_base/add_modifier/remove_modifier` (`P/entity.rs:108-135`).
  AVAILABLE.

## 5. Mining speed (`miningSpeedModifier`)

PARTIAL (works server side; client feel unverified).
- The game reads the player's own attribute modifiers on `minecraft:mining_efficiency`, `minecraft:block_break_speed`,
  `minecraft:submerged_mining_speed` when it computes the dig progress (`G/player/play.rs:92-130`, `G/inventory.rs:953-973`
  `destroy_speed` multiplies by `block_break_speed`). `blocks::destroy_progress` reads the same (blocks 1.5).
- Design: on `BlockDamage` (start digging, `A/events/block.rs:341`, runs on the player's world owner) flood fill read-only
  to count the vein size n when veinmining is active (sneak or toggle), then
  `ctx.entity(p).add_modifier(Key "minecraft:block_break_speed", Modifier{ id: "soulshale_veinminer:slow", amount: 1/(1+k*n)-1,
  operation: AddMultipliedTotal })`; remove it on `BlockDamageAbort`, after `BlockBreak`, on quit, on `PlayerChangeWorld`
  and on plugin disable (keep a per-player set so a crash/reload cannot leave a modifier: use a fixed modifier id and a
  `remove_modifier` sweep in `enable`). The modifier is "removable by id" (`A/entities.rs:1089`).
- Open points (unverified): whether the vanilla client mirrors attribute changes into its own break prediction
  (it normally does for `block_break_speed` since it reads the attribute from the synced attribute packet), and whether
  a modifier added after the dig started affects the running progress. If the client predicts wrongly the block cracks
  at the old speed and the server rejects the break (block "pops back"); then plan B.
- Plan B: no slow-down; instead pay a cost per block (`hungerPerBlock`, durability) and optionally apply a short
  `Player::set_cooldown` or a delay (`delay` between breaks) after the break.

## 6. Scheduler

AVAILABLE (`P/scheduler.rs`, `docs/plugins-scheduler.md`):
- `scheduler::run_on(owner, delay_ticks, f) -> TaskId`, `scheduler::every(owner, delay, period, f) -> TaskId`,
  `scheduler::run_async(f)` (no game access), `TaskId::cancel()`. Owners: `Owner::Global`, `World(h)`, `Entity(uuid)`
  (follows the player across worlds, ends when the entity is removed, `retired` callback in the ABI),
  `Region`, `Exclusive`, `Background` (`P/ctx.rs:65`).
- Delay between automated breaks (`delay` in ticks): one task per vein that takes up to `breaks_per_tick` positions from a
  queue and re-schedules itself with `run_on(Owner::Entity(player), delay.max(1), ..)`; stop when the queue is empty, the player
  left, the tool would break, hunger ran out, or the world changed. Period 0 is clamped to 1 for `every`.
- Cooldown storage: a `Mutex<HashMap<u128, u64>>` of "next allowed tick" keyed by player, tick from
  `server::stats().tick` (`P/server.rs:15`, `[global]`); drop entries on `PlayerLeave`. Or persistent on the player:
  `EntityMut::set_data_int` (`P/entity.rs:196`).
- A task whose owner disappears is dropped without running (`docs/plugins-host.md` "Ticks and tasks"). A panic in a task
  is caught and reported (`P/scheduler.rs:58-81`).
- No documented per-tick task budget; see section 13.

## 7. Commands

AVAILABLE. `Command::literal(..).then(..)`, `Command::argument(name, ArgType)`, `.requires(node)`, `.requires_level(0..=4)`,
`.executes(|this, ctx, inv| ..)`, `.suggests(|this, ctx, req| Ok(Vec<String>))` (`P/command.rs:265-310`); aliases = register
more roots with `load.command` (see tab list notes sec 5). Readers on `Invocation`: `string`, `int`, `float`, `bool`,
`players`, `block_pos`, `sender`, `player`, `reply`.

Argument types (`ArgType`, `P/command.rs:34-130`) relevant here:

| Need | ArgType | Reader |
|---|---|---|
| integer | `Integer{min,max}` / `Long` | `inv.int` |
| boolean | `Bool` | `inv.bool` |
| greedy string | `GreedyString` | `inv.string` |
| block id | `Resource("minecraft:block")` (client-validated registry entry; needs commands 1.8) or `Identifier` | `inv.string` |
| item id | `Resource("minecraft:item")` | `inv.string` |
| block state | `BlockState` (e.g. `oak_log[axis=x]`) | `inv.string` (text) |
| block predicate with tag | `BlockPredicate` (`#minecraft:logs[axis=y]`, as typed) / `ItemPredicate` (`#minecraft:pickaxes`) | `inv.string` |
| enum | `Word` + `.suggests(..)`, validate yourself | `inv.string` |
| tag only | no dedicated type: `Word`/`String` with suggestions from `data::registry_tags` | `inv.string` |

- Suggestions for block ids, item ids and tags: `data::registry_entries("minecraft:block")`, `("minecraft:item")` and
  `data::registry_tags("minecraft:block")` (`P/data.rs:83-93`); return `#`-prefixed names for tags; filter with
  `req.remaining()`. For `Resource`/`BlockPredicate` args the client already completes ids and tags, so the plugin only
  needs to validate. AVAILABLE.
- Permissions per node: `.requires("soulshale-veinminer.admin")` also hides the node from players without it.
- Commands run on the owner of the sender; shared state needs locks or atomics.

## 8. Config and files

AVAILABLE. `load.config(DEFAULTS) -> Config` writes `plugins/<id>/config.toml` when absent (`A/data.rs:260-262`);
readers `string/int/float/bool/toml` with dotted keys, `set` + `save` (`P/data.rs:20-62`); lists of tables via
`cfg.toml(key)` parsed with the `toml` crate into serde structs (as the placeholders plugin does). Reload by calling
`raw::data::config_load(DEFAULTS)` again (unverified outside `load`, see tab list notes sec 6; an invalid file keeps the
old table). `data::data_dir()` (`P/data.rs:73`) gives the plugin folder for extra files (JSON per-player settings,
group files); declare `uses = ["files"]` in `plugin.toml` (information only, not enforced, `docs/plugins.md:110`).
Do blocking file I/O in `scheduler::run_async`.

## 9. Registries and validation

AVAILABLE. `data::registry_entries("minecraft:block" | "minecraft:item")` (protocol id order, `NotFound` for an unknown
registry), `data::registry_tags(registry)`, `data::tag_entries`, `data::block_type(Key)` / `item_type(Key)`
(`NotFound` for unknown). Validate user ids at config load: normalise `stone` to `minecraft:stone`, check membership in
a `HashSet` built once; for `#tag` check `registry_tags(..)` contains it (the SDK does not store the `#`). Keys:
`Key::of("minecraft:stone")` (`P/key.rs`), `load.key(name)`. Rebuild caches on `event::ResourcesReloaded` (events 1.30),
since data packs can add tags.

## 10. Feedback and storage

AVAILABLE.
- `Player::send(text)`, `action_bar(text)`, `title(..)` (`P/player.rs:86-110`); `Text::mini/legacy/plain`, all `[global]`.
- Effects: `Player::particles(name, pos, delta, speed, count)`, `Player::sound(name, source, pos, volume, pitch)`
  (`P/player.rs:121-165`; `ParticleSpec`, `SoundSpec`); per viewer `PlayerView::level_event`, `block_damage`
  (crack stage 0..9 from a fake source id, `A/client.rs:446`). Break particles and sound come from
  `destroy_flag::EFFECTS` / `break_as_player`.
- Per-player storage: persistent entity data `EntityMut::set_data_int/data_int/set_data(key, kind, bytes)`
  (`P/entity.rs:173-201`, saved with the player, `PublicBukkitValues` compatible) for toggle state, pattern, personal
  `delay`; plus plugin files in the data dir for server-wide stuff. AVAILABLE.

## 11. Other hooks

AVAILABLE: `event::PlayerLeave`/`PlayerJoin` (drop caches, remove attribute modifiers, cancel queued veins),
`event::PlayerChangeWorld`, `event::PlayerRespawn`, `event::PlayerGameModeChange` (cancel vein when it becomes spectator),
`event::WorldUnload` (cancel queued tasks of that world; tasks of an unloaded world are dropped, `docs/plugins-host.md`),
`event::PlayerToggleSneak`, `event::ResourcesReloaded`, `event::TickEnd` (global owner, tick time: usable for the
per-tick budget guard). Plugin-triggered break flag: own guard, see 2.3. Not-veinmine sources: explosions, pistons,
fluids, leaf decay, burning are different event kinds (section 1). Events fired while the plugin loads are dropped
(`P/entry.rs:133`).

## 12. Client side / mining preview

AVAILABLE for a server-drawn preview, no client mod needed. "Hotkey" = sneak (`PlayerToggleSneak`) or
`PlayerInput` `SHIFT`; a dedicated key needs a client mod (plugin channels exist: `load.channel`, `Player::plugin_message`,
`announce_channels`, `P/player.rs:188-200`).
- Fake entities, per viewer: `FakeEntity::builder(kind, location).nbt(..).spawn()` then `.show(&PlayerView::of(p))` / `.hide`,
  `.move_to`, `.merge_data`, `.remove()` (`P/view.rs:617-664`, raw `fake_spawn/fake_show`, `A/client.rs:480-494`).
  Use `minecraft:block_display` with `{block_state:{Name:"minecraft:stone"},Glowing:1b,glow_color_override:..,transformation:..}`
  scaled slightly above 1.0 for an outline (NBT field names per vanilla `/summon`, unverified in this server). Limits:
  `MAX_HANDLES = 4096` fake entities per plugin, `MAX_ENTITY_VIEWS = 1024` per viewer (`A/client.rs:135-147`); keep the
  preview to at most about 64 entities per player.
- `PlayerView::block/blocks(pos, state)` (`send_block_changes`, up to 4096 per call): show the vein as another block
  (for example `minecraft:glass`/`sea_lantern`) only to that player; the world is not changed.
- `PlayerView::block_damage(pos, source, stage, ..)` crack animation on each vein block (one progress per source id).
- `Player::particles(..)` at block corners; cheap, no state.
- Which block the player looks at: `WorldMut::raytrace(from, to, flags, ignore)` (`P/world.rs:427`) with the eye position
  from `PlayerMut::state()` (`pos`, `yaw`, `pitch`) or use `BlockDamage` (start of mining) or `PlayerInteract` left click
  on a block. Update the preview on a repeating task of low frequency (5 to 10 ticks) only while sneaking and holding
  an enabled tool; remove on release, quit, world change.

## 13. Break budget per tick (inferred)

No limit for plugins is documented. Facts:
- Every `break_as_player` is a full Vanilla break including events, block updates, drops, statistics (`breaking.rs`);
  `set` with `UPDATE` runs neighbour/shape updates. `MAX_CALL_DEPTH` is 8 for nested plugin calls
  (`docs/plugins-host.md`), another reason to break from tasks, not recursively.
- The watchdog `max-tick-time` is 60000 ms by default (`docs/configuration.md:61`): a loop that is too long would stall
  the server, not crash it quickly.
- Inference (unverified, measure on the target server): 16 to 32 breaks per player per tick keeps well below a 50 ms tick;
  hard cap 64 per tick per player and an overall cap of 256 per tick across players, with the `TickEnd` event/`server::stats().mspt`
  as a brake (skip a pass when `mspt > 40`). Default config: `max_blocks = 64..128`, `blocks_per_tick = 8`.
  `blocks::get`/`get_box` for the flood fill is cheap (read-only, no events); do the BFS in one call with a node cap and
  a bounded search radius (`max_distance`), not per tick.

## 14. Risks and open questions

1. Is `break_as_player` safe to call inside the `BlockBreak` handler, and what ctx does it need? (queue to a task to be safe)
2. Does the client follow an attribute modifier for break speed (section 5)?
3. Exact NBT keys for `minecraft:item`/`experience_orb` spawns and the enchantment component SNBT shape.
4. Does `ArgType::Resource("minecraft:block")` accept tags? (assumed no; use `BlockPredicate`)
5. Exact constructor of `BlockAction::break_as_player()` (the target player UUID) in `P/props`.
6. Whether Bedrock sessions (the server has a Bedrock frontend) fire `BlockBreak` the same way: unverified.
