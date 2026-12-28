//! `wscriptman` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-wscriptman-1`): `WScriptMan_FocusLeave` (0x0030_a460).
//!
//! The manager, world object, script controller and its vtable stay in guest RAM through the
//! named offsets below. A scripted controller that handles focus itself (slot 20) gets its
//! focus-leave slot (22); a passive controller (kind 6) gets nothing; otherwise the controller's
//! owner runs its focus-leave object script (script 3) if it has one, else the owner controller's
//! slot 35. Without a controller the object's own script 3 runs if present. The controller is
//! read afresh from `obj + 0x0c` after every call, and the slot-35 fallback uses the owner's
//! controller (`owner + 0x0c`), not the original object's, exactly as the generated body did.
//! Calls into register-level code stay whole-lane calls by address (`call_full`), with the whole
//! incoming `man`/`obj` forwarded where the old body forwards them. The void body leaves the
//! last callee's full 64-bit `v0` (or the sign-extended kind on the passive path); the core
//! returns it and the adapter installs it.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, the guest stack frame and saved
//! registers, and stale argument registers of callees that ignore them. Kernel services: none.
//! No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_instance, node_type};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// `WScriptMan_HasObjScript3` (`0x0030_a2e8`).
const WSCRIPT_HAS_OBJ_SCRIPT3: u32 = 0x0030_a2e8;
/// `WScriptMan_RunObjScript3` (`0x0030_a548`).
const WSCRIPT_RUN_OBJ_SCRIPT3: u32 = 0x0030_a548;

// --- Guest object layouts. ---------------------------------------------------------------------

/// The object's script controller (or 0).
const OBJ_CONTROLLER: u32 = 0x0c;

/// The controller's vtable, script kind (6: no focus scripts), owner object.
const CTL_VTABLE: u32 = 0x0c;
#[cfg(test)]
const CTL_KIND: u32 = 0x10;
#[cfg(test)]
const CTL_OWNER: u32 = 0x18;
const CTL_KIND_PASSIVE: u64 = 6;

/// Controller vtable slots (`{ i16 delta; i16; u32 fn }`): 20 "handles focus itself",
/// 22 "focus leave", 35 "default focus leave".
const SLOT_HANDLES_FOCUS: u32 = 20;
const SLOT_FOCUS_LEAVE: u32 = 22;
const SLOT_FOCUS_LEAVE_DEFAULT: u32 = 35;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register lanes (`a0`..`a3`, `t0`..`t3`) and return its whole
/// 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, lanes: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(lanes) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call vtable slot `slot` (8 bytes each) of the object whose vtable pointer is at
/// `obj + vtoff`; `lanes` are the incoming `a0`..`t3` with `a0` replaced by the adjusted
/// `this = obj + delta`.
fn vcall_full(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, lanes: [u64; 8]) -> R<u64> {
    let vtable = c.lw(obj.wrapping_add(vtoff)) as u32;
    let at = vtable.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let target = c.lw(at.wrapping_add(4)) as u32;
    let mut lanes = lanes;
    lanes[0] = sx(obj.wrapping_add(delta));
    call_full(c, target, lanes)
}

// --- WScriptMan_FocusLeave (0x30a460). ---------------------------------------------------------

/// `void WScriptMan_FocusLeave(WScriptMan* man, WorldObj* obj)` (0x30a460): the focus leaves
/// `obj`. Returns the live `v0` the old body left behind (the last callee's whole result, or the
/// sign-extended kind on the passive path).
pub fn wscript_man_focus_leave(c: &mut Cpu, man: u64, obj: u64) -> R<u64> {
    let obj_low = obj as u32;
    let ctl_full = c.lw(obj_low.wrapping_add(OBJ_CONTROLLER));
    let ctl = ctl_full as u32;
    if ctl == 0 {
        let has = call_full(c, WSCRIPT_HAS_OBJ_SCRIPT3, [man, obj, 0, 0, 0, 0, 0, 0])?;
        if has != 0 {
            return call_full(c, WSCRIPT_RUN_OBJ_SCRIPT3, [man, obj, 0, 0, 0, 0, 0, 0]);
        }
        return Ok(has);
    }

    let handles = vcall_full(
        c,
        ctl,
        CTL_VTABLE,
        SLOT_HANDLES_FOCUS,
        [0, ctl_full, 0, 0, 0, 0, 0, 0],
    )?;
    if handles != 0 {
        let ctl2_full = c.lw(obj_low.wrapping_add(OBJ_CONTROLLER));
        let ctl2 = ctl2_full as u32;
        return vcall_full(
            c,
            ctl2,
            CTL_VTABLE,
            SLOT_FOCUS_LEAVE,
            [0, obj, ctl2_full, 0, 0, 0, 0, 0],
        );
    }

    let ctl2_full = c.lw(obj_low.wrapping_add(OBJ_CONTROLLER));
    let ctl2 = ctl2_full as u32;
    let kind = node_type(c, ctl2) as i64 as u64;
    if kind == CTL_KIND_PASSIVE {
        return Ok(kind);
    }

    let owner_full = node_instance(c, ctl2) as i32 as i64 as u64;
    let owner = owner_full as u32;
    let has = call_full(
        c,
        WSCRIPT_HAS_OBJ_SCRIPT3,
        [man, owner_full, 0, 0, 0, 0, 0, 0],
    )?;
    if has != 0 {
        return call_full(
            c,
            WSCRIPT_RUN_OBJ_SCRIPT3,
            [man, owner_full, 0, 0, 0, 0, 0, 0],
        );
    }

    let owner_ctl_full = c.lw(owner.wrapping_add(OBJ_CONTROLLER));
    let owner_ctl = owner_ctl_full as u32;
    vcall_full(
        c,
        owner_ctl,
        CTL_VTABLE,
        SLOT_FOCUS_LEAVE_DEFAULT,
        [0, owner_ctl_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_wscript_man_focus_leave(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_focus_leave(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0030_a460,
    a_wscript_man_focus_leave,
    "WScriptMan_FocusLeave",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `wscriptman`).
    const GATE: u32 = DATA + 0x4b10;
    const MAGIC: u32 = 0x5e32_0042;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x0000;
    const RESULT_PC: u32 = FX + 0x0008;
    const ANS_HAS: u32 = FX + 0x0010;
    const ANS_RUN: u32 = FX + 0x0018;
    const ANS_V20: u32 = FX + 0x0020;
    const ANS_V22: u32 = FX + 0x0028;
    const ANS_V35: u32 = FX + 0x0030;
    const V20_MUTATE: u32 = FX + 0x0038;
    const NEW_CTL: u32 = FX + 0x003c;
    const UNWIND_MASK: u32 = FX + 0x0040;

    const MAN: u32 = FX + 0x0800;
    const OBJ: u32 = FX + 0x1000;
    const CTL: u32 = FX + 0x1100;
    const CTL2: u32 = FX + 0x1200;
    const OWNER_A: u32 = FX + 0x1300;
    const OWNER_B: u32 = FX + 0x1400;
    const OWNER_CTL_A: u32 = FX + 0x1500;
    const OWNER_CTL_B: u32 = FX + 0x1600;
    const VTABLE: u32 = FX + 0x1700;
    const VTABLE2: u32 = FX + 0x1900;
    const VTABLE_OWNER_A: u32 = FX + 0x1b00;
    const VTABLE_OWNER_B: u32 = FX + 0x1d00;

    /// Real functions whose override slots are gated fakes in this fixture (slots 20/22/35).
    const V20_TARGET: u32 = 0x0022_4df0;
    const V22_TARGET: u32 = 0x003a_6b78;
    const V35_TARGET: u32 = 0x0022_5b90;

    const UNWOUND_PC: u32 = 0xdead_0000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn slot(c: &mut Cpu, vt: u32, index: u32, delta: i16, target: u32) {
        let at = vt + 8 * index;
        put16(c, at, delta as u16);
        put32(c, at + 4, target);
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// A nonzero answer: low one, high-only, all-high, or random with the low word set. The
    /// high-only forms prove the old body checks the whole 64-bit `v0`.
    fn nonzero(seed: u32, r: &mut Rng) -> u64 {
        match (seed / 8) % 4 {
            0 => 1,
            1 => 1u64 << 32,
            2 => 0xffff_ffff_0000_0000,
            _ => rand64(r) | 1,
        }
    }

    fn high_word(seed: u32, k: u32) -> u64 {
        let v = match ((seed / 8) + k) % 4 {
            0 => 0u64,
            1 => 0xdead_beefu64,
            2 => 0xffff_ffffu64,
            _ => (0x8000_0000u32.wrapping_add(seed.wrapping_mul(0x9e37_79b9))) as u64,
        };
        v << 32
    }

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn finish(c: &mut Cpu, answer_at: u32, bit: u32) {
        let answer = c.bus.read64(answer_at);
        let unwind = c.bus.read32(UNWIND_MASK) & (1 << bit) != 0;
        c.g[V0][0] = answer;
        c.pc = if unwind {
            UNWOUND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_has(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_has), ssx3_ee::s10::f_0030a2e8__generated);
        }
        finish(c, ANS_HAS, 0);
    }

    fn fake_run(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_run), ssx3_ee::s10::f_0030a548__generated);
        }
        finish(c, ANS_RUN, 1);
    }

    fn fake_v20(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_v20), ssx3_ee::s05::f_00224df0__generated);
        }
        if c.bus.read32(V20_MUTATE) != 0 {
            let new_ctl = c.bus.read32(NEW_CTL);
            c.bus.write32(OBJ + OBJ_CONTROLLER, new_ctl);
        }
        finish(c, ANS_V20, 2);
    }

    fn fake_v22(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_v22), ssx3_ee::s13::f_003a6b78__generated);
        }
        finish(c, ANS_V22, 3);
    }

    fn fake_v35(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_v35), ssx3_ee::s05::f_00225b90__generated);
        }
        finish(c, ANS_V35, 4);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A2E8),
                fake_has,
                prev_cell(fake_has),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A548),
                fake_run,
                prev_cell(fake_run),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00224DF0),
                fake_v20,
                prev_cell(fake_v20),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6B78),
                fake_v22,
                prev_cell(fake_v22),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00225B90),
                fake_v35,
                prev_cell(fake_v35),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn record(c: &mut Cpu) {
        let v0 = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v0);
        c.bus.write64(RESULT_PC, pc);
    }

    fn old_body(c: &mut Cpu) {
        ssx3_ee::s10::f_0030a460__generated(c);
        record(c);
    }

    fn new_body(c: &mut Cpu) {
        a_wscript_man_focus_leave(c);
        record(c);
    }

    /// Controller, owner controllers and four vtables (distinct deltas, negative ones included;
    /// all slot targets are gated override-slot fakes).
    fn fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0030_a460, 0);
        arm(c);

        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);

        // Object fields; the controller slot is filled per mode below.
        put32(c, OBJ + 0x0, r.next_u32());
        put32(c, OBJ + 0x8, r.next_u32());
        put32(c, OBJ + 0x10, r.next_u32());
        put32(c, OBJ + OBJ_CONTROLLER, CTL);

        // Controllers, owners and their controllers.
        for (at, vt) in [(CTL, VTABLE), (CTL2, VTABLE2)] {
            put32(c, at + 0x8, r.next_u32());
            put32(c, at + CTL_VTABLE, vt);
            put32(c, at + 0x14, r.next_u32());
        }
        for (owner, owner_ctl, owner_vt) in [
            (OWNER_A, OWNER_CTL_A, VTABLE_OWNER_A),
            (OWNER_B, OWNER_CTL_B, VTABLE_OWNER_B),
        ] {
            put32(c, owner + 0x8, r.next_u32());
            put32(c, owner + OBJ_CONTROLLER, owner_ctl);
            put32(c, owner_ctl + 0x8, r.next_u32());
            put32(c, owner_ctl + CTL_VTABLE, owner_vt);
            put32(c, owner_ctl + CTL_KIND, r.next_u32());
            put32(c, owner_ctl + CTL_OWNER, r.next_u32());
        }
        put32(c, CTL + CTL_OWNER, OWNER_A);
        put32(c, CTL2 + CTL_OWNER, OWNER_B);

        slot(c, VTABLE, SLOT_HANDLES_FOCUS, 0x10, V20_TARGET);
        slot(c, VTABLE, SLOT_FOCUS_LEAVE, 0x20, V22_TARGET);
        slot(c, VTABLE, SLOT_FOCUS_LEAVE_DEFAULT, 0x60, V35_TARGET);
        slot(c, VTABLE2, SLOT_HANDLES_FOCUS, 0x18, V20_TARGET);
        slot(c, VTABLE2, SLOT_FOCUS_LEAVE, -0x28, V22_TARGET);
        slot(c, VTABLE2, SLOT_FOCUS_LEAVE_DEFAULT, 0x70, V35_TARGET);
        for (vt, delta) in [(VTABLE_OWNER_A, 0x40i16), (VTABLE_OWNER_B, -0x18)] {
            slot(c, vt, SLOT_HANDLES_FOCUS, 0x10, V20_TARGET);
            slot(c, vt, SLOT_FOCUS_LEAVE, 0x20, V22_TARGET);
            slot(c, vt, SLOT_FOCUS_LEAVE_DEFAULT, delta, V35_TARGET);
        }

        const OTHER_KINDS: [u16; 7] = [0, 1, 5, 7, 0x8000, 0xffff, 0xff06];
        let other = OTHER_KINDS[((seed / 8) as usize) % OTHER_KINDS.len()];
        let kind_word = |kind: u16, r: &mut Rng| (r.next_u32() & 0xffff_0000) | kind as u32;

        let mode = seed % 8;
        let phase = (seed / 8) % 8;
        let (has_zero, v20_nonzero, mutate, kind_ctl, kind_ctl2, has_ctl) = match mode {
            0 => (true, false, false, other, other, false),
            1 => (false, false, false, other, other, false),
            2 => (false, true, false, other, other, true),
            3 => (false, false, true, other, 6, true),
            4 => (false, false, false, other, other, true),
            5 => (true, false, false, other, other, true),
            6 => (false, true, true, other, other, true),
            _ => (true, false, true, 6, other, true),
        };
        put32(c, OBJ + OBJ_CONTROLLER, if has_ctl { CTL } else { 0 });
        put32(c, CTL + CTL_KIND, kind_word(kind_ctl, &mut r));
        put32(c, CTL2 + CTL_KIND, kind_word(kind_ctl2, &mut r));

        put32(c, V20_MUTATE, mutate as u32);
        put32(c, NEW_CTL, CTL2);
        let has_ans = if has_zero { 0 } else { nonzero(seed, &mut r) };
        c.bus.write64(ANS_HAS, has_ans);
        c.bus.write64(
            ANS_V20,
            if v20_nonzero {
                nonzero(seed, &mut r)
            } else {
                0
            },
        );
        c.bus.write64(ANS_V22, rand64(&mut r));
        c.bus.write64(ANS_RUN, rand64(&mut r));
        c.bus.write64(ANS_V35, rand64(&mut r));

        let unwind = match phase {
            1 => 1 << 0,
            2 => 1 << 1,
            3 => 1 << 2,
            4 => 1 << 3,
            5 => 1 << 4,
            7 => 0x1f,
            _ => 0,
        };
        put32(c, UNWIND_MASK, unwind);

        // Whole incoming pointer lanes: noncanonical high halves are forwarded to callees.
        let man = high_word(seed, 0) | MAN as u64;
        let obj = high_word(seed, 1) | OBJ as u64;
        c.g[A0][0] = man;
        c.g[A1][0] = obj;
        c.g[A2][0] = rand64(&mut r);
        c.g[A3][0] = rand64(&mut r);
    }

    /// Branches reached: no controller with `HasObjScript3` zero/nonzero (and its `RunObjScript3`
    /// call); controller whose slot 20 answers nonzero (slot 22 on the re-read controller) or
    /// zero; slot-20 mutation of `obj+0xc` before slot-22, the passive check (kind 6 vs other
    /// kinds including `0x8000`/`0xffff` and the re-read kind), the owner script present
    /// (`RunObjScript3`) and absent (slot 35 on the owner's controller); every callee early
    /// return on unwind (Has, Run, slots 20/22/35); whole-64-bit `v0` checks (high-only nonzero
    /// answers) and whole-lane forwarding of incoming `a0`/`a1`; live `v0` and return pc compared
    /// through `RESULT`/`RESULT_PC`. No branch is unreachable.
    #[test]
    fn wscript_man_focus_leave_boundary() {
        fakes::boundary(old_body, new_body, 256, &|c, seed| {
            c.pc = 0x0030_a460;
            fixture(c, seed)
        });
    }
}
