# Options

Most options can be changed in the game with the settings overlay (F10): display rate,
field of view, aspect ratio, resolution, anisotropic filtering and fullscreen apply at once; renderer, sound,
pads and memory card, game files, intro movies and fast math after a restart. They are saved in
`saves/ssx3-settings.cfg` (next to the memory card in a standalone build)
as `SSX3_*` lines; an environment variable of the same name overrides the file. The
overlay's last rows are a debug group for the real-time lighting (views, sun, casters,
the bake; not saved): see "Real-time lighting: tuning and debugging" below.

All options are environment variables. A front end can also give them as its
settings (the window's settings file, the browser page's URL query, an app's
preferences; `docs/frontends.md`); the environment wins over those. The
defaults are the verified, exact configuration. The plain command above is
the recommended way to play.

**Everyday:**

| Variable | Effect |
| --- | --- |
| `SSX3_SKIP_MOVIES=1` | Skip the EA, THX and intro movies at boot. |
| `SSX3_SHORT_MEMCARD_SCREENS=0` | Keep the memory card check, load and save messages at their original length; by default they are shortened to about a quarter second each. The headless runner keeps them at their original length (scripted inputs assume it) unless set to `1`. |
| `SSX3_ISO=<path>` | Disc image location (default `./SSX 3 (USA).iso`). |
| `SSX3_MEMCARD=<path>` | Memory card file (default `saves/ssx3-mc0.ps2`, or the front end's save root; a standalone build without one uses the user's data folder, see `docs/frontends.md`). |
| `SSX3_LOG=<path>` | Where the windowed game keeps the console output of the latest run (default `ssx3.log` beside the memory card, emptied at each launch; a panic adds its backtrace). Started from a terminal on macOS or Linux, the output shows there too. |
| `SSX3_PACK=<path>` | Play from a data pack made by `cargo pack` instead of the disc image. |
| `SSX3_PAD2=1` | Plug in pad 2; a second controller drives it (Multi Play). |
| `SSX3_AUDIO=0` | No audio output (`1`: the default device, also in headless runs, which default to off; `pull`: the front end pulls the samples). See [Front ends](frontends.md#audio). |
| `SSX3_GAME_SPEAKERS=dts` | Debug aid: the speaker mode the game starts its sound with, whatever the saved option says (`mono`, `stereo`, `surround`, `dts`; the game's DTS mode is quad output). |
| `SSX3_SURROUND=5.1` | How the game's DTS speaker mode plays: unset, four speakers (quad); `5.1`, five speakers and the LFE; `headphones`, that 5.1 mix rendered binaurally to stereo; `native`, that 5.1 mix through the system's spatial audio (macOS: its spatial mixer; elsewhere plain 5.1 for the system's spatializer). The speaker menu's "5.1", "Headphones" and "Native Surround" entries keep it in the settings file; the memory card keeps DTS. |
| `SSX3_REAL_CLOCK=1` | Use the host clock for the PS2 clock's time of day and memory-card timestamps. Unset or exactly `0` keeps the fixed clock, so runs are reproducible. For compatibility, any other present value (including an empty environment value) enables the host clock. |
| `SSX3_RTC=<unix seconds>` | Pin the clock to a timestamp; a valid nonnegative integer overrides `SSX3_REAL_CLOCK`, including `0`. Invalid values fall back to the selected clock. |

**Straight into an event** (debugging, testing, benchmarks):

| Variable | Effect |
| --- | --- |
| `SSX3_EVENT=<code>[:<event>]` | Boot straight into an event: right after the boot load, the setup the menus would do is done through the game database and the race loads; the memory card check, the title and the front end never run (default profile), and the race card and the intro are pressed through, so the race runs at about frame 400 instead of ~4,600. Codes: `ARA1` Snow Jam, `BRA2` Metro City, `CRA3` Ruthless Ridge, `DRA4` Intimidator, `ERA5` Gravitude; `ASS1`/`DSS2`/`ESS3` slopestyle, `ABA1`/`CBA2`/`EBA3` big air, `BHP1`/`CHP2`/`EHP3` superpipe; `ABC1`/`DBC2`/`EBC3` backcountry (add `:<event>`, e.g. `ABC1:6`). `SSX3_EVENT=list` prints them all after the boot load (then boots normally). |
| `SSX3_RIDER=<name\|index>` | With `SSX3_EVENT`: the player's rider: `moby`, `kaori`, `allegra`, `mac`, `zoe`, `griff`, `elise`, `nate`, `psymon`, `viggo` (or the index 0..9). |

**Rendering.** By default the game's frames are drawn by the native renderer
(`crates/ssx3-gfx`, wgpu). The frame's DMA chains are not run through the emulated
VIF/VU1/GS at all, and the GS core is detached: menus, movies and loading screens come
through the native renderer too.

| Variable | Effect |
| --- | --- |
| `SSX3_RENDER=native` | The default, as above. |
| `SSX3_RENDER=emu` | The emulated GS only: the exact reference path (RAM-identical to the PS2 model). Needs a build with `--features vu1-microcode` (the VU1 programs and the emulated GS, feature `emu-gs`); the default build has no GS emulation. |
| (window size) | The native renderer draws at the window's pixel size and the game's 3D view is widened to the window's aspect (ultrawide included); the race HUD's corner elements slide to the window's edges (`SSX3_HUD_EDGE`, below), the rest of the HUD and the menus keep their 4:3 shape in the centre. |
| `SSX3_RENDER_SIZE=2560x1080` | A fixed output size instead (any size and aspect; headless too). |
| `SSX3_HUD_EDGE=16:9\|0\|<px>` | Where the race HUD's side elements sit in a window wider than 4:3 (F10 "HUD aspect"). Unset, at the window's edges, where they would be at 4:3. `16:9`: at the edges of a centred 16:9 box, for ultrawide screens. `0`: as authored, centred 4:3. Another number is a fixed slide from there in the HUD's 640-wide pixels. Unset and `16:9` also keep clear of a front end's safe area (a notch), and never go further in than `0`. Positions only, left and right; the race progress map and the pause menu are not moved. |
| `SSX3_FOV=1.2` | Field of view relative to the game's (here 20% wider). |
| `SSX3_ANISO=16` | Anisotropic filtering, 1 (off) to 16 (default), for textures with mipmaps (texture-pack replacements). |
| `SSX3_CATCHUP=0` | Turn off catch-up (window; settings "Keep speed when slow", on by default). The window always runs the game on the wall clock at the game rate, whatever the display's refresh rate (a 60 Hz display at a 120 Hz game rate gets two game updates per image). When the host itself is too slow, catch-up queues extra updates per image (at most 4) and keeps the audio device fed from the wall clock; off, the game slows down instead. Replays and headless runs never use it. |
| `SSX3_AA`, `SSX3_LOD_BIAS`, `SSX3_AO`, `SSX3_BLOOM`, `SSX3_SNOW` | Modern graphics options (F10, all off by default): see [`plans/modern-graphics.md`](plans/modern-graphics.md). `SSX3_GFX_SHOW=ao` shows the AO mask. |
| `SSX3_FAST_MATH=1` | Fast math (F10, off by default): the renderer's float math, and the speech decoder's filter (MicroTalk), in host `f32` instead of PS2-exact; same game, tiny visual and sound differences (snow glints). Off is byte-identical. |
| `SSX3_SHADOWS=1` | "Real-time lighting" (F10, experimental): the terrain, trails and snow spray lit by the renderer in linear light (a sun with shadows from the whole loaded world and tree cut-outs, a sky hemisphere, the world's lights and lamp glows, an exposure per course) instead of the game's baked layer, whose colour stays, blurred; see [`plans/shadow-maps.md`](plans/shadow-maps.md) and [`plans/terrain-lighting.md`](plans/terrain-lighting.md). Tuning and debug views: "Real-time lighting: tuning and debugging" below. |
| `SSX3_MENU_ASPECT=4:3`, `=dynamic` | How the 4:3 front end fills a wide window (F10 "Menu aspect"): `4:3` is Stock, shown whole at 4:3 with bars at the sides; unset (Fill, the default) crops it to fill the window (`SSX3_MENU_FILL_HEIGHT` tunes the crop); `dynamic` lays out supported menus across the window (Stock on other front-end screens). The course camera follows the window from the first rider shot, and Dynamic keeps the whole course in view while the pause menu opens. It replaces `SSX3_ASPECT`. |
| `SSX3_RENDER_SCALE=2` (up to 8) | N× internal resolution (native renderer; with `SSX3_RENDER=emu SSX3_RENDER_NATIVE=all`, the emulated GS's). |
| `SSX3_RENDER=shadow` | Both: the native renderer draws next to the emulated GS, which is shown (headless writes `frameNNNNN-gfx.png` too). |

In Dynamic mode the Press START title backdrop and its fade fill the window;
the logo and lettering keep their original proportions.

**Real-time lighting: tuning and debugging.** These apply with `SSX3_SHADOWS=1`
(except `SSX3_BAKED=no-sub|no-add|sub-only`, which apply either way). The first group
also changes while the game runs: the settings overlay (F10) has them as its last rows,
the debug group (blue labels below a rule). Those rows are not saved: the environment
variable sets the start value, the overlay changes it for this run.

| Variable (F10 row) | Values | Shows |
| --- | --- | --- |
| `SSX3_SHADOW_SHOW` ("Lighting view") | `factor`, `cascade`, `ndl`, `normals`, `sunlit`, `fit`, `stripcol`, `wp` | The receivers' shadow factor; their cascade; N·L; for the lighting fit (`tools/fit_lighting.py`) the lit terrain only: its normals (n·0.5+0.5), sun-lit amount, or both packed (`fit`); the board trails' vertex colour (×2); world-position bands (200 units) on every GPU draw. |
| `SSX3_GFX_SHOW` ("Buffer view") | `shadow-map`, `world`, `normal`, `light-uv`, `light-depth`, `ao` | Full-screen views of the shadow post pass: the shadow atlas, world position from depth (1000-unit bands), the depth normals, light-space UV, light depth against the map (red: in shadow, green: in front); `ao`: the AO mask (with "Ambient occlusion" on). `SSX3_SHADOW_CASCADE=0..3` picks the cascade (env only; the widest by default). |
| `SSX3_SUN` ("Sun direction") | `az,el` (degrees, z up) or `flare` | The sun towards azimuth/elevation instead of the game's key light (the meshes' SH light); `flare`: where the game draws the sun sprite. The overlay offers overhead (`90,85`), high (`0,45`) and four low (`…,15`) presets. |
| `SSX3_CASTERS` ("Shadow casters") | `patches`, `instances`, `shown`, `no-world`, `no-items`, `no-pass` (comma list) | The world's casters (read from game memory, the whole loaded course): only terrain patches, only instances (trees, buildings), only the sections the game shows; `no-world`: none of those (the game's on-screen draws cast instead); `no-items`: the game's draws (riders, meshes) do not cast; `no-pass`: no shadow pass at all. The older `SSX3_CASTERS_ONLY=patches\|instances` and `SSX3_CASTERS_SHOWN=1` still set the start value. |
| `SSX3_BAKED` ("Baked lighting") | `tint`, `baked`, `sub-only`, `no-sub`, `no-add` (comma list) | The game's baked terrain lighting: `tint` keeps its colour tints (the artists' zone tints), `baked` keeps the whole bake (the game's lighting, our shadows on the rest), `sub-only` draws only the subtractive (baked shade) layer, opaque; `no-sub` / `no-add` drop the subtractive / additive layer. |
| `SSX3_SHADOW_DEBUG` (no row) | comma list | All the switches above by their names (`no-world`, `no-items`, `no-pass`, `tint`, `baked`, `sub-only`, `no-sub`, `no-add`, `flare-sun`), plus `no-recv` (nothing but the terrain receives shadows), `no-strips` (no board trails and wakes), `no-pass2` (no terrain second pass), `game-shadows` (keep the game's rider shadows). These drawing switches add to the rows above. Logs (read once): `print` (sun, light, cascades per frame), `lightlog` (the game's live light), `recvlog` (the receivers), `items` (what casts), `gpustats`, `blend` (the terrain's blend states). |

Read once at start (environment only):

| Variable | Effect |
| --- | --- |
| `SSX3_SHADOW_RANGE` | The widest cascade's half width in world units (default 24000; four cascades, each 3× the last). |
| `SSX3_SHADOW_SIZE` | The shadow atlas' size in texels (512..8192, default 8192). |
| `SSX3_SHADOW_STRENGTH` | Shadow strength 0..1 (default 1). |
| `SSX3_SHADOW_TINT=r,g,b` | Full shadow's colour multiplier (default the cool shade of the game's baked shadows, `0.55,0.6,0.75`). |
| `SSX3_LIGHT="sun r,g,b;sky r,g,b;ground r,g,b"` | The terrain lighting's gains over the game's live light (parts given override the course's fit; `tools/fit_lighting.py` prints them). |
| `SSX3_CASTERS_DEBUG=1`, `SSX3_CASTERS_BOXES=<file>` | Log the caster set's changes and its largest instances; with both, write every instance's bounding box to the file. |

**Texture packs.** Textures can be dumped and replaced, e.g. with upscaled versions:

| Variable / folder | Effect |
| --- | --- |
| `SSX3_TEX_DUMP=1` | Write every texture the renderer decodes, once, as `textures/dump/<name>.png` (or `SSX3_TEX_DUMP=<dir>`). The name is a hash of what the texture decodes to, so it is the same in every run. |
| `textures/replace/<name>.png` | Used instead of that texture, at any size (keep the aspect ratio: 256×128 → 1024×512), with mipmaps generated at load. `SSX3_TEX_REPLACE=<dir>` reads another folder, `0` turns replacements off. |

`tools/upscale-textures.py` makes such a pack with AI upscaling (Real-ESRGAN with the
UltraSharp model, 4×; `--setup` downloads them into `textures/.tools`): it keeps tiling
textures seamless and upscales alpha separately. Replaced textures get mipmaps and
anisotropic filtering.

Alpha in the PNGs is the GS's doubled (255 = opaque). Render targets, the frame-feedback
passes and movie frames are not textures and are not dumped. `textures/` is ignored by git
(the dumps are game data).

**Native host implementations .** On by default; each has a switch back to the
emulated PS2 path for comparison:

| Variable | Effect |
| --- | --- |
| `SSX3_SND=iop` | The recompiled IOP sound driver instead of the native mixer (`ssx3-snd`). |
| `SSX3_NATIVE_FILES=0` | The emulated CD instead of reading game files through `std::fs` (from the ISO, or an extracted `DATA/` folder with `SSX3_DATA_DIR=<dir>`). |
| `SSX3_DATA_OVERLAY_DIR=<dir>` | Files served before the disc's (`<dir>/DATA/WORLDS/FOO.BIG` replaces or adds the disc's `DATA/WORLDS/FOO.BIG`, any case). Plugins add their own overlays after this one. |
| `SSX3_PLUGINS=0` | Plugins off (`docs/plugins.md`). A comma-separated list loads only those ids. |
| `SSX3_PLUGIN_DIR=<dir>` | A folder of plugin folders, searched before `plugins/` in the data folder. |
| `SSX3_DISC_DIR=<dir>` | Where plugins look for disc images (other games), before the folder of the SSX 3 image and the data folder. |
| `SSX3_IOP_SIO2=1` | The recompiled IOP controller and memory-card modules (SIO2MAN, PADMAN, MCMAN, MCSERV) on a modelled card, instead of the native padman server and memory card (`ssx3-mc`). |
| `SSX3_VU1=emu` | The translated VU1 microcode instead of the native Rust programs (only used outside native rendering). |
| `SSX3_TICK_HZ=120` | Game rate (settings: "Game rate"): the game updates N times a second, one image per update (no interpolation needed). Every 1/60 step the game loads follows the rate; per-tick code the conversion pass has not reached yet may still run fast. See [`plans/configurable-tick-rate.md`](plans/configurable-tick-rate.md). |
| `SSX3_CHARGES=1` | Count the cycles that register-level code charges as time, as before the clock moved only in the frame driver and the waits. Only with `--features ee-reference` (other builds ignore it). Set it when generated code runs the game (`--features ee-reference` with `SSX3_NO_OVERRIDES`, `SSX3_OVERRIDES`, `SSX3_SKIP_OVERRIDES` or `SSX3_SHADOW`) or when comparing with PCSX2: generated loops wait by charging, and halt without it. |
| `SSX3_SKIP_TYPED=<lo>-<hi>,...` | Debugging the typed rewrites: leave the typed game-area functions whose addresses fall in these hex ranges out, so the register-level bodies still in `ssx3-game` run instead (bisect a fault to one function). |
| `SSX3_GS=cpu` | With `SSX3_RENDER=emu`: software rasterizer instead of the GPU one (slow; for debugging). |
| `SSX3_RENDER_NATIVE=all` | With `SSX3_RENDER=emu`: the emulated GS draws with wgpu render pipelines instead of the compute GS. |

The fully emulated reference path is:

```sh
SSX3_RENDER=emu SSX3_SND=iop SSX3_NATIVE_FILES=0 target/game/ssx3
```

The native paths don't keep emulated timing byte-identical (native sound and the native
renderer's light queries shift how the game's threads interleave), so a scripted race
plays out a little differently than on the emulated path; each path is deterministic on its
own.

