//! `src/animation/animsequencer.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
pub(crate) use crate::game::world::wscriptcache::DELETE_2 as DELETE;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------- AnimSequence

/// Direct-call targets of the animation functions (shard s10).
pub(crate) mod anim_callee {}

/// `AnimSequence` layout used here (tracks of 0x1c bytes from +0).
pub(crate) mod seq {}

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------- anim sequence

// ---------------------------------------------------------------------------
// AnimSeqList.

/// `void Foo_dtor(void* self, int flags)` (0x30 frame): run the destructor
/// `base`, then `__builtin_delete(self)` when bit 0 of `flags` is set.
///
/// The original reloads `s0` (`lq 16, 0x20(sp)`) *before* the delete branch, so
/// the delete call already sees the caller's `s0` — and so does its own frame
/// save. Reproduce that order.
pub(crate) fn dtor(c: &mut Cpu, base: Callee, ret_base: u32, ret_delete: u32) -> Flow {
    c.cycles += 10;
    let frame = Frame::open(c, 0x30);
    frame.save(c, S1, 0x10);
    frame.save(c, S0, 0x20);
    c.g[S1][0] = c.g[A0][0];
    frame.save_ra(c, 0);
    c.g[S0][0] = c.g[A1][0];
    base.call(c, ret_base)?;
    c.g[S0][0] &= 1;
    let keep = c.g[S0][0] == 0;
    frame.restore(c, S0, 0x20);
    if !keep {
        c.cycles += 3;
        c.g[A0][0] = c.g[S1][0];
        DELETE.call(c, ret_delete)?;
        frame.restore(c, S0, 0x20);
    }
    frame.restore(c, S1, 0x10);
    frame.restore_ra(c, 0);
    c.cycles += 4;
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Destructor thunks and vtable forwarders.

// ---------------------------------------------------------- AnimSequence_Save

// ---------------------------------------------------------------------------
// AnimSeqList_Save (0x3147f0)

// ---------------------------------------------------------------------------
// AnimSequence_RemoveEventTrigger (0x313ba8)

// ---------------------------------------------------------------------------
// AnimSeqList_PushNew (0x3142f8)

// ---------------------------------------------------------------------------
// AnimSeqList_PushLoopingAnim (0x314588)

// ---------------------------------------------------------------------------
// AnimSequence_AddTrigger.

// ---------------------------------------------------------------------------
// AnimSeqList_RemoveEventTrigger (0x314718)

// ---------------------------------------------------------------------------
// AnimSeqList_FadeOutAll (0x3146d0)

// ---------------------------------------------------------------------------
// AnimSeqList_Clear (0x314668)

/// `base + off` as a 32-bit guest address.
#[allow(dead_code)]
pub(crate) fn oc684_addr(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ AnimSequence

    pub(crate) use crate::game::ai::ai::tests::oc258_w32;

    /// The BE-library dummy at gp-0x1f04 and a dummy world at gp-0x848.
    pub(crate) fn oc258_env(c: &mut Cpu) {
        oc258_w32(c, GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
        let wld = DATA + 0x1000;
        oc258_w32(c, GAME_GP.wrapping_sub(0x848), wld);
        oc258_w32(c, wld + 0x84, DATA + 0x1200);
        oc258_w32(c, DATA + 0x1200 + 0x20, DATA + 0x3000);
        oc258_w32(c, DATA + 0x1200 + 0x28, DATA + 0x1400);
        oc258_w32(c, wld + 0x7c, DATA + 0x1500);
    }

    use crate::difftest::fakes::{self};

    // ------------------------------------------------ AnimSeqList_PushLoopingAnim

    /// Gate of the plain logged fakes below (without it they run what their
    /// slot held before).
    pub(crate) const ASL_CTRL: u32 = DATA + 0x5_9000;

    pub(crate) const ASL_MAGIC: u32 = 0x3145_88a5;

    macro_rules! asl_gated {
        ($name:ident, $addr:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(ASL_CTRL) != ASL_MAGIC {
                    return crate::difftest::fakes::fall_back(
                        c,
                        crate::difftest::fakes::prev_cell($name),
                        $gen,
                    );
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    asl_gated!(asl_fake_alloc, 0x0031_7d70, ee::s10::f_00317d70__generated);

    asl_gated!(asl_fake_ctor, 0x0031_3508, ee::s10::f_00313508__generated);

    asl_gated!(
        asl_fake_track_anim,
        0x0031_3c50,
        ee::s10::f_00313c50__generated
    );

    asl_gated!(
        asl_fake_track_time,
        0x0031_3cf0,
        ee::s10::f_00313cf0__generated
    );

    asl_gated!(
        asl_fake_track_loop,
        0x0031_3d40,
        ee::s10::f_00313d40__generated
    );

    pub(crate) fn asl_install_fakes() {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            asl_fake_alloc,
            crate::difftest::fakes::prev_cell(asl_fake_alloc),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00313508),
            asl_fake_ctor,
            crate::difftest::fakes::prev_cell(asl_fake_ctor),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00313C50),
            asl_fake_track_anim,
            crate::difftest::fakes::prev_cell(asl_fake_track_anim),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00313CF0),
            asl_fake_track_time,
            crate::difftest::fakes::prev_cell(asl_fake_track_time),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00313D40),
            asl_fake_track_loop,
            crate::difftest::fakes::prev_cell(asl_fake_track_loop),
        );
    }

    use crate::difftest::events::driven;

    driven!(oc300_gen_fade_out_all, ee::s10::f_003146d0__generated);

    driven!(oc320_gen_clear, ee::s10::f_00314668__generated);

    // -----------------------------------------------------------------------
    // Constructors and small drivers over fake callees.

    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    use crate::game::scripter::ssxscriptengine::tests::oc423_fake;
    use crate::game::scripter::ssxscriptengine::tests::oc423_fake_call;
    use crate::game::scripter::ssxscriptengine::tests::OC423_CTRL;
    use crate::game::scripter::ssxscriptengine::tests::OC423_MAGIC;

    use std::ptr::addr_of_mut;

    /// Where the bump allocator fake keeps its next block, and the value the
    /// plane-check fake stores as `worstCase`.
    pub(crate) const OC684_BUMP: u32 = OC423_CTRL + 0x100;

    #[allow(dead_code)]
    pub(crate) const OC684_WORST: u32 = OC423_CTRL + 0x80;

    pub(crate) fn oc684_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// Gate on, the scripted result words and the allocator heap start.
    pub(crate) fn oc684_gate(c: &mut Cpu) {
        oc684_w(c, OC423_CTRL, OC423_MAGIC);
        oc684_w(c, OC684_BUMP, DATA + 0x20_0000);
    }

    oc423_fake!(
        oc684_fake_alloc_buf,
        OC684_PREV_ALLOC_BUF,
        0x0032_df28,
        ee::s11::f_0032df28__generated
    );

    #[allow(dead_code)]
    pub(crate) static OC684_PREV_CHECK_PLANE: AtomicUsize = AtomicUsize::new(0);

    /// `SphereTree_checkPlaneCollision`: stores the seed's `worstCase` in the
    /// tree (`+0x94`).
    #[allow(dead_code)]
    pub(crate) fn oc684_fake_check_plane(c: &mut Cpu) {
        if c.bus.read32(OC423_CTRL) != OC423_MAGIC {
            return fall_back(c, &OC684_PREV_CHECK_PLANE, ee::s11::f_0032d208__generated);
        }
        let tree = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        oc423_fake_call(c, 0x0032_d208);
        if c.pc == ra {
            let worst = c.bus.read32(OC684_WORST);
            c.bus.write32(tree + 0x94, worst);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn oc684_hook_sphere_fakes() {
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0032DF28),
            oc684_fake_alloc_buf,
            &OC684_PREV_ALLOC_BUF,
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_0032D208),
            oc684_fake_check_plane,
            &OC684_PREV_CHECK_PLANE,
        );
    }
}
