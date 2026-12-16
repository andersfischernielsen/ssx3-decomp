//! `src/sound/icepick/worldtriggermanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).





use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::dirtysock::tagsunk::gp_3;



pub(crate) use crate::game::fe::festatetrophyroom::r;
pub(crate) use crate::game::fe::festatetrophyroom::Ops;






pub(crate) use crate::game::intersect::worldsphtree::p;










pub(crate) use crate::game::worldpainter::quadtree::oc1052_at;
use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;




use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    (0x002b_5838, world_trigger_is_type5, "WorldTrigger_IsType5"),
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002b_6740,
        world_trigger_manager_any_trigger_flagged,
        "WorldTriggerManager_AnyTriggerFlagged",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002b_5f60,
        world_trigger_manager_play_trigger_sound,
        "WorldTriggerManager_PlayTriggerSound",
    ),
    
    
    (
        0x002b_4c38,
        world_trigger_instance_update,
        "WorldTriggerInstance_Update",
    ),
    (
        0x002b_7318,
        c_world_sound_insert_emitter,
        "cWorldSound_InsertEmitter",
    ),
    (
        0x002b_6cf8,
        cworld_sound_compute_region_bounds,
        "cWorldSound_ComputeRegionBounds",
    ),
    
    
    
    
    
    
    
    
    
    
    (
        0x002b_6918,
        world_trigger_manager_is_type3,
        "WorldTriggerManager_IsType3",
    ),
    
    (
        0x002b_7410,
        world_sound_unlink_emitter,
        "cWorldSound_UnlinkEmitter",
    ),
    
    
    
    
    
];

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {



    pub(crate) use crate::game::fe::feasyncfile::callee::AUDIO_GET_GAME_MODULE;

    pub(crate) use crate::game::fe::feasyncfile::callee::WORLD_SOUND_GET_TRIGGER_IDS;

    pub(crate) use crate::game::fe::feasyncfile::callee::WORLD_TRIGGER_IS_FLAG4;

    pub(crate) use crate::game::fe::festatetrophyroom::callee::WORLD_TRIGGER_MANAGER_GET_TRIGGER_INFO;


    /// `MCManager_GetInstance`.
    pub const MC_MANAGER_GET_INSTANCE: u32 = 0x0023_c808;

    /// `StatsProcess_UpdateStub`.
    pub const STATS_PROCESS_UPDATE_STUB: u32 = 0x002d_21b0;

    /// `StatsProcess_RenderStub`.
    pub const STATS_PROCESS_RENDER_STUB: u32 = 0x002d_21b8;

    /// `PathData_ReadFloat`.
    pub const PATH_DATA_READ_FLOAT: u32 = 0x0026_ba88;

    /// `EA_MemCopy`.
    pub const EA_MEM_COPY: u32 = 0x003e_6574;

    /// `Rand_NextMain`.
    pub const RAND_NEXT_MAIN: u32 = 0x0031_77f0;

    /// `Rand_Next`.
    pub const RAND_NEXT: u32 = 0x0031_7a08;

    /// `TexMan_SetAllocFlags`.
    pub const TEX_MAN_SET_ALLOC_FLAGS: u32 = 0x0036_6fe0;

    /// `GraphicsMan_EmptyHook`.
    pub const GRAPHICS_MAN_EMPTY_HOOK: u32 = 0x0036_9ff0;

    /// `UIStateMgr_RenderStub`.
    pub const UI_STATE_MGR_RENDER_STUB: u32 = 0x0039_eca8;

    /// `UIList_PushBack`.
    pub const UI_LIST_PUSH_BACK: u32 = 0x0039_7910;

    /// `UIList_First`.
    pub const UI_LIST_FIRST: u32 = 0x0039_7840;

    /// `UIListNode_Unlink`.
    pub const UI_LIST_NODE_UNLINK: u32 = 0x0039_7740;

    /// `World_ResetSections`.
    pub const WORLD_RESET_SECTIONS: u32 = 0x003a_6800;

    /// `strcpy`.
    pub const STRLEN_AND_STRCPY: u32 = 0x0041_66f4;



    /// `StreamBuffer_GetStatus`.
    pub const STREAM_BUFFER_GET_STATUS: u32 = 0x002a_a020;

    /// `IrradianceRef_GetEntry`.
    pub const IRRADIANCE_REF_GET_ENTRY: u32 = 0x002e_e010;


    /// `__builtin_delete`.
    pub const BUILTIN_DELETE: u32 = 0x0031_7e50;
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}



// ---------------------------------------------------------------------------
// World triggers.



// ---------------------------------------------------------------------------
// World sound octree.






// ---------------------------------------------------------------------------
// Helpers.

/// A `gp_2`-relative global.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// The shared shape of a one-call forwarding wrapper: charge `cycles`, open a
/// `size`-byte frame with `ra` saved at `size - 0x10`, run `adjust` (the
/// argument fix-ups the original does after the frame is open), call `target`
/// and return to `return_to`, then the epilogue. The callee's `v0` is the
/// result, as in the original.
pub(crate) fn forward(
    c: &mut Cpu,
    cycles: u64,
    size: u32,
    adjust: impl FnOnce(&mut Cpu),
    target: u32,
    return_to: u32,
) {
    guest(c, |c| {
        c.cycles += cycles;
        let frame = Frame::open(c, size);
        frame.save_ra(c, size - 0x10);
        adjust(c);
        call_ptr(c, target, return_to)?;
        frame.restore_ra(c, size - 0x10);
        frame.close(c);
        Ok(())
    })
}







// ---------------------------------------------------------------------------
// World triggers.




// ---------------------------------------------------------------------------
// WorldTriggerManager_FlagAllActive.


/// `int WorldTrigger_IsType5(int index)` (0x2B5838): look the trigger up in the
/// world trigger manager and report whether its type is 5.
pub fn world_trigger_is_type5(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x20);
        let manager = c.lw_r_2(A0, gp_3(c, 0x21e4));
        let _ = manager;
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0];
        c.g[A3][0] = c.g[SP][0] | 4;
        c.g[T0][0] = c.g[SP][0] | 8;
        c.g[T1][0] = 0;
        c.g[T2][0] = 1;
        callee::WORLD_TRIGGER_MANAGER_GET_TRIGGER_INFO.call(c, 0x002b_585c)?;
        let kind = c.lw_r_2(V0, r(c, SP));
        let ra = Addr(r(c, SP).wrapping_add(0x10)).ld(c);
        c.g[RA][0] = ra;
        let diff = (kind as u32) ^ 5;
        c.g[V0][0] = (diff < 1) as u64;
        frame.close(c);
        Ok(())
    })
}










/// `WorldTriggerManager_AnyTriggerFlagged` (0x2b6740): true when any of the
/// four trigger ids the world sound gives for `a1` has flag 4 set.
pub fn world_trigger_manager_any_trigger_flagged(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x002b_675c);
        let this = r(c, A0);
        c.g[S1][0] = sx(this);
        call_ptr(c, callee::AUDIO_GET_GAME_MODULE, 0x002b_675c)?;
        c.g[A0][0] = Addr(p(r(c, V0), 0x4c)).lw(c);
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[SP][0];
        c.g[A3][0] = c.g[SP][0] | 4;
        c.g[T0][0] = c.g[SP][0] | 8;
        c.g[RA][0] = sx(0x002b_6778);
        c.g[T1][0] = c.g[SP][0] | 0xc;
        callee::WORLD_SOUND_GET_TRIGGER_IDS.call(c, 0x002b_6778)?;
        c.g[A1][0] = Addr(r(c, SP)).lw(c);
        c.g[RA][0] = sx(0x002b_6784);
        c.g[A0][0] = c.g[S1][0];
        callee::WORLD_TRIGGER_IS_FLAG4.call(c, 0x002b_6784)?;
        let any = c.g[V0][0] != 0;
        c.g[V0][0] = 1;
        if !any {
            c.cycles += 5;
            c.g[A1][0] = Addr(p(r(c, SP), 4)).lw(c);
            c.g[RA][0] = sx(0x002b_6798);
            c.g[A0][0] = c.g[S1][0];
            callee::WORLD_TRIGGER_IS_FLAG4.call(c, 0x002b_6798)?;
            let any = c.g[V0][0] != 0;
            c.g[V0][0] = 1;
            if !any {
                c.cycles += 5;
                c.g[A1][0] = Addr(p(r(c, SP), 8)).lw(c);
                c.g[RA][0] = sx(0x002b_67ac);
                c.g[A0][0] = c.g[S1][0];
                callee::WORLD_TRIGGER_IS_FLAG4.call(c, 0x002b_67ac)?;
                if c.g[V0][0] == 0 {
                    c.cycles += 4;
                    c.g[A1][0] = Addr(p(r(c, SP), 0xc)).lw(c);
                    c.g[RA][0] = sx(0x002b_67c0);
                    c.g[A0][0] = c.g[S1][0];
                    callee::WORLD_TRIGGER_IS_FLAG4.call(c, 0x002b_67c0)?;
                    c.g[V0][0] = (0u64 < c.g[V0][0]) as u64;
                } else {
                    c.g[V0][0] = 1;
                }
            }
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}



// ---------------------------------------------------------------------------
// World trigger manager.


// ---------------------------------------------------------------------------
// World triggers.


// ---------------------------------------------------------------------------
// 0x002b63d0 WorldTriggerManager_GetTriggerInfo
// ---------------------------------------------------------------------------


pub(crate) mod emitter {




















}




























// ---------------------------------------------------------------------------
// cWorldSound_RefreshNearbyEmitters (0x2b75d0)
// ---------------------------------------------------------------------------








// ---------------------------------------------------------------------------
// WorldTriggerManager_Update (0x2b5d78)













// ------------------------------------------------------- cWorldSound_Update





// ---------------------------------------------------------------------------
// WorldSound_ComputeFalloff (0x002b82b8)





// ---------------------------------------------------------------------------
// 0x002b5f60 WorldTriggerManager_PlayTriggerSound

/// `WorldTriggerManager.triggers` (+0x33c): 8-byte entries `{type, info}`;
/// type 3 is a trigger that never plays.
pub(crate) const WTM_PLAY_TRIGGERS: u32 = 0x33c;

/// `WorldTriggerManager.lastEvent` (+0x328): the last event that played.
pub(crate) const WTM_PLAY_LAST_EVENT: u32 = 0x328;

/// `WorldTriggerManager.triggerCount` (+0x340).
#[cfg(test)]
pub(crate) const WTM_PLAY_TRIGGER_COUNT: u32 = 0x340;

/// The trigger type that is never played.
pub(crate) const WTM_PLAY_TYPE_MUTED: u64 = 3;

/// One `queue.table[count] = value` store of the inlined push (the
/// original's register pair; `s0` = monitor, `s1` = queue).
pub(crate) fn wtm_play_store(
    c: &mut Cpu,
    regs: (usize, usize),
    table: u32,
    shift: u32,
    extra: u32,
    value: u64,
) {
    crate::game::sound::soundsys::boost_empty_store_entry(c, regs, table, shift, extra, value);
}

/// `int WorldTriggerManager_PlayTriggerSound(WorldTriggerManager* m, void*
/// event, int id, Rider* rider, int volume)` (0x2b5f60): play world trigger
/// `id`. Muted triggers (type 3) return -1. A new `event` different from the
/// last one first marks its flagged triggers as played. The trigger's info
/// (`WorldTriggerManager_GetTriggerInfo`) gives the bank and sample; it is
/// pushed on the audio system's bank-monitor queue (defaults: pan 100, 90,
/// 50, priority 127), with `volume` clamped to 0..127, the channel-7 gain,
/// and for a rider its position source and listener; then
/// `Audio_PlayPushedSound`. Returns the play handle or -1.
pub fn world_trigger_manager_play_trigger_sound(c: &mut Cpu) {
    guest(c, |c| {
        const GET_INSTANCE: u32 = 0x0028_b180; // SSXAudioSystem_GetInstance
        c.cycles += 21;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S0, 0x90);
        frame.save(c, S1, 0x80);
        frame.save(c, S2, 0x70);
        frame.save(c, S6, 0x30);
        frame.save(c, S7, 0x20);
        frame.save(c, S3, 0x60);
        frame.save(c, S4, 0x50);
        frame.save(c, S5, 0x40);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A1][0]; // event
        c.g[S1][0] = c.g[A0][0]; // manager
        c.g[S2][0] = c.g[A2][0]; // id
        c.g[S6][0] = c.g[A3][0]; // rider
        c.g[S7][0] = c.g[T0][0]; // volume
        let mgr = c.g[S1][0] as u32;
        c.g[V1][0] = sx((c.g[S2][0] as u32) << 3);
        c.g[V0][0] = c.lw(mgr.wrapping_add(WTM_PLAY_TRIGGERS));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
        c.g[V0][0] = WTM_PLAY_TYPE_MUTED;

        // 0: v0 = -1 and restore s0 (muted, no info); 1: restore s0 (v0
        // already -1, the info's third word set); 2: played.
        let exit: u8 = 'body: {
            if c.g[A0][0] == WTM_PLAY_TYPE_MUTED {
                break 'body 0;
            }
            // A new event: mark its flagged triggers played.
            c.cycles += 2;
            c.g[A0][0] = c.g[S1][0];
            if c.g[S0][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = c.lw(mgr.wrapping_add(WTM_PLAY_LAST_EVENT));
                if c.g[S0][0] != c.g[V0][0] {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x002b_6740,
                        f: ee::s08::WorldTriggerManager_AnyTriggerFlagged,
                    }
                    .call(c, 0x002b_5fd0)?;
                    let flagged = c.g[V0][0] != 0;
                    c.g[A0][0] = c.g[S1][0];
                    if flagged {
                        c.cycles += 2;
                        c.g[A1][0] = c.g[S0][0];
                        Callee {
                            addr: 0x002b_6868,
                            f: ee::s08::WorldTriggerManager_MarkPlayed,
                        }
                        .call(c, 0x002b_5fe0)?;
                    }
                    c.cycles += 2;
                    c.sw(mgr.wrapping_add(WTM_PLAY_LAST_EVENT), c.g[S0][0]);
                    c.g[A0][0] = c.g[S1][0];
                } else {
                    c.sw(mgr.wrapping_add(WTM_PLAY_LAST_EVENT), c.g[S0][0]);
                }
            }

            // GetTriggerInfo(m, id, &bank, &sample, &extra, 1, 0).
            c.cycles += 9;
            c.g[A1][0] = c.g[S2][0];
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = c.g[SP][0] | 0x4;
            c.g[T0][0] = c.g[SP][0] | 0x8;
            c.g[T1][0] = 0x1;
            c.g[T2][0] = 0;
            Callee {
                addr: 0x002b_63d0,
                f: ee::s08::WorldTriggerManager_GetTriggerInfo,
            }
            .call(c, 0x002b_6004)?;
            let found = c.g[V0][0] != 0;
            c.g[V0][0] = c.lw(sp(c).wrapping_add(0x8));
            if !found {
                break 'body 0;
            }
            c.cycles += 2;
            let extra = c.g[V0][0] != 0;
            c.g[V0][0] = u64::MAX;
            if extra {
                break 'body 1;
            }

            // Push a new entry on the monitor's queue.
            c.cycles += 159;
            c.g[S3][0] = 0x18; // record size
            call_ptr(c, GET_INSTANCE, 0x002b_601c)?;
            c.g[S2][0] = c.g[V0][0]; // sys
            c.g[S4][0] = c.lw(sp(c)); // bank
            c.g[S0][0] = c.lw(c.g[S2][0] as u32); // monitor
            c.g[A1][0] = 0;
            c.g[S5][0] = c.lw(sp(c).wrapping_add(0x4)); // sample
            c.g[A2][0] = 0x8;
            let monitor = c.g[S0][0] as u32;
            c.g[V0][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[S1][0] = sx(monitor.wrapping_add(0x1d8)); // queue
            let queue = c.g[S1][0] as u32;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
            c.sw(monitor.wrapping_add(0x1f4), c.g[V0][0]);
            // queue.records[count] = the 24-byte template (monitor + 0x1dc).
            c.g[V1][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[V0][0] = c.lw(queue.wrapping_add(0x20));
            c.mult(0, V1, V1, S3);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.ldl(2, monitor.wrapping_add(0x1e3));
            c.ldr(2, monitor.wrapping_add(0x1dc));
            c.ldl(4, monitor.wrapping_add(0x1eb));
            c.ldr(4, monitor.wrapping_add(0x1e4));
            c.ldl(7, monitor.wrapping_add(0x1f3));
            c.ldr(7, monitor.wrapping_add(0x1ec));
            let record = c.g[V1][0] as u32;
            c.sdl(2, record.wrapping_add(0x7));
            c.sdr(2, record);
            c.sdl(4, record.wrapping_add(0xf));
            c.sdr(4, record.wrapping_add(0x8));
            c.sdl(7, record.wrapping_add(0x17));
            c.sdr(7, record.wrapping_add(0x10));
            // monitor.handles[count] = 0 (inline at +0x1fc).
            c.g[V0][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx(monitor.wrapping_add(c.g[V0][0] as u32));
            c.sw((c.g[V0][0] as u32).wrapping_add(0x1fc), 0);
            wtm_play_store(c, (V1, V0), 0x34, 2, 0, 0);
            // table 0x38[count] = the record's first byte (sign-extended).
            c.g[A3][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[A0][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[T0][0] = c.lw(queue.wrapping_add(0x20));
            c.g[A3][0] = sx((c.g[A3][0] as u32) << 2);
            c.mult(0, A0, A0, S3);
            c.g[V0][0] = c.lw(queue.wrapping_add(0x38));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
            c.g[V1][0] = c.lb(c.g[A0][0] as u32);
            c.sw(c.g[A3][0] as u32, c.g[V1][0]);
            wtm_play_store(c, (V0, V1), 0x3c, 2, 0, 0);
            // memset(&queue.slots[count] (+0x40, 8 bytes), 0, 8).
            c.g[A0][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 3);
            c.g[A0][0] = sx(queue.wrapping_add(c.g[A0][0] as u32));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
            call_ptr(c, 0x0041_6210, 0x002b_60f8)?;

            // The entry's parameters.
            c.g[A0][0] = 0x64;
            c.g[A1][0] = 0x5a;
            c.g[A2][0] = 0x32;
            c.g[A3][0] = 0x7f;
            c.g[T0][0] = 0x1;
            wtm_play_store(c, (V1, V0), 0x60, 2, 0, 0);
            wtm_play_store(c, (V0, V1), 0x64, 2, 0, 0);
            wtm_play_store(c, (V1, V0), 0x68, 2, 0, 0);
            wtm_play_store(c, (V0, V1), 0x6c, 2, 0, 0);
            wtm_play_store(c, (V1, V0), 0x70, 4, 0x4, 0);
            wtm_play_store(c, (V0, V1), 0x70, 4, 0x0, 0x64);
            wtm_play_store(c, (V1, V0), 0x70, 4, 0x8, 0x5a);
            wtm_play_store(c, (V0, V1), 0x70, 4, 0xc, 0x32);
            wtm_play_store(c, (V1, V0), 0x74, 2, 0, 0);
            wtm_play_store(c, (V0, V1), 0x80, 2, 0, 0);
            wtm_play_store(c, (V1, V0), 0x84, 2, 0, 0);
            wtm_play_store(c, (V0, V1), 0x78, 2, 0, 0x7f);
            wtm_play_store(c, (V1, V0), 0x7c, 2, 0, 0x1);

            // sys->pushBank[count] = bank; sys->pushSample[count] = sample.
            let sys = c.g[S2][0] as u32;
            c.g[A0][0] = c.lw(sys);
            c.g[V1][0] = c.lw(sys.wrapping_add(0x4));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.sw(c.g[V0][0] as u32, c.g[S4][0]);
            c.g[V1][0] = c.lw(sys);
            c.g[A0][0] = c.lw(sys.wrapping_add(0x8));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            c.sw(c.g[V0][0] as u32, c.g[S5][0]);

            // queue.volume[count] = volume; record.volume = clamp(volume, 0, 127).
            call_ptr(c, GET_INSTANCE, 0x002b_6244)?;
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
            c.g[A1][0] = c.lw(c.g[V1][0] as u32);
            let monitor = c.g[A1][0] as u32;
            c.g[V0][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[A2][0] = sx(monitor.wrapping_add(0x1d8));
            let queue = c.g[A2][0] as u32;
            c.g[V1][0] = c.lw(queue.wrapping_add(0x38));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.sw(c.g[V0][0] as u32, c.g[S7][0]);
            c.g[A0][0] = c.lw(monitor.wrapping_add(0x1f4));
            c.g[V1][0] = c.lw(queue.wrapping_add(0x1c));
            c.g[A3][0] = c.lw(queue.wrapping_add(0x38));
            c.mult(0, A0, A0, S3);
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[A1][0] = c.lw(queue.wrapping_add(0x20));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
            c.g[V0][0] = c.lw(c.g[V1][0] as u32);
            c.g[V0][0] = ((c.g[V0][0] as i64) < 127) as u64;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            let volume_at = |c: &mut Cpu| -> u32 {
                let i = c.lw(queue.wrapping_add(0x1c)) as u32;
                (i << 2).wrapping_add(c.g[A3][0] as u32)
            };
            'clamped: {
                if c.g[V0][0] != 0 {
                    c.cycles += 6;
                    let at = volume_at(c);
                    c.g[V0][0] = sx(at);
                    c.g[V1][0] = c.lw(at);
                    let negative = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = 0;
                    if negative {
                        break 'clamped;
                    }
                }
                c.cycles += 7;
                let at = volume_at(c);
                c.g[V0][0] = sx(at);
                c.g[V1][0] = c.lw(at);
                c.g[V1][0] = ((c.g[V1][0] as i64) < 127) as u64;
                if c.g[V1][0] == 0 {
                    c.g[V0][0] = 0x7f;
                } else {
                    c.cycles += 4;
                    let at = volume_at(c);
                    c.g[V0][0] = c.lbu(at);
                }
            }
            c.cycles += 15;
            c.sb(c.g[A0][0] as u32, c.g[V0][0]);

            // queue.gain[count] = SSXAudioSystem_GetChannelGainPtr(sys, 7, 0).
            call_ptr(c, GET_INSTANCE, 0x002b_62dc)?;
            c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
            call_ptr(c, GET_INSTANCE, 0x002b_62e4)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0x7;
            c.g[A2][0] = 0;
            call_ptr(c, 0x0028_7968, 0x002b_62f4)?;
            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
            c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x214));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);

            if c.g[S6][0] != 0 {
                // A rider: the position source (rider + 0x110), its
                // listener, and the "positional" flag.
                c.cycles += 30;
                call_ptr(c, GET_INSTANCE, 0x002b_6318)?;
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
                c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x110));
                c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sw((c.g[V1][0] as u32).wrapping_add(0x1fc), c.g[A1][0]);
                call_ptr(c, GET_INSTANCE, 0x002b_6338)?;
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
                call_ptr(c, GET_INSTANCE, 0x002b_6340)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S6][0];
                call_ptr(c, 0x0028_8a20, 0x002b_634c)?; // GetRiderListenerIndex
                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x23c));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                call_ptr(c, GET_INSTANCE, 0x002b_6368)?;
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
                c.g[A1][0] = 0x1;
                c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x20c));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.sw(c.g[V0][0] as u32, c.g[A1][0]);
            }
            // return Audio_PlayPushedSound(sys).
            c.cycles += 6;
            call_ptr(c, GET_INSTANCE, 0x002b_6390)?;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, 0x0029_06b8, 0x002b_6398)?;
            frame.restore(c, S0, 0x90);
            2
        };
        match exit {
            0 => {
                c.cycles += 2;
                c.g[V0][0] = u64::MAX;
                frame.restore(c, S0, 0x90);
            }
            1 => {
                c.cycles += 1;
                frame.restore(c, S0, 0x90);
            }
            _ => {}
        }
        c.cycles += 10;
        frame.restore(c, S1, 0x80);
        frame.restore(c, S2, 0x70);
        frame.restore(c, S3, 0x60);
        frame.restore(c, S4, 0x50);
        frame.restore(c, S5, 0x40);
        frame.restore(c, S6, 0x30);
        frame.restore(c, S7, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x002b8190 cWorldSound_GetTriggerIds













// ---------------------------------------------------------------------------
// WorldTriggerInstance_Update (0x2b4c38).

/// `WorldTriggerInstance` fields read by `WorldTriggerInstance_Update`.
/// Trigger id (CheckCrossing / WasPlayed key).
pub(crate) const WTI_UPD_ID: u32 = 0x4;

/// Second key of the duplicate check.
pub(crate) const WTI_UPD_KEY: u32 = 0x8;

/// Trigger index in the manager.
pub(crate) const WTI_UPD_INDEX: u32 = 0xc;

/// Volume, a float 0..1 (sent as `volume * 127`).
pub(crate) const WTI_UPD_VOLUME: u32 = 0x10;

/// Non-zero: the sound follows the position at `WTI_UPD_TARGET`.
pub(crate) const WTI_UPD_HAS_TARGET: u32 = 0x14;

/// The tracked position (its address is handed to the voice).
pub(crate) const WTI_UPD_TARGET: u32 = 0x20;

/// The playing handle: -1 = not started, -9999 = nothing playing.
pub(crate) const WTI_UPD_HANDLE: u32 = 0x30;

/// Non-zero: a crowd trigger (type 5), played through the crowd mixer.
pub(crate) const WTI_UPD_CROWD: u32 = 0x38;

/// The owning rider id.
pub(crate) const WTI_UPD_OWNER: u32 = 0x3c;

/// The trigger's sound-bank name (a C string).
pub(crate) const WTI_UPD_BANK_NAME: u32 = 0x40;

/// The sound's bank and sample, kept for restarts.
pub(crate) const WTI_UPD_BANK: u32 = 0x60;

pub(crate) const WTI_UPD_SAMPLE: u32 = 0x64;

/// Handle value: not started yet.
pub(crate) const WTI_UPD_IDLE: u64 = u64::MAX;

/// Handle value: nothing playing (-9999).
pub(crate) const WTI_UPD_NO_HANDLE: u64 = 0xffff_ffff_ffff_d8f1;

/// The world trigger manager pointer (gp-relative).
pub(crate) const WTI_UPD_GP_MANAGER: u32 = 0x21e4;

/// `.lit4` (gp - 0x4548): the fade time `BankMonitor_StopHandle` gets in f12.
pub(crate) const WTI_UPD_GP_FADE: u32 = 0x4548;

/// The empty bank name (`D_004A35A8`).
pub(crate) const WTI_UPD_EMPTY_NAME: u32 = 0x004a_35a8;

/// The trigger type whose bank is loaded on demand.
pub(crate) const WTI_UPD_BANKED_TYPE: u64 = 3;

pub(crate) const WTI_UPD_IS_TYPE5: Callee = Callee {
    addr: 0x002b_5838,
    f: ee::s08::WorldTrigger_IsType5,
};

pub(crate) const WTI_UPD_IS_DUPLICATE_ACTIVE: Callee = Callee {
    addr: 0x002b_66e8,
    f: ee::s08::WorldTriggerManager_IsDuplicateActive,
};

pub(crate) const WTI_UPD_GET_INFO: Callee = Callee {
    addr: 0x002b_5818,
    f: ee::s08::WorldTrigger_GetInfo,
};

pub(crate) const WTI_UPD_RESET: Callee = Callee {
    addr: 0x002b_5898,
    f: ee::s08::WorldTriggerInstance_Reset,
};

pub(crate) const WTI_UPD_COUNT_ACTIVE_OTHERS: Callee = Callee {
    addr: 0x002b_6630,
    f: ee::s08::WorldTriggerManager_CountActiveOthers,
};

pub(crate) const WTI_UPD_GET_NAME: Callee = Callee {
    addr: 0x002b_5878,
    f: ee::s08::WorldTrigger_GetName,
};

pub(crate) const WTI_UPD_LOAD_TRIGGER_BANK: Callee = Callee {
    addr: 0x0029_b818,
    f: ee::s08::SSXAudioSystem_LoadTriggerBank,
};

pub(crate) const WTI_UPD_IS_FLAG4: Callee = Callee {
    addr: 0x002b_67d8,
    f: ee::s08::WorldTriggerManager_IsTriggerFlag4,
};

pub(crate) const WTI_UPD_WAS_PLAYED: Callee = Callee {
    addr: 0x002b_6808,
    f: ee::s08::WorldTriggerManager_WasPlayed,
};

pub(crate) const WTI_UPD_IS_FLAG8: Callee = Callee {
    addr: 0x002b_6988,
    f: ee::s08::WorldTriggerManager_IsTriggerFlag8,
};

pub(crate) const WTI_UPD_CHECK_CROSSING: Callee = Callee {
    addr: 0x002b_69b8,
    f: ee::s08::WorldTriggerManager_CheckCrossing,
};

pub(crate) const WTI_UPD_PUSH_PLAY_PARAMS: Callee = Callee {
    addr: 0x002a_7468,
    f: ee::s08::CrowdAudio_PushPlayParams,
};

pub(crate) const WTI_UPD_ADD_SOURCE: Callee = Callee {
    addr: 0x002a_7678,
    f: ee::s08::CrowdAudio_AddSource,
};

pub(crate) const WTI_UPD_STOP_HANDLE: Callee = Callee {
    addr: 0x002a_d5f0,
    f: ee::s08::BankMonitor_StopHandle,
};

pub(crate) const WTI_UPD_SET_SOURCE_PARAM: Callee = Callee {
    addr: 0x002a_7340,
    f: ee::s08::CrowdAudio_SetSourceParam,
};

pub(crate) const WTI_UPD_FIND_INSTANCE: Callee = Callee {
    addr: 0x002a_d550,
    f: ee::s08::BankMonitor_FindInstance,
};

/// Called through the function table.
pub(crate) const WTI_UPD_GET_AUDIO: u32 = 0x0028_b180;

// SSXAudioSystem_GetInstance
pub(crate) const WTI_UPD_FIND_RIDER: u32 = 0x0028_5d98;

// SSXAudioSystem_FindRider
pub(crate) const WTI_UPD_STRCMP: u32 = 0x0041_65a8;

pub(crate) const WTI_UPD_GAIN_PTR: u32 = 0x0028_7968;

// SSXAudioSystem_GetChannelGainPtr
pub(crate) const WTI_UPD_MEMSET: u32 = 0x0041_6210;

pub(crate) const WTI_UPD_PLAY_PUSHED: u32 = 0x0029_06b8;

// Audio_PlayPushedSound

/// The address of field `off` of the instance (kept in s6).
#[inline(always)]
pub(crate) fn wti_upd_field(c: &Cpu, off: u32) -> u32 {
    (c.g[S6][0] as u32).wrapping_add(off)
}

/// `lw a0, 0x21e4(gp)`: the world trigger manager.
#[inline(always)]
pub(crate) fn wti_upd_load_manager(c: &mut Cpu) {
    let a = (c.g[GP][0] as u32).wrapping_add(WTI_UPD_GP_MANAGER);
    c.g[A0][0] = c.lw(a);
}

/// `void WorldTriggerInstance_Update(WorldTriggerInstance* self)` (0x2b4c38):
/// the per-frame update of one active world sound trigger.
///
/// Not started yet (handle -1): check that the trigger may play (not a
/// duplicate, its info found, for bank-loaded type-3 triggers the owning
/// rider, no other instance active, the bank loaded; for flag-4 triggers
/// `WasPlayed`), then start it when the rider crosses it: a crowd
/// trigger through the crowd mixer, any other one by queueing the sound on
/// the audio system's push queue and playing it. Failing a check resets the
/// instance. Already started: restart the sound on a new crossing (stopping
/// the old one), else update the playing sound's volume.
pub fn world_trigger_instance_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x90);
        c.g[V1][0] = WTI_UPD_IDLE;
        frame.save(c, S6, 0x20);
        frame.save(c, S0, 0x80);
        c.g[S6][0] = c.g[A0][0];
        frame.save(c, S1, 0x70);
        frame.save(c, S2, 0x60);
        frame.save(c, S3, 0x50);
        frame.save(c, S4, 0x40);
        frame.save(c, S5, 0x30);
        frame.save_ra(c, 0x10);
        c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_HANDLE));
        if c.g[V0][0] != c.g[V1][0] {
            wti_upd_load_manager(c);
            wti_upd_running(c, frame)?;
        } else {
            wti_upd_start(c, frame)?;
        }
        c.cycles += 9;
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore(c, S6, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The common exit of the play paths (`lq s0` before the epilogue).
pub(crate) fn wti_upd_done(c: &mut Cpu, frame: Frame) {
    c.cycles += 1;
    frame.restore(c, S0, 0x80);
}

/// The trigger may not play: `WorldTriggerInstance_Reset(self)`.
pub(crate) fn wti_upd_reset(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 4;
    c.g[A0][0] = c.g[S6][0];
    WTI_UPD_RESET.call(c, 0x002b_527c)?;
    frame.restore(c, S0, 0x80);
    Ok(())
}

/// Store v0 as the handle and leave.
pub(crate) fn wti_upd_store_handle(c: &mut Cpu, frame: Frame) {
    c.cycles += 2;
    c.sw(wti_upd_field(c, WTI_UPD_HANDLE), c.g[V0][0]);
    wti_upd_done(c, frame);
}

/// Handle -1: the trigger has not started yet.
pub(crate) fn wti_upd_start(c: &mut Cpu, frame: Frame) -> Flow {
    // Crowd triggers are type 5.
    c.cycles += 4;
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));
    WTI_UPD_IS_TYPE5.call(c, 0x002b_4c78)?;
    let crowd = c.g[V0][0] != 0;
    c.g[V0][0] = 1;
    if crowd {
        c.cycles += 2;
        c.sw(wti_upd_field(c, WTI_UPD_CROWD), 1);
    } else {
        c.cycles += 1;
        c.sw(wti_upd_field(c, WTI_UPD_CROWD), 0);
    }

    // Sound triggers: not while the same sound is already active.
    c.cycles += 3;
    c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_CROWD));
    if c.g[V0][0] == 0 {
        c.cycles += 7;
        wti_upd_load_manager(c);
        c.g[A3][0] = c.g[S6][0];
        c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_ID));
        c.g[A2][0] = c.lw(wti_upd_field(c, WTI_UPD_KEY));
        WTI_UPD_IS_DUPLICATE_ACTIVE.call(c, 0x002b_4cac)?;
        if c.g[V0][0] != 0 {
            return wti_upd_reset(c, frame);
        }
        c.cycles += 1;
    }
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));

    // The trigger's info: type, sample, deferred flag (on the frame).
    c.cycles += 12;
    c.g[A0][0] = c.g[S6][0];
    c.g[T1][0] = c.lw(wti_upd_field(c, WTI_UPD_OWNER));
    c.g[A2][0] = c.g[SP][0];
    c.g[A3][0] = c.g[SP][0] | 0x4;
    c.g[T0][0] = c.g[SP][0] | 0x8;
    c.g[T2][0] = 0;
    WTI_UPD_GET_INFO.call(c, 0x002b_4cd4)?;
    c.g[A0][0] = c.lw(sp(c));
    c.g[V1][0] = c.lw(sp(c).wrapping_add(0x4));
    c.sw(wti_upd_field(c, WTI_UPD_BANK), c.g[A0][0]);
    let found = c.g[V0][0] != 0;
    c.sw(wti_upd_field(c, WTI_UPD_SAMPLE), c.g[V1][0]);
    if !found {
        return wti_upd_reset(c, frame);
    }
    c.cycles += 3;
    c.g[V0][0] = c.lw(sp(c).wrapping_add(0x8));
    let deferred = c.g[V0][0] != 0;
    c.g[V0][0] = WTI_UPD_NO_HANDLE;
    if deferred {
        wti_upd_store_handle(c, frame);
        return Ok(());
    }

    // Type 3: the owning rider's trigger only, alone, its bank loaded (s0:
    // the load result, -1 for other types).
    c.cycles += 3;
    c.g[V0][0] = WTI_UPD_BANKED_TYPE;
    let banked = c.g[A0][0] == c.g[V0][0];
    c.g[S0][0] = u64::MAX;
    if banked {
        c.cycles += 9;
        call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_4d08)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = u64::MAX;
        call_ptr(c, WTI_UPD_FIND_RIDER, 0x002b_4d14)?;
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x870));
        c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_OWNER));
        let other_rider = c.g[V1][0] != c.g[V0][0];
        wti_upd_load_manager(c);
        if other_rider {
            return wti_upd_reset(c, frame);
        }
        c.cycles += 4;
        c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));
        WTI_UPD_COUNT_ACTIVE_OTHERS.call(c, 0x002b_4d2c)?;
        let others = (c.g[V0][0] as i64) > 0;
        c.g[A0][0] = sx(wti_upd_field(c, WTI_UPD_BANK_NAME));
        if others {
            return wti_upd_reset(c, frame);
        }
        c.cycles += 6;
        c.g[A1][0] = WTI_UPD_EMPTY_NAME as u64;
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, WTI_UPD_STRCMP, 0x002b_4d44)?;
        let named = c.g[V0][0] != 0;
        c.g[A0][0] = c.g[S6][0];
        if !named {
            // No bank name yet: ask the manager for it.
            c.cycles += 5;
            c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));
            c.g[A2][0] = c.g[S0][0];
            WTI_UPD_GET_NAME.call(c, 0x002b_4d58)?;
            if c.g[V0][0] == 0 {
                return wti_upd_reset(c, frame);
            }
        }
        c.cycles += 7;
        call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_4d68)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[V0][0];
        c.g[A2][0] = c.g[SP][0];
        WTI_UPD_LOAD_TRIGGER_BANK.call(c, 0x002b_4d78)?;
        c.g[S0][0] = c.g[V0][0];
    }

    // Flag-4 triggers: only when `WasPlayed` (which also marks the id as
    // the last one) reports the id played.
    c.cycles += 5;
    wti_upd_load_manager(c);
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));
    WTI_UPD_IS_FLAG4.call(c, 0x002b_4d88)?;
    let one_shot = c.g[V0][0] != 0;
    wti_upd_load_manager(c);
    if one_shot {
        c.cycles += 4;
        c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_ID));
        WTI_UPD_WAS_PLAYED.call(c, 0x002b_4d98)?;
        if c.g[V0][0] == 0 {
            return wti_upd_reset(c, frame);
        }
    }

    // Type 3 waits until the bank is loaded (LoadTriggerBank returned 1).
    c.cycles += 4;
    c.g[V1][0] = c.lw(sp(c));
    c.g[V0][0] = WTI_UPD_BANKED_TYPE;
    let banked = c.g[V1][0] == c.g[V0][0];
    wti_upd_load_manager(c);
    if banked {
        c.cycles += 3;
        c.g[V0][0] = 1;
        let not_loaded = c.g[S0][0] != c.g[V0][0];
        frame.restore(c, S0, 0x80);
        if not_loaded {
            return Ok(());
        }
        c.cycles += 1;
        wti_upd_load_manager(c);
    }

    // Flag-8 triggers start only when crossed.
    c.cycles += 4;
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));
    WTI_UPD_IS_FLAG8.call(c, 0x002b_4dc8)?;
    let on_crossing = c.g[V0][0] != 0;
    wti_upd_load_manager(c);
    if !on_crossing {
        c.cycles += 1;
        c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_CROWD));
    } else {
        c.cycles += 5;
        c.g[A2][0] = c.g[S6][0];
        c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_ID));
        WTI_UPD_CHECK_CROSSING.call(c, 0x002b_4ddc)?;
        if c.g[V0][0] != 0 {
            c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_CROWD));
        } else {
            c.cycles += 1;
            c.g[V0][0] = WTI_UPD_NO_HANDLE;
            wti_upd_store_handle(c, frame);
            return Ok(());
        }
    }

    c.cycles += 2;
    if c.g[V0][0] != 0 {
        // Crowd: push the play parameters, set up the voice, add a source.
        c.cycles += 31;
        call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_4e04)?;
        c.g[A0][0] = c.g[V0][0];
        WTI_UPD_PUSH_PLAY_PARAMS.call(c, 0x002b_4e0c)?;
        call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_4e14)?;
        c.g[A2][0] = 0x18;
        wti_upd_volume(c, A3, T0, A2, 0);
        wti_upd_voice_tail(c, 0x002b_4ebc, 16)?;
        c.g[A1][0] = c.lw(sp(c).wrapping_add(0x4));
        c.g[A0][0] = c.g[V0][0];
        WTI_UPD_ADD_SOURCE.call(c, 0x002b_4fa0)?;
    } else {
        // Sound: queue the info's bank and sample, play it.
        wti_upd_queue_sound(c, 0x002b_4fa8, true)?;
        wti_upd_volume(c, A2, A3, S3, 2);
        wti_upd_voice_tail(c, 0x002b_55ac, 15)?;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, WTI_UPD_PLAY_PUSHED, 0x002b_568c)?;
    }
    c.sw(wti_upd_field(c, WTI_UPD_HANDLE), c.g[V0][0]);
    wti_upd_done(c, frame);
    Ok(())
}

/// Handle != -1 (a0 = the manager): restart on a new crossing, else follow
/// the volume.
pub(crate) fn wti_upd_running(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 4;
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_INDEX));
    WTI_UPD_IS_FLAG8.call(c, 0x002b_528c)?;
    let on_crossing = c.g[V0][0] != 0;
    wti_upd_load_manager(c);
    if on_crossing {
        c.cycles += 5;
        c.g[A2][0] = c.g[S6][0];
        c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_ID));
        WTI_UPD_CHECK_CROSSING.call(c, 0x002b_52a0)?;
        let crossed = c.g[V0][0] != 0;
        c.g[V0][0] = WTI_UPD_NO_HANDLE;
        if crossed {
            // Stop the old sound (0.1 s fade), queue and play it again.
            c.cycles += 3;
            c.g[V1][0] = c.lw(wti_upd_field(c, WTI_UPD_HANDLE));
            if c.g[V1][0] != c.g[V0][0] {
                c.cycles += 9;
                call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_52bc)?;
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
                c.g[A2][0] = 1;
                c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_HANDLE));
                c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                let fade = (c.g[GP][0] as u32).wrapping_sub(WTI_UPD_GP_FADE);
                c.lwc1(12, fade);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d8));
                WTI_UPD_STOP_HANDLE.call(c, 0x002b_52d8)?;
            }
            wti_upd_queue_sound(c, 0x002b_52d8, false)?;
            wti_upd_volume(c, A2, A3, S3, 0);
            wti_upd_voice_tail(c, 0x002b_55ac, 15)?;
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, WTI_UPD_PLAY_PUSHED, 0x002b_568c)?;
            c.sw(wti_upd_field(c, WTI_UPD_HANDLE), c.g[V0][0]);
            wti_upd_done(c, frame);
            return Ok(());
        }
    }

    // Not (re)crossed: follow the volume of what is playing.
    c.cycles += 3;
    c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_CROWD));
    let crowd = c.g[V0][0] != 0;
    c.g[V0][0] = WTI_UPD_NO_HANDLE;
    c.cycles += 3;
    c.g[V1][0] = c.lw(wti_upd_field(c, WTI_UPD_HANDLE));
    let silent = c.g[V1][0] == c.g[V0][0];
    frame.restore(c, S0, 0x80);
    if silent {
        return Ok(());
    }
    if crowd {
        c.cycles += 13;
        call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_56b4)?;
        c.g[AT][0] = 0x42fe_0000; // 127.0
        c.mtc1(AT, 1);
        c.g[A0][0] = c.g[V0][0];
        c.lwc1(0, wti_upd_field(c, WTI_UPD_VOLUME));
        c.mul_s(0, 0, 1);
        c.cvt_w_s(1, 0);
        c.mfc1(A2, 1);
        c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_HANDLE));
        WTI_UPD_SET_SOURCE_PARAM.call(c, 0x002b_56d8)?;
        frame.restore(c, S0, 0x80);
        return Ok(());
    }
    c.cycles += 10;
    call_ptr(c, WTI_UPD_GET_AUDIO, 0x002b_56f4)?;
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
    c.g[A2][0] = 1;
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_HANDLE));
    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d8));
    WTI_UPD_FIND_INSTANCE.call(c, 0x002b_570c)?;
    let found = c.g[V0][0] != 0;
    frame.restore(c, S0, 0x80);
    if !found {
        return Ok(());
    }
    // The instance's volume byte (+0x64) = volume * 127.
    c.cycles += 6;
    c.lwc1(0, wti_upd_field(c, WTI_UPD_VOLUME));
    c.g[AT][0] = 0x42fe_0000;
    c.mtc1(AT, 1);
    c.mul_s(0, 0, 1);
    c.cvt_w_s(1, 0);
    c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0x64));
    wti_upd_done(c, frame);
    Ok(())
}

/// One `table[cur] = value` store of the push queue set-up: `idx` gets the
/// queue's current slot (`s0 + 0x1f4`), `base` the table at `s1 + off`.
pub(crate) fn wti_upd_queue_store(
    c: &mut Cpu,
    idx: usize,
    base: usize,
    off: u32,
    shift: u32,
    field: u32,
    value: u64,
) {
    c.g[idx][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
    c.g[base][0] = c.lw((c.g[S1][0] as u32).wrapping_add(off));
    c.g[idx][0] = sx((c.g[idx][0] as u32) << shift);
    c.g[idx][0] = sx((c.g[idx][0] as u32).wrapping_add(c.g[base][0] as u32));
    c.sw((c.g[idx][0] as u32).wrapping_add(field), value);
}

/// Open a new slot on the audio system's push queue (the inlined
/// `SFX_PushDefault`): copy the 24-byte default entry, reset the slot's
/// per-sound tables (fade 100/90/50, volume 127, flag 1) and set its bank
/// and sample (from the info on the frame, or kept in the instance for a
/// restart). `base` is the compiled block's address (the return addresses
/// follow from it).
pub(crate) fn wti_upd_queue_sound(c: &mut Cpu, base: u32, from_frame: bool) -> Flow {
    c.cycles += 164;
    c.g[S3][0] = 0x18;
    call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x8)?;
    c.g[S2][0] = c.g[V0][0];
    c.g[S4][0] = if from_frame {
        c.lw(sp(c))
    } else {
        c.lw(wti_upd_field(c, WTI_UPD_BANK))
    };
    c.g[S0][0] = c.lw(c.g[S2][0] as u32);
    c.g[A1][0] = 0;
    c.g[S5][0] = if from_frame {
        c.lw(sp(c).wrapping_add(0x4))
    } else {
        c.lw(wti_upd_field(c, WTI_UPD_SAMPLE))
    };
    c.g[A2][0] = 0x8;
    let mgr = c.g[S0][0] as u32;
    c.g[V0][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[S1][0] = sx(mgr.wrapping_add(0x1d8));
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
    c.sw(mgr.wrapping_add(0x1f4), c.g[V0][0]);
    // entries[cur] = the default entry (24 bytes, unaligned copy).
    c.g[V1][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
    c.mult(0, V1, V1, S3);
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.ldl(V0, mgr.wrapping_add(0x1e3));
    c.ldr(V0, mgr.wrapping_add(0x1dc));
    c.ldl(A0, mgr.wrapping_add(0x1eb));
    c.ldr(A0, mgr.wrapping_add(0x1e4));
    c.ldl(A3, mgr.wrapping_add(0x1f3));
    c.ldr(A3, mgr.wrapping_add(0x1ec));
    let entry = c.g[V1][0] as u32;
    c.sdl(V0, entry.wrapping_add(0x7));
    c.sdr(V0, entry);
    c.sdl(A0, entry.wrapping_add(0xf));
    c.sdr(A0, entry.wrapping_add(0x8));
    c.sdl(A3, entry.wrapping_add(0x17));
    c.sdr(A3, entry.wrapping_add(0x10));
    // The target pointer (mgr + 0x1fc + 4 cur) and table 0x34.
    c.g[V0][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx(mgr.wrapping_add(c.g[V0][0] as u32));
    c.sw((c.g[V0][0] as u32).wrapping_add(0x1fc), 0);
    wti_upd_queue_store(c, V1, V0, 0x34, 2, 0, 0);
    // values[cur] = entries[cur].volume (signed byte).
    c.g[A3][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[A0][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
    c.g[A3][0] = sx((c.g[A3][0] as u32) << 2);
    c.mult(0, A0, A0, S3);
    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
    c.g[V1][0] = c.lb(c.g[A0][0] as u32);
    c.sw(c.g[A3][0] as u32, c.g[V1][0]);
    wti_upd_queue_store(c, V0, V1, 0x3c, 2, 0, 0);
    // memset(&queue[0x40 + 8 cur], 0, 8).
    c.g[A0][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[A0][0] = sx((c.g[A0][0] as u32) << 3);
    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
    call_ptr(c, WTI_UPD_MEMSET, base + 0xe4)?;
    // Constants of the stores below (fade 100/90/50, volume 127, flag 1).
    c.g[A0][0] = 0x64;
    c.g[A1][0] = 0x5a;
    c.g[A2][0] = 0x32;
    c.g[A3][0] = 0x7f;
    let mgr = c.g[S0][0] as u32;
    c.g[V1][0] = c.lw(mgr.wrapping_add(0x1f4));
    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.sw(c.g[V1][0] as u32, 0);
    c.g[T0][0] = 1;
    wti_upd_queue_store(c, V0, V1, 0x64, 2, 0, 0);
    wti_upd_queue_store(c, V1, V0, 0x68, 2, 0, 0);
    wti_upd_queue_store(c, V0, V1, 0x6c, 2, 0, 0);
    wti_upd_queue_store(c, V1, V0, 0x70, 4, 0x4, 0);
    let (fade0, fade1, fade2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
    wti_upd_queue_store(c, V0, V1, 0x70, 4, 0x0, fade0);
    wti_upd_queue_store(c, V1, V0, 0x70, 4, 0x8, fade1);
    wti_upd_queue_store(c, V0, V1, 0x70, 4, 0xc, fade2);
    wti_upd_queue_store(c, V1, V0, 0x74, 2, 0, 0);
    wti_upd_queue_store(c, V0, V1, 0x80, 2, 0, 0);
    wti_upd_queue_store(c, V1, V0, 0x84, 2, 0, 0);
    let (volume, flag) = (c.g[A3][0], c.g[T0][0]);
    wti_upd_queue_store(c, V0, V1, 0x78, 2, 0, volume);
    wti_upd_queue_store(c, V1, V0, 0x7c, 2, 0, flag);
    // The system's bank[cur] and sample[cur].
    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.sw(c.g[V0][0] as u32, c.g[S4][0]);
    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    c.sw(c.g[V0][0] as u32, c.g[S5][0]);
    call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x230)?;
    Ok(())
}

/// `v0 = &values[cur]` (the queue in `sub`, the values table in `table`).
pub(crate) fn wti_upd_value_slot(c: &mut Cpu, sub: usize, table: usize) -> u32 {
    c.g[V0][0] = c.lw((c.g[sub][0] as u32).wrapping_add(0x1c));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[table][0] as u32));
    c.g[V0][0] as u32
}

/// The queued sound's volume (v0 = the audio system): `values[cur] =
/// (int)(volume * 127)`, then a0 = `&entries[cur]` and v0 = that value
/// clamped to 0..127 (stored as the entry's byte by the caller). `sub` and
/// `table` are the registers the compiled copy keeps the queue and the
/// values table in, `stride` the one holding 0x18, `high_cycles` what the
/// 127 clamp costs in this copy.
pub(crate) fn wti_upd_volume(
    c: &mut Cpu,
    sub: usize,
    table: usize,
    stride: usize,
    high_cycles: u64,
) {
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
    c.lwc1(0, wti_upd_field(c, WTI_UPD_VOLUME));
    c.g[A1][0] = c.lw(c.g[V1][0] as u32);
    c.g[AT][0] = 0x42fe_0000; // 127.0
    c.mtc1(AT, 1);
    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1f4));
    c.g[sub][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1d8));
    c.g[V1][0] = c.lw((c.g[sub][0] as u32).wrapping_add(0x38));
    c.mul_s(0, 0, 1);
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.cvt_w_s(1, 0);
    c.swc1(1, c.g[V0][0] as u32);
    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1f4));
    c.g[V1][0] = c.lw((c.g[sub][0] as u32).wrapping_add(0x1c));
    c.g[table][0] = c.lw((c.g[sub][0] as u32).wrapping_add(0x38));
    c.mult(0, A0, A0, stride);
    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
    c.g[A1][0] = c.lw((c.g[sub][0] as u32).wrapping_add(0x20));
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[table][0] as u32));
    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
    c.g[V0][0] = ((c.g[V0][0] as i64) < 127) as u64;
    let high = c.g[V0][0] == 0;
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
    if !high {
        c.cycles += 6;
        let slot = wti_upd_value_slot(c, sub, table);
        c.g[V1][0] = c.lw(slot);
        let negative = (c.g[V1][0] as i64) < 0;
        c.g[V0][0] = 0;
        if negative {
            return;
        }
    }
    c.cycles += 7;
    let slot = wti_upd_value_slot(c, sub, table);
    c.g[V1][0] = c.lw(slot);
    c.g[V1][0] = ((c.g[V1][0] as i64) < 127) as u64;
    if c.g[V1][0] == 0 {
        c.cycles += high_cycles;
        c.g[V0][0] = 0x7f;
    } else {
        c.cycles += 4;
        let slot = wti_upd_value_slot(c, sub, table);
        c.g[V0][0] = c.lbu(slot);
    }
}

/// The voice set-up after the volume (the inlined `voiceTail`): store the
/// entry's volume byte, the channel gain, for tracked sounds the target
/// pointer and its flags, the owner; return with v0 = the audio system.
/// `base` is the compiled block's address, `tail_cycles` the cost of its
/// last block.
pub(crate) fn wti_upd_voice_tail(c: &mut Cpu, base: u32, tail_cycles: u64) -> Flow {
    c.cycles += 17;
    c.sb(c.g[A0][0] as u32, c.g[V0][0]);
    call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x8)?;
    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
    call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x10)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 5;
    c.g[A2][0] = 0;
    call_ptr(c, WTI_UPD_GAIN_PTR, base + 0x20)?;
    // gains[cur] = the channel-5 gain pointer.
    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x214));
    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
    c.g[V0][0] = c.lw(wti_upd_field(c, WTI_UPD_HAS_TARGET));
    if c.g[V0][0] != 0 {
        c.cycles += 26;
        call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x4c)?;
        // targets[cur] = &self.target.
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
        c.g[A1][0] = sx(wti_upd_field(c, WTI_UPD_TARGET));
        c.g[V1][0] = c.lw(c.g[A0][0] as u32);
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x1fc), c.g[A1][0]);
        call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x6c)?;
        // tracked[cur] = 1.
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
        c.g[A1][0] = 1;
        c.g[V1][0] = c.lw(c.g[A0][0] as u32);
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24c));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.sw(c.g[V0][0] as u32, c.g[A1][0]);
        call_ptr(c, WTI_UPD_GET_AUDIO, base + 0x90)?;
        // table 0x7c [cur] = 0.
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x254));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, 0);
    }
    c.cycles += tail_cycles;
    call_ptr(c, WTI_UPD_GET_AUDIO, base + 0xb4)?;
    // owners[cur] = self.owner.
    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x118));
    c.g[A1][0] = c.lw(wti_upd_field(c, WTI_UPD_OWNER));
    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x23c));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    c.sw(c.g[V0][0] as u32, c.g[A1][0]);
    call_ptr(c, WTI_UPD_GET_AUDIO, base + 0xd8)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// cWorldSound_InsertEmitter (0x2b7318)

pub(crate) const INSERT_EMITTER_BOUNDS: Callee = Callee {
    addr: 0x002b_6cf8,
    f: ee::s08::cWorldSound_ComputeRegionBounds,
};

/// `void cWorldSound_InsertEmitter(cWorldSound* self, Trigger* trig)`
/// (0x2b7318): put a trigger with a shape region into the game module's
/// spatial hash (+0x20): compute its region bounds, mark it state 5, build
/// the `{min, 1} {max, 1}` box, take its spatial key and insert it at the
/// hash level the key selects (cell 0x50 / 0x28 / 0x14 offsets).
pub fn c_world_sound_insert_emitter(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S1, 0x60);
        frame.save(c, S0, 0x70);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x50);
        'restored: {
            if c.g[S1][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                frame.restore(c, S0, 0x70);
                if c.g[V0][0] == 0 {
                    break 'restored;
                }
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                c.g[A2][0] = c.g[SP][0];
                if c.g[V1][0] == 0 {
                    break 'restored;
                }
                c.cycles += 43;
                c.g[A3][0] = sx(frame.at(c, 0x10));
                INSERT_EMITTER_BOUNDS.call(c, 0x002b_7354)?; // (self, trig, &min, &max)
                call_ptr(c, 0x0028_b1c8, 0x002b_735c)?; // SSXAudioSystem_GetGameModule
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = 0x5;
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(1, 6);
                let sp_ = sp(c);
                c.g[A0][0] = sx(sp_.wrapping_add(0x40));
                c.lwc1(5, sp_);
                c.g[A1][0] = sx(sp_.wrapping_add(0x20));
                c.lwc1(4, sp_.wrapping_add(0x4));
                c.lwc1(0, sp_.wrapping_add(0x8));
                c.lwc1(1, sp_.wrapping_add(0x10));
                c.lwc1(2, sp_.wrapping_add(0x14));
                c.lwc1(3, sp_.wrapping_add(0x18));
                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                // box = {min, 1}, {max, 1} at sp+0x20
                c.swc1(5, sp_.wrapping_add(0x20));
                c.swc1(4, sp_.wrapping_add(0x24));
                c.swc1(0, sp_.wrapping_add(0x28));
                c.swc1(1, sp_.wrapping_add(0x30));
                c.swc1(2, sp_.wrapping_add(0x34));
                c.swc1(3, sp_.wrapping_add(0x38));
                c.swc1(6, sp_.wrapping_add(0x3c));
                c.swc1(6, sp_.wrapping_add(0x2c));
                call_ptr(c, 0x0032_8f28, 0x002b_73b4)?; // SpatialKey_FromAABB(&key, &box)
                                                        // The level: key fields (+4, +8, +0xc) > -1 pick 0, 0x28, 0x14 steps.
                c.g[V0][0] = c.lw(sp_.wrapping_add(0x44));
                c.g[A3][0] = 0xffff_ffff_ffff_ffff;
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = c.lw(sp_.wrapping_add(0x48));
                c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[A2][0] = c.lw(sp_.wrapping_add(0x4c));
                if c.g[V0][0] != 0 {
                    c.g[V1][0] = c.g[S0][0];
                }
                c.g[A1][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
                if c.g[A1][0] != 0 {
                    c.g[A0][0] = c.g[V1][0];
                }
                c.g[A2][0] = c.g[S1][0];
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                c.g[A1][0] = 0x2;
                if c.g[A3][0] == 0 {
                    c.g[A0][0] = c.g[V0][0];
                }
                c.g[A3][0] = sx(sp_.wrapping_add(0x40));
                call_ptr(c, 0x0032_8c20, 0x002b_73f8)?; // SpatialHash_Insert(level, 2, trig, &key)
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x70);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    })
}

/// `void cWorldSound_ComputeRegionBounds(cWorldSound* self, Entry* entry, Vec3* lo, Vec3* hi)`: the world-space box of
/// a sound region: the union of its volume boxes (`cWorldSound_GetShapeBounds` per record), shifted by the
/// instance translation.
/// Transcribed from the generated body (registers, cycles and call order kept).
#[allow(
    unused_variables,
    unused_assignments,
    unreachable_code,
    unused_parens,
    unused_mut
)]
pub fn cworld_sound_compute_region_bounds(c: &mut Cpu) {
    ssx3_ee_rt::prof::enter(c, 0x002b6cf8);
    'b_2b6ea8: {
        c.cycles += 43;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x4544));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S1][0] = c.g[A2][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S5][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[S6][0] = c.g[A1][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S2][0] = c.g[A3][0];
        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
        c.g[S3][0] = 0u64;
        c.swc1(0, (c.g[SP][0] as u32));
        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
        c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
        c.ldr(2, (c.g[SP][0] as u32));
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
        c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x7));
        c.sdr(2, (c.g[S1][0] as u32));
        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x4540));
        c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
        c.swc1(1, (c.g[SP][0] as u32));
        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
        c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
        c.ldr(2, (c.g[SP][0] as u32));
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
        c.sdl(2, (c.g[S2][0] as u32).wrapping_add(0x7));
        c.sdr(2, (c.g[S2][0] as u32));
        c.sw((c.g[S2][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.g[S4][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
        c.g[V0][0] = c.lw((c.g[S4][0] as u32));
        c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x8));
        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        let t = (c.g[A0][0] as i64) <= 0;
        c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add((c.g[V0][0] as u32)));
        if t {
            break 'b_2b6ea8;
        } else {
            c.cycles += 3;
            c.g[FP][0] = 0x2;
            c.g[S7][0] = 0x3;
            c.g[A0][0] = c.g[S5][0];
            'l_2b6db0: loop {
                'b_2b6dd8: {
                    c.cycles += 10;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002b6dc0);
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.pc = 0x002b6f40;
                    ee::s08::f_002b6f40(c);
                    if c.pc != 0x002b6dc0 {
                        return;
                    }
                    c.lwc1(1, (c.g[SP][0] as u32));
                    c.lwc1(0, (c.g[S1][0] as u32));
                    c.c_lt_s(1, 0);
                    if c.fcc() {
                        c.swc1(1, (c.g[S1][0] as u32));
                        break 'b_2b6dd8;
                    } else {
                        break 'b_2b6dd8;
                    }
                }
                'b_2b6df0: {
                    c.cycles += 6;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x4));
                    c.c_lt_s(1, 0);
                    if c.fcc() {
                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x4));
                        break 'b_2b6df0;
                    } else {
                        break 'b_2b6df0;
                    }
                }
                'b_2b6e08: {
                    c.cycles += 6;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x8));
                    c.c_lt_s(1, 0);
                    if c.fcc() {
                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x8));
                        break 'b_2b6e08;
                    } else {
                        break 'b_2b6e08;
                    }
                }
                'b_2b6e20: {
                    c.cycles += 6;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(0, (c.g[S2][0] as u32));
                    c.c_lt_s(0, 1);
                    if c.fcc() {
                        c.swc1(1, (c.g[S2][0] as u32));
                        break 'b_2b6e20;
                    } else {
                        break 'b_2b6e20;
                    }
                }
                'b_2b6e38: {
                    c.cycles += 6;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x4));
                    c.c_lt_s(0, 1);
                    if c.fcc() {
                        c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0x4));
                        break 'b_2b6e38;
                    } else {
                        break 'b_2b6e38;
                    }
                }
                'b_2b6e50: {
                    c.cycles += 6;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x8));
                    c.c_lt_s(0, 1);
                    if c.fcc() {
                        c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0x8));
                        break 'b_2b6e50;
                    } else {
                        break 'b_2b6e50;
                    }
                }
                'b_2b6e98: {
                    'b_2b6e94: {
                        'b_2b6e90: {
                            c.cycles += 4;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32));
                            c.g[V0][0] = 0x1;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                            if t {
                                break 'b_2b6e90;
                            } else {
                                'b_2b6e78: {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] == 0u64;

                                    if t {
                                        break 'b_2b6e78;
                                    } else {
                                        c.cycles += 2;
                                        if c.g[V1][0] == 0u64 {
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
                                            break 'b_2b6e94;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[V0][0] =
                                                c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                                            if t {
                                                break 'b_2b6e98;
                                            } else {
                                                break 'b_2b6e78;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 2;
                                if c.g[V1][0] == c.g[FP][0] {
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30));
                                    break 'b_2b6e94;
                                } else {
                                    c.cycles += 2;
                                    if c.g[V1][0] == c.g[S7][0] {
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                                        break 'b_2b6e94;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                                        if t {
                                            break 'b_2b6e98;
                                        } else {
                                            break 'b_2b6e90;
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x30));
                        break 'b_2b6e94;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                    break 'b_2b6e98;
                }
                c.cycles += 4;
                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = c.g[S5][0];
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x002b6db0);
                    }
                    continue 'l_2b6db0;
                } else {
                    break 'b_2b6ea8;
                }
            }
        }
    }
    c.cycles += 37;
    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xc));
    c.lwc1(1, (c.g[S1][0] as u32));
    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x40));
    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x4));
    c.add_s(1, 1, 0);
    c.lwc1(3, (c.g[S1][0] as u32).wrapping_add(0x8));
    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
    c.swc1(1, (c.g[S1][0] as u32));
    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x44));
    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
    c.add_s(2, 2, 0);
    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x4));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x48));
    c.add_s(3, 3, 0);
    c.swc1(3, (c.g[S1][0] as u32).wrapping_add(0x8));
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x40));
    c.lwc1(0, (c.g[S2][0] as u32));
    c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x4));
    c.add_s(0, 0, 1);
    c.lwc1(3, (c.g[S2][0] as u32).wrapping_add(0x8));
    c.swc1(0, (c.g[S2][0] as u32));
    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x44));
    c.add_s(2, 2, 1);
    c.swc1(2, (c.g[S2][0] as u32).wrapping_add(0x4));
    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x48));
    c.add_s(3, 3, 0);
    c.swc1(3, (c.g[S2][0] as u32).wrapping_add(0x8));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
    c.pc = t;
    return;
}












/// `bool WorldTriggerManager_IsType3(TriggerManager* m, ...)` (0x2b6918):
/// asks `GetTriggerInfo` for the type of trigger 2 and returns whether that
/// type is 3.
pub fn world_trigger_manager_is_type3(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x20);
        c.g[T1][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0];
        c.g[A3][0] = c.g[SP][0] | 0x4;
        c.g[T0][0] = c.g[SP][0] | 0x8;
        c.g[T2][0] = 0x2;
        call_ptr(c, 0x002b_63d0, 0x002b_6938)?; // WorldTriggerManager_GetTriggerInfo
        c.g[V0][0] = Addr(sp(c)).lw(c);
        frame.restore_ra(c, 0x10);
        c.g[V0][0] ^= 0x3;
        c.g[V0][0] = (c.g[V0][0] < 0x1) as u64;
        frame.close(c);
        Ok(())
    })
}


/// Entry of `cWorldSound_UnlinkEmitter` (the dispatcher's entry `pc`).
pub(crate) const UNLINK_EMITTER_ENTRY: u32 = 0x002b_7410;

/// `cWorldSound_ComputeRegionBounds` (0x2b6cf8).
pub(crate) const WS_COMPUTE_REGION_BOUNDS: Callee = Callee {
    addr: 0x002b_6cf8,
    f: ee::s08::cWorldSound_ComputeRegionBounds,
};

/// `cWorldSound_RemoveEmitter` (0x2b77c0).
pub(crate) const WS_REMOVE_EMITTER: Callee = Callee {
    addr: 0x002b_77c0,
    f: ee::s08::cWorldSound_RemoveEmitter,
};

/// `void cWorldSound_UnlinkEmitter(self, e)` (0x2b7410): takes emitter `e` out of
/// the world-sound grid cell (and frees the cell's list when `e` was its last
/// instance) and removes it from the overlap list. A null `e` does nothing.
/// Written as the generated dispatcher's normal entry; any other `pc` (a resume
/// after an unwound callee or event) runs the generated body.
pub fn world_sound_unlink_emitter(c: &mut Cpu) {
    if c.pc != UNLINK_EMITTER_ENTRY {
        return world_sound_unlink_emitter_resume(c);
    }
    guest(c, unlink_emitter_body);
}

/// Native resume of `world_sound_unlink_emitter` (converted from the `generated` body): any entry
/// other than 0x002b7410, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn world_sound_unlink_emitter_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002b7410 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S2][0] = c.g[A0][0];
                    let t = c.g[S1][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[RA][0]);
                    if t {
                        pc = 0x002b75b4;
                        continue;
                    }
                    pc = 0x002b7430;
                    continue;
                }
                0x002b7430 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    if t {
                        pc = 0x002b75b8;
                        continue;
                    }
                    pc = 0x002b743c;
                    continue;
                }
                0x002b743c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = c.g[V1][0] == 0u64;
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x002b75b8;
                        continue;
                    }
                    pc = 0x002b744c;
                    continue;
                }
                0x002b744c => {
                    c.cycles += 50;
                    c.g[RA][0] = sx(0x002b7454);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002b6cf8,
                        f: ee::s08::cWorldSound_ComputeRegionBounds,
                    }
                    .call(c, 0x002b7454)?;
                    c.g[RA][0] = sx(0x002b745c);
                    call_ptr(c, 0x0028b1c8, 0x002b745c)?;
                    c.lwc1(6, c.g[SP][0] as u32);
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x20));
                    c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x38));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x3c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x002b74b8);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x002b74b8)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[A3][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A2][0] = c.g[S1][0];
                    if c.g[A3][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x002b7504);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x002b7504)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7514;
                    continue;
                }
                0x002b7514 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7520;
                    continue;
                }
                0x002b7520 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b752c;
                    continue;
                }
                0x002b752c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7538;
                    continue;
                }
                0x002b7538 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7544;
                    continue;
                }
                0x002b7544 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7550;
                    continue;
                }
                0x002b7550 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b755c;
                    continue;
                }
                0x002b755c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x002b7570;
                        continue;
                    }
                    pc = 0x002b7568;
                    continue;
                }
                0x002b7568 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7570;
                    continue;
                }
                0x002b7570 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0u64;
                    pc = 0x002b7578;
                    continue;
                }
                0x002b7578 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x002b7568) {
                            return Ok(());
                        }
                        pc = 0x002b7568;
                        continue;
                    }
                    pc = 0x002b7584;
                    continue;
                }
                0x002b7584 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b7578) {
                            return Ok(());
                        }
                        pc = 0x002b7578;
                        continue;
                    }
                    pc = 0x002b7590;
                    continue;
                }
                0x002b7590 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x002b7594;
                    continue;
                }
                0x002b7594 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002b75ac;
                        continue;
                    }
                    pc = 0x002b759c;
                    continue;
                }
                0x002b759c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b75a4);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x002b75a4)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[A0][0] = c.g[S2][0];
                    pc = 0x002b75ac;
                    continue;
                }
                0x002b75ac => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002b75b4);
                    c.g[A1][0] = c.g[S1][0];
                    Callee {
                        addr: 0x002b77c0,
                        f: ee::s08::cWorldSound_RemoveEmitter,
                    }
                    .call(c, 0x002b75b4)?;
                    pc = 0x002b75b4;
                    continue;
                }
                0x002b75b4 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    pc = 0x002b75b8;
                    continue;
                }
                0x002b75b8 => {
                    c.cycles += 5;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002b7410, 0x002b75cc);
                    return Ok(());
                }
            }
        }
    });
}

pub(crate) fn unlink_emitter_body(c: &mut Cpu) -> Flow {
    c.cycles += 8;
    let f = Frame::open(c, 0x90);
    f.save(c, S1, 0x70);
    f.save(c, S2, 0x60);
    c.g[S1][0] = c.g[A1][0];
    f.save(c, S0, 0x80);
    c.g[S2][0] = c.g[A0][0];
    let null_e = c.g[S1][0] == 0;
    f.save_ra(c, 0x50);
    if null_e {
        return unlink_emitter_exit_full(c, f);
    }
    // 0x2b7430: the grid cell of the emitter.
    c.cycles += 3;
    let cell = oc1052_at(c, S1, 0xc).lw(c);
    c.g[V0][0] = cell;
    let no_cell = cell == 0;
    f.restore(c, S0, 0x80);
    if no_cell {
        return unlink_emitter_exit(c, f);
    }
    // 0x2b743c: the cell's first list entry.
    c.cycles += 4;
    let first = oc1052_at(c, S1, 0x10).lw(c);
    c.g[V0][0] = first;
    c.g[V1][0] = oc1052_at(c, V0, 4).lw(c);
    let no_entry = c.g[V1][0] == 0;
    c.g[A3][0] = sx(sp(c).wrapping_add(0x10));
    if no_entry {
        return unlink_emitter_exit(c, f);
    }
    // 0x2b744c: bounds of the emitter, then the audio and world calls.
    c.cycles += 50;
    c.g[A2][0] = c.g[SP][0];
    WS_COMPUTE_REGION_BOUNDS.call(c, 0x002b_7454)?;
    call_ptr(c, 0x0028_b1c8, 0x002b_745c)?;
    c.lwc1(6, sp(c));
    c.g[A0][0] = sx(sp(c).wrapping_add(0x40));
    c.lwc1(5, sp(c).wrapping_add(4));
    c.g[A1][0] = sx(sp(c).wrapping_add(0x20));
    c.lwc1(1, sp(c).wrapping_add(8));
    c.lwc1(2, sp(c).wrapping_add(0x10));
    c.lwc1(3, sp(c).wrapping_add(0x14));
    c.lwc1(4, sp(c).wrapping_add(0x18));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 0);
    c.g[S0][0] = oc1052_at(c, V0, 0x20).lw(c);
    c.swc1(6, sp(c).wrapping_add(0x20));
    c.swc1(5, sp(c).wrapping_add(0x24));
    c.swc1(1, sp(c).wrapping_add(0x28));
    c.swc1(2, sp(c).wrapping_add(0x30));
    c.swc1(3, sp(c).wrapping_add(0x34));
    c.swc1(4, sp(c).wrapping_add(0x38));
    c.swc1(0, sp(c).wrapping_add(0x3c));
    c.swc1(0, sp(c).wrapping_add(0x2c));
    let count = oc1052_at(c, S0, 0xa0).lw(c);
    let count = sx((count as u32).wrapping_add(1));
    c.g[V0][0] = count;
    oc1052_at(c, S0, 0xa0).sw(c, count);
    call_ptr(c, 0x0032_8f28, 0x002b_74b8)?;
    // 0x2b74b8: which of the two candidate cells the emitter belongs to.
    c.g[V0][0] = oc1052_at(c, SP, 0x44).lw(c);
    c.g[A3][0] = u64::MAX;
    c.g[A0][0] = oc1052_at(c, SP, 0x48).lw(c);
    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
    c.g[A1][0] = oc1052_at(c, SP, 0x4c).lw(c);
    if c.g[V0][0] != 0 {
        c.g[V1][0] = c.g[S0][0];
    }
    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
    if c.g[A0][0] != 0 {
        c.g[V0][0] = c.g[V1][0];
    }
    c.g[A1][0] = 2;
    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
    c.g[A2][0] = c.g[S1][0];
    if c.g[A3][0] != 0 {
        c.g[S0][0] = c.g[V0][0];
    }
    c.g[A0][0] = oc1052_at(c, S0, 0x10).lw(c);
    c.g[A3][0] = sx(sp(c).wrapping_add(0x40));
    c.g[T0][0] = c.g[S0][0];
    call_ptr(c, 0x0032_84b8, 0x002b_7504)?;
    // 0x2b7504 .. 0x2b755c: is any of the cell's six slots in use?
    c.g[V1][0] = oc1052_at(c, S0, 0x10).lw(c);
    c.g[V0][0] = oc1052_at(c, V1, 0).lw(c);
    let mut busy = c.g[V0][0] != 0;
    c.g[V0][0] = 0;
    if !busy {
        for off in [4u32, 8, 0xc, 0x10, 0x14, 0x18] {
            c.cycles += 3;
            c.g[V0][0] = oc1052_at(c, V1, off).lw(c);
            busy = c.g[V0][0] != 0;
            c.g[V0][0] = 0;
            if busy {
                break;
            }
        }
    }
    // Slot-scan tail: 0x2b755c (the last slot, then the walk over the rest).
    let mut walk = false;
    if !busy {
        c.cycles += 3;
        c.g[V0][0] = oc1052_at(c, V1, 0x1c).lw(c);
        let last_empty = c.g[V0][0] == 0;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
        if last_empty {
            walk = true;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
    }
    // 0x2b7570 .. 0x2b7590: walk the remaining slots, four at a time.
    if walk {
        c.cycles += 2;
        c.g[A0][0] = 0;
        loop {
            c.cycles += 3;
            c.g[V0][0] = oc1052_at(c, V1, 0).lw(c);
            let used = c.g[V0][0] != 0;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
            if used {
                if event_due(c) && deliver_event(c, 0x002b_7568) {
                    return Ok(());
                }
                c.cycles += 2;
                c.g[V0][0] = 0;
                break;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
            let more = c.g[V0][0] != 0;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(4));
            if more {
                if event_due(c) && deliver_event(c, 0x002b_7578) {
                    return Ok(());
                }
                continue;
            }
            c.cycles += 1;
            c.g[V0][0] = 1;
            break;
        }
    }
    // 0x2b7594: the cell is empty when V0 is 1: free its list.
    c.cycles += 2;
    let cell_empty = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S2][0];
    if cell_empty {
        c.cycles += 4;
        c.g[A0][0] = oc1052_at(c, S0, 0x10).lw(c);
        call_ptr(c, 0x0031_7e50, 0x002b_75a4)?;
        oc1052_at(c, S0, 0x10).sw(c, 0);
        c.g[A0][0] = c.g[S2][0];
    }
    // 0x2b75ac: unlink the emitter from the overlap list.
    c.cycles += 2;
    c.g[A1][0] = c.g[S1][0];
    WS_REMOVE_EMITTER.call(c, 0x002b_75b4)?;
    unlink_emitter_exit_full(c, f)
}

/// 0x2b75b4: restore `s0`, then the common epilogue.
pub(crate) fn unlink_emitter_exit_full(c: &mut Cpu, f: Frame) -> Flow {
    c.cycles += 1;
    f.restore(c, S0, 0x80);
    unlink_emitter_exit(c, f)
}

/// 0x2b75b8: restore `s1`, `s2` and `ra`, pop the frame.
pub(crate) fn unlink_emitter_exit(c: &mut Cpu, f: Frame) -> Flow {
    c.cycles += 5;
    f.restore(c, S1, 0x70);
    f.restore(c, S2, 0x60);
    f.restore_ra(c, 0x50);
    f.close(c);
    Ok(())
}






#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;


    use crate::difftest::events::driven;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;



    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;








    pub(crate) use crate::game::fe::feasyncfile::tests::alloc_base_setup;





    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_13 as SEEDS_7;



    pub(crate) use crate::game::fe::festatetrophyroom::tests::belib;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;










    pub(crate) use crate::game::movie::movieplayer::tests::W;







    use ssx3_ee as ee;











    // -----------------------------------------------------------------------
    // Looping helpers.


    driven!(gen_flag_all_active, ssx3_ee::s08::f_002b6a68__generated);

    


    #[test]
    fn world_trigger_is_type5_matches() {
        check(
            ssx3_ee::s08::f_002b5838__generated,
            world_trigger_is_type5,
            60,
            &|c, seed| {
                machine(c, seed, 0x2b58_38, 1);
                belib(c);
                c.g[A1][0] = (seed % 6) as u64;
                if seed % 2 == 0 {
                    w(c, GAME_GP + 0x21e4, DATA + 0x200);
                }
            },
        );
    }



    // ----------------------------------------------------------- triggers








    #[test]
    fn world_trigger_manager_any_trigger_flagged_matches() {
        check(
            ee::s08::f_002b6740__generated,
            world_trigger_manager_any_trigger_flagged,
            SEEDS_7,
            &alloc_base_setup(|c, _seed, _r| {
                let this = DATA;
                let sound = DATA + 0x800;
                w(c, W + 0x1000 + 0x4c, sound);
                w(c, DATA + 0xc00 + 0x8c, DATA + 0x900);
                w(c, DATA + 0x900 + 0x10, DATA + 0xa00);
                w(c, DATA + 0xa00, 1);
                w(c, DATA + 0xa00 + 4, 1);
                w(c, this + 0x33c, DATA + 0x1000);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (DATA + 0xc00) as u64;
            }),
        );
    }





    // -- 0x002b63d0 WorldTriggerManager_GetTriggerInfo ------------------



    /// `WorldTriggerManager_PlayTriggerSound`: muted (type 3), special
    /// (type 0: the real GetSpecialTriggerInfo's no-info path) and playable
    /// (type 1) triggers, ids inside and past the count; no event, the last
    /// event again, or a new one whose trigger ids (real
    /// cWorldSound_GetTriggerIds on an empty list, ids taken from the stack
    /// slots) are flagged or not (the real MarkPlayed); volumes below 0,
    /// inside, at and above 127; with or without a rider (the real
    /// GetRiderListenerIndex, in game or not). The push runs on the audio
    /// test world (real memset, gain lookup and `Audio_PlayPushedSound` with
    /// no bank). Not reached: a non-zero third info word (only trigger 0x4d,
    /// whose special path plays speech).
    #[test]
    fn world_trigger_manager_play_trigger_sound_matches() {
        use crate::difftest::{check, GAME_GP, SP as STACK_TOP};
        use crate::game::sound::soundsys::tests::audio;
        const MGR: u32 = audio::SYS + 0x8_0000;
        const TRIGGERS: u32 = MGR + 0x1000;
        const INFOS: u32 = MGR + 0x2000;
        const EVENT: u32 = MGR + 0x4000;
        const RIDER: u32 = MGR + 0x6000;
        check(
            ee::s08::f_002b5f60__generated,
            world_trigger_manager_play_trigger_sound,
            200,
            &|c, seed| {
                let mut r = audio::world(c, seed, 0x2b_5f60, 0x002b_5f60);
                c.bus.write32(GAME_GP + 0x410, audio::SYS); // SSXAudioSystem_GetInstance
                                                            // The manager: six triggers, nothing played yet.
                for i in 0..0x100 {
                    c.bus.write32(MGR + 4 * i, 0);
                }
                c.bus.write32(MGR + WTM_PLAY_TRIGGERS, TRIGGERS);
                c.bus.write32(MGR + WTM_PLAY_TRIGGER_COUNT, 6);
                c.bus.write32(MGR + WTM_PLAY_LAST_EVENT, EVENT + 0x100);
                c.bus.write32(MGR + 0x32c, 0x7777); // last played id
                for i in 0..8u32 {
                    let ty = match (seed + i) % 7 {
                        0 => 3,
                        1 => 0,
                        _ => 1,
                    };
                    let info = INFOS + 0x40 * i;
                    c.bus.write32(TRIGGERS + 8 * i, ty);
                    c.bus.write32(TRIGGERS + 8 * i + 4, info);
                    c.bus.write32(info + 4, (r.next_u32() % 2 == 0) as u32); // flag
                    c.bus.write32(info + 0x10, r.next_u32() % 4); // bank (none loaded)
                    c.bus.write32(info + 0x14, r.next_u32() % 256); // sample
                }
                // The event's trigger list (empty) and the stack slots
                // AnyTriggerFlagged reads the ids from.
                c.bus.write32(EVENT + 0x8c, EVENT + 0x200);
                c.bus.write32(EVENT + 0x200 + 0x10, EVENT + 0x300);
                c.bus.write32(EVENT + 0x300, 0);
                c.bus.write32(EVENT + 0x304, 0);
                let ids = STACK_TOP - 0xe0;
                for k in 0..4 {
                    c.bus.write32(ids + 4 * k, 0);
                }
                c.bus.write32(ids + 4 * (seed % 4), r.next_u32() % 8);
                // The rider: a fixed listener.
                c.bus.write32(RIDER + 0x874, 1);
                c.bus.write32(RIDER + 0x87c, 1);
                c.bus.write32(RIDER + 0x870, 3);
                // Arguments.
                c.g[A0][0] = sx(MGR);
                c.g[A1][0] = match seed % 4 {
                    0 => 0,
                    1 => sx(EVENT + 0x100),
                    _ => sx(EVENT),
                };
                c.g[A2][0] = (if seed % 5 == 4 {
                    r.next_u32() % 8
                } else {
                    r.next_u32() % 6
                }) as u64;
                c.g[A3][0] = if seed % 3 == 0 { 0 } else { sx(RIDER) };
                c.g[T0][0] = sx(match seed % 6 {
                    0 => (r.next_u32() % 100).wrapping_neg(),
                    1 => 127 + r.next_u32() % 100,
                    2 => 127,
                    3 => 0,
                    _ => r.next_u32() % 127,
                });
            },
        );
    }


    // -- 0x002b8190 cWorldSound_GetTriggerIds --------------------------------







    driven!(oc325_gen_trigger_ids, ee::s08::f_002b8190__generated);

    



    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::game::sound::soundsys::tests::audio;
    use std::sync::atomic::AtomicUsize;

    /// Fake control block: gate word, strcmp call count, results per callee
    /// (`+0x10 + 4 k`), the info record GetInfo writes (`+0x80`).
    pub(crate) const OC359_CTRL: u32 = DATA + 0x28_3000;

    pub(crate) const OC359_MAGIC: u32 = 0x0c35_9a11;

    pub(crate) const OC359_SELF: u32 = DATA + 0x28_0000;

    pub(crate) const OC359_RIDER: u32 = DATA + 0x28_1000;

    pub(crate) const OC359_SOUND: u32 = DATA + 0x28_2000;

    pub(crate) const OC359_MGR: u32 = DATA + 0x28_4000;

    pub(crate) const OC359_IS_TYPE5: u32 = 0;

    pub(crate) const OC359_IS_DUPLICATE: u32 = 1;

    pub(crate) const OC359_GET_INFO: u32 = 2;

    pub(crate) const OC359_FIND_RIDER: u32 = 3;

    pub(crate) const OC359_COUNT_OTHERS: u32 = 4;

    pub(crate) const OC359_STRCMP: u32 = 5;

    pub(crate) const OC359_GET_NAME: u32 = 6;

    pub(crate) const OC359_FLAG4: u32 = 7;

    pub(crate) const OC359_WAS_PLAYED: u32 = 8;

    pub(crate) const OC359_FLAG8: u32 = 9;

    pub(crate) const OC359_CROSSING: u32 = 10;

    pub(crate) const OC359_PUSH_PARAMS: u32 = 11;

    pub(crate) const OC359_STOP_HANDLE: u32 = 12;

    pub(crate) const OC359_SET_PARAM: u32 = 13;

    pub(crate) const OC359_FIND_INSTANCE: u32 = 14;

    /// strcmp after the first call (inside LoadTriggerBank and below).
    pub(crate) const OC359_STRCMP_LATER: u32 = 15;

    /// A gated fake: logs the call (`fakes::fake`), then returns the result
    /// the fixture scripted for this callee; GetInfo also writes the info
    /// record through its three pointer arguments.
    pub(crate) fn oc359_fake_call(c: &mut Cpu, addr: u32, slot: u32) {
        let record = [c.g[A2][0] as u32, c.g[A3][0] as u32, c.g[T0][0] as u32];
        let ra = c.g[RA][0] as u32;
        fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let mut slot = slot;
        if slot == OC359_STRCMP {
            let n = c.bus.read32(OC359_CTRL + 4);
            c.bus.write32(OC359_CTRL + 4, n + 1);
            if n > 0 {
                slot = OC359_STRCMP_LATER;
            }
        }
        c.g[V0][0] = sx(c.bus.read32(OC359_CTRL + 0x10 + 4 * slot));
        if slot == OC359_GET_INFO {
            for (i, p) in record.into_iter().enumerate() {
                let v = c.bus.read32(OC359_CTRL + 0x80 + 4 * i as u32);
                c.bus.write32(p, v);
            }
        }
    }

    macro_rules! oc359_fake {
        ($name:ident, $prev:ident, $addr:expr, $slot:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC359_CTRL) != OC359_MAGIC {
                    return fall_back(c, &$prev, $gen);
                }
                oc359_fake_call(c, $addr, $slot);
            }
        };
    }

    oc359_fake!(
        oc359_fake_is_type5,
        OC359_PREV_IS_TYPE5,
        0x002b_5838,
        OC359_IS_TYPE5,
        ee::s08::f_002b5838__generated
    );

    oc359_fake!(
        oc359_fake_is_duplicate,
        OC359_PREV_IS_DUPLICATE,
        0x002b_66e8,
        OC359_IS_DUPLICATE,
        ee::s08::f_002b66e8__generated
    );

    oc359_fake!(
        oc359_fake_get_info,
        OC359_PREV_GET_INFO,
        0x002b_5818,
        OC359_GET_INFO,
        ee::s08::f_002b5818__generated
    );

    oc359_fake!(
        oc359_fake_find_rider,
        OC359_PREV_FIND_RIDER,
        0x0028_5d98,
        OC359_FIND_RIDER,
        ee::s07::f_00285d98__generated
    );

    oc359_fake!(
        oc359_fake_count_others,
        OC359_PREV_COUNT_OTHERS,
        0x002b_6630,
        OC359_COUNT_OTHERS,
        ee::s08::f_002b6630__generated
    );

    oc359_fake!(
        oc359_fake_strcmp,
        OC359_PREV_STRCMP,
        0x0041_65a8,
        OC359_STRCMP,
        ee::s15::f_004165a8__generated
    );

    oc359_fake!(
        oc359_fake_get_name,
        OC359_PREV_GET_NAME,
        0x002b_5878,
        OC359_GET_NAME,
        ee::s08::f_002b5878__generated
    );

    oc359_fake!(
        oc359_fake_flag4,
        OC359_PREV_FLAG4,
        0x002b_67d8,
        OC359_FLAG4,
        ee::s08::f_002b67d8__generated
    );

    oc359_fake!(
        oc359_fake_was_played,
        OC359_PREV_WAS_PLAYED,
        0x002b_6808,
        OC359_WAS_PLAYED,
        ee::s08::f_002b6808__generated
    );

    oc359_fake!(
        oc359_fake_flag8,
        OC359_PREV_FLAG8,
        0x002b_6988,
        OC359_FLAG8,
        ee::s08::f_002b6988__generated
    );

    oc359_fake!(
        oc359_fake_crossing,
        OC359_PREV_CROSSING,
        0x002b_69b8,
        OC359_CROSSING,
        ee::s08::f_002b69b8__generated
    );

    oc359_fake!(
        oc359_fake_push_params,
        OC359_PREV_PUSH_PARAMS,
        0x002a_7468,
        OC359_PUSH_PARAMS,
        ee::s08::f_002a7468__generated
    );

    oc359_fake!(
        oc359_fake_stop_handle,
        OC359_PREV_STOP_HANDLE,
        0x002a_d5f0,
        OC359_STOP_HANDLE,
        ee::s08::f_002ad5f0__generated
    );

    oc359_fake!(
        oc359_fake_set_param,
        OC359_PREV_SET_PARAM,
        0x002a_7340,
        OC359_SET_PARAM,
        ee::s08::f_002a7340__generated
    );

    oc359_fake!(
        oc359_fake_find_instance,
        OC359_PREV_FIND_INSTANCE,
        0x002a_d550,
        OC359_FIND_INSTANCE,
        ee::s08::f_002ad550__generated
    );

    pub(crate) fn oc359_hook_all() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B5838),
            oc359_fake_is_type5,
            &OC359_PREV_IS_TYPE5,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B66E8),
            oc359_fake_is_duplicate,
            &OC359_PREV_IS_DUPLICATE,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B5818),
            oc359_fake_get_info,
            &OC359_PREV_GET_INFO,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00285D98),
            oc359_fake_find_rider,
            &OC359_PREV_FIND_RIDER,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6630),
            oc359_fake_count_others,
            &OC359_PREV_COUNT_OTHERS,
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            oc359_fake_strcmp,
            &OC359_PREV_STRCMP,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B5878),
            oc359_fake_get_name,
            &OC359_PREV_GET_NAME,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B67D8),
            oc359_fake_flag4,
            &OC359_PREV_FLAG4,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6808),
            oc359_fake_was_played,
            &OC359_PREV_WAS_PLAYED,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6988),
            oc359_fake_flag8,
            &OC359_PREV_FLAG8,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B69B8),
            oc359_fake_crossing,
            &OC359_PREV_CROSSING,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7468),
            oc359_fake_push_params,
            &OC359_PREV_PUSH_PARAMS,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD5F0),
            oc359_fake_stop_handle,
            &OC359_PREV_STOP_HANDLE,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7340),
            oc359_fake_set_param,
            &OC359_PREV_SET_PARAM,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD550),
            oc359_fake_find_instance,
            &OC359_PREV_FIND_INSTANCE,
        );
    }

    /// The audio test world (real `GetInstance`, memset, gain lookup,
    /// `LoadTriggerBank` on its bank-state path, `CrowdAudio_AddSource` with
    /// no crowd mixer, `Audio_PlayPushedSound` with no bank), the trigger
    /// manager queries and the crowd/bank-monitor calls faked with scripted
    /// results, and an instance not started (half the seeds), silent
    /// (-9999) or playing.
    pub(crate) fn oc359_update_setup(c: &mut Cpu, seed: u32) {
        let mut r = audio::world(c, seed, 0x2b_4c38, 0x002b_4c38);
        c.bus.write32(GAME_GP + 0x410, audio::SYS); // SSXAudioSystem_GetInstance
        c.bus.write32(GAME_GP + WTI_UPD_GP_MANAGER, OC359_MGR);
        c.bus.write32(audio::SYS + 0x18, 0); // no crowd mixer: AddSource returns -1
        if seed % 5 == 0 {
            c.bus.write32(LOG_UNWIND_AT, r.next_u32() % 12);
        }
        // Scripted callee results.
        c.bus.write32(OC359_CTRL, OC359_MAGIC);
        c.bus.write32(OC359_CTRL + 4, 0);
        let owner = r.next_u32() % 4;
        let results: [u32; 16] = [
            r.next_u32() % 2,                                       // IsType5
            (r.next_u32() % 5 == 0) as u32,                         // IsDuplicateActive
            (r.next_u32() % 8 != 0) as u32,                         // GetInfo
            OC359_RIDER,                                            // FindRider
            [0, 0, 0, u32::MAX, 1, 5][(r.next_u32() % 6) as usize], // CountActiveOthers
            r.next_u32() % 2,                                       // strcmp (bank name vs "")
            (r.next_u32() % 5 != 0) as u32,                         // GetName
            r.next_u32() % 2,                                       // IsTriggerFlag4
            (r.next_u32() % 4 != 0) as u32,                         // WasPlayed
            (r.next_u32() % 3 != 0) as u32,                         // IsTriggerFlag8
            (r.next_u32() % 4 != 0) as u32,                         // CheckCrossing
            r.next_u32(),                                           // PushPlayParams
            r.next_u32(),                                           // StopHandle
            r.next_u32(),                                           // SetSourceParam
            if r.next_u32() % 3 == 0 {
                0
            } else {
                OC359_SOUND
            }, // FindInstance
            0,                                                      // strcmp later: same bank
        ];
        for (k, v) in results.into_iter().enumerate() {
            c.bus.write32(OC359_CTRL + 0x10 + 4 * k as u32, v);
        }
        // The info record: type (3 = bank-loaded), sample, deferred flag.
        let kind = if r.next_u32() % 2 == 0 {
            3
        } else {
            r.next_u32() % 3
        };
        c.bus.write32(OC359_CTRL + 0x80, kind);
        c.bus.write32(OC359_CTRL + 0x84, r.next_u32() % 0x100);
        c.bus.write32(
            OC359_CTRL + 0x88,
            if r.next_u32() % 6 == 0 {
                r.next_u32() | 1
            } else {
                0
            },
        );
        // LoadTriggerBank's bank state for type 3: loaded (1), failed (2, -1).
        c.bus.write32(
            audio::TABLES + 0x1180 + 3 * 0x60,
            [1, 1, 1, 2, u32::MAX][(r.next_u32() % 5) as usize],
        );
        // The owning rider.
        c.bus.write32(
            OC359_RIDER + 0x870,
            if r.next_u32() % 5 == 0 {
                owner ^ 1
            } else {
                owner
            },
        );
        // The instance.
        let s = OC359_SELF;
        c.bus.write32(s + WTI_UPD_ID, r.next_u32() % 16);
        c.bus.write32(s + WTI_UPD_KEY, r.next_u32() % 16);
        c.bus.write32(s + WTI_UPD_INDEX, r.next_u32() % 16);
        let volume = match r.next_u32() % 6 {
            0 => 0xbf00_0000, // -0.5
            1 => 0x3f80_0000, // 1.0
            2 => 0x3fc0_0000, // 1.5
            3 => 0,
            _ => r.f32(1.0),
        };
        c.bus.write32(s + WTI_UPD_VOLUME, volume);
        c.bus.write32(s + WTI_UPD_HAS_TARGET, r.next_u32() % 2);
        let handle = if seed % 2 == 0 {
            u32::MAX
        } else if (seed / 2) % 3 == 0 {
            WTI_UPD_NO_HANDLE as u32
        } else {
            r.next_u32() % 0x40
        };
        c.bus.write32(s + WTI_UPD_HANDLE, handle);
        c.bus.write32(s + WTI_UPD_CROWD, r.next_u32() % 2);
        c.bus.write32(s + WTI_UPD_OWNER, owner);
        c.bus.write32(s + WTI_UPD_BANK_NAME, 0x6b6e_6162); // "bank"
        c.bus.write32(s + WTI_UPD_BANK_NAME + 4, 0);
        c.bus.write32(s + WTI_UPD_BANK, r.next_u32() % 4);
        c.bus.write32(s + WTI_UPD_SAMPLE, r.next_u32() % 0x100);
        c.g[A0][0] = sx(s);
    }

    /// `WorldTriggerInstance_Update`: not started (duplicates, no info,
    /// deferred, type 3 with the wrong rider / other instances / no name /
    /// the bank loaded or not, one-shots played or not, crossings or not,
    /// crowd and sound starts with volumes below 0, inside and above 127,
    /// tracked or not), and started (restart on a crossing with and without
    /// a handle to stop, crowd volume, sound-instance volume found or not,
    /// silent). Callees unwind at random calls on a fifth of the seeds.
    #[test]
    fn world_trigger_instance_update_matches() {
        oc359_hook_all();
        check(
            ee::s08::f_002b4c38__generated,
            world_trigger_instance_update,
            240,
            &oc359_update_setup,
        );
    }

    use crate::difftest::fakes::covered;

    pub(crate) use crate::game::ai::rider::tests::OC396_CTRL;
    pub(crate) use crate::game::ai::rider::tests::OC396_MAGIC;
    use std::ptr::addr_of_mut;

    pub(crate) use crate::game::ai::rider::tests::oc396_fake;
    pub(crate) use crate::game::ai::rider::tests::oc396_fake_call;

    oc396_fake!(
        oc396_fake_spatial_key,
        OC396_PREV_SPATIAL_KEY,
        0x0032_8f28,
        ee::s10::f_00328f28__generated
    );

    oc396_fake!(
        oc396_fake_spatial_insert,
        OC396_PREV_SPATIAL_INSERT,
        0x0032_8c20,
        ee::s10::f_00328c20__generated
    );

    /// A trigger with one or two sphere shapes (real bounds), the spatial
    /// key and insert faked; the key words on the stack decide the level.
    #[test]
    fn c_world_sound_insert_emitter_matches() {
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328F28),
            oc396_fake_spatial_key,
            &OC396_PREV_SPATIAL_KEY,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328C20),
            oc396_fake_spatial_insert,
            &OC396_PREV_SPATIAL_INSERT,
        );
        covered(
            ee::s08::f_002b7318__generated,
            c_world_sound_insert_emitter,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002b_7318, 2);
                c.pc = 0x002b_7318;
                c.bus.write32(OC396_CTRL, OC396_MAGIC);
                // The game module's spatial hash.
                let world = DATA + 0x1000;
                let module = DATA + 0x1100;
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(world + 0x84, module);
                c.bus.write32(module + 0x20, DATA + 0x1200);
                let trig = DATA + 0x2000;
                let region = DATA + 0x2100;
                let origin = DATA + 0x2200;
                c.bus
                    .write32(trig + 0xc, if seed % 7 == 0 { 0 } else { origin });
                c.bus.write32(trig + 0x10, region);
                for i in 0..3 {
                    c.bus.write32(origin + 0x40 + 4 * i, r.f32(100.0));
                }
                let n = if seed % 5 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 2
                };
                c.bus.write32(region, 1);
                c.bus.write32(region + 4, n);
                for k in 0..n {
                    let shape = region + 0xc + 0x1c * k;
                    c.bus.write32(shape, 0);
                    for i in 1..7 {
                        c.bus.write32(shape + 4 * i, r.f32(50.0));
                    }
                }
                c.bus.write32(GAME_GP - 0x4544, 1.0e30f32.to_bits());
                c.bus.write32(GAME_GP - 0x4540, (-1.0e30f32).to_bits());
                c.g[A0][0] = sx(DATA + 0x3000);
                c.g[A1][0] = if seed % 11 == 0 { 0 } else { sx(trig) };
            },
        );
    }

    /// `cWorldSound_ComputeRegionBounds`: `nvol` volume records of the four
    /// kinds (0x1c, 0x30, 0x30, 0x18 bytes; kind 4 is an unknown one that does
    /// not advance), the instance translation at +0x40, and the 10000 limits
    /// next to gp. The shape callee is the real leaf.
    #[test]
    fn cworld_sound_compute_region_bounds_matches() {
        check(
            ee::s08::f_002b6cf8__generated,
            cworld_sound_compute_region_bounds,
            300,
            &|c, seed| {
                let mut r = Rng(0x002b_6cf8 ^ (seed as u64) << 12);
                scramble(c, &mut r);
                c.g[GP][0] = sx(GAME_GP);
                let entry = DATA + 0x100;
                let info = DATA + 0x200;
                let obj = DATA + 0x300;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(entry);
                c.g[A2][0] = sx(DATA + 0x400);
                c.g[A3][0] = sx(DATA + 0x410);
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x4544), 10000.0f32.to_bits());
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x4540), (-10000.0f32).to_bits());
                c.bus.write32(entry + 0x10, info);
                c.bus.write32(entry + 0xc, obj);
                for i in 0..3 {
                    c.bus.write32(obj + 0x40 + 4 * i, r.f32(50.0));
                }
                let ntrig = r.next_u32() % 3;
                let nvol = (seed % 5) as i32 - 1;
                c.bus.write32(info, ntrig);
                c.bus.write32(info + 4, nvol as u32);
                let mut cur = info + 8 + 4 * ntrig;
                for i in 0..0x40u32 {
                    c.bus.write32(cur + 4 * i, r.f32(500.0));
                }
                for _ in 0..nvol.max(0) {
                    let kind = r.next_u32() % 5;
                    c.bus.write32(cur, kind);
                    cur += [0x1c, 0x30, 0x30, 0x18, 0][kind as usize];
                    // Later records start at the advanced cursor: random floats there.
                    for i in 0..0x10u32 {
                        c.bus.write32(cur + 4 * i + 4, r.f32(500.0));
                    }
                }
            },
        );
    }


    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC770_CTRL;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC770_MAGIC;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_CTRL;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_MAGIC;



    pub(crate) use crate::game::fe::ovtemplatedialog::tests::oc784_mail;





    macro_rules! oc770_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC770_CTRL) != OC770_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc770_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc770_fakes!(
        (
            oc770_fake_2b6c90,
            OC770_PREV_2B6C90,
            ee::s08::OVERRIDE_002B6C90,
            ee::s08::f_002b6c90__generated,
            0x002b_6c90
        ),
        (
            oc770_fake_227f80,
            OC770_PREV_227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc770_fake_23d5a8,
            OC770_PREV_23D5A8,
            ee::s06::OVERRIDE_0023D5A8,
            ee::s06::f_0023d5a8__generated,
            0x0023_d5a8
        ),
        (
            oc770_fake_14dc80,
            OC770_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc770_fake_14dd58,
            OC770_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc770_fake_152948,
            OC770_PREV_152948,
            ee::s01::OVERRIDE_00152948,
            ee::s01::f_00152948__generated,
            0x0015_2948
        ),
        (
            oc770_fake_23cc58,
            OC770_PREV_23CC58,
            ee::s06::OVERRIDE_0023CC58,
            ee::s06::f_0023cc58__generated,
            0x0023_cc58
        ),
        (
            oc770_fake_23caa0,
            OC770_PREV_23CAA0,
            ee::s06::OVERRIDE_0023CAA0,
            ee::s06::f_0023caa0__generated,
            0x0023_caa0
        ),
        (
            oc770_fake_23c8f0,
            OC770_PREV_23C8F0,
            ee::s06::OVERRIDE_0023C8F0,
            ee::s06::f_0023c8f0__generated,
            0x0023_c8f0
        ),
        (
            oc770_fake_152ba8,
            OC770_PREV_152BA8,
            ee::s01::OVERRIDE_00152BA8,
            ee::s01::f_00152ba8__generated,
            0x0015_2ba8
        ),
        (
            oc770_fake_241d40,
            OC770_PREV_241D40,
            ee::s06::OVERRIDE_00241D40,
            ee::s06::f_00241d40__generated,
            0x0024_1d40
        ),
        (
            oc770_fake_2c2540,
            OC770_PREV_2C2540,
            ee::s08::OVERRIDE_002C2540,
            ee::s08::f_002c2540__generated,
            0x002c_2540
        ),
        (
            oc770_fake_241aa0,
            OC770_PREV_241AA0,
            ee::s06::OVERRIDE_00241AA0,
            ee::s06::f_00241aa0__generated,
            0x0024_1aa0
        ),
        (
            oc770_fake_2c26d0,
            OC770_PREV_2C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            oc770_fake_354648,
            OC770_PREV_354648,
            ee::s11::OVERRIDE_00354648,
            ee::s11::f_00354648__generated,
            0x0035_4648
        ),
        (
            oc770_fake_319cc8,
            OC770_PREV_319CC8,
            ee::s10::OVERRIDE_00319CC8,
            ee::s10::f_00319cc8__generated,
            0x0031_9cc8
        ),
        (
            oc770_fake_317d70,
            OC770_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc770_fake_2e4d88,
            OC770_PREV_2E4D88,
            ee::s09::OVERRIDE_002E4D88,
            ee::s09::f_002e4d88__generated,
            0x002e_4d88
        ),
        (
            oc770_fake_416210,
            OC770_PREV_416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x0041_6210
        ),
        (
            oc770_fake_3e6448,
            OC770_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
    );



    /// The "first n calls return 1" counter of the fake for `addr`.
    pub(crate) fn oc784_count(addr: u32) -> u32 {
        DATA + 0x30_4000 + (addr & 0xffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (or 1 while its counter runs) unless it
    /// unwound.
    pub(crate) fn oc784_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc784_mail(addr));
        let count = c.bus.read32(oc784_count(addr));
        if count > 0 {
            c.bus.write32(oc784_count(addr), count - 1);
        }
        fakes::fake_call(c, addr);
        if c.pc == ra {
            if count > 0 {
                c.g[V0][0] = 1;
            } else if mail != 0 {
                c.g[V0][0] = match mail {
                    1 => 0,
                    m => (m - 3) as u64,
                };
            }
        }
    }

    macro_rules! oc784_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC784_CTRL) != OC784_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc784_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc784_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc784_fakes!(
        (
            oc784_fk_14dc80,
            OC784_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc784_fk_14dd58,
            OC784_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc784_fk_227f80,
            OC784_PREV_00227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc784_fk_152948,
            OC784_PREV_00152948,
            ee::s01::OVERRIDE_00152948,
            ee::s01::f_00152948__generated,
            0x0015_2948
        ),
        (
            oc784_fk_1d9948,
            OC784_PREV_001D9948,
            ee::s04::OVERRIDE_001D9948,
            ee::s04::f_001d9948__generated,
            0x001d_9948
        ),
        (
            oc784_fk_23ca28,
            OC784_PREV_0023CA28,
            ee::s06::OVERRIDE_0023CA28,
            ee::s06::f_0023ca28__generated,
            0x0023_ca28
        ),
        (
            oc784_fk_152688,
            OC784_PREV_00152688,
            ee::s01::OVERRIDE_00152688,
            ee::s01::f_00152688__generated,
            0x0015_2688
        ),
        (
            oc784_fk_14e048,
            OC784_PREV_0014E048,
            ee::s01::OVERRIDE_0014E048,
            ee::s01::f_0014e048__generated,
            0x0014_e048
        ),
        (
            oc784_fk_152ba8,
            OC784_PREV_00152BA8,
            ee::s01::OVERRIDE_00152BA8,
            ee::s01::f_00152ba8__generated,
            0x0015_2ba8
        ),
        (
            oc784_fk_2ade88,
            OC784_PREV_002ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc784_fk_317e30,
            OC784_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc784_fk_2ab9e0,
            OC784_PREV_002AB9E0,
            ee::s08::OVERRIDE_002AB9E0,
            ee::s08::f_002ab9e0__generated,
            0x002a_b9e0
        ),
        (
            oc784_fk_2ad848,
            OC784_PREV_002AD848,
            ee::s08::OVERRIDE_002AD848,
            ee::s08::f_002ad848__generated,
            0x002a_d848
        ),
        (
            oc784_fk_39fe00,
            OC784_PREV_0039FE00,
            ee::s13::OVERRIDE_0039FE00,
            ee::s13::f_0039fe00__generated,
            0x0039_fe00
        ),
        (
            oc784_fk_2b3eb0,
            OC784_PREV_002B3EB0,
            ee::s08::OVERRIDE_002B3EB0,
            ee::s08::f_002b3eb0__generated,
            0x002b_3eb0
        ),
        (
            oc784_fk_2a77f8,
            OC784_PREV_002A77F8,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8
        ),
        (
            oc784_fk_2a7c68,
            OC784_PREV_002A7C68,
            ee::s08::OVERRIDE_002A7C68,
            ee::s08::f_002a7c68__generated,
            0x002a_7c68
        ),
        (
            oc784_fk_2a7a20,
            OC784_PREV_002A7A20,
            ee::s08::OVERRIDE_002A7A20,
            ee::s08::f_002a7a20__generated,
            0x002a_7a20
        ),
        (
            oc784_fk_41aa88,
            OC784_PREV_0041AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88
        ),
        (
            oc784_fk_2a7ff8,
            OC784_PREV_002A7FF8,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8
        ),
        (
            oc784_fk_2b3ee8,
            OC784_PREV_002B3EE8,
            ee::s08::OVERRIDE_002B3EE8,
            ee::s08::f_002b3ee8__generated,
            0x002b_3ee8
        ),
        (
            oc784_fk_2a7f90,
            OC784_PREV_002A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90
        ),
        (
            oc784_fk_4165a8,
            OC784_PREV_004165A8,
            ee::s15::OVERRIDE_004165A8,
            ee::s15::f_004165a8__generated,
            0x0041_65a8
        ),
        (
            oc784_fk_2a7890,
            OC784_PREV_002A7890,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890
        ),
        (
            oc784_fk_20a380,
            OC784_PREV_0020A380,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020_a380
        ),
        (
            oc784_fk_317670,
            OC784_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc784_fk_39d860,
            OC784_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc784_fk_417828,
            OC784_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc784_fk_3a1000,
            OC784_PREV_003A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc784_fk_317f38,
            OC784_PREV_00317F38,
            ee::s10::OVERRIDE_00317F38,
            ee::s10::f_00317f38__generated,
            0x0031_7f38
        ),
        (
            oc784_fk_3e22f0,
            OC784_PREV_003E22F0,
            ee::s14::OVERRIDE_003E22F0,
            ee::s14::f_003e22f0__generated,
            0x003e_22f0
        ),
    );


    pub(crate) use crate::game::worldpainter::quadtree::tests::oc1052_machine;



    /// Gate word of this module's callee fakes: the fakes only record the
    /// call while [`OC1051_MAGIC`] is in RAM here, otherwise they run the body
    /// they replaced (so other tests see the real callees).
    pub(crate) const OC1051_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC1051_MAGIC: u32 = 0x1051_0a0a;

    pub(crate) fn gate_on(c: &mut Cpu) {
        c.bus.write32(OC1051_GATE, OC1051_MAGIC);
    }

    /// A gated fake for one callee: logs the call and returns to `ra` (or
    /// unwinds when the machine asks for it).
    macro_rules! oc1051_fake {
        ($fake:ident, $prev:ident, $addr:expr, $generated:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC1051_GATE) != OC1051_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                fakes::fake_call(c, $addr)
            }
        };
    }

    oc1051_fake!(
        oc1051_fake_003b58a0,
        OC1051_PREV_003B58A0,
        0x003b_58a0,
        ssx3_ee::s13::f_003b58a0__generated
    );

    oc1051_fake!(
        oc1051_fake_003b58d8,
        OC1051_PREV_003B58D8,
        0x003b_58d8,
        ssx3_ee::s13::f_003b58d8__generated
    );

    oc1051_fake!(
        oc1051_fake_003b65d0,
        OC1051_PREV_003B65D0,
        0x003b_65d0,
        ssx3_ee::s13::f_003b65d0__generated
    );

    oc1051_fake!(
        oc1051_fake_002b9f88,
        OC1051_PREV_002B9F88,
        0x002b_9f88,
        ssx3_ee::s08::f_002b9f88__generated
    );

    oc1051_fake!(
        oc1051_fake_002b4be0,
        OC1051_PREV_002B4BE0,
        0x002b_4be0,
        ssx3_ee::s08::f_002b4be0__generated
    );

    oc1051_fake!(
        oc1051_fake_002b5758,
        OC1051_PREV_002B5758,
        0x002b_5758,
        ssx3_ee::s08::f_002b5758__generated
    );

    oc1051_fake!(
        oc1051_fake_002b7410,
        OC1051_PREV_002B7410,
        0x002b_7410,
        ssx3_ee::s08::f_002b7410__generated
    );

    oc1051_fake!(
        oc1051_fake_00317e98,
        OC1051_PREV_00317E98,
        0x0031_7e98,
        ssx3_ee::s10::f_00317e98__generated
    );

    oc1051_fake!(
        oc1051_fake_00317e50,
        OC1051_PREV_00317E50,
        0x0031_7e50,
        ssx3_ee::s10::f_00317e50__generated
    );

    oc1051_fake!(
        oc1051_fake_002523a8,
        OC1051_PREV_002523A8,
        0x0025_23a8,
        ssx3_ee::s06::f_002523a8__generated
    );

    /// `GetTriggerInfo` also writes the trigger type through its out pointer
    /// (`a2`, the frame slot the caller reads back); the type comes from the
    /// gate block at `OC1051_GATE + 4`.
    pub(crate) static OC1051_PREV_002B63D0: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1051_fake_002b63d0(c: &mut Cpu) {
        if c.bus.read32(OC1051_GATE) != OC1051_MAGIC {
            return fakes::fall_back(
                c,
                &OC1051_PREV_002B63D0,
                ssx3_ee::s08::f_002b63d0__generated,
            );
        }
        let out = c.g[A2][0] as u32;
        let ty = c.bus.read32(OC1051_GATE + 4);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x002b_63d0);
        if c.pc == ra {
            c.bus.write32(out, ty);
        }
    }

    /// Hook every callee fake into its override slot (once per process).
    pub(crate) fn oc1051_install() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
            oc1051_fake_003b58a0,
            &OC1051_PREV_003B58A0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
            oc1051_fake_003b58d8,
            &OC1051_PREV_003B58D8,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B65D0),
            oc1051_fake_003b65d0,
            &OC1051_PREV_003B65D0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B9F88),
            oc1051_fake_002b9f88,
            &OC1051_PREV_002B9F88,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4BE0),
            oc1051_fake_002b4be0,
            &OC1051_PREV_002B4BE0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B5758),
            oc1051_fake_002b5758,
            &OC1051_PREV_002B5758,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B7410),
            oc1051_fake_002b7410,
            &OC1051_PREV_002B7410,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B63D0),
            oc1051_fake_002b63d0,
            &OC1051_PREV_002B63D0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            oc1051_fake_00317e98,
            &OC1051_PREV_00317E98,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            oc1051_fake_00317e50,
            &OC1051_PREV_00317E50,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
            oc1051_fake_002523a8,
            &OC1051_PREV_002523A8,
        );
    }





    #[test]
    fn world_trigger_manager_is_type3_matches() {
        oc1051_install();
        check(
            ssx3_ee::s08::f_002b6918__generated,
            world_trigger_manager_is_type3,
            300,
            &|c, seed| {
                let _ = machine(c, seed, 0x2b69_18, 1);
                gate_on(c);
                c.bus.write32(OC1051_GATE + 4, seed % 5);
            },
        );
    }


    #[test]
    fn world_sound_unlink_emitter_matches() {
        check(
            ee::s08::f_002b7410__generated,
            world_sound_unlink_emitter,
            300,
            &|c, seed| {
                oc1052_machine(c, seed, 0x1052_0001);
                c.pc = UNLINK_EMITTER_ENTRY;
                let emitter = DATA + 0x1000;
                c.g[A0][0] = sx(DATA + 0x2000);
                // Null emitter, a missing cell, a cell with no first entry, and the full path.
                c.g[A1][0] = if seed % 7 == 0 { 0 } else { sx(emitter) };
                c.bus
                    .write32(emitter + 0xc, if seed % 3 == 1 { 0 } else { DATA + 0x1100 });
                c.bus.write32(emitter + 0x10, DATA + 0x1200);
                c.bus
                    .write32(DATA + 0x1204, if seed % 3 == 2 { 0 } else { DATA + 0x1300 });
                c.bus.write32(DATA + 0x1300, seed);
                c.bus.write32(DATA + 0x1320, seed.wrapping_mul(3));
            },
        );
    }





    /// Gated fakes of the callees (hooked once per process; with the gate off
    /// they run the body they replaced).
    macro_rules! oc1548_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1548_CTRL) != OC1548_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*

        };
    }

    oc1548_fakes! {
    }



    // WorldPainter_StaticInit's callee cWorldSound_StaticInit.



}
