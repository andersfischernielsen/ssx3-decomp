//! `src/world/worldcache.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::sound::bankmonitor::add32;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_9258,
        c_world_cache_streamer_update,
        "cWorldCache_StreamerUpdate",
    ),
    (0x003a_7fc0, world_cache_load, "cWorldCache_Load"),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// World block pool

// ---------------------------------------------------------------------------
// World block pool / section allocator.

// ---------------------------------------------------------------------------
// World cache hulls.

// ---------------------------------------------------------------------------
// World cache.

// ---------------------------------------------------------------------------
// World memory manager and cache.

pub(crate) mod streamer {

    pub const CACHE: u32 = 0x0;

    pub const INFO: u32 = 0x4;

    pub const SECTIONS: u32 = 0x8;

    pub const ENTRIES: u32 = 0x14;

    pub const RESIDENT: u32 = 0x2e0;

    pub const FADING: u32 = 0x2e4;

    /// `info + 8`: number of sections.
    pub const INFO_COUNT: u32 = 0x8;

    pub const SECTION_SIZE: u64 = 0x58;

    pub const SECTION_ID: u32 = 0x18;

    pub const SECTION_TREE: u32 = 0x1c;

    /// The sky section name prefixes `"ASKY"`..`"ESKY"` (`.rodata`, 8 apart).
    pub const SKY_NAMES: u32 = 0x004a_47e8;

    /// The state jump table (seven entries) in `.rodata`.
    pub const STATE_TABLE: u32 = 0x0049_4ef0;
}

// ---------------------------------------------------------------------------
// cWorldCache_UpdateHullLRU (0x3a8668)
// ---------------------------------------------------------------------------

pub(crate) const STRNCMP: u32 = 0x0041_6b18;

pub(crate) const CREATE_SECTION_TABLE: Callee = Callee {
    addr: 0x003a_81a8,
    f: ee::s13::f_003a81a8,
};

pub(crate) const REQUEST_HULL: Callee = Callee {
    addr: 0x003a_8448,
    f: ee::s13::f_003a8448,
};

pub(crate) const SET_HULL_PINNED: Callee = Callee {
    addr: 0x003a_84f8,
    f: ee::s13::f_003a84f8,
};

pub(crate) const IS_HULL_RESIDENT: Callee = Callee {
    addr: 0x003a_8618,
    f: ee::s13::f_003a8618,
};

pub(crate) const IS_HULL_FREE: Callee = Callee {
    addr: 0x003a_8638,
    f: ee::s13::f_003a8638,
};

pub(crate) const ARE_NODE_HULLS_FREE: Callee = Callee {
    addr: 0x003a_95c0,
    f: ee::s13::f_003a95c0,
};

pub(crate) const FREE_SECTION_TABLE: Callee = Callee {
    addr: 0x003a_8230,
    f: ee::s13::f_003a8230,
};

pub(crate) const WORLD_RESET_LIGHTS: Callee = Callee {
    addr: 0x003a_d1a8,
    f: ee::s13::f_003ad1a8,
};

pub(crate) const EXPIRE_HULL: Callee = Callee {
    addr: 0x003a_84c8,
    f: ee::s13::f_003a84c8,
};

pub(crate) const RELEASE_NODE_HULLS: Callee = Callee {
    addr: 0x003a_9558,
    f: ee::s13::f_003a9558,
};

pub(crate) const STREAMER_UPDATE_VIEW: Callee = Callee {
    addr: 0x003a_9d60,
    f: ee::s13::f_003a9d60,
};

/// `void cWorldCache_StreamerUpdate(Streamer* self)` (0x3a9258): step every
/// section's streaming state machine once per frame, then update both views.
///
/// States: 0 idle; 1 load requested (create the section table, sky sections
/// with kind 0, others 2; request and pin its hull) -> 2; 2 loading (hull
/// resident: tell the app, vtable `+0x330`) -> 5; 3 unload requested (expire
/// the hull and the node tree's hulls) -> 4; 4 unloading (hull and all node
/// hulls free: free the table, reset lights) -> 0; 5 resident and 6 fading
/// are counted.
pub fn c_world_cache_streamer_update(c: &mut Cpu) {
    use streamer::*;
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S1, 0x50);
        frame.save(c, S0, 0x60);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x40);
        frame.save(c, S3, 0x30);
        frame.save(c, S4, 0x20);
        frame.save_ra(c, 0x10);
        let this = r32(c, S1);
        c.g[V0][0] = Addr(this + INFO).lw(c);
        frame.restore(c, S0, 0x60);
        if c.g[V0][0] != 0 {
            c.cycles += 5;
            Addr(this + RESIDENT).sw(c, 0);
            Addr(this + FADING).sw(c, 0);
            c.g[V0][0] = Addr(r32(c, V0) + INFO_COUNT).lw(c);
            c.g[S2][0] = 0;
            if c.g[V0][0] != 0 {
                c.cycles += 2;
                c.g[V1][0] = sx(this + ENTRIES);
                loop {
                    // Head 0x3a92a0: s3 = i * 8, s4 = entries, v1 = state.
                    c.cycles += 8;
                    c.g[V0][0] = sx(r32(c, S2) << 3);
                    c.g[S4][0] = c.g[V1][0];
                    c.g[S3][0] = c.g[V0][0];
                    c.g[V1][0] = add32(c.g[V1][0], c.g[V0][0]);
                    c.g[V1][0] = Addr(r32(c, V1)).lw(c);
                    let in_table = c.g[V1][0] < 7;
                    c.g[V0][0] = 0x49_0000;
                    let entry = add32(c.g[S4][0], c.g[S3][0]) as u32;
                    // v1 at the tail: the info pointer, or set by the case.
                    let mut tail_loads_info = true;
                    if in_table {
                        c.cycles += 6;
                        c.g[V1][0] = sx(r32(c, V1) << 2);
                        c.g[V0][0] = sx(STATE_TABLE);
                        c.g[V1][0] = add32(c.g[V1][0], c.g[V0][0]);
                        c.g[A0][0] = Addr(r32(c, V1)).lw(c);
                        match r32(c, A0) {
                            0x003a_92d8 => {
                                // 1: load requested.
                                c.cycles += 10;
                                c.g[V0][0] = 0x58;
                                c.g[A0][0] = Addr(this + SECTIONS).lw(c);
                                c.mult(0, S0, S2, V0);
                                let mut sky = false;
                                for k in 0..5u32 {
                                    if k == 0 {
                                        c.g[A1][0] = sx(SKY_NAMES);
                                    } else {
                                        c.cycles += 7;
                                        c.g[A0][0] = Addr(this + SECTIONS).lw(c);
                                        c.g[A1][0] = sx(SKY_NAMES + 8 * k);
                                    }
                                    c.g[A2][0] = 4;
                                    c.g[A0][0] = add32(c.g[A0][0], c.g[S0][0]);
                                    let ret = [
                                        0x003a_92f8,
                                        0x003a_9314,
                                        0x003a_9330,
                                        0x003a_934c,
                                        0x003a_9368,
                                    ][k as usize];
                                    call_ptr(c, STRNCMP, ret)?;
                                    if k < 4 {
                                        c.g[A1][0] = 0x4a_0000;
                                    }
                                    if c.g[V0][0] == 0 {
                                        sky = true;
                                        break;
                                    }
                                }
                                if sky {
                                    c.cycles += 6;
                                    c.g[A0][0] = Addr(this + CACHE).lw(c);
                                    c.g[A1][0] = c.g[S2][0];
                                    c.g[A2][0] = 0;
                                    CREATE_SECTION_TABLE.call(c, 0x003a_9380)?;
                                } else {
                                    c.g[A0][0] = Addr(this + CACHE).lw(c);
                                    c.cycles += 4;
                                    c.g[A1][0] = c.g[S2][0];
                                    c.g[A2][0] = 2;
                                    CREATE_SECTION_TABLE.call(c, 0x003a_9394)?;
                                }
                                c.g[S0][0] = SECTION_SIZE;
                                c.cycles += 17;
                                c.g[V1][0] = Addr(this + SECTIONS).lw(c);
                                c.mult(0, S0, S2, S0);
                                c.g[V0][0] = add32(c.g[S1][0], c.g[S3][0]);
                                c.lwc1(12, (c.g[V0][0] as u32).wrapping_add(0x18));
                                c.g[A0][0] = Addr(this + CACHE).lw(c);
                                c.g[V1][0] = add32(c.g[S0][0], c.g[V1][0]);
                                c.g[A1][0] = Addr(r32(c, V1) + SECTION_ID).lw(c);
                                REQUEST_HULL.call(c, 0x003a_93b8)?;
                                c.g[V0][0] = Addr(this + SECTIONS).lw(c);
                                c.g[A2][0] = 1;
                                c.g[A0][0] = Addr(this + CACHE).lw(c);
                                c.g[S0][0] = add32(c.g[S0][0], c.g[V0][0]);
                                c.g[A1][0] = Addr(r32(c, S0) + SECTION_ID).lw(c);
                                SET_HULL_PINNED.call(c, 0x003a_93d0)?;
                                c.g[V1][0] = sx(entry);
                                c.g[V0][0] = 2;
                                c.cycles += 1;
                                Addr(entry).sw(c, 2);
                            }
                            0x003a_93dc => {
                                // 2: loading.
                                c.cycles += 9;
                                c.g[V0][0] = 0x58;
                                c.g[V1][0] = Addr(this + SECTIONS).lw(c);
                                c.mult(0, V0, S2, V0);
                                c.g[A0][0] = Addr(this + CACHE).lw(c);
                                c.g[V0][0] = add32(c.g[V0][0], c.g[V1][0]);
                                c.g[A1][0] = Addr(r32(c, V0) + SECTION_ID).lw(c);
                                IS_HULL_RESIDENT.call(c, 0x003a_93f8)?;
                                let resident = c.g[V0][0] != 0;
                                c.g[V1][0] = sx(entry);
                                if resident {
                                    c.cycles += 11;
                                    c.g[V0][0] = 5;
                                    Addr(entry).sw(c, 5);
                                    c.g[A1][0] = c.g[S2][0];
                                    c.g[A2][0] =
                                        Addr((c.g[GP][0] as u32).wrapping_add(0x2a90)).lw(c);
                                    c.g[V0][0] = Addr(r32(c, A2) + 0x10d8).lw(c);
                                    c.g[A0][0] = Addr(r32(c, V0) + 0x330).lh(c);
                                    c.g[V1][0] = Addr(r32(c, V0) + 0x334).lw(c);
                                    let target = r32(c, V1);
                                    c.g[A0][0] = add32(c.g[A2][0], c.g[A0][0]);
                                    call_ptr(c, target, 0x003a_9424)?;
                                    c.g[V1][0] = Addr(this + INFO).lw(c);
                                    tail_loads_info = false;
                                }
                            }
                            0x003a_942c => {
                                // 4: unloading.
                                c.cycles += 9;
                                c.g[V1][0] = 0x58;
                                c.g[V0][0] = Addr(this + SECTIONS).lw(c);
                                c.mult(0, S0, S2, V1);
                                c.g[A0][0] = Addr(this + CACHE).lw(c);
                                c.g[V0][0] = add32(c.g[S0][0], c.g[V0][0]);
                                c.g[A1][0] = Addr(r32(c, V0) + SECTION_ID).lw(c);
                                IS_HULL_FREE.call(c, 0x003a_9448)?;
                                let free = c.g[V0][0] != 0;
                                c.g[V1][0] = 1;
                                if free {
                                    c.cycles += 10;
                                    c.g[V0][0] = Addr(this + SECTIONS).lw(c);
                                    let ok = sp(c);
                                    Addr(ok).sw(c, 1);
                                    c.g[A0][0] = c.g[S1][0];
                                    c.g[V0][0] = add32(c.g[S0][0], c.g[V0][0]);
                                    c.g[A2][0] = c.g[SP][0];
                                    c.g[A1][0] = Addr(r32(c, V0) + SECTION_TREE).lw(c);
                                    ARE_NODE_HULLS_FREE.call(c, 0x003a_946c)?;
                                    c.g[V0][0] = Addr(sp(c)).lw(c);
                                    let all_free = c.g[V0][0] != 0;
                                    c.g[V0][0] = sx(entry);
                                    if all_free {
                                        c.cycles += 8;
                                        c.g[A1][0] = c.g[S2][0];
                                        Addr(entry).sw(c, 0);
                                        c.g[A0][0] = Addr(this + CACHE).lw(c);
                                        FREE_SECTION_TABLE.call(c, 0x003a_9488)?;
                                        WORLD_RESET_LIGHTS.call(c, 0x003a_9490)?;
                                        c.g[V1][0] = Addr(this + INFO).lw(c);
                                        tail_loads_info = false;
                                    }
                                }
                            }
                            0x003a_9498 => {
                                // 5: resident.
                                c.cycles += 4;
                                c.g[V0][0] = add32(Addr(this + RESIDENT).lw(c), 1);
                                Addr(this + RESIDENT).sw(c, c.g[V0][0]);
                            }
                            0x003a_94a8 => {
                                // 6: fading (also counted as resident).
                                c.cycles += 7;
                                c.g[V0][0] = add32(Addr(this + RESIDENT).lw(c), 1);
                                c.g[V1][0] = add32(Addr(this + FADING).lw(c), 1);
                                Addr(this + RESIDENT).sw(c, c.g[V0][0]);
                                Addr(this + FADING).sw(c, c.g[V1][0]);
                            }
                            0x003a_94c4 => {
                                // 3: unload requested.
                                c.cycles += 14;
                                c.g[S0][0] = SECTION_SIZE;
                                c.g[V0][0] = Addr(this + SECTIONS).lw(c);
                                c.mult(0, S0, S2, S0);
                                c.g[A0][0] = Addr(this + CACHE).lw(c);
                                c.g[V0][0] = add32(c.g[S0][0], c.g[V0][0]);
                                c.g[A1][0] = Addr(r32(c, V0) + SECTION_ID).lw(c);
                                EXPIRE_HULL.call(c, 0x003a_94e0)?;
                                c.g[V0][0] = Addr(this + SECTIONS).lw(c);
                                c.g[A0][0] = c.g[S1][0];
                                c.g[S0][0] = add32(c.g[S0][0], c.g[V0][0]);
                                c.g[A1][0] = Addr(r32(c, S0) + SECTION_TREE).lw(c);
                                RELEASE_NODE_HULLS.call(c, 0x003a_94f4)?;
                                c.g[V1][0] = sx(entry);
                                c.g[V0][0] = 4;
                                c.cycles += 1;
                                Addr(entry).sw(c, 4);
                            }
                            0x003a_9500 => {
                                // 0: idle.
                            }
                            t => {
                                c.jump_out(t, 0x003a_9258, 0x003a_9558);
                                return Err(crate::call::Unwound);
                            }
                        }
                    }
                    if tail_loads_info {
                        c.cycles += 1;
                        c.g[V1][0] = Addr(this + INFO).lw(c);
                    }
                    // Tail 0x3a9504.
                    c.cycles += 5;
                    c.g[S2][0] = add32(c.g[S2][0], 1);
                    c.g[V0][0] = Addr(r32(c, V1) + INFO_COUNT).lw(c);
                    c.g[V0][0] = (c.g[S2][0] < c.g[V0][0]) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[V1][0] = sx(this + ENTRIES);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x003a_92a0);
                    }
                }
            }
            c.cycles += 2;
            c.g[S0][0] = 0;
            c.g[A1][0] = 0;
            loop {
                c.cycles += 6;
                c.g[A0][0] = c.g[S1][0];
                STREAMER_UPDATE_VIEW.call(c, 0x003a_9528)?;
                c.g[S0][0] = add32(c.g[S0][0], 1);
                c.g[V0][0] = ((c.g[S0][0] as i64) < 2) as u64;
                c.g[A1][0] = c.g[S0][0];
                if c.g[V0][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003a_9520);
                }
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x60);
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cWorldCache_StreamerGetViewClearance (0x3a96e0)

pub(crate) mod world_cache_alloc {}

// ---------------------------------------------------------------------------
// 0x003a8cd0 cWorldCache_ResolveResource

// ---------------------------------------------------------------------------
// SectionAllocator_Alloc (0x3a7878)

/// `int cWorldCache_Load(cWorldCache* self, char* name)`: allocates the world memory manager and the shared/section cache tables, loads `<dir>/<name>.sdb`, builds the chunk resolver, then initialises the stream manager and the world view (returns 0 when either fails) and the page map.
/// (`cWorldCache_Load`, 0x003a7fc0)
pub fn world_cache_load(c: &mut Cpu) {
    guest(c, |c| {
        'b_3a811c: {
            c.cycles += 76;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
            c.g[A3][0] = 0u64;
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[S4][0] = c.g[A1][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S3][0] = c.g[A0][0];
            c.g[S5][0] = c.g[A2][0];
            c.g[A1][0] = 0x490000;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[A2][0] = 0u64;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4e30));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            c.g[A0][0] = 0x13c;
            call_ptr(c, 0x00317d70, 0x003a8004)?;
            c.g[A0][0] = c.g[V0][0];
            Callee {
                addr: 0x003a7a20,
                f: ee::s13::WorldMemman_ctor,
            }
            .call(c, 0x003a800c)?;
            c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[S0][0] = 0x4a0000;
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x47c0));
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S4][0];
            c.sw((c.g[S3][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            call_ptr(c, 0x003182d8, 0x003a802c)?;
            c.g[A2][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S0][0];
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x003186d0, 0x003a803c)?;
            c.g[A2][0] = 0x4a0000;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x47c8));
            c.g[A1][0] = c.g[S1][0];
            call_ptr(c, 0x00318630, 0x003a8050)?;
            c.g[A0][0] = c.lw(c.g[SP][0] as u32);
            c.g[A1][0] = 0x2000000;
            call_ptr(c, 0x003e18c8, 0x003a805c)?;
            c.g[A0][0] = c.g[SP][0];
            c.sw(c.g[S3][0] as u32, c.g[V0][0]);
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x00318260, 0x003a806c)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x00318260, 0x003a8078)?;
            c.g[A1][0] = 0x2;
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, 0x00318260, 0x003a8084)?;
            c.g[V1][0] = c.lw(c.g[S3][0] as u32);
            c.g[A1][0] = 0x490000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4e40));
            c.g[A2][0] = 0u64;
            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x50));
            c.g[A3][0] = 0u64;
            c.sw((c.g[V1][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            c.g[A0][0] = 0xe8;
            call_ptr(c, 0x00317d70, 0x003a80a8)?;
            c.g[A1][0] = c.lw(c.g[S3][0] as u32);
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x18));
            Callee {
                addr: 0x003a7c88,
                f: ee::s13::SectionTable_ctor,
            }
            .call(c, 0x003a80b8)?;
            c.sw((c.g[S3][0] as u32).wrapping_add(0x4), c.g[V0][0]);
            c.g[A1][0] = 0x490000;
            c.g[V0][0] = c.lw(c.g[S3][0] as u32);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4e50));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
            call_ptr(c, 0x00317e30, 0x003a80dc)?;
            c.sw((c.g[S3][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[V0][0] = c.lw(c.g[S3][0] as u32);
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
            let t = c.g[V1][0] == 0u64;
            c.g[A0][0] = 0u64;
            if t {
                break 'b_3a811c;
            } else {
                c.cycles += 2;
                c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                'l_3a80f8: loop {
                    c.cycles += 9;
                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = (c.g[A0][0] < c.g[V0][0]) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                        if event_due(c) {
                            deliver_event_here(c, 0x003a80f8);
                        }
                        continue 'l_3a80f8;
                    } else {
                        break 'b_3a811c;
                    }
                }
            }
        }
        'b_3a8184: {
            'b_3a8180: {
                c.cycles += 15;
                Callee {
                    addr: 0x003aad98,
                    f: ee::s13::cPS2ChunkResolve_Create,
                }
                .call(c, 0x003a8124)?;
                c.sw((c.g[S3][0] as u32).wrapping_add(0x3e8), c.g[V0][0]);
                c.g[A1][0] = c.g[S5][0];
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                let t = c.g[A2][0] as u32;
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x003a8140)?;
                c.g[A1][0] = c.g[S4][0];
                c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x300));
                c.g[A2][0] = c.g[S3][0];
                Callee {
                    addr: 0x003a6e98,
                    f: ee::s13::cStreamMan_Init,
                }
                .call(c, 0x003a8150)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x10));
                if t {
                    break 'b_3a8180;
                } else {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.g[S3][0];
                    Callee {
                        addr: 0x003a9000,
                        f: ee::s13::cWorldCache_StreamerAttachSdb,
                    }
                    .call(c, 0x003a8164)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        break 'b_3a8184;
                    } else {
                        c.cycles += 4;
                        c.g[A0][0] = c.g[S3][0];
                        Callee {
                            addr: 0x003a82c8,
                            f: ee::s13::cWorldCache_InitHullSlots,
                        }
                        .call(c, 0x003a8178)?;
                        let t = true;
                        c.g[V0][0] = c.g[S0][0];
                        if t {
                            break 'b_3a8184;
                        } else {
                            break 'b_3a8180;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 0u64;
            break 'b_3a8184;
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::put_words;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // World cache.

    // ------------------------------------------------------------------
    // World memory manager and cache.

    use crate::difftest::events::driven;

    pub(crate) use crate::game::replay::playbackman::playback_man_read_input_frame;
    pub(crate) use crate::game::replay::playbackman::tests::read_input_frame_setup;

    /// Write a NUL-terminated string.
    pub(crate) fn put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, &b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// A streamer with up to six sections in random states (every state and
    /// out-of-table values), sky and non-sky names, hull ref counts that make
    /// the resident/free tests go both ways, node trees with or without a
    /// section hull, both views disabled (the view update takes its short
    /// path). The section-table creation runs for real on a dlmalloc arena.
    #[test]
    fn c_world_cache_streamer_update_matches() {
        check(
            ee::s13::f_003a9258__generated,
            c_world_cache_streamer_update,
            120,
            &|c, seed| {
                let mut r: Rng = machine(c, seed, 0x3a_9258, 2);
                crate::game::fe::feasyncfile::tests::be_library_7(c);
                crate::game::fe::feasyncfile::tests::world_4(c);
                crate::game::bx::bxstring::tests::heap_init_3(c);
                c.pc = 0x003a_9258;
                // `.rodata` the body reads: the state jump table and the sky
                // name prefixes.
                put_words(
                    c,
                    streamer::STATE_TABLE,
                    &[
                        0x3a9500, 0x3a92d8, 0x3a93dc, 0x3a94c4, 0x3a942c, 0x3a9498, 0x3a94a8,
                    ],
                );
                for (k, n) in [b"ASKY", b"BSKY", b"CSKY", b"DSKY", b"ESKY"]
                    .iter()
                    .enumerate()
                {
                    put_str(c, streamer::SKY_NAMES + 8 * k as u32, &n[..]);
                }
                let this = DATA + 0x1_0000;
                let info = DATA + 0x1_0400;
                let sections = DATA + 0x1_0800;
                let cache = DATA + 0x1_2000;
                let desc = DATA + 0x1_4000;
                let frames = DATA + 0x1_5000;
                let app = DATA + 0x1_6000;
                let vt = DATA + 0x1_8000;
                let lights = DATA + 0x1_a000;
                // World_ResetLights: the lights object of the game (world_4's
                // `+0x84`) is empty, no race manager.
                c.bus.write32(DATA + 0x1200 + 0x90, lights);
                c.bus.write32(GAME_GP + 0x2a74, frames);
                c.bus.write32(frames + 0x1c, r.next_u32() % 1000);
                c.bus.write32(cache + 0x1bf0, r.next_u32() % 1000);
                c.bus.write32(GAME_GP + 0x2a90, app);
                c.bus.write32(app + 0x10d8, vt);
                c.bus.write16(vt + 0x330, (r.next_u32() % 0x40) as u16 * 4);
                c.bus.write32(vt + 0x334, FAKE);
                // The cache: descriptors, table array, memory manager.
                c.bus.write32(cache, desc);
                c.bus.write32(desc + 0x14, desc + 0x100);
                c.bus.write32(cache + 8, desc + 0x800);
                c.bus.write32(cache + 0xc, desc + 0xc00);
                for id in 0..5u32 {
                    c.bus.write32(
                        cache + 0x3f0 + 0x18 * id,
                        [0, 3, 1, 4, 0, 3][(r.next_u32() % 6) as usize],
                    );
                }
                c.bus.write32(this + streamer::CACHE, cache);
                c.bus
                    .write32(this + streamer::INFO, if seed % 10 == 0 { 0 } else { info });
                c.bus.write32(this + streamer::SECTIONS, sections);
                let count = if seed % 10 == 1 { 0 } else { 1 + seed % 6 };
                c.bus.write32(info + streamer::INFO_COUNT, count);
                c.bus.write32(this + streamer::RESIDENT, r.next_u32());
                c.bus.write32(this + streamer::FADING, r.next_u32());
                const NAMES: [&[u8]; 8] = [
                    b"ASKY01", b"BSKY", b"CSKYx", b"DSKY", b"ESKY_a", b"TERR", b"AS", b"ESKX",
                ];
                for i in 0..count {
                    let e = this + streamer::ENTRIES + 8 * i;
                    c.bus.write32(e, r.next_u32() % 9);
                    c.bus.write32(e + 4, r.f32(100.0));
                    let s = sections + 0x58 * i;
                    put_str(c, s, NAMES[(r.next_u32() % 8) as usize]);
                    c.bus.write32(s + streamer::SECTION_ID, r.next_u32() % 5);
                    let node = DATA + 0x1_9000 + 0x100 * i;
                    c.bus.write32(s + streamer::SECTION_TREE, node);
                    let hull = node + 0x80;
                    c.bus
                        .write32(node + 0x58, if r.next_u32() % 2 == 0 { 0 } else { hull });
                    c.bus.write16(hull + 2, (r.next_u32() % 5) as u16);
                }
                c.g[A0][0] = sx(this);
            },
        );
    }

    driven!(gen_read_input_frame, ee::s07::f_0026ce50__generated);

    driven!(hand_read_input_frame, playback_man_read_input_frame);

    /// The same with events (delivered, or unwinding and re-entering at the
    /// loop heads) at the back edges.
    #[test]
    fn playback_man_read_input_frame_events_match() {
        use crate::difftest::events::{check_events, schedule};
        check_events(
            gen_read_input_frame,
            hand_read_input_frame,
            96,
            &|c, seed| {
                let mut r = Rng(0x26_ce50 ^ (seed as u64) << 20);
                crate::difftest::scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                // Play and record only (the loops).
                read_input_frame_setup(c, &mut r, (seed / 3) % 4);
                // The output pad already holds every button, so InputPad_Update
                // skips its memset (whose own event checks would take the
                // scheduled event outside this function's resume heads).
                c.bus.write32(DATA + 0x1000, 0x10);
                let mode = schedule(
                    c,
                    &mut r,
                    seed,
                    crate::game::replay::playbackman::playback::ENTRY,
                );
                c.g[GP][0] = GAME_GP as u64;
                c.next_event = c.cycles + 4 + (r.next_u32() % 40) as u64;
                mode
            },
        );
    }

    // -- 0x003a8a90 cWorldCache_AllocResource ----------------------------------

    pub(crate) use crate::game::be::belibrary::tests::oc431_force;
    pub(crate) use crate::game::be::belibrary::tests::oc431_install;
    pub(crate) use crate::game::be::belibrary::tests::oc431_machine;

    pub(crate) use crate::game::be::belibrary::tests::OC431_BASE;

    pub(crate) use crate::game::be::belibrary::tests::OC431_PATH;

    /// `cWorldCache_Load`: the allocations and constructors are fakes, the
    /// file load returns 0 so the header is address 0 (its counts are written
    /// to the low words), the chunk resolver comes from a forced pointer with
    /// a vtable, the stream manager init and the sdb attach decide the result
    /// (0 or the attach's).
    #[test]
    fn world_cache_load_matches() {
        oc431_install();
        covered(
            ee::s13::f_003a7fc0__generated,
            world_cache_load,
            100,
            &|c, seed| {
                let mut r = oc431_machine(c, seed, 0x3a7fc0, 20, 0x003a_7fc0);
                let (this, nash, table, resolver, rvt) = (
                    OC431_BASE + 0x100,
                    OC431_BASE + 0x400,
                    OC431_BASE + 0x1000,
                    OC431_BASE + 0x1400,
                    OC431_BASE + 0x1500,
                );
                c.g[A0][0] = this as u64;
                c.g[A1][0] = OC431_PATH as u64;
                c.g[A2][0] = nash as u64;
                // Header words at address 0: the section count (8) and the next count (0xc).
                c.bus.write32(8, r.next_u32() % 3);
                c.bus.write32(0xc, 0);
                // Fake calls: 0 alloc, 1 memman ctor, 2-4 strings, 5 queue open,
                // 6 service queue, 7-9 string dtors, 10 alloc, 11 table ctor,
                // 12 section table allocation, 13 chunk resolver, 14 its vtable
                // call, 15 stream init, 16.. hull slots.
                oc431_force(c, 12, table);
                oc431_force(c, 13, resolver);
                c.bus.write32(resolver + 8, rvt);
                c.bus.write16(rvt + 0x10, (r.next_u32() & 0xfc) as u16);
                c.bus.write32(rvt + 0x14, FAKE);
                let init_ok = r.next_u32() % 4 != 0;
                oc431_force(c, 15, init_ok as u32);
                oc431_force(c, 16, r.next_u32() % 2);
            },
        );
    }
}
