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

    use ssx3_ee as ee;

    // ------------------------------------------------------------ AnimSequence

    // ------------------------------------------------ AnimSeqList_PushLoopingAnim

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

    #[allow(dead_code)]
    pub(crate) const OC684_WORST: u32 = OC423_CTRL + 0x80;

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
