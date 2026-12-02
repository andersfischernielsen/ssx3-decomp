# Review harness, module layout, runtime (history and status)

Executed in order (2026-10-22 onward):

1. **Scenario harness and review** ✅. Scripted headless scenarios (`tools/scenarios.py`,
   `scripts/scenarios.sh`; every event of the three peaks, Conquer The Mountain, the lodge, a new
   career, random menu input) compared with and without the hand-written ports. Run once; its
   findings (about 20 ports whose wrong value only reached scratch registers) are fixed. Further
   checks use the unit tests, `SSX3_DIFF_STRICT=args` (callee and arguments of every call) and
   `SSX3_SHADOW=addr,...` / `SSX3_SKIP_OVERRIDES=addr,...` / `tools/bisect_overrides.py` to find
   the port that makes a run differ.
2. **Module layout** ✅. The `ocN.rs` staging batches are merged into
   `crates/ssx3-game/src/game/<dir>/<unit>.rs`, laid out like the C++ decompilation's `src/` tree
   (`tools/reorg_modules.py`).
3. **Runtime**:
   - ✅ Guest threads: first coroutines, then removed. The game's threads are async jobs on one
     executor and its loops are typed (`single-loop.md`).
   - ✅ `Machine` shrunk to what the native race touches (GS privileged registers and CSR,
     scratchpad DMA, GIF/VIF1, timer 1, VU0 memory). The GS core (VRAM, rasterizers) is compiled
     only with `emu-gs`; the IPU model runs only with `SSX3_NATIVE_MPEG=0`.
   - 🟡 What remains PS2-shaped: `native-rendering.md` (N6), `roadmap.md` ("What is PS2-shaped
     today").
