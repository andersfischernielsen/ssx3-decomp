# Configurable tick rate (no interpolation)

Goal: the game's base update rate is a setting (60, 90, 120, 144, 240 Hz).
Every tick is 1/N seconds of game time; the renderer shows each tick's frame,
so no interpolation is needed. Game speed, physics, timers, animation and
audio cues are the same at every rate. At 60 Hz the game stays exactly the
original (the race RAM gate and the differential tests keep working).

Status (2026-10-23):

- ✅ Rate switch: `ssx3_game::tick`, `SSX3_TICK_HZ`, the settings
  overlay's "Game rate" (F10, applies after a restart).
- ✅ Every `1/60` the game loads, and the app manager's rate and step, follow
  the rate: at 120 Hz the race clock and course progress match 60 Hz.
- ✅ A slow host keeps game time real time (catch-up, below); interpolation
  is removed (the game rate replaces it).
- ✅ T1: the 193 `1/60` entries classified (187 STEP, 6 NOT_A_STEP, 2 UNSURE);
  the script/animation frame-time entries no longer follow the rate.
- ✅ T2 (hand-written functions): every `60.0`/`3600`/`1/30`/`30.0`/`1/50`/
  `50.0` site of the 36 ported functions classified — most are authored
  30 fps data, distances or seconds-per-hour constants; the tick counts
  (`Rider_SetTimedEvent`, `Rider_EstimateFinishTime`, the trick-HUD and
  state slews, the air state's last partial tick) now scale. The 98
  still-generated functions with such constants are porting work first.
- ✅ T3 waves (see "Fast at 240 Hz"): the front-end attract loop and menu drift
  (title idle timeout, pre-fade wait), the HUD/trick-score ramps, rider
  steering/slew/spin steps, boost drain, camera FOV smoothing and fade
  counters, effects per-tick blends, and the front-end refresh/poll/fade/
  credits timers follow the rate. The front end is in lockstep with 60 Hz at
  240 Hz and the race clock/course % agree up to the start offset.
- ✅ Porting follow-up for T3: `InSeq_InstanceUpdate` (0x274a30) and
  `cFEStateOptionsController_OnWidgetAction` (0x18ca10) are hand-written now
  (`ssx3-game-replay/src/replaycache.rs`,
  `ssx3-game-fe/src/festates_4.rs`); their differential
  tests pass with the strict register/call comparison. Their rate work:
  the options vibration timers (60 ticks) follow the rate, the UV-scroll
  velocity is a per-60-Hz-frame value applied as `60/rate`, and the two
  per-tick chase-camera blend rates are converted at their callers
  (`docs/plans/tick/chasecam-callers.tsv`).
- ✅ UI animation: menu widgets take in-between values on the ticks between
  their 60 Hz frames (`UIAnim_Apply`, see "UI animation and screen scripts").
- ⏳ T3 next (see "Left for a design decision"): the script timeline (now
  portable) and the race-start offset.

## How the game keeps time

- `cAppMan_run` (0x316d60) sets the app manager's rate and step: `+0x10 = 60`,
  `+0x14 = 1/60` (`D_004A5B64` points to the app manager), and passes 60 to
  the execution manager (vtable slot 2; what it does with it is not yet
  known, nothing visible depends on it).
- `App_VSyncTick` (0x317348) runs on every VSync: `accum += step` (`+0x24`,
  1.0) and queues one game tick per whole unit.
- `cAppMan_mainLoop` (0x316f00) runs the queued ticks (at most `+0x20` = 12
  to catch up), then renders once.

So the game is a fixed-tick loop with a rate setting, but most code ignores the
setting and loads `1/60` itself.

## The rate switch

`ssx3_game::tick` (`crates/ssx3-game/src/tick.rs`) is the one place the rate
lives:

- `tick::install()` reads `SSX3_TICK_HZ` (the settings file puts the
  overlay's choice there). The engine (`crates/ssx3-engine/src/boot.rs`) passes
  the rate to `ssx3_ps2::machine::set_vsync_hz` (VSync at N × 1000/1001 Hz;
  60 is the original 59.94 Hz) and installs `tick::on_vblank` as the
  machine's VSync hook.
- `tick::on_vblank`, at each VSync, once the app manager exists: writes N
  and 1/N into `+0x10`/`+0x14`, and 1/N into every `.lit4` entry holding
  `1/60` (193 entries; [`tick::NOT_A_STEP`] lists entries to leave alone).
  At 60 it writes nothing.
- Hand-written code reads `tick::rate(c)` / `tick::dt(c)` (from the app
  manager; 60 and 1/60 in unit tests) and `tick::ticks_from_frames60(c, n)`.
  Unit tests at another rate call `tick::set_for_test(c, hz)`.
- The window paces one tick per `1.001 / N` s and draws in-between images
  only when the display is faster than the game rate.

Why the `.lit4` patch works: the compiler gives every `1/60` use its own
gp-relative `.lit4` entry (193 entries, one or two loads each, no `1/60` built
in a register anywhere). Generated code and the hand-written ports both load
the entry from memory (ports keep the `lwc1` from `gp-N`), so rewriting the
entries changes every such use at once. One port had inlined the constant
(`math.rs`, the loading indicator); it now reads its entry.

## Frame pacing: the game runs at its rate, whatever the display or host

The window is a fixed-timestep loop (`ssx3_game::tick::Pacer`), as modern
games are:

- The game advances one VSync per update period of wall time (1.001 / rate
  s). Each VSync runs the game's update and render, so game time and the
  emulated clock (loading, streaming, timers) stay real time.
- A display slower than the game rate gets several VSyncs per image (at most
  game rate / display rate, rounded up); a faster display waits for the next
  update and shows each game image until then. The display rate never
  changes the game's speed. Measured on a 60 Hz display at a 120 Hz game
  rate: 119 updates, 118 VSyncs and 290 M EE cycles (294.9 M nominal) per
  second.
- Locked to the display (`Pacer::lock_to_display`) when the game rate is a
  whole multiple or fraction of the display rate (within 1%: 120 Hz on a 120
  or 60 Hz display, 60 Hz on 120 Hz): a fixed number of updates per image,
  the last image shown again when none is due, and the wall clock only
  corrects when it is more than one whole update away. Rounding the wall
  clock at every image instead stuttered: a 119.88 Hz game and a 120 Hz
  display stay in phase for seconds at a time, and present jitter around the
  half-update point flipped between 0 updates (a repeated image) and 2 (a
  catch-up VSync, the game's frame drop). Simulated (1 ms jitter, 60 s):
  locked, one repeated image per ~8 s and no catch-up. Measured (120 Hz game,
  60 Hz display, 30 s): no repeated images, catch-up only during loading.
  The status line counts both (`repeated images`, `catch-up VSyncs`).
- A host too slow to run that many VSyncs: with catch-up (`SSX3_CATCHUP`,
  settings "Keep speed when slow", on by default) the extra updates are
  queued per VSync instead, through the game's own frame-drop path
  (`App_VSyncTick` queues `+0x24` updates per VSync, 1.0; the main loop runs
  them, then renders once), at most 4 per VSync; beyond that, or with
  catch-up off, the game slows down rather than spiralling. A debt or lead
  over 0.25 s (pause, overlay, window drag) is forgotten.
- There are no in-between images: the game rate is the frame rate.
  Rendering faster than the game rate would only repeat images.
- Audio (`snd_native::service`, `machine::set_realtime`): the mixer ticks on
  the EE clock as before, and when the device's queue is under the lead it
  runs an extra tick and moves the EE-clock schedule along. As on the
  console, where the IOP keeps its own time, sound no longer depends on how
  fast the guest runs. Two details matter:
  - An extra tick waits for the EE's next tag buffer (`note_dma` marks it
    fresh). Each buffer carries the next 10.7 ms of the music the EE mixes;
    ticking twice on one buffer replays it (measured: 67% of 10.7 ms blocks
    repeated their predecessor, heard as a metallic sound; with the check
    0.2%, as at normal speed).
  - The lead adapts (`CatchUp::audio_lead`: 2.5 × the longest recent frame,
    60-180 ms), because the guest, which mixes, does not run while the host
    draws or presents a frame. With a fixed 60 ms a slow frame (2×
    resolution) emptied the device: choppy sound. The window logs the gaps
    (`audio gaps ... lead ... ms`); `SSX3_AUDIO=null` is a silent device
    drained in real time for headless tests.
  - Extras run at least half a tick of EE time apart (`MIN_EXTRA_GAP`).
    One per fresh buffer with no spacing chained 2-8 ticks into one game
    step (long steps on a slow device). Below half the lead the spacing
    gives way, so a guest under half speed still feeds the device.
- Replays, headless runs and the gate never use it (`SSX3_CATCHUP=1` turns
  catch-up on in `ssx3-headless` for tests, one VSync per frame; with `SSX3_SLOW_FRAME_MS` it simulates a
  slow host). This replaced `SSX3_HOST_CLOCK` (deleted), which skipped EE
  cycles and starved loading.

Measured, race replay with 20 ms added per frame (a ~35 fps host), 60 Hz:

| | catch-up off | catch-up on |
| --- | --- | --- |
| Game updates after 169 s of wall time | (one per VSync: ~5900) | 10084 (real time: 10148) |
| Race clock over 2000 frames (~60 s of wall time) | 0:01 → 0:34 (slow motion) | 0:04 → 1:05 (real time) |
| Audio, a 19 fps host (50 ms added per frame), 178 s | (follows the game: slow) | 177 s of audio, no gaps, lead ~150 ms |

Not covered: the browser (its page drains audio every frame; its frame loop
is the worker's `requestAnimationFrame`, catch-up to be wired there).

Interpolation (in-between images from blended matrices, `SSX3_FPS`) is
removed: the game rate gives one real image per update, and a display faster
than the game rate shows each image until the next. The 60 Hz screenshots
are byte-identical to before.

## Rider physics: scale, no sub-stepping

Rider velocity is stored in units per second (`Rider +0x1e0`, see
`rider_logic.rs`) and integrated with the loaded `1/60` step (ground state,
air state, wipeout, rail, hand-plant updates all load it from `.lit4`; the
air predictor also steps at the `1/60` entry). With the entries at 1/N the
integration runs at the smaller step: no sub-stepping at 60 Hz is needed.

Measured, the race replay at 120 Hz against 60 Hz at matched real time
(`tools/tick_ab.py`):

| | 60 Hz | 120 Hz, before | 120 Hz, entries patched |
| --- | --- | --- | --- |
| Race clock | 0:01 0:05 0:09 0:17 0:25 0:34 0:42 | 2× fast (0:42 vs 1:28) | 0:02 0:06 0:10 0:18 0:27 0:35 0:44 |
| Course progress | 0 2 4 8 13 18 22 % | 2× fast (22 vs 42 %) | 1 3 6 10 15 20 23 % |
| Speed (MPH) | 55 59 58 55 48 7 | similar | 55 55 57 59 50 63 |
| Rail tricks, landings | BS Rail, 50/50 Rail | | BS Rail landed |

The 120 Hz run starts its race about a second earlier (menu timing), hence
the constant offset. The paths differ (a different step is a different
simulation), the rates agree. Drag and friction look step-correct (the
speeds match); a per-tick factor there would show as a lower top speed.

**Exception: the air predictor.** `AirPredictor_Update` (0x113648), which
moves an airborne rider, already runs fixed 1/60 s steps on its own clock
(`while elapsed >= 1/60: AirPredictor_Step`), and the step's gravity
(-31.67, -14.17 rising) and drag are per step. T1 had its three `1/60`
entries as STEP, so at 240 Hz it took a 1/240 s step per tick with a full
step's gravity: 4× gravity, riders airborne 15 % of the time against 44 % at
60 ("almost impossible to jump"). The entries are now in `tick::NOT_A_STEP`,
and `AirPredictor_Update` is an override: at 60 the generated body; above,
when under 0.01 s is left over (the original then holds the last step), it
interpolates to the current time like the original does above 0.01 s, so the
rider moves every tick. Measured (jump sequence, 5400 60 Hz frames): player
airborne 6.9 s with 6 takeoffs at 60, 7.7 s with 7 at 240; gravity -7.92 per
tick at 240; takeoff pops +602/+590 against +616/+496.

Keep watching for: rail catches and landings decided by a per-tick distance
threshold, jump heights (semi-implicit Euler at a smaller step gives slightly
different arcs), wall collisions. If one of them changes behaviour at N Hz,
the fix is local to that check (scale the threshold), not a sub-stepped
physics loop.

## Fast at 240 Hz (baseline, before T1/T2/T3)

`python3 tools/tick_ab.py 240` on the 2026-10-23 baseline (two headless runs
of the same race input, 60 Hz left and 240 Hz right at matched real time;
sheets in `/tmp/ssx3-tick-ab-240/sheet*.png`). The 240 Hz run is still in the
front end when the 60 Hz run reaches the race, so each row also tells where
the two runs are in the sequence.

| System | What is wrong at 240 Hz | Evidence (sheet row) |
| --- | --- | --- |
| Front end, attract loop | ~4× fast: the title/attract cycle reaches the attract-mode demo (rider, LIVE overlay) at 16.7 s of real time while 60 Hz is still on the first "Press START" image | `sheet0` rows 1-3 (60 Hz frames 1000/1250/1500 vs 240 Hz 4000/5000/6000) |
| Front end, screen transitions | ~4× slow: title→main menu and every menu step take 4× the real time, so at the same instant the 240 Hz run is one screen behind; the race starts ~2 s later and that offset then stays constant | `sheet1` rows 2-4, `sheet2`, `sheet3` row 3 (clock 00:00:03 vs 00:00:01) |
| Race clock, course % | right: agree with 60 Hz up to the start offset (22 % both at the last row, 55 MPH both) | `sheet3`-`sheet6` |
| Rider physics, speed | right: speeds and progress match (55 MPH both; drag/friction follow the step) | `sheet4`-`sheet5` |
| HUD and effects | not separable yet: the front-end offset puts the two runs at different points of the course; re-check after the front end is fixed | — |

**Fixed by the first T1/T2/T3 waves** (`tools/tick_ab.py 240`,
`/tmp/ssx3-tick-ab-240-t2/sheet*.png`):

| System | Before | Now |
| --- | --- | --- |
| Title idle timeout (`cFEStateTitle_Update`, 1801 update) and pre-fade wait (`D_004A17C0`, 300 update) | attract loop 4× fast, menus out of sync | both are wall-clock durations (`tick::ticks_from_frames60`, `tick::FRAME_COUNTS`): title and every menu screen are in lockstep at matched real time (`sheet0`-`sheet2`) |
| Race clock, course %, speed | agree up to the start offset | still agree; course % now tracks the clock at both rates (13/14, 15/16, 18/18, 21/21 % at clocks 25/23, 30/32, 34/35, 38/40 s, `sheet5`) |
| Timed events (`Rider_SetTimedEvent`), finish-time estimate, trick-HUD slews, board-press/rail slews, last-partial-tick air turn | `seconds * 60` and `1/30` steps per tick | scaled to the rate; 60 Hz unchanged |
| Board-wake and spray effects: anim blend, alpha smoothing, level rise, strength decay | per-tick factors | `60/rate` / `k^(60/rate)`; 60 Hz unchanged |

**Still wrong at 240 Hz** (next T3 work, in this order):

| System | What is wrong | Evidence |
| --- | --- | --- |
| Front-end title/attract particles | the title snow flurry runs at the tick rate | `sheet0` rows 1-3 |

**Converted since** (measured on the 240 Hz sheets): the trick-history and
boost-meter ramps with their ±step bands, the smoothed speed, heading, leg-IK
blend, the timer windows (180-frame event window, AI reset-path timers), the
camera FOV smoothing, the handplant fade counter and takeoff threshold, the
magnet/halo/texflip per-tick steps, the rider boost drain, the animation
time-scale slew, the crouch/brake slew fractions, and the front-end
refresh/poll/retry/fade/credits timers.

### Measured after the T3 waves (all three rates)

`python3 tools/tick_ab.py HZ` for 240, 120 and 144 (`/tmp/ssx3-tick-final-*`):

| rate | menu/title flow | race clock offset | course % | speed |
| --- | --- | --- | --- | --- |
| 120 | in lockstep (same screen at the same instant) | ~1 s (0:02 vs 0:01 at the start), then constant | tracks within 1 % | 55 vs 55 MPH |
| 144 | in lockstep | ~1 s, constant | tracks within 1 % | 55 vs 50 MPH (the 144 Hz run is airborne there) |
| 240 | in lockstep | ~2 s, constant (now 0, see below) | tracks within 1-2 % (4/6, 7/8, 8/10, 11/12, 13/14, 21/21 %) | 53/55, 47/55, 53/55 MPH |

Re-measured after the porting follow-up (`/tmp/ssx3-tick-port-120`,
`/tmp/ssx3-tick-port-240`): unchanged — 120 Hz clock 0:02 vs 0:01, course 1/3 %
at the start and 13/14, 15/16, 18/18, 21/21 % at 240 Hz, 55 MPH both. The ports
did not change the replay (the gate is identical) and the two conversions
(vibration timers, UV scroll) do not run in the race replay.

The remaining start offset is the load/intro (scripted) timeline, see
"Left for a design decision". The score shown in the HUD differs, but the two
runs land different tricks (85 Rail vs 50/50 Rail) because a different step is
a different simulation; it is not a timing quantity.

### T2 on functions ported after the inventory (2026-11)

59 inventory functions were ported in waves 206-212 after this pass. Their
`.lit4` 1/60, 1/30, 1/50 loads and app-manager reads already followed the
rate (the ports read the same memory); their register-built and `.sdata`
30.0/50.0/60.0/3600 sites were classified (`target/gate/tick2/brief.md`).
Converted, exact at 60, each with a 60/120/240 rate test:

- `DynamicEmitter_Setup`: the particle ring has `ceil(life * rate)` slots
  (one spawn per tick); at 240 Hz trails and wakes were cut to a quarter.
  The rings are rate/60 larger.
- `RiderBase_UpdateCheatCode`: the speed and steer blend shares (rider
  +0x314/+0x310) keep their share per 1/60 s.
- `Rider_HandleImpact`, `Rider_BounceOffWall`: the wall-impact (+0x3f0) and
  bounce (+0x3f4) accumulators that reset a stuck rider gain 60/rate per
  contact tick.
- `cBoardTrailFX_ShouldEmit`: the per-tick turn threshold (cos 0.999 per
  60 Hz tick) scales to the same turn per second; the restart cooldown is in
  60 Hz ticks.
- `SSXAudioSystem_RiderSay207D`: the 600-tick race-start wait for pass lines.
- `cOVStateHUD1P_Update`: the countdown's round-up of a started second and the
  last-10-s blink threshold.

The rest are distances, speeds, widths, a probability, a listener range,
display units or authored 30 fps data. Measured (`tick_ab.py 240`): no halt,
no allocation failure with the larger particle rings, race clock in step
(0:25/0:30/0:34/0:38 both). Course % now drifts at 240 Hz (13/13, 15/14,
13/17, 21/18 %: the 240 Hz run hits a tree at 0:25). The commit before this
pass (98291ba) gives the identical sheet, so the drift is older than these
conversions.

Bisected (240 Hz replay, frame 24000 is the tree): every commit up to
ce96a45 stays on the line; the first that hits the tree is #19 (96d5ea0,
four handling rate terms). #19's own four commits on its base (a7d81ab) stay
on the line, and so does #18 (4ad701a) alone: it is #18 and #19 together.
The two touch disjoint code (#18: rider bumps, countdown/freeride timers,
flag manager, power-up trail; #19: ground handling slews, lean braking, yaw
alignment), and #19's two `.lit4` entries (0x49b9e8, 0x49c0a8) are loaded only
by their own functions, so nothing is converted twice. The 240 Hz run tracks
60 Hz within 1 % up to 0:21 (4/5, 7/7, 8/9, 11/11 %), then takes a lower line
and hits a tree at 0:25: a small steering difference that compounds over the
replay (the input is the 60 Hz recording scaled), not a wrong conversion.
#19 names the remaining handling gap itself: the steering-dependent yaw term
is not converted.

Fixed: `RiderGroundState_Update`'s steering yaw (`f23 -= max(cos - 0.1, 0) ·
steer · curve(speed)` before `Rider_RotateAroundAxis` about the ground normal,
radians per tick) is scaled by 60/rate, and the velocity's per-tick turn into
the ground plane (0.4 of the normal component, `.lit4` 0x49c124, capped at -40
built in a register) keeps its share per 1/60 s; exact at 60, rate tests
`ground_steering_yaw_follows_the_rate` and
`ground_velocity_plane_share_follows_the_rate`. Measured (`tick_ab.py 240`):
no tree; course 13/13, 15/16, 21/22 % and 55/55 MPH at 0:38 (back to the
earlier 21/22 %). `tick_ab.py` takes `SSX3_AB_FRAMES` to judge a shorter
window, since one different line ends a long replay's comparison.

### Race countdown and script clock (done)

The constant race-clock offset (~1 s at 120, ~2 s at 240) was the start
countdown, not a script: `RaceStateCountdown_Enter` sets 180 frames at
`race+0x1c`, `RaceStateCountdown_Update` (0x113d48) took one per tick, so
"3, 2, 1, GO" took 0.75 s at 240 Hz. It now counts once per `rate / 60` ticks
of its own (`tick::frame60_due`). `GameStateCountdown_Update` (0x234c68,
override running the generated body) sounds a start light when the value is
a multiple of 60; above 60 Hz it runs only when the value changed
(`tick::value_changed`), so each light sounds once. Measured (`tick_ab.py
240`): race clock 0:01/0:01, 0:05/0:05, 0:42/0:42, course 2/2 %, 21/22 %.

The script VM's clock follows the rate too: `InSeq_InstanceUpdate`'s
per-tick `InSeq_InstanceTick` (`pos += speed`, channels advanced to `pos`)
runs with `speed · 60 / rate` (the instance's own speed restored after,
and kept on the host for a tick that unwinds), with a rate test. The race
replay does not show a scripted sequence, so this one is unit-tested only.

### Memory-card manager (done)

The boot "Checking for memory card" screen ended ~4.5 s early at 240 Hz. The
memory-card manager's states wait in 60 Hz frames (`+0x108`: 60, 90 or 120,
set by `MCManager_v01`; e.g. `MCManager_State02` polls the card every 90
frames), and `MCManager_Update` (0x23d618) ran once per tick. It now runs
once per `rate / 60` ticks of its own (`tick::frame60_due`, keyed by the
manager), with a rate test; the save and load messages wait as at 60 too.
Measured (race replay, 60 Hz frame F vs 240 Hz frame 4F): frames 190-430
now identical (were 175 mean abs diff); the screen leaves ~0.25 s early at
240 because boot loading creates the manager ~10 frames earlier (not this
timer).

### UI animation and screen scripts (done)

`UIAnim_Advance` (0x3974b0) and `UIScreen_RunThreadFrame` (0x39c978, now an
override that runs the generated body) take their next frame only when
`tick::frame60_due` says so: every call at 60; above 60, once per `rate / 60`
ticks *of that animation or thread*, and at once when it is new or was moved
(its frame differs from the one recorded after its last step). The clocks
live on the host (`tick.rs`, keyed by the guest address), so no guest
structure changes.

Each object keeps its own phase on purpose. A shared 60 Hz boundary
(`ui_frame_due`) delays a thread's first frame by up to `rate / 60 - 1`
ticks; tick-driven menu code then sets the description text before the
screen script has sized its box, and the text wraps at the stale width
(measured at 240 Hz: "Continue / to / peak / selection"). That, not the
skipped layout, is why the whole-screen gate (`1ea2b3b`) wrapped the text.

Measured (race replay, 60 Hz frame F vs 240 Hz frame 4F, mean absolute
difference): the screen transitions after each button press went from 45-105
to 0-12; the description text wraps as at 60. Remaining differences are the
loading/race start.

`UIAnim_Apply` (0x3975e0) and `UIScreen_Update` (0x39d778) are ported, and
the in-between values live inside the `UIAnim_Apply` port: on the ticks
between steps each channel is set between its frame and the next one by the
stepping clock's phase (`tick::frame60_phase`, 0 at or below 60, where the
original runs untouched). Mode 0 blends along the timeline thread of the
screen whose `UIScreen_Update` is running, other modes along the
animation's own clock. Only one frame at a time: a held or stopped timeline
keeps its frame's values, parameter 12 keeps its integer steps, and no blend
spans a wrap, a jump or a multi-frame step. In the browser build an update
cut off by a VBlank unwind is finished by the generated body, and its
timeline widgets keep their frame's values for the rest of that tick.
Measured (race replay input at 120 Hz, the 90 frames after each scripted
button press, 320x240 captures): a menu frame changes on 1772 of 1800 ticks,
1418 before.

### T4: per-tick updates with no 1/60 marker (done)

The T1 scan only finds loads of 1/60. Code that moves a value by another
constant once per tick (`x += 0.015`, `v *= 0.98`, `x += (t - x) * 0.1`,
`frames++` against a frame threshold) carries no marker. The start gate's
launch progress (`RiderGateSub_UpdateLaunch`, `+= 0.015` per tick) handed
control back mid-air at 240 Hz, and a held stick then flipped the rider into a
crash. `tools/scan_tick_patterns.py` finds stores of a value computed from the
same field plus a constant (and integer `+= n`); with a menu and a race call
profile, 416 candidates in functions that run at least every other frame.
Classified in `docs/plans/tick/t4-a..e.tsv` (e: the readers of the AI frame
counter); about 85 were real. Fixed:

- Single-site `.lit4` constants: `tick::PER_TICK` rewrites them for the rate
  like the 1/60 entries (step `k*60/rate`, factor `k^(60/rate)`, taken
  share `1-(1-k)^(60/rate)`, affine decay): boost drain (4x fast at 240 Hz),
  target-speed blend, impact decays, ground wobble, tweak layer, spin/flip
  lean, rumble, wipeout meter, wind push, the HUD's pulse/blink/fade/timer
  steps.
- Hand-written conversions: chase camera smoothing (target height, camera
  height, ground FOV, follow distance and its boost fall, pitch), anger glow
  ramp and pulse counters, board wake blends, air streamer ring/fade/scroll,
  flag waves, lens snow, menu input debounce and repeat, race music fade-in,
  lightning flash/thunder/strike chance, game-mode deadlines (seconds *
  rate).
- Ported and converted: `GameCamera_AvoidCollision` (lift decay),
  `ChaseCameraAlgorithm_ApplyJumpCurves` (takeoff countdown in 60 Hz frames,
  landing decay; two bugs of the old uninstalled port fixed),
  `cSpeedBoostStreamerFX_Update`, `cSplashManager_Update`, the crowd flashes
  (`CrowdMan2d_Update`/`SpawnSprites`), speech event contexts, `DangerMan_Update`,
  `ComputerActorRider_ThinkSpin`, `ScriptList_Update` (entry and skip waits),
  `ScriptEngine_Update` (skip delay), `GMHandler0_v06` and the
  `GMHandler0/4/6/7_Reset` deadlines. `tick::countdowns60` and
  `tick::frame60_due` hold integer countdowns to 60 Hz frames.

The AI frame counter's readers (t4-e) are converted too: the bump and
knock-down cooldowns (`Rider_CheckRiderCollisions`), the AI's gate start and
steering jitter (`ComputerActorRider_ThinkGate`, ported), the attack cooldown
(`FindAttackTarget`, ported), the once-per-second path reselect
(`Rider_UpdateRaceProgress`/`UpdateAIPathProgress`), the 10 s idle look
cooldown (`Rider_UpdateIdleLookAnim`, ported), the landing speed factor from
air time and the "left the ground long ago" stamp (`RiderGroundState_Enter`/
`Exit`, ported), and the time-trial medal times (`GMHandler4_OnRiderFinished`,
ported). Left in ticks: `FocusMan_Update`'s 20-frame rescan limit (only CPU)
and `AI_UpdateRaceTimeLimit` (online only). The scan covers code that ran in
the two profiles only.

### T5: the whole game (done)

The T4 scan used a menu and a race profile. T5 profiled all 33 scenarios of
`tools/scenarios.py` (every single event, Conquer The Mountain transport,
free-ride, lodge, collectibles, a fresh career, random input) with the
overrides off, extended the scanner with constants passed to stepping helpers
(CALLSTEP) and random chances rolled per tick (CHANCE), and classified every
remaining candidate, also in code that ran in no scenario (other camera views,
replays, online, unvisited screens): `docs/plans/tick/t5-a..h.tsv`, about
1300 sites. Converted (exact at 60, gate and browser form identical):

- `tick::PER_TICK`: the finish-line coast, the reset to the path, the
  character select/equip zoom and pitch, the event-select fade, the load and
  boot screen fades and timer, the pause indicator blink, roller damping, the
  manual and Matrix orbit cameras, the pause map's icon pulse.
- Hand-written: the chase camera helpers' handplant, rail pull-back and rail
  align smoothing (all five chase views), the finish-screen delay, boost
  zone windows, AI trick picking once per 60 Hz frame.
- Ported and converted: the character equip preview camera, input and preview
  delay, character select input, the confirm popup's grow-in, the post-race
  orbit camera, the Gravitude avalanche playback, the reset overlay and race
  restart waits, lens splash drops, crystals and deep-powder build-up, rolling
  objects, debounce nodes, fences (wobble and the wave along them), replay
  step-repeat, the 2D crowd animation, the progressive-scan confirm window,
  the network-config delay, and `FocusMan_Update` (3 rescans a second).
- The lead in a heat that counts towards harder races in the career (`GMHandler1_OnRiderFinished`):
  10, 5 and 3 seconds, which the original compares in ticks.

Left in ticks on purpose: the online-only timers (connection, ping, peer
timeouts, `AI_UpdateRaceTimeLimit`): the port has no network play, and a
lockstep session would need both peers at one rate anyway.

### Left for a design decision (not converted)

| Where | What | Why it needs a decision |
| --- | --- | --- |
| `ChaseCamController_Update` (0x161bb8) blend weights | `w += rate` per update | Classified per caller in `docs/plans/tick/chasecam-callers.tsv`; the two raw per-tick rates are converted at their callers. What remains is `ChaseCamController_SetAlgorithm` (0x15d078), still generated: the node rate is written inside it, so its end-to-end rate test needs that port. Mission/script rates are authored data and stay. |
| `tick::ui_frame_due` (credits scroll) under catch-up | the gate reads the VSync counter, so several updates queued per VSync advance one 60 Hz frame (average correct, jitter ≤ 1 frame) | Only affects a host slower than the game rate; the 60 Hz path is always true and unchanged. |



## Inventory

`python3 tools/scan_framerate.py --tsv docs/plans/tick-rate-functions.tsv`
lists every function with a rate constant: unit, whether hand-written, the
instruction addresses (`sites`) and, for loads, the `.lit4` entry each loads
(`pool`: `site=entry`). Current result:

| Kind | Functions | Hand-written | State |
| --- | --- | --- | --- |
| `1/60` loads (193 entries) | 129 (with `60.0`/`3600`) | 41 | follow the rate; T1 classified all 193 |
| `60.0` (27 sites, 24 built in registers), `3600` (17) | in the above | | T2: the ported ones classified (all non-timing except `Rider_SetTimedEvent`, `Rider_EstimateFinishTime`); the generated ones need a port first |
| `1/30`, `30.0` (mostly 30 fps animation data) | 35 | 8 | T2: the ported ones are authored 30 fps data or per-tick slews (converted) |
| `1/50`, `50.0` (mostly not timing) | 15 | 6 | T2: the ported ones are distances/angles, not time |
| App manager rate or step reads | 29 | 14 | follow the rate |

Not found by the scan (T3):

- frame counting: 32 calls of `AI_GetFrameCounter` (e.g. `Rider_BeginFrame`
  gathers overlaps every third frame), integer timers counted in ticks,
  thresholds in frames, scripter and camera-script durations in frames;
- per-tick factors without the step: `v *= k`, `x += (t - x) * a`, `+= c`;
- random chances per tick.

### T1: the 193 `1/60` entries, classified

Four workers read every load site (hand-written port or `generated/ee`, plus
the C++ reference) and wrote one row per entry to `docs/plans/tick/t1-{a,b,c,d}.tsv`
(`entry site function class reason`). Result: **187 STEP, 6 NOT_A_STEP, 2
UNSURE**. Every entry is loaded by exactly one function, so the split is a
per-site decision.

The six `NOT_A_STEP` entries are script/animation data converted with the
fixed 60 Hz authoring unit, now listed in `tick::NOT_A_STEP`:

| entries | use |
| --- | --- |
| `0x49b860`, `0x49b868` | `Rider_ApplyScriptTrack`: script track time/start frame → seconds for `AnimController_SampleAnimPose` / `PlayAnimDirect` |
| `0x49e8ec`, `0x49e8f0` | `ScriptList_Start`: keyframe counts → the transition duration |
| `0x49e8f4`, `0x49e8f8` | `ScriptList_StartTransition`: script shorts → transition start/duration |

Why they stay `1/60`: the transition manager advances its fade by
`1.0 / rate` per tick (`cTransitionMan_Update`, 0x2e46c8) and compares it with
the duration, so the duration is a wall-clock time; the script timeline is
data authored at a fixed 60 frames/s (T3 makes the script engine advance
`N/60` frames per tick, which keeps the authoring unit fixed).

Two entries are `UNSURE` and stay STEP (they behave the same either way): a
DSock channel virtual getter that returns `1/60` with no resolvable caller
(`0x49e694`), and a `DebugMenu_ctor` store to a write-only global
(`0x49d5d0`).

T1 also found one constant the scan misses: `0x49bf24` holds `59.999996`
(the reciprocal of the `1/60` bits) in `RiderAirState_Update`, alongside the
`1/60` guard at `0x49bf20`; it is a T2 item (the air-turn fraction's
fallback), not a `.lit4` step.


## Conversion rules (exact at 60)

1. Read the rate from `crate::tick` only (`rate`, `dt`,
   `ticks_from_frames60`). No second copy, no `1.0 / 60.0` literal.
2. At 60 the converted code must give the original bits, so the existing
   differential test against the generated body still passes unchanged:
   - a step already loaded from `.lit4`: nothing to do (it follows);
   - `x * 60.0` meaning "per second → per tick": `x * dt * 60` is not exact;
     write `if tick::rate(c) == 60 { original } else { converted }`;
   - frames: thresholds `t >= F` → `t >= tick::ticks_from_frames60(c, F)`
     (exact at 60); `n % 3` load spreading stays in ticks (not timing);
   - per-tick decay `v *= k` → on the non-60 branch `v *= k.powf(60.0 / r)`;
     smoothing `x += (t - x) * a` → `a' = 1 - (1 - a).powf(60.0 / r)`;
   - per-tick increments without a step (`+= c`) → `+= c * 60 / r` on the
     non-60 branch.
3. A function that is still generated is first ported (the normal porting
   loop, exact to the generated body), then converted.
4. Each converted function gets a rate test next to its differential test:
   from the same state, run it `r/60` times at rate r (`set_for_test`, its
   `.lit4` entries at `step_bits(r)`) and once at 60, and compare the
   timing-relevant outputs (exact for counters, a tolerance for floats).

## Verification

- At 60 Hz: the differential tests (`SSX3_DIFF_STRICT=args`) and the race
  gate, unchanged.
- At N Hz: the rate tests per function, and `python3 tools/tick_ab.py 120`
  (two headless runs, side-by-side sheets): race clock and course % agree,
  nothing visibly fast or slow.

## Work order (by what a player notices)

1. T1: classify the 193 `1/60` entries (no code; `NOT_A_STEP` entries).
2. T2: `60.0`, `3600`, `1/30`, `30.0`, `1/50`, `50.0`: classify, convert the
   rate-related ones.
3. T3, by system: race and HUD timers, rider (states, animation, boost),
   camera, AI riders (`ai/ai`, `ai/computer`, air predictor), effects (board
   wake/trail/spark, particles, effect links), front end and scripter, sound
   cues.
