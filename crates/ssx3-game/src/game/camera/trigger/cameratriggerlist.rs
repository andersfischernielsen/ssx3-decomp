//! `src/camera/trigger/cameratriggerlist.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0016_c228,
    camera_trigger_man_parse,
    "CameraTriggerMan_Parse",
)];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// CameraTriggerMan_Destroy.

// ---------------------------------------------------------------------------
// Camera trigger file loading.

/// `int CameraTriggerMan_Parse(self, void** cursor)` (0x16c228): reads the
/// camera trigger list from a stream. Resets the header, reads the version
/// cookie (`self + 0xc`; anything but 7 resets it to 7 and returns 3), reads
/// the header (count at +4; a non-zero status is returned as is), allocates
/// the `count * 4` array (stored at `self + 0`) and for each trigger allocates
/// 0x24 bytes (`{kind 4, type 3}`, fields cleared), reads it with
/// `ReadTrigger` and adds it with `AddTrigger`. A failing read frees the
/// trigger with `CameraTrigger_dtor(t, 3)` (when allocated) and returns its
/// status. Returns 0 and sets `self + 0xc = 7` on success. Frame 0x80 (s0-s5).
pub fn camera_trigger_man_parse(c: &mut Cpu) {
    const RESET_HEADER: Callee = Callee {
        addr: 0x0016_c390,
        f: ee::s02::f_0016c390,
    };
    const READ_VERSION: Callee = Callee {
        addr: 0x0016_c3a8,
        f: ee::s02::f_0016c3a8,
    };
    const READ_HEADER: Callee = Callee {
        addr: 0x0016_c3d0,
        f: ee::s02::f_0016c3d0,
    };
    const READ_TRIGGER: Callee = Callee {
        addr: 0x0016_c428,
        f: ee::s02::f_0016c428,
    };
    const ADD_TRIGGER: Callee = Callee {
        addr: 0x0016_c120,
        f: ee::s02::f_0016c120,
    };
    const TRIGGER_DTOR: Callee = Callee {
        addr: 0x0016_c5a8,
        f: ee::s02::f_0016c5a8,
    };
    const COUNT: u32 = 0x4;
    const VERSION: u32 = 0xc;
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S1, 0x60);
        let cursor_slot = r32(c, SP);
        c.sw(cursor_slot, c.g[A1][0]);
        frame.save(c, S0, 0x70);
        frame.save(c, S2, 0x50);
        frame.save(c, S3, 0x40);
        frame.save(c, S4, 0x30);
        frame.save(c, S5, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S1][0] = c.g[A0][0];
        RESET_HEADER.call(c, 0x0016_c254)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[SP][0];
        READ_VERSION.call(c, 0x0016_c260)?;
        let this = r32(c, S1);
        c.g[V0][0] = c.lw(this.wrapping_add(VERSION));
        c.g[V1][0] = 7;
        let version_ok = c.g[V0][0] == c.g[V1][0];
        c.g[V0][0] = 3;
        // 'status: the epilogue after `lq s0`; 'tail: the `cycles += 1; lq s0`
        // exit every non-early path takes.
        'status: {
            'tail: {
                if !version_ok {
                    c.cycles += 2;
                    c.sw(this.wrapping_add(VERSION), c.g[V1][0]);
                    break 'tail;
                }
                c.cycles += 7;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = 7;
                READ_HEADER.call(c, 0x0016_c288)?;
                c.g[S0][0] = c.g[V0][0];
                let failed = c.g[S0][0] != 0;
                frame.restore(c, S0, 0x70);
                if failed {
                    break 'status;
                }
                // Trigger array: operator_new(count * 4).
                c.cycles += 11;
                c.g[A0][0] = c.lw(this.wrapping_add(COUNT));
                c.g[A1][0] = sx(0x46_0000u32.wrapping_sub(0x40c0));
                c.g[A2][0] = 0;
                c.g[A0][0] = sx(r32(c, A0) << 2);
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7e30, 0x0016_c2b0)?;
                c.g[S2][0] = 0;
                c.g[V1][0] = c.lw(this.wrapping_add(COUNT));
                let empty = (c.g[V1][0] as i64) <= 0;
                c.sw(this, c.g[V0][0]);
                'done: {
                    if empty {
                        break 'done;
                    }
                    c.cycles += 4;
                    c.g[S5][0] = 0x46_0000;
                    c.g[S4][0] = 4;
                    c.g[S3][0] = 3;
                    c.g[A0][0] = 0x24;
                    loop {
                        c.cycles += 18;
                        c.g[A1][0] = sx(r32(c, S5).wrapping_sub(0x40a8));
                        c.g[A2][0] = 0;
                        c.g[A3][0] = 0;
                        call_ptr(c, 0x0031_7d70, 0x0016_c2e0)?;
                        c.g[A2][0] = c.lw(this.wrapping_add(VERSION));
                        c.g[A0][0] = c.g[SP][0];
                        let slot = cursor_slot.wrapping_add(4);
                        c.sw(slot, c.g[V0][0]);
                        c.g[A1][0] = sx(slot);
                        let trig = r32(c, V0);
                        c.sw(trig.wrapping_add(0x1c), c.g[S4][0]);
                        c.sw(trig.wrapping_add(0x8), 0);
                        c.sw(trig.wrapping_add(0xc), 0);
                        c.sw(trig.wrapping_add(0x10), 0);
                        c.sw(trig, 0);
                        c.sw(trig.wrapping_add(0x4), c.g[S3][0]);
                        READ_TRIGGER.call(c, 0x0016_c30c)?;
                        c.g[S0][0] = c.g[V0][0];
                        c.g[A0][0] = c.lw(slot);
                        if c.g[S0][0] != 0 {
                            c.cycles += 2;
                            let none = c.g[A0][0] == 0;
                            c.g[V0][0] = c.g[S0][0];
                            if !none {
                                c.cycles += 4;
                                c.g[A1][0] = 3;
                                TRIGGER_DTOR.call(c, 0x0016_c328)?;
                                c.g[V0][0] = c.g[S0][0];
                            }
                            break 'tail;
                        }
                        c.cycles += 9;
                        c.g[A1][0] = c.lw(slot);
                        c.g[A2][0] = c.g[S2][0];
                        c.g[A0][0] = c.g[S1][0];
                        c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
                        ADD_TRIGGER.call(c, 0x0016_c344)?;
                        c.g[V1][0] = c.lw(this.wrapping_add(COUNT));
                        c.g[V1][0] = ((c.g[S2][0] as i64) < (c.g[V1][0] as i64)) as u64;
                        let more = c.g[V1][0] != 0;
                        c.g[A0][0] = 0x24;
                        if !more {
                            break 'done;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0016_c2d0);
                        }
                    }
                }
                c.cycles += 3;
                c.g[V1][0] = 7;
                c.g[V0][0] = 0;
                c.sw(this.wrapping_add(VERSION), c.g[V1][0]);
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x70);
        }
        c.cycles += 8;
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore(c, S5, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::ee;
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    // -----------------------------------------------------------------------
    // CameraTriggerMan_Destroy.

    use crate::difftest::fakes;
    pub(crate) use crate::game::ai::ai::tests::oc432_fake;
    pub(crate) use crate::game::ai::ai::tests::OC432_CTRL;
    pub(crate) use crate::game::ai::ai::tests::OC432_MAGIC;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    oc432_fake!(
        fake_delete,
        PREV_DELETE,
        ee::s10::f_00317e50__generated,
        0x0031_7e50
    );

    oc432_fake!(
        fake_trigger_reset_header,
        PREV_TRIGGER_RESET_HEADER,
        ee::s02::f_0016c390__generated,
        0x0016_c390
    );

    oc432_fake!(
        fake_trigger_read_header,
        PREV_TRIGGER_READ_HEADER,
        ee::s02::f_0016c3d0__generated,
        0x0016_c3d0,
        |c: &mut Cpu| {
            c.g[V0][0] = c.bus.read32(OC432_CTRL + 8) as u64;
        }
    );

    oc432_fake!(
        fake_trigger_add,
        PREV_TRIGGER_ADD,
        ee::s02::f_0016c120__generated,
        0x0016_c120
    );

    oc432_fake!(
        fake_operator_new_named,
        PREV_OPERATOR_NEW_NAMED,
        ee::s10::f_00317e30__generated,
        0x0031_7e30,
        |c: &mut Cpu| {
            c.g[V0][0] = (DATA + 0x6_0000) as u64;
        }
    );

    oc432_fake!(
        fake_mem_alloc_named,
        PREV_MEM_ALLOC_NAMED,
        ee::s10::f_00317d70__generated,
        0x0031_7d70,
        |c: &mut Cpu| {
            if c.bus.read32(OC432_CTRL + 0x18) != 0 {
                c.g[V0][0] = 0;
            }
        }
    );

    oc432_fake!(
        fake_read_u32_2,
        PREV_READ_U32_2,
        ee::s09::f_002d2558__generated,
        0x002d_2558
    );

    oc432_fake!(
        fake_read_sphere_trigger,
        PREV_READ_SPHERE_TRIGGER,
        ee::s02::f_00172e18__generated,
        0x0017_2e18,
        |c: &mut Cpu| {
            c.g[V0][0] = c.bus.read32(OC432_CTRL + 0x10) as u64;
        }
    );

    oc432_fake!(
        fake_read_action,
        PREV_READ_ACTION,
        ee::s02::f_001712b0__generated,
        0x0017_12b0,
        |c: &mut Cpu| {
            c.g[V0][0] = c.bus.read32(OC432_CTRL + 0x14) as u64;
        }
    );

    pub(crate) fn camera_trigger_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            fake_delete,
            &PREV_DELETE,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C390),
            fake_trigger_reset_header,
            &PREV_TRIGGER_RESET_HEADER,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C3D0),
            fake_trigger_read_header,
            &PREV_TRIGGER_READ_HEADER,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C120),
            fake_trigger_add,
            &PREV_TRIGGER_ADD,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            fake_operator_new_named,
            &PREV_OPERATOR_NEW_NAMED,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            fake_mem_alloc_named,
            &PREV_MEM_ALLOC_NAMED,
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D2558),
            fake_read_u32_2,
            &PREV_READ_U32_2,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_00172E18),
            fake_read_sphere_trigger,
            &PREV_READ_SPHERE_TRIGGER,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_001712B0),
            fake_read_action,
            &PREV_READ_ACTION,
        );
    }

    /// `CameraTriggerMan_Parse`: the stream readers, allocator, header
    /// reset/read and AddTrigger are fakes; ReadTrigger and ReadVersion run
    /// real on top of them (version 7 or not, header status 0 or not, 0..3
    /// triggers, allocation that fails, sphere/action reads that fail).
    #[test]
    fn camera_trigger_man_parse_matches() {
        camera_trigger_install_fakes();
        fakes::covered(
            ee::s02::f_0016c228__generated,
            camera_trigger_man_parse,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x16c228, 14);
                let this = DATA + 0x5_0000;
                c.bus.write32(OC432_CTRL, OC432_MAGIC);
                c.bus
                    .write32(OC432_CTRL + 8, if r.next_u32() % 4 == 0 { 5 } else { 0 });
                c.bus
                    .write32(OC432_CTRL + 0x10, (r.next_u32() % 5 != 0) as u32);
                c.bus
                    .write32(OC432_CTRL + 0x14, (r.next_u32() % 5 != 0) as u32);
                c.bus
                    .write32(OC432_CTRL + 0x18, (r.next_u32() % 6 == 0) as u32);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (DATA + 0x5_8000) as u64;
                c.bus.write32(this + 0x4, r.next_u32() % 4);
                c.bus
                    .write32(this + 0xc, if r.next_u32() % 5 == 0 { 3 } else { 7 });
            },
        );
    }
}
