# VU0 writer brief (#410)

Typed functions still compute through the VU0 model: macro ops (`c.vu0().madd(...)`), moves
between EE and VU0 registers (`c.lqc2`, `c.sqc2`, `c.qmtc2`, `c.qmfc2`, `c.cfc2`, `c.ctc2`),
and values passed from helper to helper in VF registers. Every macro op runs the VU's per-op
bookkeeping (pipeline, FMAC latency, flags). This pass makes the arithmetic plain `VuF32` math
and leaves the VU0 model only as storage for the values a later reader may see.

Read `docs/porting/native-brief.md` first (writer rules, boundary tests); this brief adds the
rules of this pass. The inventory is `python3 tools/vu0_sites.py` (`--tsv` for one row per
function); your list is a slice of it: every function of your files that still uses VU0 through
the machine.

## The rules

1. **Arithmetic is `VuF32` math in the old order** (`ssx3_game_base::ps2f`): `+`, `-`, `*`,
   `VuF32::madd`/`msub` (one MADD/MSUB: product rounded, then the sum; this is what
   `madd`/`madda`/`msub`/`msuba` with ACC do), `VuF32::div`/`sqrt`/`rsqrt` (the Q value),
   `add4`/`sub4`/`mul4`/`madd4`/`msub4` on lanes, `combine_rows` (a matrix times a vector, as
   `mula`/`madda`/`madda`/`madd`). The VU rounds every operation, so keep each operation the old
   body did, in its order: `a * b + c` as two ops is not one MADD. Broadcasts (`Src::Bc(r, X)`)
   are the lane repeated; `Src::Q` is the Q value you computed. `opmula`/`opmsub` (the cross
   product) are `ACC.xyz = fs.yzx * ft.zxy`, then `fd.xyz = ACC.xyz - fs.zxy * ft.yzx` (one
   MSUB per lane); `max`/`mini`, `abs`, `ftoi`/`itof`, `clipw`: read the VU's own code
   (`crates/ssx3-vu/src/vu/mod.rs`, `fast.rs`) and write the same lane rule as a small function
   in your file. Lanes a masked op (`dest`) leaves alone keep their old value.
2. **Values stay in Rust.** A value one helper leaves in a VF register for the next becomes a
   return value or an argument (`Vec4`, `[VuF32; 4]`, `VuF32`). Helpers that only move values in
   and out of VF registers (`set_vec`, `vector`, `vu_add`, ...) become pure functions on values,
   or are deleted. `c.lqc2(r, addr)` is a load (`Addr(addr & !0xf).read_vec4(c)`: the low four
   address bits are ignored), `c.sqc2(r, addr)` a store of the value; `qmfc2`/`qmtc2`/`cfc2`/`ctc2` move a
   value between a Rust variable and a GPR: keep the GPR write only where the old body leaves
   it for a reader (the boundary test says so).
3. **Write the residue the old body leaves in VU0.** The VU0 context savers copy VF, ACC and Q
   to guest RAM, so the replay gate sees them (the boundary tests of `difftest::fakes` compare
   calls, the end and RAM, not VU0; a test that snapshots VU0 into RAM does). After the arithmetic,
   write the final value of every VF register the old body wrote (only the lanes it wrote) with
   `ps2f::vu0_scratch::set_vf(c, reg, dest, v)`, ACC with `set_acc`, Q with `set_q`, an integer
   register (VI1..VI15, R, I) with `set_vi`. Write each register once, with its final value;
   when the function calls out between VU ops (`gcall`, a typed callee that reads VU0, a
   context saver), the registers also hold what the old body left there at that call. A
   register the function reads but did not write (an input a caller left) is read with
   `vu0_scratch::vf(c, reg)` / `acc(c)` / `vi(c, reg)`. The MAC, status and clip flags (16..18)
   are not reproduced (the test compares them softly; their only readers are the context
   savers): say so in the report.
4. **VU0 data memory** (`0x1100_4000`, what `sqi`/`lqi`/`sq`/`lq` with a VI address reach) is
   guest memory on the bus: `lqi`/`sqi` become a read or write of `0x1100_4000 + 16 * vi` (the
   address in quadwords, wrapped to VU0's 4 KiB), and the final VI pointer is residue
   (`set_vi`).
5. **Hardware control stays hardware.** Writes that act on the machine (FBRST, CMSAR0/1 and
   `vcallms`, VPU-STAT, TPC; in `libdev`, `sceDevVu0*`/`sceDevVu1*`) keep their effect: call
   them on `c.bus.plat` (`read_ctrl`/`write_ctrl`/`vcallms`) directly, not through `c.vu0()`, and
   say in the report which callers reach them.
6. **Do not change anything else.** Calls, RAM writes, results and GPR outputs stay. The
   existing boundary tests must pass unchanged; a function without one gets one
   (`difftest::fakes::boundary`), and its recorded outcomes (`vectors.bin`) must not change.
   Where the residue is more than a copy of loaded values, a plain `#[test]` of the old macro
   sequence on the VU0 model against the `VuF32` code and its residue (VF, ACC, Q over edge and
   random values) covers it without the oracle.

After your pass, `python3 tools/vu0_sites.py --crate <yours>` lists none of your functions:
no `c.vu0()`, no `lqc2`/`sqc2`/`qmtc2`/`qmfc2`/`cfc2`/`ctc2` in non-test code of your files.

## Report

Per function: rewritten or left (and why); the registers it writes as residue (VF, lanes, ACC,
Q, VI); the inputs it reads from VU0; the flags not reproduced; anything uncertain.
