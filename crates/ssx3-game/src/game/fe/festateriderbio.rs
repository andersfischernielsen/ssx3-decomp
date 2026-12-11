//! `src/fe/festateriderbio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;
pub(crate) use crate::game::wscript::wscriptman::p;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0018_3d08,
    cfestateubertrick_set_button_icon,
    "cFEStateUberTrick_SetButtonIcon",
)];

/// Direct calls through the generated function (which dispatches into the
/// replacement when one is installed).
pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// `void cFEStateUberTrick_SetButtonIcon(self, Rect* rect)` (0x183d08): pass
/// the rect's size (scaled) to the icon widget, or hide it when there is no
/// rect.
pub fn cfestateubertrick_set_button_icon(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A1][0];
        c.swc1(20, frame.at(c, 0x40));
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        let no_rect = c.g[S0][0] == 0;
        c.mov_s(20, 12);
        if !no_rect {
            c.cycles += 33;
            c.g[V0][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = Addr(p(r32(c, V0), 0xa0)).lh(c);
            c.g[V1][0] = Addr(p(r32(c, V0), 0xa4)).lw(c);
            let getpos = r32(c, V1);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, getpos, 0x0018_3d44)?;
            c.lwc1(4, p(r32(c, S0), 0xc));
            c.g[A1][0] = c.g[SP][0];
            c.lwc1(2, p(r32(c, S0), 0x14));
            c.lwc1(3, p(r32(c, S0), 0x10));
            c.lwc1(1, p(r32(c, S0), 0x18));
            c.g[AT][0] = 0x43800000;
            c.mtc1(1, 0);
            c.sub_s(2, 2, 3);
            c.sub_s(1, 1, 4);
            c.g[V1][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.mul_s(0, 20, 0);
            c.mul_s(1, 1, 0);
            c.mul_s(2, 2, 0);
            c.swc1(1, p(r32(c, SP), 4));
            c.swc1(2, r32(c, SP));
            c.g[A0][0] = Addr(p(r32(c, V1), 0xa8)).lh(c);
            c.g[V0][0] = Addr(p(r32(c, V1), 0xac)).lw(c);
            let setpos = r32(c, V0);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, setpos, 0x0018_3d90)?;
            c.g[V1][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.g[A1][0] = 1;
            c.g[A0][0] = Addr(p(r32(c, V1), 0x48)).lh(c);
            c.g[V0][0] = Addr(p(r32(c, V1), 0x4c)).lw(c);
            let show = r32(c, V0);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, show, 0x0018_3da8)?;
        } else {
            c.cycles += 7;
            c.g[V0][0] = Addr(p(r32(c, S1), 8)).lw(c);
            c.g[A1][0] = 0;
            c.g[A0][0] = Addr(p(r32(c, V0), 0x48)).lh(c);
            c.g[V1][0] = Addr(p(r32(c, V0), 0x4c)).lw(c);
            let show = r32(c, V1);
            c.g[A0][0] = sx(p(r32(c, S1), r32(c, A0)));
            call_ptr(c, show, 0x0018_3dc8)?;
        }
        c.lq(S0, frame.at(c, 0x30));
        c.cycles += 5;
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        c.lwc1(20, frame.at(c, 0x40));
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cFEStateRiderDetail_OnActivate.

// ---------------------------------------------------------------------------
// SndPlayParams_dtor.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::vtable;

    use crate::difftest::DATA;

    pub(crate) use crate::game::ai::rider::tests::clear_2 as clear_3;
    pub(crate) use crate::game::sound::soundsys::tests::base_9 as base;

    pub(crate) use crate::game::sound::soundsys::tests::w;
    pub(crate) use crate::game::sound::soundsys::tests::wf;
    use ssx3_ee as ee;

    #[test]
    fn cfestateubertrick_set_button_icon_matches() {
        check(
            ee::s02::f_00183d08__generated,
            cfestateubertrick_set_button_icon,
            12,
            &|c, seed| {
                let mut r = base(c, seed, 0x183d08, 3);
                let this = DATA;
                clear_3(c, this, 0x400);
                c.g[A0][0] = this as u64;
                let rect = DATA + 0x200;
                clear_3(c, rect, 0x100);
                c.g[A1][0] = if seed % 3 == 0 { 0 } else { rect as u64 };
                c.f[12] = if seed % 2 == 0 {
                    1.0f32.to_bits()
                } else {
                    0.5f32.to_bits()
                };
                wf(c, rect + 0xc, 1.0);
                wf(c, rect + 0x10, 2.0);
                wf(c, rect + 0x14, 3.0);
                wf(c, rect + 0x18, 4.0);
                let vt = vtable(c, &mut r, &[0xa0, 0xa8, 0x48]);
                w(c, this + 8, vt);
            },
        );
    }
}
