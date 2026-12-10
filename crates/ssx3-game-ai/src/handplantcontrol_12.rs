//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-12`): the destructors of the rider sub-states (`RiderBumpSub`,
//! `RiderNaturalAirSub`, `RiderSpinSub`, `RiderGateSub`, `RiderRailslideSub`, `RiderUberGrindSub`,
//! `RiderWipeoutSub`, `RiderFinishLineSub`).
//!
//! All eight are one gcc 2.9x destructor of an object with a virtual `cRider` base, differing in
//! the offset of the rider pointer, the class' vtable addresses and the `this` delta. The rider's
//! three vtable words (`+0x6e8`, `+0x6d0`, `+0x6c0`) are pointed at the class' own. As a base
//! subobject (flags zero) the script-object vtable (0x48 bytes) and the rider vtable (0xb0 bytes)
//! are copied into the destructor's frame (`sp+0` and `sp+0x50`), their `this` deltas (the
//! halfword at `+8` of each) adjusted by the subobject offset, and the rider's vtable words
//! pointed at the copies. The rider keeps pointers into that frame after the destructor returned
//! (a register-level reader may follow them), so the frame has the old size (0x130) and the same
//! offsets. Then flags bit 1 runs the base `cRider` destructor and bit 0 deletes `this`.
//!
//! Guest state stays in guest RAM at its address and layout; the callees are `gcall`s by address.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`/`s1`/`ra`, the stale
//! argument registers the callees do not read (`a2`/`a3` of the two calls), the leftover
//! temporaries, and event delivery inside the vtable copy loops. Kernel services: none.

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// `cRider::~cRider(rider, 0)` and `__builtin_delete(this)`.
const RIDER_DTOR: u32 = 0x0011_b978;
const DELETE: u32 = 0x0031_7e50;

/// The base the vtables are addressed from (`lui 0x46`).
const VT_BASE: u32 = 0x46_0000;
/// The script rider's vtable (shared by every class), `VT_BASE - 0x6470`.
const SCRIPT_RIDER_VT: u32 = 0x6470;
/// The rider's vtable words: the script object, the script rider and the rider itself.
const R_SCRIPT_OBJ_VT: u32 = 0x6e8;
const R_SCRIPT_RIDER_VT: u32 = 0x6d0;
const R_VT: u32 = 0x6c0;
/// The destructor's frame, and what is copied into it: the script-object vtable (0x48 bytes) at
/// `sp+0`, the rider vtable (0xb0 bytes) at `sp+0x50`; the `this` delta is the halfword at `+8`.
const FRAME: u32 = 0x130;
const SCRIPT_VT_SIZE: u32 = 0x48;
const RIDER_VT_COPY: u32 = 0x50;
const RIDER_VT_SIZE: u32 = 0xb0;
const VT_DELTA: u32 = 0x8;

/// What differs between the destructors: `VT_BASE - script_vt` is the script-object vtable (the
/// rider vtable is `0x48` above it in the data page, `VT_BASE - (script_vt - 0x48)`), `rider_ptr`
/// the offset of the rider pointer in `this`, and `rider_at` what is subtracted from the rider
/// pointer to find where the whole object starts.
struct Layout {
    script_vt: u32,
    rider_ptr: u32,
    rider_at: u32,
}

const BUMP: Layout = Layout {
    script_vt: 0x6e20,
    rider_ptr: 0,
    rider_at: 0x10,
};
const NATURAL_AIR: Layout = Layout {
    script_vt: 0x6f18,
    rider_ptr: 0x14,
    rider_at: 0x20,
};
const SPIN: Layout = Layout {
    script_vt: 0x7010,
    rider_ptr: 0x58,
    rider_at: 0x60,
};
const GATE: Layout = Layout {
    script_vt: 0x7108,
    rider_ptr: 0x14,
    rider_at: 0x20,
};
const RAILSLIDE: Layout = Layout {
    script_vt: 0x7200,
    rider_ptr: 0x8,
    rider_at: 0x10,
};
const UBER_GRIND: Layout = Layout {
    script_vt: 0x72f8,
    rider_ptr: 0x8,
    rider_at: 0x10,
};
const WIPEOUT: Layout = Layout {
    script_vt: 0x73f0,
    rider_ptr: 0x80,
    rider_at: 0x90,
};
const FINISH_LINE: Layout = Layout {
    script_vt: 0x74e8,
    rider_ptr: 0x4,
    rider_at: 0x10,
};

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a frame of `size` bytes below `sp` (the vtable copies the rider points at, at the
/// offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `void T_dtor(T* this, int flags)`: the rider's vtable words, the frame copies for a base
/// subobject (flags zero), the base `cRider` destructor (bit 1) and the delete (bit 0).
fn sub_dtor(c: &mut Cpu, this: u32, flags: u32, l: &Layout) -> R<()> {
    framed(c, FRAME, |c, buf| {
        let rider = rd32(c, this.wrapping_add(l.rider_ptr));
        let script_vt = VT_BASE.wrapping_sub(l.script_vt);
        let rider_vt = VT_BASE.wrapping_sub(l.script_vt - SCRIPT_VT_SIZE);
        wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), script_vt);
        wr32(
            c,
            rider.wrapping_add(R_SCRIPT_RIDER_VT),
            VT_BASE.wrapping_sub(SCRIPT_RIDER_VT),
        );
        wr32(c, rider.wrapping_add(R_VT), rider_vt);
        if flags == 0 {
            // A base subobject: where the whole object starts, from the rider's address.
            let delta = this.wrapping_sub(rider.wrapping_sub(l.rider_at));
            // The script-object vtable to sp, its delta adjusted; the rider points at the copy.
            for i in 0..SCRIPT_VT_SIZE / 4 {
                let w = rd32(c, script_vt.wrapping_add(4 * i));
                wr32(c, buf.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), buf);
            let d = c.lhu(script_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(buf.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
            // The rider vtable to sp+0x50, likewise.
            let copy = buf.wrapping_add(RIDER_VT_COPY);
            for i in 0..RIDER_VT_SIZE / 4 {
                let w = rd32(c, rider_vt.wrapping_add(4 * i));
                wr32(c, copy.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_VT), copy);
            let d = c.lhu(rider_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(copy.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
        }
        if flags & 2 != 0 {
            let rider = rd32(c, this.wrapping_add(l.rider_ptr));
            gcall(c, RIDER_DTOR, [rider, 0])?;
        }
        if flags & 1 != 0 {
            gcall(c, DELETE, [this])?;
        }
        Ok(())
    })
}

/// `void RiderBumpSub_dtor(this, flags)` (0x1419e8).
pub fn rider_bump_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &BUMP)
}

/// `void RiderNaturalAirSub_dtor(this, flags)` (0x141b48).
pub fn rider_natural_air_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &NATURAL_AIR)
}

/// `void RiderSpinSub_dtor(this, flags)` (0x141ca8).
pub fn rider_spin_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &SPIN)
}

/// `void RiderGateSub_dtor(this, flags)` (0x141e08).
pub fn rider_gate_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &GATE)
}

/// `void RiderRailslideSub_dtor(this, flags)` (0x141f68).
pub fn rider_railslide_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &RAILSLIDE)
}

/// `void RiderUberGrindSub_dtor(this, flags)` (0x1420c8).
pub fn rider_uber_grind_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &UBER_GRIND)
}

/// `void RiderWipeoutSub_dtor(this, flags)` (0x142228).
pub fn rider_wipeout_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &WIPEOUT)
}

/// `void RiderFinishLineSub_dtor(this, flags)` (0x1424d0).
pub fn rider_finish_line_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &FINISH_LINE)
}

// --- Register adapters. ------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! adapters {
    ($($adapter:ident $typed:ident;)*) => {
        $(
            fn $adapter(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let r = $typed(c, arg(c, 0), arg(c, 1));
                done_void(c, ra, r);
            }
        )*
    };
}

adapters! {
    a_bump rider_bump_sub_dtor;
    a_natural_air rider_natural_air_sub_dtor;
    a_spin rider_spin_sub_dtor;
    a_gate rider_gate_sub_dtor;
    a_railslide rider_railslide_sub_dtor;
    a_uber_grind rider_uber_grind_sub_dtor;
    a_wipeout rider_wipeout_sub_dtor;
    a_finish_line rider_finish_line_sub_dtor;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_19e8, a_bump, "RiderBumpSub_dtor"),
    (0x0014_1b48, a_natural_air, "RiderNaturalAirSub_dtor"),
    (0x0014_1ca8, a_spin, "RiderSpinSub_dtor"),
    (0x0014_1e08, a_gate, "RiderGateSub_dtor"),
    (0x0014_1f68, a_railslide, "RiderRailslideSub_dtor"),
    (0x0014_20c8, a_uber_grind, "RiderUberGrindSub_dtor"),
    (0x0014_2228, a_wipeout, "RiderWipeoutSub_dtor"),
    (0x0014_24d0, a_finish_line, "RiderFinishLineSub_dtor"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE_WORD: u32 = DATA + 0x6320;
    const MAGIC: u32 = 0x5e07_0032;

    /// The object and the rider windows.
    const THIS: u32 = DATA + 0x2_0000;
    const RIDER: u32 = DATA + 0x2_1000;

    const SEEDS: u32 = 400;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE_WORD) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE_WORD, MAGIC);
            }
        };
    }

    // Each fake answers from its arguments only (the oracle compares the target and `a0`-`a3` of
    // every call).
    gated_fakes! {
        fake_rider_dtor s00 OVERRIDE_0011B978 f_0011b978__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let h = fakes::mix(c.g[A0][0]) as u32;
            answer(c, h)
        };
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    /// The fixture: the object at a random 16-byte offset in its window with its rider pointer
    /// (at the layout's offset) at a random offset in the rider window, random vtable sources
    /// (the script-object 0x48 bytes and the rider 0xb0 bytes, so the delta halfwords and the
    /// copies are checked), a random stack, and the flags `seed % 8`: zero (the frame copies),
    /// 1, 2, 3 (the callees), and 4..7 (nothing but the vtable words, for 4 a flags word that is
    /// nonzero with neither low bit set).
    fn setup(c: &mut Cpu, seed: u32, pc: u32, l: &Layout) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        arm(c);
        c.pc = pc;
        let this = THIS + 0x10 * (r.next_u32() % 8);
        fill(c, &mut r, THIS, 0x100);
        fill(c, &mut r, RIDER, 0x800);
        fill(c, &mut r, VT_BASE - l.script_vt, 0x100);
        let rider = RIDER + 0x10 * (r.next_u32() % 16);
        c.bus.write32(this + l.rider_ptr, rider);
        c.g[A0][0] = sx(this);
        c.g[A1][0] = (seed % 8) as u64;
    }

    macro_rules! boundary_tests {
        ($($test:ident $adapter:ident $pc:literal $layout:ident $shard:ident $gen:ident;)*) => {
            $(
                #[test]
                fn $test() {
                    fn old(c: &mut Cpu) {
                        ssx3_ee::$shard::$gen(c);
                    }
                    fakes::boundary_mapped(
                        old,
                        $adapter,
                        SEEDS,
                        &|c, seed| setup(c, seed, $pc, &$layout),
                        fakes::kernel_map,
                        &[],
                    );
                }
            )*
        };
    }

    // Each destructor against its generated twin: flags zero (both vtable copies with their
    // delta halfwords, the rider's vtable words pointing into the 0x130 frame), 1 (delete), 2
    // (the rider destructor), 3 (both, in that order) and 4..7 (neither).
    boundary_tests! {
        rider_bump_sub_dtor_boundary a_bump 0x0014_19e8 BUMP s01 f_001419e8__generated;
        rider_natural_air_sub_dtor_boundary a_natural_air 0x0014_1b48 NATURAL_AIR s01 f_00141b48__generated;
        rider_spin_sub_dtor_boundary a_spin 0x0014_1ca8 SPIN s01 f_00141ca8__generated;
        rider_gate_sub_dtor_boundary a_gate 0x0014_1e08 GATE s01 f_00141e08__generated;
        rider_railslide_sub_dtor_boundary a_railslide 0x0014_1f68 RAILSLIDE s01 f_00141f68__generated;
        rider_uber_grind_sub_dtor_boundary a_uber_grind 0x0014_20c8 UBER_GRIND s01 f_001420c8__generated;
        rider_wipeout_sub_dtor_boundary a_wipeout 0x0014_2228 WIPEOUT s01 f_00142228__generated;
        rider_finish_line_sub_dtor_boundary a_finish_line 0x0014_24d0 FINISH_LINE s01 f_001424d0__generated;
    }
}
