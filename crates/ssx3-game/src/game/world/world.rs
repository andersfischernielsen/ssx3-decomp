//! `src/world/world.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::Callee;
use crate::call::Frame;
use crate::call::call_ptr;
use crate::call::guest;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {

    pub(crate) use crate::game::ai::rider::callee::STREAMER_GET_SECTION_COUNT;

    pub(crate) use crate::game::ai::rider::callee::WORLD_CACHE_LOAD;
    pub(crate) use crate::game::ai::rider::callee::WORLD_CACHE_RESET;
    pub(crate) use crate::game::ai::rider::callee::WSCRIPT_CACHE_ALLOC;
}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {

    pub(crate) use crate::game::fe::festaterewards::table_callee::BXSTRING_CTOR;
    pub(crate) use crate::game::fe::festaterewards::table_callee::BXSTRING_DTOR;

    pub(crate) use crate::game::fe::festaterewards::table_callee::SECTION_TABLE_CTOR;
}

/// `void World_Load(World* self, char* name, u32 flags)` (0x3a6ae0): reset and
/// load the world cache, allocate the script cache from the section count and
/// release the name string.
pub fn world_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[A0][0] = c.g[SP][0];
        c.g[S2][0] = c.g[A2][0];
        call_ptr(c, table_callee::BXSTRING_CTOR, 0x003a_6b08)?;
        c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
        callee::WORLD_CACHE_RESET.call(c, 0x003a_6b10)?;
        c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
        c.g[A2][0] = c.g[S2][0];
        c.g[A1][0] = c.g[S1][0];
        callee::WORLD_CACHE_LOAD.call(c, 0x003a_6b20)?;
        c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
        callee::STREAMER_GET_SECTION_COUNT.call(c, 0x003a_6b2c)?;
        c.g[A0][0] = Addr(c.g[S0][0] as u32).off(0x4).lw(c);
        c.g[A1][0] = c.g[V0][0];
        callee::WSCRIPT_CACHE_ALLOC.call(c, 0x003a_6b38)?;
        c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
        callee::STREAMER_GET_SECTION_COUNT.call(c, 0x003a_6b44)?;
        c.g[A0][0] = Addr(c.g[S0][0] as u32).off(0x8).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, table_callee::SECTION_TABLE_CTOR, 0x003a_6b50)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        call_ptr(c, table_callee::BXSTRING_DTOR, 0x003a_6b5c)?;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// World.

// ---------------------------------------------------------------------------
// World.

// ---------------------------------------------------------------------------
// World_GetSectionScriptFunc (0x3a6d18)
// ---------------------------------------------------------------------------

/// `Callee` for a named generated function (direct call through its alias).
macro_rules! oc435_callee {
    ($addr:expr, $f:path) => {
        Callee { addr: $addr, f: $f }
    };
}
pub(crate) use oc435_callee;

/// `void World_Load(World *w, a1, a2)` (0x3a6ae0): resets and loads the world
/// cache (`w->+0`), sizes the script caches by the streamer's section count
/// (`cWScriptCache_Alloc(w->+4, n)`, 0x2bb1d0 on `w->+8`), bracketed by a
/// 0x3182d8 / 0x318260 pair on a stack record. Frame 0x50 (s0..s2).
pub fn world_load_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[A0][0] = c.g[SP][0];
        c.g[S2][0] = c.g[A2][0];
        call_ptr(c, 0x0031_82d8, 0x003a_6b08)?;
        c.g[A0][0] = Addr(r32(c, S0)).lw(c);
        oc435_callee!(0x003a_7f90, ee::s13::cWorldCache_Reset).call(c, 0x003a_6b10)?;
        c.g[A0][0] = Addr(r32(c, S0)).lw(c);
        c.g[A2][0] = c.g[S2][0];
        c.g[A1][0] = c.g[S1][0];
        oc435_callee!(0x003a_7fc0, ee::s13::cWorldCache_Load).call(c, 0x003a_6b20)?;
        c.g[A0][0] = Addr(r32(c, S0)).lw(c);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x10));
        oc435_callee!(0x003a_9800, ee::s13::cWorldCache_StreamerGetSectionCount)
            .call(c, 0x003a_6b2c)?;
        c.g[A0][0] = Addr(r32(c, S0).wrapping_add(4)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        oc435_callee!(0x003a_c800, ee::s13::cWScriptCache_Alloc).call(c, 0x003a_6b38)?;
        c.g[A0][0] = Addr(r32(c, S0)).lw(c);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x10));
        oc435_callee!(0x003a_9800, ee::s13::cWorldCache_StreamerGetSectionCount)
            .call(c, 0x003a_6b44)?;
        c.g[A0][0] = Addr(r32(c, S0).wrapping_add(8)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x002b_b1d0, 0x003a_6b50)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x003a_6b5c)?;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    // -------------------------------------------------------------- world

    // ------------------------------------------------------- world / triggers

    /// Fixture objects live above the area the fakes' default results point
    /// into (`DATA..DATA + 0x40000`).
    pub(crate) const BASE_2: u32 = DATA + 0x4_0000;

    pub(crate) fn w_2(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }
}
