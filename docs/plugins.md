# Plugins

Plugins add content to SSX 3 without changing this repository: courses from
SSX Tricky, SSX On Tour or the original SSX, each as its own peak on the
mountain, and anything else that a plugin's code can do. The design and its
open questions are in [`docs/plans/plugins.md`](plans/plugins.md).

A plugin is a **folder**. With no plugin the game is unchanged.

```
plugins/tricky/
  plugin.toml      id, api version, inputs (disc serials), peaks, events
  content/         files the plugin ships (data-only plugins)
  prepare/         an importer that makes content from your disc image
  Cargo.toml, src/ optional: Rust code (hooks, new mechanics)
```

## Using plugins

Put plugin folders in `plugins/` next to the game data (or in `SSX3_PLUGIN_DIR`)
and your disc images next to the SSX 3 image (or in `SSX3_DISC_DIR`).

```sh
ssx3 plugins list              # what is found, and what each one still needs
ssx3 plugins prepare [id]      # make a plugin's content from your disc image
ssx3 plugins build             # a front end with the Rust code of the plugins that have it
```

- A plugin that makes its content from a disc (`[prepare]`) loads once
  `prepare` has run; the content goes in the cache folder, never into git.
- A plugin with Rust code (`[code]`) needs a build with that code in it:
  `ssx3 plugins build` writes `target/ssx3-custom/` and builds
  `ssx3-custom`, which is `ssx3` with those plugins linked in. A plugin whose
  code is not in the running build stays out, and says so in the log.
- `SSX3_PLUGINS=0` turns plugins off; `SSX3_PLUGINS=a,b` loads only those.
- The log lines start with `[plugins]`.

## Writing a plugin: `plugin.toml`

```toml
[plugin]
id = "tricky"             # lower-case letters, digits, '-'
api = "0.1"               # the engine's plugin API; before 1.0 it must match

[inputs]
disc = { serials = ["SLUS-20326"] }   # which disc image the content comes from

[prepare]                 # absent: the folder ships its content in content/
command = ["python3", "prepare/prepare.py"]

[code]                    # absent: data only
package = "ssx3-plugin-tricky"

[[peak]]
id = "tricky"
name = "Peak Tricky"
picture = "ui/peak.png"   # inside the content folder: relative, no '..', no ':'

[[event]]
id = "garibaldi-race"
peak = "tricky"
kind = "race"             # or "freestyle"
template = "ARA1"  # the native event (`SSX3_EVENT=list`) whose rules and flow it takes
world = "garibaldi"  # data/worlds/<world>.big; letters, digits, '_', at most 15
# career = true       # optional: let the result land in the template's career record (see "Career and saves")
```

Ids are local; the engine names them `<plugin>/<id>` (`tricky/garibaldi-race`).
`ssx3 plugins list` shows every problem a manifest has.

**Disc images.** To find the disc a plugin needs, the engine reads `.iso` and
raw single-track `.bin` images and matches the boot serial in `SYSTEM.CNF`.
Any other format (a multi-track `.cue`, `.chd`, `.nrg`, ...) is the plugin's to
read: name the program in `detect` and the file extensions in `extensions`:

```toml
disc = { serials = ["SLES-50030"], extensions = ["chd"], detect = ["python3", "prepare/detect.py"] }
```

`detect` runs in the plugin folder with an image's path appended, prints the
boot serial on its first line and exits 0, or exits non-zero for a file it does
not understand. The importer reads the image itself (`SSX3_PLUGIN_DISC`), in
whatever format, so the engine never needs to know the format.

**The importer** runs in the plugin folder with no shell and these variables:
`SSX3_PLUGIN_ID`, `SSX3_PLUGIN_DISC` (the disc image that matched `serials`),
`SSX3_BASE_DISC` (the SSX 3 image) and `SSX3_PLUGIN_OUT` (where to write). It
writes its files under `$SSX3_PLUGIN_OUT/overlay/` mirroring the disc's paths
(`overlay/DATA/WORLDS/garibaldi.big`), then creates `$SSX3_PLUGIN_OUT/ready`.
Derived data must never go anywhere else, and never into git.

**The overlay** is served before the disc's own files, case-insensitively, as
if it were part of the disc (`SSX3_FILE_LOG` shows which source served a read).

## Peaks and events on the Select Peak screen

A plugin gets its peaks and events onto the game's Select Peak screen with
`plugin.toml` alone: no menu code, no game data. This is how SSX Tricky,
SSX On Tour and community-made maps are listed. Try it with
`examples/plugins/menu-test` (see "Testing a menu" below).

```toml
[[peak]]
id = "alps"
name = "Alps"                # shown in the peak list; ASCII, 31 characters
picture = "ui/alps.png"      # optional, in the content folder (a plugin with
                             # [prepare]: where the importer writes, $SSX3_PLUGIN_OUT)

[[event]]
id = "col-run"
name = "Col Run"             # shown in the event list; or name_key = "kT_..."
peak = "alps"
kind = "race"                # or "freestyle"
template = "ARA1"            # the game's event whose rules it takes
world = "alps"               # data/worlds/alps.big, served from the overlay
```

**What the player sees.** Every plugin peak is a row in the peak list, after
the game's three. Picking it shows a Race and a Freestyle row (only the kinds
the peak has events of), then the events of that kind, in manifest order;
picking an event starts it: the rules screen, the load and the race are the
`template` event's own, in the world `world`. The loading screen shows the
event's `name`. The game's own peaks and events, and the Mountain, behave as
before. Several plugins coexist: peaks are listed in plugin id order, then
manifest order.

**Community maps need no official disc.** A folder with `plugin.toml`,
`content/DATA/WORLDS/<world>.big` (and optionally `content/ui/<picture>.png`,
audio) and the `[[peak]]`/`[[event]]` tables is a complete plugin (no
`[inputs]` or `[prepare]`). The only disc it needs is the SSX 3 image the
game runs from. To pick `template`, run `SSX3_EVENT=list`; the template
decides the rules, rider count, scoring and the section names its world must
have (`docs/plans/plugins.md`, "What a world needs").

**Text.** `name` is shown as is, in the game's font (ASCII: other characters
show as `?`). `name_key` names a string of the game's own text table
(`CMNAMER.LOC`, such as `kT_240SelectPeak`) and shows it in the player's
language; the key wins over `name` when both are given.

**Pictures.** `picture` is a PNG (any colour type and size up to 4,096
pixels a side and 16 MB). The engine scales it to 256x256, reduces it to 256
colours and serves it as a member of `MAPGFX.BIG`, in memory, next to the
peak list (while the peak is highlighted or picked). Without a picture, or
with one that cannot be read, the mountain's picture is shown, and the log
says why (`[plugin-menu]`). The picture is made at boot from your own SSX 3
disc and kept in memory; nothing is written to disk.

**Limits.** The screen has no scrolling; more would run off it. Surplus
entries are left out, with a line in the log naming the plugin:

| What | Limit |
| --- | --- |
| plugin peaks on the screen, all plugins together | 4 |
| events in one list (a peak's race or freestyle events) | 10 |
| name length | 31 ASCII characters |
| peaks without events | not listed |
| the same `world` in two plugins | the first plugin keeps it, the other's events are left out |

A "More" row that pages the list is not built; ask for it if a map pack needs
more than four peaks.

**After a race.** The Select Peak screen of the results menu ("Next event",
`OV.LUI`) lists the plugin peaks too, and a plugin event can be picked and
started there.

**In the career.** Transport in the pause menu of Conquer the Mountain is the
same screen with the game's Mountain row on it (flow 2 and up). Plugin peaks
are not part of the career: their rows are not listed there.

**What the engine does not do.** Plugin peaks are always unlocked, show no
medals or best times, and there are no info panels for them. Multiplayer events,
rider gating and the Freeride kind are not offered.

**Career and saves.** A plugin event runs on its template event (say ARA1), so
the game would file its result under the template: the event's high-score table
(the "Records" screen), and in career-mode rules also best times, medals,
rewards and unlocks, all of which the next save writes to the player's memory
card. The engine keeps plugin events out of that by default. While a plugin
event is the one being played (from the pick on the Select Peak screen, through
restarts, until the world is left or a game event is picked) it skips:

- `BEScoreInt_SubmitRaceResult` (0x154ab8, called by
  `GameModeMan_OnRiderFinished` 0x238358): the best stats, the high-score table,
  the records and the profile score. The race stats still go to the score object
  the results screen reads.
- `BEScoreInt_SubmitPlacement` (0x154ee8): the event-result messages, the medal
  and the reward. The place is still stored for the results screen.
- `BERewardInt_GrantReward` (0x159cd0, the mountain award in
  `OnRiderFinished`), `BERewardInt_OnCollectibleCollected` (0x1599a0) and
  `OnMissionCompleted` (0x159b08): nothing granted or recorded.

The results screen, Restart, Replay, Quit and "Next event" work as in the game;
a game event started from the in-game Select Peak after a plugin event records
as always (`event_boot::end_plugin_event` ends the guard). The hooks exist only
when the loaded plugins add events; without them the game runs its own code.
`tools/plugin_menu_test.py career_*` checks it on a copy of the memory card.

A plugin that keeps its own records (a map pack with times of its own) reads the
result from the game (`GameModeMan_OnRiderFinished`, the score object) or from
its event listener and writes its own file; the guard keeps the template's
record clean for it. **To opt out** (the event really should write the template's
record), set `career = true` on the `[[event]]` in `plugin.toml`, or call
`ssx3_game::career_guard::set_career_allowed(true)` from the `started` function
of the event listener (`plugin_host::add_event_listener`); the engine switches
it off again when the event ends. The guard keys on the event being a plugin
event, so a plugin that starts a game event itself is not covered.

Not covered: anything else the game itself saves while a plugin event is up,
such as an autosave that the player's own progress triggers; those write the
career state as it is, which the guard has left untouched.

**Testing a menu.** `tools/plugin_menu_test.py` copies
`examples/plugins/menu-test` and `world-copy` to a scratch folder, makes their
content from your SSX 3 disc into the cache folder, and drives the menus
headless with scripted pad input (`SSX3_INPUT`): into a plugin event, the
game's own event with the plugin installed and with plugins off, back
navigation, the limits, and the in-game screen after a race. The same input strings work for your plugin: the
Select Peak screen is up at about frame 2850, and the plugin peaks follow the
game's three (Down from Peak 1).

## Writing a plugin: Rust code

The package exports `plugin()`:

```rust
use ssx3_plugin::{Cpu, HookError, Hooks, Plugin, Prev};

static PREV: Prev = Prev::new();

struct Mine;

impl Plugin for Mine {
    fn id(&self) -> &str { "mine" }

    fn install(&self, hooks: &mut Hooks<'_>) -> Result<(), HookError> {
        hooks.chain(0x0017_6448, wrap, &PREV)
    }
}

fn wrap(c: &mut Cpu) {
    PREV.call(c);               // the function that was in the slot
    // ... change what it returned
}

pub fn plugin() -> Box<dyn Plugin> { Box::new(Mine) }
```

- `chain` wraps: the hook runs what was in the slot through its own `Prev`
  (one `static` per hook). Hooks of several plugins on one function run in load
  order. `replace` drops what was there and is an error when another plugin
  already hooked the function.
- Hooks are installed last, after every installer of the game itself (the file
  layer, the draw capture, the debug hooks), so a hook wraps what those left in
  the slot and cannot be replaced by them.
- Only functions with an override slot can be hooked: every ported function
  (`crates/ssx3-game/overrides.txt`) and the addresses of
  `crates/ssx3-game/hookable.txt`. Add the address you need to `hookable.txt`
  in your pull request; regenerate with `python3 tools/integrate_wave.py regen`.
- A hook is ordinary game code: `Cpu` registers, guest memory and cycle counts
  as in the ported functions (`docs/porting/native-brief.md`).
- A plugin's own tests cover its behaviour; `examples/plugins/hello` is a
  complete small one.
- The plugin API is `0.x`: pin the commit of `ssx3-decomp` your plugin builds
  against.

### Host hooks for plugin code

Small generic hooks the engine offers next to the function hooks. All are
no-ops without a plugin that uses them (the race replay gate stays identical).

- `plugin_host::add_event_listener(EventListener { started, ended })`: be told
  when an event of the catalog is started from the Select Peak screen
  (`started(c, event, back)`, after the world and course name are set and before
  the load; `back` is the return address for guest calls, as in the game's own
  hooks) and when it ends (`ended(c)`: the front end is back, or another event
  starts). `SSX3_EVENT=<plugin>/<event>` boots do not call `started`; the plugin
  knows its event from the variable. A plugin that needs per-event state (a
  record, a rule set) switches it here.
- `native_files::add_read_patch(fn(&str, u32, &mut [u8]) -> bool)`: change the
  bytes the game reads from a file, in place, after they are read: the file's
  upper-case path, the read's offset and the bytes. For a file whose content
  depends on the plugin's state, such as a sound bank that follows the course.
- `packetless::set_opaque_blend_hook(fn(&mut Cpu, inst, material_table) ->
  Option<(u32, u32)>)`: decide the blend of one model's opaque materials in the
  native renderer's model draw (`base_state`'s pair; `None` keeps the game's).
  Such a model skips the fast bucket path. For models that are not ordinary
  textures, such as a screen playing a movie.
- Mid-function edits of a draw call can sometimes be made at the callee,
  `PS2GraphicsMan_DrawModel`: `RA` can say which caller made the call, with the
  caller's saved registers still in place. Native callers do not all set them:
  check the one you need.

### Reading the game's structs from guest memory

The game's structs move into Rust one by one (`docs/plans/typed-state.md`). The guest bytes of a
struct that has moved can be old, and what a plugin writes there can be lost. Use the typed
struct where you can (`c.read_object::<GameModule, _>(module, |g| g.world)`).

The engine keeps the way to a loaded course in guest memory for plugins that read it there. The
words hold from the end of a successful `World_Load` until the course is reset or torn down. After
that they can point at freed memory: do not follow them. The pool's words hold while a course loads
too.

| word | what |
| --- | --- |
| section manager `+0x1b0` | the game module |
| game module `+0x10`, `gp + 0x16c8`, script manager `+0x28c` | the world |
| world `+0`, `+4` | its section cache, its script cache |
| section cache `+8` | the pointers to the sections' tables, one word per section |
| section cache `+0x14` | the section file (`.sdb`) |
| section table `+0x1c`, `+0x20` | its instance references, their count |
| section table `+0x44`, `+0x48` | its spline references, their count |
| script cache `+4` | the sections' script entries, `0xc` bytes each: `+0` the state (16 bits), `+8` the script data |
| script data `+0x38` | the number of its functions |
| block pool `+0`, `+0x10` | the size of its blocks, the next free block |
| block `+0`, `+4` | its memory, its size |

`WorldBlockPool_AllocBlock` is entered with the original's return address (`0x3a78a8` for an
allocator's first block, `0x3a79d0` for another one) and the size of the request in `S1` when the
section allocator calls it, so a hook can make a block bigger.

The list is what a plugin can read. It says nothing about writes: what a plugin changes in the
game's memory (names in the section file, track and race settings, script contexts, spline flags) it
does on its own account. Fields of the game module, the cameras, the AI, the paths, the overlap
lists and the riders that are not in the list are not part of this interface: many are typed, so
their guest bytes can be old, and they need typed access.

The tests check single links of this way, not a whole load: the words are in guest memory where the
constructors and the loads set them, and a stand-in for a plugin finds the section file and makes a
block bigger through its hooks. The rows of the tables and the script data have no test of their own.

## Hazards for converted and community worlds

- **Guest heap.** Converted worlds can leave only a few hundred KB of the
  guest heap free where Snow Jam leaves about 2 MB. When UI allocation then
  overlaps world streaming, the game hangs in the screen-data lookup with no
  error. Mostly it is the same textures repeated per stream group:
  de-duplicate them in the importer.
- **Dense collision.** `0x334888` appends query hits to the 64-entry stack
  buffer from `0x104e70` without checking the room left; past it, saved
  registers are overwritten and the game jumps to 0. Keep the hit count of a
  world's collision queries low until the engine clamps it.

## Rules

- No game data in a plugin repository: the importer reads the user's disc and
  writes to the cache. The same CI check as this repository.
- Code plugins run with the rights of the process, so the user builds them
  from source; nothing loads a binary from elsewhere.

## Playing a plugin event

`SSX3_EVENT=<plugin>/<event>` boots straight into a plugin's event: the game
sets up its `template` event and, at the world load, reads `data/worlds/<world>`
(from your overlay) in place of the template's own. The name is put back at
the start of the next world load (and swapped in again while the plugin event
is still the active one). Verified: a copy of Snow Jam's world played as `ARA1` leaves
the race RAM identical except for the world's name.

From code, `ssx3_game::event_boot::set_world(Some(name))` makes the world
loads from now on use `name` (it stays set, so a reload keeps it),
`set_world(None)` goes back to the course's own; whoever starts
a native event after a plugin event must clear it.
