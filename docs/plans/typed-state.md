# Typed state: guest-RAM layouts become Rust state

Status: started 2026-12-22 (census, design). Roadmap: "Shared guest-RAM layouts → typed Rust
state with explicit serialization/ABI views at real boundaries" (`docs/plans/roadmap.md`,
issue #217).

## Goal

The typed functions still keep their state in guest RAM: `c.lw(this + 0x1e0)` instead of
`rider.vel`. This step moves that state into Rust values, one struct at a time. A struct's guest
layout survives only as an explicit **view** at a real boundary: code that has to see the bytes
(the gate's RAM dump, the renderer's frame snapshot, a save file, a network packet, a remaining
register-level reader).

## Rule: a struct moves only when every accessor is typed

A struct leaves guest RAM when every function that reads or writes it is typed. Until then it
stays at its address and layout, accessed through named offsets.

- **Held functions that block a struct are made native as part of that struct's work.** A held
  entry (`docs/porting/*-held.tsv`) that touches the struct is not a reason to skip it: the
  cluster types the held function first (giving its producer an owned result, as the printf
  and UTF-16 formatter work did), then moves the struct. The held entries left are the ones
  no struct needs yet.
- **Crate-root register-level ports** (`crates/ssx3-game/src/*.rs`, about 385 functions) are
  claimed by brad-richardson (#217). A struct with crate-root accessors waits for that work, or
  is coordinated with it; it is not converted around it.
- **Render data** (vertex buffers, matrices, emitter arrays, VIF caches) is read by the native
  renderer from the frame snapshot and by DMA chains: those are hardware boundaries and move
  with the native-rendering steps (`docs/plans/native-rendering.md`), not here.

## Measure: the census

The census build counts every guest-RAM access per dispatched function and records every
named allocation, so each accessed byte is attributed to an allocation tag (the class name the
game passes to `EA_MemAllocNamed`) and each accessor to its status.

```sh
sh tools/census_runs.sh                      # census build, menu replay, four events, every scenario (~1 h)
SSX3_CENSUS_QUICK=1 sh tools/census_runs.sh  # menu replay and four events only (~10 min)
C=target/gate/census                         # a folder stands for every run recorded in it
python3 tools/census.py $C --all > summary.tsv
python3 tools/census.py $C/replay $C/ev-ARA1 --tag InputPad   # one struct: accessors, offsets
python3 tools/census.py $C --own             # structs by own accessors
```

- Feature `census` (`crates/ssx3-ee-rt/src/census.rs`, `SSX3_CENSUS=<prefix>:<from>:<to>`): every
  slot wrapper of the function table pushes its entry address for the call, the bus and the
  `Cpu` fast paths count reads and writes per (entry, 16-byte line), and `EA_MemAllocNamed`
  records (pointer, size, tag) from boot. The tables are written at the window's last frame or
  at exit, whichever comes first (a halt still leaves its census). Without the feature every
  hook is an empty inline function.
- After a conversion, a census of one run on the converted build is the check that no raw reader
  is left: under the struct's tag only the creator and the allocator still touch its lines.
- Classes: `typed` (an installed `TYPED` entry), `held` (a held row), `root` (a crate-root
  register-level port), `legacy` (another register-level port), `job` (no dispatched function:
  native job-level code).
- **What it does not see:** paths the runs do not take (online play, rare menus), direct
  `bus.ram` slice accesses (native `memcpy`/`memset`, about 50 sites), the renderer's reads of
  the frame snapshot, and DMA. A struct's census is completed by a static pass: the reference
  C++ users of the class (`../devvydont-ssx3`, `include/` and `src/`), the holders of its
  pointer, and the `bus.ram` sites.

First census (menu replay 6000 frames and ARA1, ASS1, ABA1, BHP1 1600 frames each, all counted
from frame 1):

| | tags |
| --- | ---: |
| allocation tags touched | 607 |
| only typed accessors | 197 |
| typed and held accessors only | 59 |
| crate-root or other register-level accessors too | 351 |

The core race objects all have crate-root accessors: `Player` (14 held, 43 root),
`ComputerRider` (12 held, 36 root), `GameCamera` (1 held, 26 root: `chase.rs`), the chase
camera algorithm (21 root), `GameModule` (16 held, 21 root), `AI` (11 held, 5 root). The fully
typed tags are mostly world-painter patch caches and render data, and the input chain:
`InputPad` (6.2M accesses, 7 typed accessors), `InputMap`, `Input` (`cInput`) and `OVUIInput`.

## Typed state

A converted struct is a plain Rust type in the crate that owns it, implementing
`ssx3_ee_rt::GuestObject` (`load` from its guest block, `store` back: its one view of the old
layout). The machine keeps one table per type, keyed by block address
(`crates/ssx3-ee-rt/src/state.rs`):

- **Identity stays a guest address.** Guest code and other structs hold pointers to the object,
  so the guest block stays allocated and its address is the handle.
- **Writers adopt, readers do not.** `c.object::<T>(addr)` returns `&mut T`, loading it from
  the block the first time (the constructor's own writes, and whatever the block held, come
  along exactly). `c.read_object::<T, _>(addr, |t| ...)` reads the typed object when there is
  one, else a value loaded for that read only, so a pointer nothing has written as a `T`
  (a null input, a fixture) is never adopted and never written back.
- **Leaf kernels can borrow the bus too.** `c.with_live::<T, _>(addr, |bus, object| ...)`
  gives a mutable bus and an optional mutable object. `c.with_live_buffers::<T, U, _>`
  takes two addresses and a closure over the bus and both options. It requires distinct
  types because the borrow splits the table by type. Neither helper adopts a missing
  object. Both synchronize enclosing windows. End the borrow before calling guest code.
- **The allocator keeps the tables honest.** `EA_MemAllocNamed` records every block it hands
  out (`note_block`: start and size) and drops any object in it; `MEM_FreeInternal` writes back
  and drops every object inside the freed block and forgets the block (`free_block`). So the
  guest bytes of a freed block are what they would have been, and a reused block is never
  mistaken for its old object.
- **Arrays get their length from the allocation.** A variable-length array (one word per bone, a
  table sized at run time) implements `GuestArray`: `load(bus, addr, len)` gets the bytes from
  `addr` to the end of the block holding it, so an array behind a `new[]` cookie works too.
  `c.array::<T>(addr)` and `c.read_array::<T, _>(addr, f)` return `None` for an address in no
  live block (the accessor halts). Boundary fixtures do not run the allocator: they call
  `c.note_block(block, len)` for each array block.
- **No guest storage while the struct is typed.** Between flushes the guest bytes are stale by
  design; nothing reads them, because every accessor is typed.
- **Exact values.** Fields keep the guest words where the old code compares raw words (flag
  words, signed counts); a state the game never reaches (a count past the array, a negative
  index) halts with a message instead of reading past the object.

## Views at the boundaries

The view (`GuestObject::store`) is written back only at:

1. **The gate's RAM dump.** `SSX3_RAM_DUMP` flushes every object (`Cpu::flush_objects`) before
   writing RAM. With the struct typed and behaving the same, **the replay RAM stays
   byte-identical to the baseline**: the gate keeps checking the moved state exactly, and a
   conversion needs no re-baseline. A difference is a bug in the conversion (or a view).
2. **Frees** (above).
3. **Test runs.** Every harness (`fakes::boundary*`, `compare_with`, `compare_boundary`) flushes
   both machines after the function ran, so each boundary test compares the typed side's view
   with the old body's RAM on every seed. Fixtures still write guest bytes; the typed side loads
   them on first use.
4. **The renderer's frame snapshot**, only for a struct the renderer reads (none so far). Such
   a struct flushes before the snapshot, or the renderer reads the typed value.
5. **Files and packets**: memory-card saves, replays, the online input sync. The serializer
   reads the typed value; the struct itself never lives in guest RAM.

## Pointers into objects

A typed function that hands a pointer *into* a typed object to code that reads or writes guest
bytes (a callee's out parameter, a getter returning `&rider.position`, an emitter keeping its
source's position) is an escape. Each one is resolved where the pointer is used, not where it
is made, so the call protocols and the boundary tests stay as they are:

- `c.lend_at(&[ptr, ...], f)` (`lend_span` for a length): `f` may read and write the bytes (the
  path search writing `path_pos`, the air predictor moving `position`, the stick quantizer, a bulk
  stream read or clear). A window of the object's bytes at each pointer (0x40, clipped to the
  object's extent) is written back and opened to raw code while `f` runs; the objects stay typed.
- `c.peek_at(&[ptr, ...], f)` (`peek_span`): `f` only reads (a getter's answer, a kept position,
  a box handed to the overlap gather). The window is written back; `f` must not change it: a raw
  write there reaches the object only through a lend that covers it too, and the guard reports it
  when there is none.
- `c.lend_object::<T, _>(addr, f)` (`lend_rider`) and `c.lend_whole`: the whole object is written
  back and taken out of its table while `f` runs. On return it is loaded again unless the
  allocation was freed or reused, or typed code already adopted the object again. Once adopted,
  the typed object owns its bytes again.

Windows nest, and typed code runs inside them (a raw callee calling a typed one), so both sides
stay coherent through a snapshot of each lent window, the bytes as the object last had them:

- `read_object`, `with_view` and `object` first load what raw code changed in the lent windows of
  that object since the snapshot (`live_object` does not); `with_view` then writes the view back
  into all its open windows, so raw code later in them reads the typed change;
- a window, lent or peeked, opening over bytes of a lent window of the same object first loads what
  raw code changed anywhere in that outer one; one that shares no bytes with it loads nothing;
- a lent window closing loads what raw code changed in it, then what it changed anywhere in the
  outer lent windows of the same object that share bytes with it. A peek closing loads nothing.

Every typed access to a lent object compares its windows, so lend the bytes the raw code touches
rather than the whole object around a typed callee.

Only bytes that differ from the snapshot are loaded, so a typed change is never reverted by a
stale copy in RAM (the rider's `DynamicSprayFx::is_player`, set by a typed callee between two
nested lends, and `path_pos`, written by a raw path search past an inner window, were lost before).

The object's extent is its last owned byte (`GuestObject::guard_ranges`), so a pointer past the
owned fields lends nothing. The raw-access guard also checks bulk copies (`Bus::read_bytes` and
`write_bytes`, the native `memcpy`, `memset` and `strcpy`); object flushes are not raw accesses
and stay quiet.

A raw fallback can land inside a typed object without any pointer escaping: an index of -1 into
a table of the audio system reads or writes the word before the table, which is a field of the
same object (`reset_wipeout_sfx` writing `last_time`). Such a fallback runs in a window
(`lend_at` for a write, `peek_at` for a read). The census does not find these, nor callers that
run only in some events: the guard over every event and scenario does. A struct adopted only in
one of the shapes its functions handle (the PATH track of the song overlay but not of the song
stream) leaves the functions reading the other shapes raw and the typed one stale: adopt every
instance, whatever the creator. A test fixture that calls a production helper (`subset_map`)
changes with it: the live run still passes, both sides seeing the changed fixture, and only the
replay digest tells. Adopt an object at its allocation, before its constructors run: adopted
after them, every typed write of the constructors was a fallback view of the whole struct (for
the 0x7780-byte audio system, 33M counted accesses); code that finds the object through a
global set only after the constructors needs the address another way meanwhile
(`audio::Building`).

The guard sees only the game's accesses. The renderer reads the frame snapshot, guest RAM as
it is at the frame's kick, and the shadow casters (`ssx3_render::world_casters`) walk the
spatial hash there: a struct the renderer reads is a snapshot object (`snapshot: true`), flushed
before the kick. A replay that differs while the guard logs nothing, the helpers never fall
back and no object outlives its block is such a reader: a run whose per-frame state log
flushes every object (`SSX3_STATE_LOG`) shows it, the log then matching where the end dump
did not.

Naming a struct's skipped range makes fixtures that laid other data there fail live: a stale
adoption (`adopt_stale`) inverts every byte the object owns, and the unrelated tables in the
range read back inverted. In the game nothing else lives inside the object: move the fixture's
data out rather than wrapping production reads in windows.

A typed array (`GuestArray`) owns no span: no window opens on it, so `lend_span` hands nothing
over, and a raw write after adoption (a `memset`, a register-level callee) is lost and later
overwritten by the array's stale copy. Adopt an array after the last raw write, or write it
typed. Events start on fresh memory and hide this; the menu scenarios reuse what the front end
freed (the section tables' storage read old words there and called through them).

Several partial objects can share one block and even one address: a `cMeshAnimFrame` element
holds an `AnimFrame` (0x00-0x84) and a `FrameMatrix` (0x90-0xd0), an anim object block an
`AnimObjectPart`, an `AnimNodePart` and a `NodePart` at its class offsets. Each owns only its
named fields; the links, vtables and class words between them stay guest. A method's `this` is
often not the block: the `ModObj_*` and `AnimObject_*` getters get the `cAnimNode`, so their
`this + 0x26` is the node's flags at `+0x14 + 0x12`. Work out each offset against the class
layout, not against the method's name.

Run the guard build over every event and scenario before the gate, not after a failure: a struct
read in many places keeps raw readers no list names (an anim node's instance read raw in
`AnimObject_AllocNodeInfo`, the killed object's instance in `WorldObj_KillRestorable`, a Nash
cell's list head in `Nash_ClassifyEffects` from an older struct). The adopted part makes such a
reader see stale bytes, and four of seventeen runs halted far from the cause; the guard log names
each site and its callers in one pass.

A test's fake of a production callee reads the state the way that callee reads it. When the
lens query (`LensFX_v04`) and the native renderer's hook started reading the query record through
`lens_query_record`, the caller dropped its peek, and the fake query, which still read the record
from guest bytes, saw stale words in the live test. Change the fake together with the callee it
stands for, never put the peek back for it.

## Done

| struct | owner | accessors switched | notes |
| --- | --- | --- | --- |
| `cInputPad` (App P1/P2, replay, online synced pads) | `ssx3_game_input::pad` | `InputPad_Update`, `InputVM_ReadPadChannel`, `cFEStateTitle_Update`, `FEUIInput_HasBinding`, `GameModule_CheckPauseRequest`, `ScriptEngine_Update`, `InputSync_Update`, the four creators (`SSXApp_Init`, `PlaybackMan_ctor`, both `InputSync` pad adds), `PlaybackMan_ReadInputFrame`, `cFEStateNetHelpPopup_Update`, `MenuSys_Update` | `EA_MemSet` of new buttons became a Rust clear; the register-level `ssx_BootMoviesUpdate` releases the pad before it reads the count; replay RAM identical |
| `cInputMap` (the map header: count, offsets table, parser, code buffer) | `ssx3_game_input::inputmap::InputMap` | `InputMap_Init`, `_CreateParser`, `_CompileEntry`, `_FinalizeOpcodes`, `_Free`, the four `Eval*` | the offsets table and the code buffer stay guest buffers (the VM reads the code) |
| `cLunoTable` (a script table's header: refcount, modulus, node array) | `ssx3_game_luno::lunovm::LunoTable` | every `cLunoTable_*`, `LunoTable_dtor` | the node array (`TableData`) stays guest: the VM writes values through pointers into it; the replay stream reads and writes the header's first 8 bytes, so `Write`/`Read` release the object around the stream call |
| `cWScriptCache` (the world's section-script cache header) | `ssx3_game_world::wscriptcache::WScriptCache` | `cWScriptCache_ctor`, `_Alloc`, `_SetData`, `_GetData`, `_dtor`, `_Update`, `_Load`, the six `World_GetSection*`, `World_GetSectionScriptFunc`, `World_GetObjectScriptFunc`, `WScriptMan_IsScriptedInstance`/`FocusEnter`/shutdown, `WScriptMan_CreateLocalTables`, `UnloadSectionAndFree`, `GameModule_CreateSectionScriptTable` | the header moved to `ssx3_game_base::wscript_state` with the script state (#407), and the entries are typed there too |
| `cHullPage` (a world-cache slot's page of pending stream entries) | `ssx3_game_world::worldcache::HullPage` | `cHullPage_ctor`, `_dtor`, `cWorldCache_FreeHullPage`, `cWorldCache_AllocResource`, `cWorldCache_ResolveResource` (one `append_page_entry`) | the entry buffer stays guest |
| `BoneChannelOffset` (`cAnimModel::boneChannelIndex`, one word per bone) | `ssx3_game_animation::animmodel::BoneChannelIndex` (`GuestArray`) | `RiderModel_Setup` (writer), `RiderModel_BlendAnimPose` (one read per call, 1.86M raw reads per census run before), `RiderModel_SamplePartTransform` | the pointer at `cAnimModel+0x20` stays a guest word |
| `BoneOffset`, `BoneQuaternion` (`cAnimModel::localPos`, `localRot`: the local pose, one 16-byte entry per bone) | `ssx3_game_animation::animmodel::BonePose` (`GuestArray`, `local_pose_entry`/`set_local_pose_entry`) | `RiderModel_BlendAnimPose` (the writer: both arrays taken once per call and stored back at the end), `RiderModel_ApplyPose`, `Rider_UpdateSkeleton`, `Rider_SolveLegIK`, `Rider_UpdateBoardLean`, `RiderSpinSub_ApplyPoseRotation`, `Rider_StartWipeout`, `RiderWipeoutSub_StartGetUp`, `Rider_TryAirReverse`, `Rider_ApplyScriptTrack`, `FEModule_RiderPreviewApplyTransform` | 13.7M raw accesses per census run before; the pointers at `+0x24`/`+0x28` stay guest words; `RiderModel_ApplyPose` reads without adopting (its fixtures alias the arrays with the bones); replay RAM identical |
| `SkelPoses` (`cAnimModel::bones`, 32 bytes a bone: position, rotation) and `SkelMatrices` (`SkelMatrices`, `SkelMatricesScaled`: a `t4Matrix` a bone, two blocks) | `ssx3_game_animation::animmodel::SkelPoses`, `SkelMatrices` (both `WordRecords<N>`, the `GuestArray` of fixed-size word records that `BonePose` now also is; `skel_bone`, `skel_matrix` and their setters) | writers: `RiderModel_Setup`, `RiderModel_ApplyPose`, `RiderModel_BuildBoneMatrix`, `RiderModel_Translate`, `Rider_UpdateSkeleton`, `Rider_SolveLegIK`; readers: the two render passes, `RiderModel_GetPartPointWorld`, the rider's rail, wall, ground, light, hips, wipeout, script-track and load-step code, `RiderSphereTree_UpdateFromBones`, `BoaderShadow_ComputeProjection`, `Rider_DrawShadow`, the board spray, wake, spark, trail, streamer, attack, anger and pulse effects | 36.3M raw accesses per census run before (20.5M of them the render passes); the three pointers stay guest words; the replay-frame transfer (`RiderModel_SaveState`/`LoadState`) and the callees that still take a bone pointer (`OverlapList_FindNearestRail`, `Quat_Slerp`, the sphere-tree update, `PROBE_GROUND`, the wipeout root override, `PHYS_INIT`) release the skeleton first, and so do two raw reads of one bone: the chase camera's hips (`chase_view.rs`, `hips`) and the root bone that lights the character preview (`FEModule_RiderPreviewRender`); replay RAM identical |
| `GameModule` (`cGame`, 0x22c) | `ssx3_game_base::race::GameModule` | every reader and writer of its own fields in the area crates (cluster n46): the module's managers, view manager, replay, state words; the AppModule base (vtable, fade timer, exit flag) and the overlay state objects stay guest (`skip`) | the renderer's snapshot reads it, so it flushes before every frame snapshot (`snapshot: true`); the register-level bodies left in `ssx3-game` that read its fields (menus, load states, the camera trigger manager, the wait popup) release it before each group of raw reads; the replay menu, which runs every frame, reads it typed |
| `AI` (`cAI`, the race manager, 0xd0) | `ssx3_game_base::race::Ai` | state, ticks, the rider/player/computer/actor tables and counts, the handler words, focus and danger managers (n46) | the embedded state handlers and the vtable stay guest; an index past a table (rider -1, riders 6 and 7) reads the neighbouring table's word (`Ai::table_word`), and outside the tables `ai_table_word` reads the written-back block; the register-level menus and load states release it before each group of raw reads |
| `GameCamera` (0x4b0) and `CameraBase` (its first 0xa0 bytes) | `ssx3_game_base::race::{GameCamera, CameraBase}` | the camera crate (compute view, shake, safe position, stream view, controllers), the sound listeners, the snowfall, the FE preview cameras (n46) | the chase algorithm at `+0xc0` is its own typed object (`ChaseAlgorithm`, below; `skip`), and the collision hint stays guest. The front end embeds plain `CameraBase`s in its modules with the module's fields right after: the base methods use `camera_base`/`read_camera_base`, which change the live `GameCamera` when one is typed there and otherwise only the 0xa0 base bytes, never adopting a whole camera; the avalanche render releases the view before `setRot` gets its matrix, the register-level options menu and event switch before their raw reads |
| `Rider` (`cRiderState` plus `cRider`, the virtual base), the rider handler's 27 parts (five motion states, ten controls, eleven FX mixins' logic fields, `RiderHandlerState`), `PlayerFields` (0x20) and `ComputerFields` (0x160) after the handler, and the sub-objects `RiderMetrix`, `AirPredictor`, `FocusMan`, `RiderSphereTree`, `SurfPropCache` | `ssx3_game_base::race::{rider, rider_handler, rider_owner, rider_parts}` | the 543 typed functions on the `Player` and `ComputerRider` tags; over the 38 census runs their raw traffic fell from 467M to 94M (`Player`) and 600M to 139M (`ComputerRider`) accesses, the rest being the bytes that stay guest (irradiance info, sphere-tree cells, FX buffers) | all partial structs (`guest_struct!` with `partial`); adopted where they are constructed (`RiderBase_ctor` adopts the parts, the player and computer ctors their own fields, the load the sub-objects); the vtables, the script object, the FX vertex and particle buffers and the protocol records other code takes by pointer (irradiance, collide and intersect infos) stay guest; raw callees given pointers into them run in windows; replay RAM identical; the census does not count the objects' own loads, write-backs and window syncs |
| `ChaseAlgorithm` (`cLookAtChaseAlgorithm`, 0x390: the chase camera, every instance: the camera's own at `GameCamera+0xc0`, the controller's allocated subclasses, the front end's stack-local preview algorithms) and `AlgorithmBase` (the `cCameraAlgorithm` base's four words) | `ssx3_game_base::race::{ChaseAlgorithm, AlgorithmBase}` (`read_chase`/`with_chase`, `algorithm_base`/`read_algorithm_base`) | the chase passes (heading, jump curves, shake, pitch, follow distance, holds, rail, air and half-pipe swings, transitions), the subclasses' updates and resets (Default, Spoke, Post-Race, Superpipe, Idle, Lazy, Look Back, Matrix, Spline, Relative), the controller's blend and list code, `GameCamera_ComputeView` and `_AvoidCollision` (the camera's eye and look-at are the embedded algorithm's `position` and `target_pos`), the preview snap | adopted at the end of the `cLookAtChaseAlgorithm` constructor, which every subclass runs, and released by its destructor (stack-local algorithms die with their frame); the vtable, the five embedded splines (`+0x304`) and the subclasses' own fields past `+0x390` stay guest; code that runs on algorithms of every class (the 0x40-byte basic, manual, editor and script ones too) uses `algorithm_base`, which changes a live chase algorithm or else only those 16 bytes; a non-adopted outer view (`read_object`/`with_view`) checks only its own fields, so the camera's loads around the typed algorithm are not raw accesses; replay RAM identical |
| `IntHint` (`tIntHint`, 0x10: the rider's "Line Intersect Hint" and "Wall Intersect Hint", the camera's hint at `GameCamera+0x480`) and `PathIntersectInfo` (`tPathIntersectInfo`, 0x20: the rider's "AI path intersect info" and "Track path intersect info") | `ssx3_game_base::race::hints` (`with_hint`/`read_hint`, `with_path_info`/`read_path_info`) | the cell scan `AIFwdDiffCache_CollideEntry` (`cWorldIntersectType::IsPatchInt`), `Path_GetClosestPointFrom`, `Rider_Place`'s clear, the path resets of `Rider_InitTrackPaths`, `Rider_SelectAIPath`, `Rider_SnapToNearestAIPath`, `Rider_SelectRacePath` and `Rider_UpdateRaceProgress`, `RiderBase_SaveState`/`LoadState` (the replay frames: the patch id and the patch stored back) | the rider's four blocks are adopted by its constructor and dropped by the frees of its destructor; the camera's hint by its first ground sweep; the searches take the cache by pointer for every owner and change the typed object when one lives there, else the guest bytes (a roller modifier's hint at `+0x2c0`, the fixtures), never adopting; the stream calls of the save and load see the blocks through their windows; the terrain-intersect chain (`worldsphtree`, the overlap lists, `bxnash`, the wipeout and hand-plant probes) only passes the pointer on |
| The 14 world-painter query-data kinds (`tWPInGameData_<X>`, tags `tWPIGD_<X>`: MusicTrigger, Mix, Ambience, Speech, Camera, Fog, LightGlow, ScreenTint, SkyBox, Sun, Surface, Lighting, Weather, Danger) | `ssx3_game_base::world_painter` (`WpMusicTrigger` .. `WpDanger`, the `WpKind` trait; `read_kind`/`with_kind`, `with_travel` for code on every kind, `wp_word`/`set_wp_word` by offset) | the kind constructors, `blend`, `isEqual` and `setDefaults` of every kind, the replay frames' `writeToReplayFrame`/`readFromReplayFrame`, `WorldPainterQuery_UpdateAtPos` and `_ResetList` (the travel word), the `WorldPainter_Get*` getters of visualfx (fog, sun, weather, light glow, screen tint, camera, sky box, surface, lighting), `SSXAudioSystem_HandleMusicTrigger` and `_ApplyMixPaint`, `WorldLightMan_GetInstanceLighting` | the constructors adopt and the query's destructor frees (writes back and drops); the vtable word at `+4` stays guest (virtual calls read it); the getters read the field instead of calling the data's virtual getter, which returned its address; the irradiance-name getters still answer a name's address, which `IrradianceRef_GetEntry` lends to its raw reads and to the resolver that stores the resolved name; the replay-frame stream calls see a field through its window; the blends' sources are the region file's packed values and stay guest |
| `Input` (`cInput`, 8 bytes: the pad and the input map; tags "Input", "SyncedInput", "cInput") | `ssx3_game_base::input::Input` (`with_input`/`read_input`) | the setters `cInput::setPad`/`setMap` (the generic `ValuePair_SetFirst`/`SetSecond`), `cInput::getState`/`getValue`/`getState1`/`getValue1`, `cFEInput::isActive`, `cFEStateTitle::onUpdate`, `cMenuSys::input`, `cAI::InitPlayers`, `cSSXScriptEngine::Update`; the creators `cSSXApp::initload`, `cInputSync::createlocalinput`/`createremoteinput`, `cPlaybackMan::cPlaybackMan` | the creators adopt right after the allocation and the frees drop the objects; the setters also set other pairs (the buddy manager's messages), so they and the readers change the typed input when one lives at the pointer, else the guest words; the pad and the map behind the two pointers are their own structs |
| `AnimModel` (`cAnimModel`, 0x160, tag "RiderModel": one per rider, board and preview model) and its arrays: the parts (`ModelPart`, 0x58, tag "ModelRefs"), the part-number index (`PartIndex`, tag "PartModelOffset") and each LOD slot's refs (`LodRef`, 0x10, tag "ModelVariant") | `ssx3_game_base::anim_model` (`read_model`/`with_model`, `read_record`/`with_record`, `part_slot`/`set_part_slot`) | `RiderModel_ctor` (adopts), the destructor (releases), `RiderModel_Setup`, `_BlendAnimPose`, `_LoadVariant`, `_AddModelRef`, `_FindBone`, `_GetBoneMask`, `_SamplePartTransform`, `_GetPartPointWorld`, `_SaveState`/`LoadState`, the part visibility and LOD setters, the two render passes, the skeleton and bone-matrix code, and the readers of the scale, bones and matrices in the AI, effect, camera and FE units | the arrays are `GuestArray`s sized by their blocks; `Setup` releases the parts before its `qsort` and its shrinking copy and lends the texture-file words to `SetShapeBanks`; `TexMan_LoadTexture` copies a palette in 0x400-byte steps past the end of its block, which can be the parts array, so `Setup` writes the parts back before it loads textures; the morph channels (`+0x3c`) stay a guest buffer (the renderer reads the floats); "SectionMan" in the census was the world section manager in reused memory, not the model; replay RAM identical |
| The animation controller and what it plays: `RiderAnim` (`cRiderAnim`, 0x70), `Sequencer` (`cAnimSequencer`, 8 bytes, six per controller), `AnimSequence` (`cAnimSequence`, 0xd0, with its three `SubAnim`s), `AnimDataBase` (`cAnimDataBase`, 0x3fc), `AdfDataSource` (`cAdfDataSource`, 0x18: a loaded bank), `GameAnimMap` (`cGameAnimMap`, 0x1848) and the channel-cache ring nodes (`ChanCacheNode`, `tCmpChanCache`, 0x24) | `ssx3_game_base::anim` (`read_anim`/`with_anim`, `read_sequencer`, `read_sequence`/`with_sequence`, `read_database`, `read_source`, `read_game_anim_map`, `read_chan_node`, each with its `with_*`) | the constructors adopt (`AnimController_ctor`, `AnimSeqList_Init`, `AnimSequence_ctor`, `AnimDataBase_ctor`, both `cAdfDataSource` constructors, `GameAnimMap_ctor`, `AnimDataBase_AllocChanCache`); the controller, sequencer, sequence, track and trigger code of the animation crate, the bank and channel-cache code, the map (`BuildNameIndex`, `FindHash`, `SetHandle`, `Register`/`UnregisterBank`), `RiderModel_BlendAnimPose`, and the readers and writers in the AI states, the rider placement and stance code, the FE previews and bank loads, the script animation banks and the game crate's controller ports | the controller's vtable word and each node's decoder state (`node + 4`, 0x18 bytes) stay guest (`skip`); the trigger lists, the loaded bank data behind a source and the curve arrays stay guest buffers; callees that take a pointer to a sequence's event flags get it through `peek_at`/`lend_at`, and `Flags64_*` read and write through a window; the map's name index is sorted natively by `ssx3_game_base::qsort::bsd_qsort`, EA's (BSD) `qsort` with the guest's compare and swap order, so equal hashes keep the guest's order (a test compares it with the guest `qsort`); the census missed many accessors that run rarely or in other events (grinds, wipeouts, resets, the FE): the raw-access guard over every event and scenario found them; replay RAM identical |
| The paths (`cPath`, 0x38, as `PathCore`: `AiPath` (`cAIPath`, 0x40, tag "AIPaths") and `TrackPath` (`cTrackPath`, 0x3c, tag "TrackPaths")) and the AI's forward-difference cache (`FwdDiffCache`, `cAIFwdDiffCache`, 0x10, and its entries `FwdDiff`, `tAIFwdDiff`, 0x1cd0, tag "AIFwdDiffCache": the key, the age-queue and hash links, the 10 x 10 vertex grid and the 9 x 9 and 3 x 3 cells' normals and boxes) | `ssx3_game_base::race::{paths, fwd_diff}` (`read_path`/`with_path` for a `cPath*` of either kind, `read_ai_path`, `read_track_path`, `read_fwd_diff_cache`, `read_fwd_diff`, each with its `with_*`) | `PathData_ReadAIPaths`/`_ReadTrackPaths` (adopt each element with its vtable), `Path_Read`, the path queries (`GetPointAtDistance`, `GetClosestPoint(From)`, `GetDirAtDistance`, `BoundsDistance`, `QueryEvents(Reversed)`, `HasEventInRange(Reversed)`, `FindMarkerBoundary`, `GetLength`), the field initialisers, `PathData_FindNear*Paths`, the AI's progress, distance, race-path, branch-score and marker code; `AIFwdDiffCache_ctor` and `_Init` (adopt), `_dtor`, `_Touch`, `_Get`, `_BuildEntry`, `_ResetEntries`, `_HashInsert`/`_HashRemove`, `_CollideEntry` | a `cPath*` can point at either kind: `read_path` finds the live one; virtual calls on a path read the vtable typed (`path_vcall`) or run in a window (`peek_at`); `Path_Read`'s file-data readers that write into the path get it whole (`lend_whole`); the events and nodes a path points to are the path file's data and stay guest; the cache's bucket array stays a guest array of entry pointers; `CollideEntry` reads a cell's box, normals and vertices in one lookup and hands the volume's triangle test the vertex and normal pointers through `peek_at`; the VU0 output copy writes the vertex grid through a lent span; the guard over every event and scenario logged no raw access; replay RAM identical |
| The fonts (`cFont`, 0x84, tags "UI Font" and "DebugFont"), the HUD effects (`cHUDFX`, 0x9c, tag "cHUDFX": a rider's on-screen messages), the texture elements (`cTextureElement`, 0x20, tag "UITextureELs": a texture bank's shapes and UV rectangles, and the HUD's embedded glow) and the race HUD (`cOVStateHUD1P`, 0xc98) | `ssx3_game_base::{font::Font, race::HudFx, ui::TextureElement, hud::Hud1P}` (`read_font`/`with_font`, `read_hud_fx`/`with_hud_fx`, `read_texture_element`/`with_texture_element`, `read_hud`/`with_hud`) | `Font_ctor`, `cHUDFX_ctor`, `UIEngine_LoadTextures` and both `cOVStateHUD1P` constructors adopt; the font readers in the renderer, the UI, the front end, the menus, the debug text and the glyph packets; the effect code of the visualfx, AI and sound crates, `RiderMetrix_RemoveHUDMessage` and the HUD item walk; `UITextureSet_Find`, `HUD_DrawSprite`, `HUD_GetElemSize`, `UIIcon_Render`; `cOVStateHUD1P_Init`, `_Update`, `_HandleEvent`, `_DrawProgressMeter`, the race-time, collected-count and mission draws, and every item arm of `_Render` (the six `hud_render*` files); `HUD_DrawTime`, `HUD_DrawFadingText`, `HUD_DrawPositionPanel`, `HUD_DrawControlHint`, `HUD_DrawRiderIndicator`, `HUD_DrawWrappedText`, `HUD_DrawMeterBar`, `HUD_DrawStretchedPanel`, `HUD_DrawSpeedometer`; `HUDMeter_ctor`/`_dtor`/`_SetRect` | `Hud1P` is partial: the `cUIState` base, the four text-and-picture lines and every text buffer (the two messages, the radio lines' strings, the slope-style scores) stay guest bytes, which string code fills and draws by pointer; code handed a rider panel, a radar or a `tBarConfig` pointer finds the live HUD around it (else reads the bytes: a fixture's); the font name and an effect's text are lent to `sprintf`/`cHUDFX_SetText` and the HUD item walk opens one window over each item's text for its draws; the loader keeps the old `memset` of `count * 4` bytes over the elements (in a lent span); `cOVStateHUD1P_Init` copies the found elements' UVs into `gTextPictDB` typed (raw reads of the adopted elements had copied stale bytes into it); the guard over every event and scenario logged no raw access; replay RAM identical |
| Aligned dry output planes (0x800 each) | `ssx3_game_sys::snd_ee::DryBus` | Clear, scaled mix, ramp, declick and clip | The SND arena owns the aligned slices. Replaced processing stages borrow the whole mixer set. Free releases the original slot extent before compaction. |
| Voice render block (0x800), scratch (0x2000) and four resampler samples | `snd_ee::{RenderBlock, Scratch}` and `snd_dsp::Frame` | Voice render, decoder writers, resampling and FX | The frame is at node +0x28. Links and allocation padding stay in guest memory. |
| MicroTalk decoder (0xd68) | `snd_dec::Utk` | Reader, synthesis, history and delivery | `SND_UtkReset` adopts it when it lies in the sound arena. Compressed input stays in guest memory. |
| EA-XA decoder (0xa8) | `snd_dec::Eaxa` | History, prediction, PCM and pending tail | The read cursor remains a guest pointer. A standalone predictor uses a 20-byte view. |
| The audio system (`cSSXAudio`, 0x7780, the singleton at `gp+0x410`: music, speech, sound, bank manager, bank monitor and stream systems), the sound manager (`cPS2SoundManager`), the PATH library's records (`sPathVoice` 0x110, `tPathPlayer` 0x70 and their requests, tags "PathfinderOverlay" and "PathfinderStream"), the bank monitor's instances' callbacks and sources, the speech tables and their slot list (tag "bank mem") and the SND library's settings and encoder hooks (`sndgs+0x20..+0x174`, `0x50c840`) | `ssx3_game_base::{audio, pathfinder}`, `ssx3_game_sound::sound_state`, `ssx3_game_sys::{speech_bank, snd_state}` | the creators adopt (`SSXAudioSystem_Create` and `PS2SoundManager_Create` right after the allocation, before the constructors run, `PATH_AddTrack`, `PATH_PlatAddTrack`, `SPCH_AddBank`, `SPCH_SetBankTable`, the SND library's first configuration); every reader and writer of their fields in the sound, front-end, AI, script, main, misc and game crates and the SND library | the bank manager's message slots, the monitor instances' stream names, the PATH name texts and play options, and the rest of `sndgs` (channels, banks, voices) stay guest bytes; `cWorldSound`'s two listener lists were typed already and its last 0x10 bytes have no reader: the census put the Nash hash cells' traffic in reused memory on its tag; raw fallbacks that land inside the audio system (index -1 of a table) and the timer and volume records handed out by address run in windows; `SND_SetConfig` still gets the settings as a stack copy (#371's output modes); the guard over every event and scenario logged no raw access |
| The spatial hash (`Nash`, 0xa8 at `GameModule+0x20`: eight roots by sign octant, the removals count, the AI's forward-difference cache) and its cells (`nash_Cell`, 0x2c, tag "Cell": eight children, three item lists) | `ssx3_game_base::nash` (`read_hash`/`with_hash`, `read_cell`/`with_cell`) | `GameModule_Load` and the native load job adopt the hash, `new_node` (both copies) each cell at its allocation; every reader and writer of their words: the inserts, moves, removals and updates (`SpatialHash_*`, `SpatialKey_ClassifyAABB`), the culling (`Nash_GatherVisible`, `Nash_CullNode`, the classifiers and collectors), the overlap gathers and every `Cell_*Recursive` and `*_Subtree` walk, the collisions and probes (`Nash_CollideVolume`, `Nash_ProbeVertical`, `Nash_CollideObjects`, `Nash_FindNearestRail`), the forward-difference cache's creation, `FocusMan_Update`, `Rider_BeginFrame`, `cWorldSound_QueryTreeNode` and `RefreshNearbyEmitters`, the camera triggers' octree walks | both are snapshot objects (the shadow casters walk them); the items in the lists are the objects themselves (their first two words link them) and stay guest; the keys stay guest words: a root's key is read by address in a peek; the walks read a cell word at the point the old body read it, since their callees may change the cell; the other tenants of the 64-byte pool slots (UI vectors, process lists, Luno registers) were on the tag "Cell" in the census; replay RAM identical |
| The world cache's section states (`Streamer::section_states`, 64 {state, priority}) and hull slots (`SectionCache::hull_slots`, 256 of 0x18: state, pin, page, priority, ages), the two arrays `cWorldCache` had left in guest RAM | `ssx3_game_base::section_cache` (`section_state`/`with_section_state`, `hull_slot`/`with_hull_slot`: the typed object when one lives there, else the record's guest words, never the whole cache) | the culling's per-item checks (`section_active`, `hull_resident`: `Nash_Classify*`/`Collect*`, `ModObj_Render`, `cFlagManager_GroupRender`, `WorldPainter_UpdateView`), the hull LRU, requests, pins, expiry, residency and page frees, the streamer's update, attach, reset, requests, activation and release, the view streaming, `cWorldCache_Load` | the cache and the streamer are snapshot objects now (the shadow casters read both arrays); a slot or state past the arrays (the file's counts are unchecked) is read or written raw in a window; fixtures that laid tables in the arrays' old skip ranges moved them out, and a seed that points the clock at a slot word reads it in a window; 12.8M raw accesses per census before; replay RAM identical |
| The world tables, memory manager and resolver: the section tables (`SectionTable`, 0xe8: storage, 28 {references, count} rows, counts), their reference storage, the cache's section pointer array and the hull pages' entry buffers (`Words`), the world memory manager (`WorldMemman`, 0x13c: three block pools and 64 allocator slots), the pools' block arrays (`WorldBlocks`, "WORLD BLOCK ARRAY"), the section allocators (`SectionAllocator`, 0x14) and the chunk resolver (`ChunkResolve`, 0x14) | `ssx3_game_base::world_tables` (`read_table`/`with_table`, `table_word`/`set_table_word`, `block`/`with_block`, `read_memman`, `read_allocator`/`with_allocator`, `read_resolver`/`with_resolver`) | the constructors adopt each at its creation (`SectionTable_ctor`, `WorldBlockPool_Init`, `WorldMemman_ctor`, `SectionAllocator_ctor`, `cWorldCache_Load`, the resolver's constructor); the pools' block allocation and frees, the section allocators' allocation and `FreeAll`, the memory manager's allocator slots, the table creation, resource allocation, resolution and release, `FlagSectionObjects`, `section_resource`, `shared_textures`, the resolver's virtuals, `MeshAnim_Render`'s reference read, the hull page's entry append and `FreeHullPage` | the resolver's vtable word stays guest (`skip`); its virtual calls and the destructors run in a lend over the object; the storage is adopted after its `memset` (an array takes no raw write); the Load fixture's heap step grew so its allocations do not overlap; replay RAM identical |
| The object nodes: the node words every `cObjNode` subclass shares (`NodePart`, at `+0x10`: type, flags, sort index, instance), the move node's words (`ModPart`), the anim object's state (`AnimObjectPart`, 0x1c: type, active, complete, delay, speed, range), the anim node (`AnimNodePart`, 0x50: times, window, dirty flag, mesh count, matrices, frames, velocities), the anim frames (`AnimFrame`, 0x84: cursors, record, values; `FrameMatrix` at `+0x90` of a mesh frame) and the spline modifier's node instance array (`Words`) | `ssx3_game_base::obj_node` (`node_type`, `node_flags`/`set_node_flags`, `node_sort_index`, `node_instance`, `read_anim_node`/`with_anim_node`, `read_anim_object`/`with_anim_object`, `read_frame`/`with_frame`, `read_frame_matrix`/`with_frame_matrix`), `world_tables::table_word` | the constructors adopt each part after the base constructor writes the node type, only for the node types whose every accessor is typed (`TYPED_NODE_TYPES`); `AnimObject_AllocNodeInfo`, the frame constructors and the crowd's mesh frames adopt each frame element; `MultiSplineModifier_AllocNodeInstances` and `_ctor_2` adopt the array after their fill; every reader of these words in the object, intersect, replay, script, seg and main crates | the links (`0x00`-`0x0c`), vtables and the classes' own state stay guest; streams of these words run in a window; the key search lends the cursor word it advances; the deferred tags `Instance`, `AnimMats` and `MultiAnimMats` are render data with interior pointers (#403); the buckets are typed (#405, census 168K to 185); census AnimObject 3.73M to 0.87M, IntersectInfo 4.07M to 0.54M, NodeInsts 0.32M to 0; replay RAM identical |
| The effects: the lens viewport (`LensFx::viewport`) and its view count and busy word (`LensViews`, `+0x6490`), the attached emitter FX (`AttachedEmitterFx`, 0xa8: bone indices, the ten emitter words, model, rider, FE rider, spray flag), the rider handler's buffers (`WakeLines`, 32 trail lines; `AirStreamerSegs`, 25 ribbon segments; `AngerSlots`, one per view), the fog particle manager (`FogParticleMan`, 0x3010: count and 256 sprites), the effects manager's 17 effect words (`VfxMan`) and the splash managers (`SplashManager` head, one `SplashDrop` and `SplashCrystal` per element) | `ssx3_game_base::{lens, fog, splash, race::attached_emitter_fx}`, `ssx3_game_visualfx::{fx_buffers, vfx_state, lensfx_state}` | adopted at their allocation or constructor (`LensFXBase_ctor`, both `AttachedEmitterFX` constructors, the three FX constructors, `GameModule_LoadWorld`, `PS2VisualEffectsMan_Create`, `cSplashManager_ctor`, `tDrop`/`tCrystal`); every reader in the visualfx, seg, misc, main, fe, ai and packetless code; the anger reset's `EA_MemSet` is a typed clear; the lens query record is read by `lens_query_record` in the game's query and the native renderer's hook, so the occlusion query needs no peek | the vtables, the splash manager's node links and the lens DMA block stay guest; the wake vertices and the fog sort keys (sorted natively) are typed since #405 (census WakeVerts 1.29M to 0); `AddDrop` peeks the crystal position it gets, `render_draw` peeks the sprite size; out-of-range indices halt; census LensFX 0.81M to 0.08M, AttachedEmitterFX 0.68M to 1K, WakeLines 0.64M and cAirStreamerFX 0.28M to 0, cAngerFX 0.48M to 91, fog 0.47M to 2K, PS2VisualEffectsMan 0.30M to 17K (the process vtable), cSplashManager 0.13M to 54; replay RAM identical |
| The emitters: the particle emitter descriptor (`ParticleEmitter`, 0x150: paths, seeds, timing, colour and UV ranges), the static emitter (`StaticEmitter`: duration, flip words, initialized), the dynamic emitter (`DynEmitter`, 0x200: duration, enables, ring head and count, the current position, velocity and colour, the draw bits and ids) and the colour emitter's tail (`ColourEmitter`: `is_avalanche`, the colour ring) | `ssx3_game_base::emitter` (`read_*`/`with_*` per struct, `ParticleEmitter::qwords`, `seed_mut`) | adopted in their constructors (`Emitter_ctor`, `DynamicEmitter_ctor`, `mEmitter_ctor`, the board spark emitter's); every reader and writer in render (the descriptor setters as value cores: `curve_a`, `curve_b`, `path_coeffs`, `path_coeffs_scaled`, `set_desc_time`, `advance_desc_time`, `linear_path`, `accel_scaled`, `velocity_curve`, `compute_desc_bounds_value`, `update_descriptor`; spawn, reset, render, save and load; the draw slots v82, v83, v84 and their packetless twins), visualfx (board spark, the spray, the avalanche), seg and object; `Vu0_RandNext` is the pure `vu0_rand_next`, `DynamicEmitter_ctor`'s `memset` a typed clear | the position, velocity and colour rings stay guest (render data the draw slots read in the call); the vptrs, the bound boxes (out-pointers of `ComputeDescBounds`), the new[] cookie and the attached emitter's tail stay guest; the avalanche's "last fade" store is the emitter's `cr0[3]`; census DynamicSprayEmitter 6.16M to 1.4K, ParticleModifier 4.46M to 1.39M (the grid-mesh and modifier-block tenants), Board Spark Emitter 1.03M to its UI tenants, mEmitter 0.88M to 22K; replay RAM identical |
| The world light manager (`WorldLightMan`: the nash, the world-painter query, the 32 hash heads and the entry count), its 8 overlap nodes (`OverlapNode`, 0x40: key, tick, box, overlap list), its 32 cache entries (`LightCacheEntry`, 0x180: key, tick, position, node, base irradiance set, links) and each entry's real-time set (`Irradiance`, 0xa0) | `ssx3_game_base::lighting` (`read_*`/`with_*` per part, `adopt_world_light_man`, `Irradiance::qwords`) | adopted at the top of `WorldLightMan_ctor`; the overlap-list allocation, reset and free, the eviction, `GetOverlapRegion`, `GetInstanceLighting`, the model-lighting emit and its packetless twin; the light math takes the position by value through cores (`light_contribution_at`, `find_strongest_lights_at`, `irradiance_*_light_vector_at`, `irradiance_add_dynamic_light_at`, `irradiance_add_directional_scaled_at`, `add_point_lights_at`) | the real-time set is keyed at its address, the pointer the draw and the irradiance math take, so it needs no window; the node box goes to `OverlapList_GatherType2` in a peek; the irradiance database (`IrradianceArray`) is the irradiance file's sets, read-only after `Irradiance_Load`, and stays guest like the other file images; the light records stay world data; census WorldLightMan 2.43M to 0.28M (the front end's BoltFile cache reusing the block, and the gather's reads in its peek); replay RAM identical |
| The replay recorder: `cReplay`'s own words (`Replay`: state, ticks, links, flags, the save writer), its 16 frames and the playback manager's (`ReplayFrame`, 0x38: the stream header `Block`/`WriteData`/`ReadData`/`Size`, links, frame type, rankings, ticks), the two frame lists (`ReplayFrameList`) and the two highlights (`ReplayHighlight`, with `RiderStats`) | `ssx3_game_base::replay` (`read_*`/`with_*` per part, `adopt_replay`, `adopt_replay_frame`, `replay_state`, `is_playback`) | adopted at the top of `Replay_ctor` and of the frame constructor (`WorldStateStream_ctor`); the stream methods, the snapshot lists, the highlights, recording, playback, input and cameras, the memory-card save writer and the saved-replay load; the 25 reads of the replay's state in main, fe, wscript, camera, sound, ai, visualfx and the audit | the recorded bytes stay guest (each frame's Frame Block, the save's `WriteBlock`/`WriteTmp`, the input caches' command frames): `ReplayStream_Write` reads the typed cursor and copies into them; the frame vptr stays guest (every virtual stream call and the 79 `*_Save` serializers read it, nothing else), so the serializers needed no change; the save footer's checksum goes to `EA_MemCopy` in a peek, `PS2VisualEffectsMan_IsHandleNull` runs in a peek of the state, the highlight stats clear is typed; census Replay 1.97M to 0.30M (the vptr reads and the peek); replay RAM identical |
| The leftovers (#405): the view manager (`GameViewMan`), the world painter manager and its sections, the front end's bolt-file cache, the input VM's compiled opcodes (`OpCodes`), map table (`MapOffsets`) and parser, the App's two `cInput` objects, the rider handler's 31 VbPtrs and its FX parts, the audio system's VbPtrs, the game mode manager and its handlers, the Profile Bolts Map, the wake vertices, the fog sort keys, `PS2AIVisualEffectsMan` and the buckets | `ssx3_game_base::{vbase, profile_bolts, gamemode, world_painter}`, `ssx3_game_input::vmdata` (`adopt_opcodes`, `adopt_map_offsets`, `op_word`/`set_op_word`, `statement_words`) | adopted at their constructor or allocation (`game_view_man_ctor`, `GameModeMan_GetInstance`, `RiderBase_ctor`, the cSSXAudio constructor, `be_init_char_profile_bolt_map`, `InputMap_Init` and the code buffer's growth and finalize); the input VM runs natively on the statement's words | the world-painter query and its kinds are snapshot objects (the renderer's sun reads them); a guest copy of a typed array writes it back first (`sync_object`: windows open no array); `Instance`, `AnimMats` and `MultiAnimMats` go to #403; census (quick) GameViewMan 581K to 0, cWorldPainterMan 1.11M to 360, InputOpCodes 1.02M to 101K, InputMapTable 422K to 21K, WakeVerts 1.29M to 0, Buckets 168K to 185, WorldPainterQuery 4.88M to 0.78M, ComputerRider 14.75M to 1.17M, Player 7.21M to 0.64M, SSXAudioSystem 4.11M to 0.21M, CrowdMan3d 7.94M to 6K; total 1304M to 1232M |
| The script state (#407): the world-script manager (`WScriptMan`, 0x498) with its menu queue (`MissionMenuQueue`), process lists (`ProcessList`) and collect pool (`CollectPool`), its processes (`WScriptProcess`, 0x60), tasks (`WScriptTask`, 0x44) and mission parts (`WScriptMissionPart`), the section-script cache entries (`WScriptCacheEntry`, 0xc); the script engine (`ScriptEngine`, 0xa50, partial) with its 16 requests (`ScriptRequest`) and 10 bank slots (`ScriptBankInfo`), the movie engine (`VidEngine`), the data manager (`DataManager`), the two camera managers (`ScriptObjCamMgr`), the event object (`ScriptObjEvent`), the two bank managers (`BankManager`) and the script cameras (`ScriptObjCamera`); the sequencer (`InSeq`, its `ScriptHeap`), its main nodes (`ScriptMainNode`), player entities (`ScriptPlayerEntity`), the four channels and their block, event and object entries; the rider camera target (`RiderCameraTarget`) | `ssx3_game_base::{wscript_state, script_engine, inseq_state, camera_target}` | the constructors adopt (`WScriptMan_ctor` with its parts, the process, task and mission constructors, `tWScriptCache_ctor`, `ScriptEngine_ctor` with its slots, the movie, data, bank and camera managers, `ScriptAudioObj_ctor`, `ScriptObj_ctor`, `InSeq_ctor` and the instance, track and entry setup, `game_camera_init`); every reader in the wscript, world, scripter, replay and camera crates and in seg, misc, fe, main, ai, sound, net, visualfx and the game crate | the vptrs, the engine's bank array, the Script Cam Controller, the loaded custom tags and the frame actor's stack buffers stay guest; the InSeq heap's frees release the objects of the freed block (`Cpu::release_range`) and its allocations forget stale ones; the cache entries' state and data stay synced for plugins (`docs/plugins.md`); the guard over every event and scenario found raw readers of this PR's InSeq records and of #405's virtual base pointers and board spark states, now typed, and logs no raw access; replay RAM identical |

## Blocked (as of the census)

Nothing is blocked: `MultiParticleMan`, the last entry, is typed (`ssx3_game_object::multiparticle_state`, adopted in its constructor; only the allocator's free still reads its block).

Census lesson: a tag names an allocation, not a class. Arrays (`ModelVariant`, `TableData`) move with their owner, and lines read by fonts, graphics or `memcpy` under a struct's tag are usually a block freed and reused under another owner.

## Order

1. Census and this plan (done with the first PR).
2. The input chain: `InputPad` (P1/P2 and the online synced pads), then `InputBinding` and
   `InputMap`. All accessors typed; the replay and the online sync are the boundaries to check.
3. Other fully typed logic structs from the census (`AIFwdDiffCache` (done), `cWScriptCache`,
   `IdleLists`, `GameAnimMap`, `BERace`, `TableData`, ...), by traffic.
4. Structs with held accessors only (59 tags): type the held functions, then move the struct.
5. The race objects after the crate-root ports are typed (coordinated with that work).

After the crate-root batches (census of the merged `main`): 396 tags have only typed accessors,
137 only typed and held, 68 still crate-root ones. The race objects (`Player`, `ComputerRider`,
`GameModule`, `AI`) are 86-98% typed but wait for 29 held and 8 crate-root functions and touch
hundreds of functions each; the rider model's arrays come first (`BoneChannelOffset`, then the
local pose), then `SkelPoses`/`SkelMatrices` (read by about a dozen effect, script and FE units).

With the chase camera port (#268) no crate-root accessor is left on the race objects. Their held
accessors were held under Rule 4 because a register-level callee filled a private stack out-value;
those callees are typed now, so cluster n43 gave them owned-result cores (`*_value`: the HUD
element getters, `Font_MeasureText`, the steer target and steer, the jump/speed/board-press marker
queries on the path objects, the spin/flip progress, the nearest-rail hit, the surface colours,
the irradiance mix, the viewport, the spatial key, the camera-trigger bounds, `Mat4_Inverse`) and
typed 22 of the 25 blockers on them: the four spray emitters, `WorldPainter_SampleSurfaceColours`
and `_UpdateView`, the computer rider's cruise, air, spin-plan and marker functions,
`Rider_ProbeRail`, `HUD_DrawSpeedometer`, `HUD_DrawRiderIndicator`, `cOVStateHUD1P_Init`,
`_Update` and `_DrawProgressMeter`, `cSplashManager_Render`, `OVScreenRacePre_Init`,
`cPS2ChunkResolve_Resolve`, `CameraTriggerMan_UpdateTriggers`. Left (reasons in the ledgers):

- `cOVStateHUD1P_Render` (all four race objects): no C++, an 8.5k-line old body whose ~90 draw
  helpers take vectors by pointer. Either give the draw helpers value-taking cores and type it
  per item arm, or keep it as a register-level reader with a view at its boundary (flush the
  typed objects before it runs, reload after: once per frame).
- `GameModule_Render` (`GameModule`, `GameCamera`, `AI`): the held `Nash_GatherVisible` fills the
  0x81d0-byte `sWorld` the render passes take as a guest pointer; the graphics slot-43 matrix.
- `GameModule_LoadWorld`: `cBXString` temporaries.
- The sound rows (`SSXAudioSystem_RiderSay207D`, `cWorldSound_InsertEmitter`, the trigger manager)
  and `ChaseCameraAlgorithm_PostUpdate` are claimed by brad-richardson (#217).

Clusters n45 and n46 typed the remaining blockers (the sound rows, `ChaseCameraAlgorithm_PostUpdate`,
`Nash_GatherVisible`'s callers, `GameModule_LoadWorld`'s strings, the trick name and line-break
text, and `cOVStateHUD1P_Render` itself: its ~50 item arms are typed in six `hud_render*` files on
value-taking draw cores) and moved `GameModule`, `AI` and `GameCamera` (table above). The replay is
deterministic and its RAM equals the n45 run except for the two pad bytes of some replay records,
which the recorder copies from its stack (dead stack bytes, like the stacks themselves).
`Player`/`ComputerRider` (the rider base, its handler parts, own fields and sub-objects) moved
next (#305), then `ChaseAlgorithm` (#315; table above).

With n46 and brad-richardson's lobby and sound batches merged (#274–#289), 467 held entries are
left in `docs/porting/*-held.tsv` (FE 221, dirtysock 55, camera/misc 34, object 32, render 20, bx
18, sound 16, world 14, main 12, ui 10, visualfx 11, be 9, worldpainter 8, seg 7).

Cluster n47 (#291) installed all of them; no held ledger is left. 387 had typed bodies whose tests
or argument decisions were missing, 27 were rewritten (the HUD panel segment, the boot movies, the
load-screen pictures, the reward list and multi-freestyle screens, the buddy presence, player
stats and the seven chat-room functions, `cPS2ChunkResolve_Release` on the spatial key's value
core), and the seven blocked on stale argument lanes were decided at their real receivers
(`docs/porting/n47-dropped-args.tsv`, `native-accepted-decisions.tsv`). The 53 `lbl_*` rows were
jump-table fragments, not functions: 52 are reached only from installed typed bodies, and the
DMA-chain labels at 0x372144.. from nothing (`docs/porting/fragments.tsv`). The replaced old
bodies are pruned. Every function of the game now runs as a typed port; what is left is the
typed state itself (the tables above) and the guest views at real boundaries.

Cluster n44 moved the model's skeleton and bone matrices (`SkelPoses`, `SkelMatrices`) into Rust
(table above): every accessor was already typed, so the work was switching about 45 functions in
34 files to the typed arrays. Next: the race objects themselves, with the held functions above typed
as they block.

Each struct: census and static pass (the reference C++ users of the class, the Rust readers of
its offsets), the typed struct and its view, the accessors switched to it, the boundary tests
(they stay as they are; a fixture's fake that the typed side no longer calls is dropped from the
comparison), the nine events, eight scenarios and the replay gate, which must stay identical.
