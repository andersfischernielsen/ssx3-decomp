//! `src/fe/festateload.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
pub(crate) use crate::game::dirtysock::tagsunk::arg;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated crate's readable aliases, which dispatch through
// their override slot exactly as the generated `jal`/`call_indirect` does).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::EVENT_SELECT_ON_WIDGET_NOTIFY;

    pub const SONG_INSTANCE_PAUSE: Callee = Callee {
        addr: 0x002b_2018,
        f: ee::s08::SongInstance_Pause,
    };

    pub const SONG_INSTANCE_RESUME: Callee = Callee {
        addr: 0x002b_2070,
        f: ee::s08::SongInstance_Resume,
    };

    pub const WORLD_TRIGGER_MANAGER_DTOR: Callee = Callee {
        addr: 0x002b_5988,
        f: ee::s08::WorldTriggerManager_dtor,
    };

    pub const MODIFIER_BLOCK_FORWARD_V43: Callee = Callee {
        addr: 0x0035_3020,
        f: ee::s11::ModifierBlock_ForwardV43,
    };

    pub const MODIFIER_BLOCK_FORWARD_V42: Callee = Callee {
        addr: 0x0035_3098,
        f: ee::s11::ModifierBlock_ForwardV42,
    };

    pub const WSCRIPT_CACHE_SET_DATA: Callee = Callee {
        addr: 0x003a_cc50,
        f: ee::s13::tWScriptCache_SetData,
    };

    pub const CHAR_SELECT_UPDATE_RIDER_PREVIEW: Callee = Callee {
        addr: 0x0018_1ef0,
        f: ee::s02::cFEStateCharSelect_UpdateRiderPreview,
    };

    pub const CHAR_SETUP_UPDATE_RIDER_PREVIEW: Callee = Callee {
        addr: 0x0018_2ec0,
        f: ee::s02::cFEStateCharSetup_UpdateRiderPreview,
    };

    pub const BOLT_FILE_CACHE_INIT: Callee = Callee {
        addr: 0x0019_ce68,
        f: ee::s03::BoltFile_CacheInit,
    };

    pub const RIDER_PREVIEW_APPLY_TRANSFORM: Callee = Callee {
        addr: 0x0019_f2d0,
        f: ee::s03::FEModule_RiderPreviewApplyTransform,
    };

    pub const BE_LIBRARY_GET_INSTANCE: Callee = Callee {
        addr: 0x0014_dc80,
        f: ee::s01::BELibrary_GetInstance,
    };

    pub const BE_LIBRARY_GET_SAVE_DATA_SIZE: Callee = Callee {
        addr: 0x0014_e048,
        f: ee::s01::BELibrary_GetSaveDataSize,
    };

    // Cross-shard calls the generator emitted as `call_indirect` (libc and
    // the frontend base states).
    pub const STRLEN_COPY: u32 = 0x0041_66f4;
    // strcpy (newlib)

    pub const EA_MEM_FREE: u32 = 0x0031_7e98;

    pub const UI_STATE_V13: u32 = 0x0039_e510;
}

/// `gp`-relative globals used here.
pub(crate) mod g {

    /// The music player's song-instance pointer (`D_004A52D4` is at +0x21e4).
    pub const WORLD_TRIGGER_MANAGER: i32 = 0x21e4;

    /// The save buffer and its end (`BESaveInt`).
    pub const SAVE_BUFFER: i32 = -0x1ecc;

    pub const SAVE_BUFFER_END: i32 = -0x1ec8;

    /// The `BEOptionInt` singleton head.
    pub const BE_OPTION_SINGLETON: i32 = -0x1ee4;

    /// The bolt-file cache singleton.
    pub const BOLT_FILE_CACHE: i32 = -0x1784;
}

// ---------------------------------------------------------------------------
// Forwards into another virtual method of `this`.

// ---------------------------------------------------------------------------
// Front-end state hooks.

/// `if (EventSelect_OnWidgetNotify(self + off, a1, notify)) return 0x101;`
pub(crate) fn event_select_notify(c: &mut Cpu, off: u32, ret: u32) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[A0][0] = sx(arg(c, 0).wrapping_add(off));
        call_ptr(c, callee::EVENT_SELECT_ON_WIDGET_NOTIFY.addr, ret)?;
        c.g[V1][0] = 0x101;
        frame.restore_ra(c, 0);
        if c.g[V0][0] == 0 {
            c.g[V1][0] = 0;
        }
        c.g[V0][0] = c.g[V1][0];
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A `gp`-relative global address.
#[inline(always)]
pub(crate) fn glo(c: &Cpu, off: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Widget actions.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    // ------------------------------------------------------------- front end

    pub(crate) fn notify_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 0);
        c.g[A0][0] = sx(DATA + 0x4000);
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = match seed % 4 {
            0 => 6,
            1 => 9,
            2 => 8,
            _ => r.next_u32() as u64,
        };
    }

    /// Where test objects live (all within [`DATA`]).
    pub(crate) const OBJ: u32 = DATA;

    /// The behaviour library singleton (a zeroed dummy, so
    /// `BELibrary_GetInstance` neither constructs one nor reads the disc) and
    /// a world whose race manager holds one rider (rider loops in the sound
    /// and UI code would otherwise walk a garbage count and run away).
    pub(crate) fn globals(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x6_c000);
        let (world, ail, arr) = (DATA + 0x6_8000, DATA + 0x6_8100, DATA + 0x6_8200);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x84, ail);
        c.bus.write32(ail + 0xc, arr);
        c.bus.write32(arr + 8, 20);
        c.bus.write32(arr + 0x28, DATA + 0x6_8400);
        c.bus.write32(arr + 0x7c, 1);
    }

    /// Zero `n` words from the object page, so no callee reads a stale value.
    pub(crate) fn clear(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    // -----------------------------------------------------------------------
    // 0x1867a8 cFEStateEventSelect_OnWidgetAction.
}
