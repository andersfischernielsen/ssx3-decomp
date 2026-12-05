//! `src/scripter/bxscriptengine.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
pub(crate) use crate::game::fe::feasyncfile::at_2;
pub(crate) use crate::game::main::ssxapp::oc429_at;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Instrument-sequence instances.

// ---------------------------------------------------------------------------
// Script engine: registration table.

// ---------------------------------------------------------------------------
// Script engine: process records.

// ---------------------------------------------------------------------------
// Script objects.

// ---------------------------------------------------------------------------
// Script bindings.

// ---------------------------------------------------------------------------
// Transitions, memory and pads.

// ---------------------------------------------------------------------------
// Script engine listeners.

/// `void ScriptObj_dtor(ScriptObj* self, int flags)` (0x283228): release the
/// script object (unregister it when its registration word is 0 or -1) and
/// optionally free it.
pub fn script_obj_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = 0x4825_58;
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        Addr(at_2(c, S0, 0xc)).sw(c, c.g[V0][0]);
        c.g[V1][0] = Addr(at_2(c, S0, 4)).lw(c);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
        c.g[V1][0] = (c.g[V1][0] < 0x2u64) as u64;
        let t = c.g[V1][0] != 0;
        c.g[S1][0] = c.g[A1][0];
        if !t {
            c.cycles += 4;
            call_ptr(c, 0x0028_32d8, 0x0028_3264)?;
            c.g[V0][0] = u64::MAX;
            Addr(at_2(c, S0, 4)).sw(c, c.g[V0][0]);
        }
        c.cycles += 3;
        c.g[V0][0] = c.g[S1][0] & 1;
        if c.g[V0][0] != 0 {
            c.cycles += 3;
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x0031_7e50, 0x0028_3280)?;
        }
        frame.restore(c, S0, 0x20);
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Script camera binding.

// ---------------------------------------------- ScriptEngine_UpdateProcesses

/// `int ScriptEngine_KillProcess(ScriptEngine* self, int id)` (0x282540):
/// tear down script process `id` (always returns 6). Nothing for a missing
/// or inactive process; otherwise by process type (jump table at
/// `0x481f90`): type 1 releases its table entry through vtable `+0x40`
/// unless the entry is set, types 3..5 stop the process' sequence
/// (`StopProcessSeq`), others nothing; then `vtbl +0x60(id, proc->+0xc)`, its
/// sequence object (`InSeq_InstanceSetUserData(obj, 0)`, `InSeq_FreeSequence`),
/// the table refcount (`vtbl +0x48` when it drops to 0), mark the slot type 7
/// and `ClearProcess`. Resume entries go to the generated `__entries`.
pub fn script_engine_kill_process(c: &mut Cpu) {
    if c.pc != 0x0028_2540 {
        return script_engine_kill_process_resume(c);
    }
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S1, 0x20);
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0);
        c.g[S2][0] = c.g[A1][0];
        call_ptr(c, 0x0028_2cb0, 0x0028_2560)?; // ScriptEngine_GetProcess
        c.g[S0][0] = c.g[V0][0];
        let missing = c.g[S0][0] == 0;
        c.g[V0][0] = 6;
        'done: {
            if missing {
                break 'done;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw(oc429_at(c.g[S0][0], 0x20));
            let inactive = c.g[V0][0] == 0;
            c.g[V0][0] = 6;
            if inactive {
                break 'done;
            }
            'release: {
                'by_type: {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(oc429_at(c.g[S0][0], 0x4));
                    c.g[V0][0] = (c.g[V1][0] < 7) as u64;
                    let bad_type = c.g[V0][0] == 0;
                    c.sh(oc429_at(c.g[S0][0], 0x10), 0);
                    if bad_type {
                        break 'by_type;
                    }
                    'stop_seq: {
                        c.cycles += 7;
                        c.g[V0][0] = 0x48_0000;
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                        c.g[V0][0] = sx(oc429_at(c.g[V0][0], 0x1f90));
                        c.g[V1][0] = sx(oc429_at(c.g[V1][0], c.g[V0][0] as u32));
                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                        let target = c.g[A0][0] as u32;
                        match target {
                            // Type 1: release the table entry unless it is set.
                            0x0028_25a4 => {
                                c.cycles += 7;
                                c.g[A1][0] = c.lw(oc429_at(c.g[S0][0], 0x14));
                                c.g[V0][0] = c.lw(oc429_at(c.g[S1][0], 0x2b0));
                                c.g[V1][0] = sx((c.g[A1][0] as u32) << 3);
                                c.g[V0][0] = sx(oc429_at(c.g[V0][0], c.g[V1][0] as u32));
                                c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                let set = c.g[A0][0] != 0;
                                c.g[V0][0] = c.lw(oc429_at(c.g[S1][0], 0x2a8));
                                if set {
                                    break 'release;
                                }
                                c.cycles += 6;
                                c.g[A0][0] = c.lh(oc429_at(c.g[V0][0], 0x40));
                                c.g[V1][0] = c.lw(oc429_at(c.g[V0][0], 0x44));
                                let method = c.g[V1][0] as u32;
                                c.g[A0][0] = sx(oc429_at(c.g[S1][0], c.g[A0][0] as u32));
                                call_ptr(c, method, 0x0028_25d0)?;
                                c.g[V0][0] = c.lw(oc429_at(c.g[S1][0], 0x2a8));
                                break 'release;
                            }
                            // Types 3, 4, 5: stop the process' sequence.
                            0x0028_25d8 => break 'stop_seq,
                            // Types 0, 2, 6: nothing.
                            0x0028_25e4 => break 'by_type,
                            _ => {
                                c.jump_out(target, 0x0028_2540, 0x0028_2698);
                                return Ok(());
                            }
                        }
                    }
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S2][0];
                    call_ptr(c, 0x0028_2338, 0x0028_25e4)?; // ScriptEngine_StopProcessSeq
                }
                c.cycles += 1;
                c.g[V0][0] = c.lw(oc429_at(c.g[S1][0], 0x2a8));
            }
            // vtbl +0x60: the process is going away.
            'seq: {
                c.cycles += 9;
                c.g[A1][0] = c.g[S2][0];
                c.g[A2][0] = c.lw(oc429_at(c.g[S0][0], 0xc));
                c.g[A0][0] = c.lh(oc429_at(c.g[V0][0], 0x60));
                c.g[V1][0] = c.lw(oc429_at(c.g[V0][0], 0x64));
                let method = c.g[V1][0] as u32;
                c.g[A0][0] = sx(oc429_at(c.g[S1][0], c.g[A0][0] as u32));
                call_ptr(c, method, 0x0028_2600)?;
                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                if c.g[A0][0] == 0 {
                    c.g[A0][0] = c.lw(oc429_at(c.g[S0][0], 0x8));
                    break 'seq;
                }
                c.cycles += 7;
                c.g[A1][0] = 0;
                call_ptr(c, 0x0027_4c10, 0x0028_2614)?; // InSeq_InstanceSetUserData
                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                c.g[A0][0] = c.lw(oc429_at(c.g[S1][0], 0x2b8));
                c.g[A1][0] = c.lw(c.g[V1][0] as u32);
                call_ptr(c, 0x0027_29a8, 0x0028_2624)?; // InSeq_FreeSequence
                c.g[A0][0] = c.lw(oc429_at(c.g[S0][0], 0x8));
            }
            'mark: {
                'unref: {
                    c.cycles += 2;
                    let no_entry = (c.g[A0][0] as i64) < 0;
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 3);
                    if no_entry {
                        break 'unref;
                    }
                    c.cycles += 8;
                    c.g[V0][0] = c.lw(oc429_at(c.g[S1][0], 0x2b0));
                    c.g[V0][0] = sx(oc429_at(c.g[V0][0], c.g[A0][0] as u32));
                    c.g[V1][0] = c.lhu(oc429_at(c.g[V0][0], 0x4));
                    c.g[V1][0] = sx(oc429_at(c.g[V1][0], 0u32.wrapping_sub(1)));
                    c.sh(oc429_at(c.g[V0][0], 0x4), c.g[V1][0]);
                    c.g[V1][0] &= 0xffff;
                    let still_used = c.g[V1][0] != 0;
                    c.g[V0][0] = 7;
                    if still_used {
                        break 'mark;
                    }
                    c.cycles += 6;
                    c.g[V0][0] = c.lw(oc429_at(c.g[S1][0], 0x2a8));
                    c.g[A1][0] = c.lw(oc429_at(c.g[S0][0], 0x8));
                    c.g[A0][0] = c.lh(oc429_at(c.g[V0][0], 0x48));
                    c.g[V1][0] = c.lw(oc429_at(c.g[V0][0], 0x4c));
                    let method = c.g[V1][0] as u32;
                    c.g[A0][0] = sx(oc429_at(c.g[S1][0], c.g[A0][0] as u32));
                    call_ptr(c, method, 0x0028_2668)?;
                }
                c.cycles += 1;
                c.g[V0][0] = 7;
            }
            c.cycles += 5;
            c.g[A0][0] = c.g[S1][0];
            c.sw(oc429_at(c.g[S0][0], 0x4), c.g[V0][0]);
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x0028_2c88, 0x0028_267c)?; // ScriptEngine_ClearProcess
            c.g[V0][0] = 6;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `script_engine_kill_process` (converted from the `entries` body): any entry
/// other than 0x00282540, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_engine_kill_process_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00282540 => {
                    c.cycles += 11;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[RA][0] = sx(0x00282560);
                    c.g[S2][0] = c.g[A1][0];
                    Callee {
                        addr: 0x00282cb0,
                        f: ee::s07::ScriptEngine_GetProcess,
                    }
                    .call(c, 0x00282560)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x00282680;
                        continue;
                    }
                    pc = 0x0028256c;
                    continue;
                }
                0x0028256c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x20));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x00282680;
                        continue;
                    }
                    pc = 0x00282578;
                    continue;
                }
                0x00282578 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.sh((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    if t {
                        pc = 0x002825e4;
                        continue;
                    }
                    pc = 0x00282588;
                    continue;
                }
                0x00282588 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1f90));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x002825a4 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2b0));
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 3);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[A0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2a8));
                    if t {
                        pc = 0x002825e8;
                        continue;
                    }
                    pc = 0x002825c0;
                    continue;
                }
                0x002825c0 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x002825d0);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x002825d0)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2a8));
                    if t {
                        pc = 0x002825e8;
                        continue;
                    }
                    pc = 0x002825d8;
                    continue;
                }
                0x002825d8 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002825e4);
                    c.g[A1][0] = c.g[S2][0];
                    Callee {
                        addr: 0x00282338,
                        f: ee::s07::ScriptEngine_StopProcessSeq,
                    }
                    .call(c, 0x002825e4)?;
                    pc = 0x002825e4;
                    continue;
                }
                0x002825e4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2a8));
                    pc = 0x002825e8;
                    continue;
                }
                0x002825e8 => {
                    c.cycles += 9;
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x60));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x64));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00282600);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00282600)?;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);

                    if c.g[A0][0] == 0u64 {
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x00282628;
                        continue;
                    }
                    pc = 0x0028260c;
                    continue;
                }
                0x0028260c => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x00282614);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x00274c10,
                        f: ee::s07::InSeq_InstanceSetUserData,
                    }
                    .call(c, 0x00282614)?;
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2b8));
                    c.g[RA][0] = sx(0x00282624);
                    c.g[A1][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x002729a8,
                        f: ee::s07::InSeq_FreeSequence,
                    }
                    .call(c, 0x00282624)?;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    pc = 0x00282628;
                    continue;
                }
                0x00282628 => {
                    c.cycles += 2;
                    let t = (c.g[A0][0] as i64) < 0;
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 3);
                    if t {
                        pc = 0x00282668;
                        continue;
                    }
                    pc = 0x00282630;
                    continue;
                }
                0x00282630 => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2b0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    c.sh((c.g[V0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                    c.g[V1][0] = c.g[V1][0] & 0xffff;
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x7;
                    if t {
                        pc = 0x0028266c;
                        continue;
                    }
                    pc = 0x00282650;
                    continue;
                }
                0x00282650 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2a8));
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00282668);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00282668)?;
                    pc = 0x00282668;
                    continue;
                }
                0x00282668 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x7;
                    pc = 0x0028266c;
                    continue;
                }
                0x0028266c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S1][0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0028267c);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00282c88,
                        f: ee::s07::ScriptEngine_ClearProcess,
                    }
                    .call(c, 0x0028267c)?;
                    c.g[V0][0] = 0x6;
                    pc = 0x00282680;
                    continue;
                }
                0x00282680 => {
                    c.cycles += 6;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00282540, 0x00282698);
                    return Ok(());
                }
            }
        }
    });
}

/// `ScriptCamBinding.state` (+0xc): 9 once unbound.
pub(crate) const OC436_BINDING_STATE: u32 = 0xc;

/// `void ScriptCamBinding_Unbind(ScriptCamBinding* b)` (0x283180):
/// `ScriptBinding_Unbind(b)`, then state (+0xc) = 9.
pub fn oc436_script_cam_binding_unbind(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, 0x0028_3000, 0x0028_3194)?;
        c.g[V0][0] = 9;
        frame.restore_ra(c, 0);
        c.sw(
            (c.g[S0][0] as u32).wrapping_add(OC436_BINDING_STATE),
            c.g[V0][0],
        );
        frame.restore(c, S0, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `ScriptEngine_FindCommandHandler` (0x00282a80): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn script_engine_find_command_handler(c: &mut Cpu) {
    if c.pc != 0x00282a80 {
        return script_engine_find_command_handler_resume(c);
    }
    guest(c, |c| {
        c.cycles += 21;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x100));
        c.g[A3][0] = 0x1e;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.g[S2][0] = 0u64;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[S3][0] = c.g[A1][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[S4][0] = 0u64;
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[S6][0] = c.g[A2][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[RA][0]);
        c.g[A2][0] = c.g[SP][0];
        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
        c.g[RA][0] = sx(0x00282ac8);
        c.g[A1][0] = c.lw(c.g[V0][0] as u32);
        Callee {
            addr: 0x0027d578,
            f: ee::s07::ScriptEngine_CollectFreeBindings,
        }
        .call(c, 0x00282ac8)?;
        c.g[S5][0] = c.g[V0][0];
        c.g[S1][0] = c.g[SP][0];
        // walk the collected bindings until one's handler accepts the command
        loop {
            // loop test (0x00282adc)
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S5][0] as i64)) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[A1][0] = c.g[S3][0];
            if t {
                break;
            }
            // call the binding's handler (0x00282ae8)
            c.cycles += 9;
            c.g[S0][0] = c.lw(c.g[S1][0] as u32);
            c.g[A2][0] = c.g[S6][0];
            c.g[V1][0] = c.lw(c.g[S0][0] as u32);
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x00282b04);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x00282b04)?;
            let t = c.g[V0][0] == 0u64;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
            if !t {
                // accepted (0x00282b0c)
                c.cycles += 1;
                c.g[S4][0] = c.g[S0][0];
                break;
            }
            if back_edge_unwinds(c, 0x00282ad8) {
                return Ok(());
            }
            // next index (0x00282ad8)
            c.cycles += 1;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
        }
        // epilogue (0x00282b10)
        c.cycles += 11;
        c.g[V0][0] = c.g[S4][0];
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x80));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `script_engine_find_command_handler` (converted from the `generated` body): any entry
/// other than 0x00282a80, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_engine_find_command_handler_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00282a80 => {
                    c.cycles += 21;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x100));
                    c.g[A3][0] = 0x1e;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.g[S2][0] = 0u64;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[S3][0] = c.g[A1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[S4][0] = 0u64;
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.g[S6][0] = c.g[A2][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[RA][0]);
                    c.g[A2][0] = c.g[SP][0];
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x00282ac8);
                    c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                    Callee {
                        addr: 0x0027d578,
                        f: ee::s07::ScriptEngine_CollectFreeBindings,
                    }
                    .call(c, 0x00282ac8)?;
                    c.g[S5][0] = c.g[V0][0];
                    let t = true;
                    c.g[S1][0] = c.g[SP][0];
                    if t {
                        pc = 0x00282adc;
                        continue;
                    }
                    pc = 0x00282ad4;
                    continue;
                }
                0x00282ad4 => {
                    c.cycles += 1;
                    pc = 0x00282ad8;
                    continue;
                }
                0x00282ad8 => {
                    c.cycles += 1;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    pc = 0x00282adc;
                    continue;
                }
                0x00282adc => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S5][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S3][0];
                    if t {
                        pc = 0x00282b10;
                        continue;
                    }
                    pc = 0x00282ae8;
                    continue;
                }
                0x00282ae8 => {
                    c.cycles += 9;
                    c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A2][0] = c.g[S6][0];
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00282b04);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00282b04)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00282ad8) {
                            return Ok(());
                        }
                        pc = 0x00282ad8;
                        continue;
                    }
                    pc = 0x00282b0c;
                    continue;
                }
                0x00282b0c => {
                    c.cycles += 1;
                    c.g[S4][0] = c.g[S0][0];
                    pc = 0x00282b10;
                    continue;
                }
                0x00282b10 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.g[S4][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x80));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00282a80, 0x00282b3c);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {

    // ----------------------------------------------------------------- scripts

    // ------------------------------------------------------------------
    // Script / player / crowd.

    // ---------------------------------------------------------- script cam
}
