//! `src/fe/festatecharselect.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0018_1bd0,
    cfe_state_char_select_update_attribute_bars,
    "cFEStateCharSelect_UpdateAttributeBars",
)];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Frontend states.

// ---------------------------------------------------------------------------
// Front-end states: activate / refresh / shutdown hooks.

// ---------------------------------------------------------------------------
// FE state helpers.

/// `cFEStateCharSelect` preview fields driven by the sticks.
mod select_preview {}

/// `void cFEStateCharSelect::UpdateAttributeBars(self, rider, char)`
/// (0x181bd0): reads the seven human-rider stats (accel, edging, speed, spin,
/// stability, toughness, trick) from the BE stat interface, writes each into
/// its text field (`sprintf` + `cUIText_setAsciiString`, `"%.1f"` of
/// stat * 0.2) and progress bar (value 55 into `+0x80`, then `setValue`), then
/// the overall rating (sum rounded down to a multiple of 5, / 7) and sets the
/// human character on the rider manager.
pub fn cfe_state_char_select_update_attribute_bars(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 84;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x170));
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 24);
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[A2][0] = sx((c.g[A2][0] as u32) << 24);
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[V1][0] = 0x460000;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.g[S5][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[S4][0] = sx(((c.g[A2][0] as u32) as i32 >> 24) as u32);
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[V0][0] = 0x4a0000;
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.g[S6][0] = 0u64;
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.g[S7][0] = 0u64;
        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xb0), c.g[A0][0]);
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[RA][0]);
        c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2920));
        c.ldl(4, (c.g[A3][0] as u32).wrapping_add(0x7));
        c.ldr(4, c.g[A3][0] as u32);
        c.g[A1][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x8));
        c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7));
        c.sdr(4, c.g[SP][0] as u32);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x14));
        c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x13a8));
        c.lwl(8, (c.g[A3][0] as u32).wrapping_add(0x3));
        c.lwr(8, c.g[A3][0] as u32);
        c.swl(8, (c.g[SP][0] as u32).wrapping_add(0x13));
        c.swr(8, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A2][0] = 0x4;
        c.g[A1][0] = 0u64;
        call_ptr(c, 0x00416210, 0x00181c64)?;
        c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5a1c));
        call_ptr(c, 0x0014dc80, 0x00181c70)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x3;
        call_ptr(c, 0x0014dd58, 0x00181c7c)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148bc8, 0x00181c90)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x90), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148c68, 0x00181ca4)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x94), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148b78, 0x00181cb8)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x98), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148cb8, 0x00181ccc)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x9c), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148d58, 0x00181ce0)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148d08, 0x00181cf4)?;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xa4), c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[S4][0];
        call_ptr(c, 0x00148c18, 0x00181d08)?;
        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xa8), c.g[V0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0xb4), c.g[T0][0]);
        c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        'l_181d20: loop {
            'b_181ddc: {
                c.cycles += 18;
                c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x30));
                c.g[A0][0] = c.g[SP][0];
                c.sb((c.g[SP][0] as u32).wrapping_add(0x7), c.g[S0][0]);
                call_ptr(c, 0x00317670, 0x00181d30)?;
                c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x40));
                call_ptr(c, 0x0039d860, 0x00181d40)?;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb4));
                c.g[S1][0] = c.g[V0][0];
                c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                call_ptr(c, 0x00317670, 0x00181d50)?;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                call_ptr(c, 0x0039d860, 0x00181d60)?;
                let t = c.g[S1][0] == 0u64;
                c.g[S2][0] = c.g[V0][0];
                if t {
                    break 'b_181ddc;
                } else {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[A0][0] = 0xffffffffffffffff;
                    if t {
                        break 'b_181ddc;
                    } else {
                        c.cycles += 27;
                        c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                        c.g[S0][0] = 0u64;
                        c.mtc1(3, 12);
                        c.cvt_s_w(12, 12);
                        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            c.g[S0][0] = c.g[V1][0];
                        }
                        c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.mul_s(12, 12, 20);
                        call_ptr(c, 0x00413af8, 0x00181d94)?;
                        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.g[A1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x1d40));
                        c.g[A2][0] = c.g[V0][0];
                        call_ptr(c, 0x00417828, 0x00181da4)?;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        c.g[A1][0] = 0x1;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                        let t = c.g[V0][0] as u32;
                        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x00181dbc)?;
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.g[A0][0] = c.g[S1][0];
                        call_ptr(c, 0x003a0c50, 0x00181dc8)?;
                        c.g[A1][0] = 0x37;
                        c.g[A0][0] = c.g[S2][0];
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x80), c.g[A1][0]);
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, 0x0039c428, 0x00181ddc)?;
                        break 'b_181ddc;
                    }
                }
            }
            c.cycles += 4;
            c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[S6][0] as i64) < 7i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x00181d20);
                }
                continue 'l_181d20;
            } else {
                'b_181e04: {
                    c.cycles += 6;
                    c.g[V0][0] = 0x5;
                    c.g[A0][0] = 0x460000;
                    c.div(0, 23, 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2910));
                    if c.g[V0][0] == 0u64 {
                        break 'b_181e04;
                    } else {
                        break 'b_181e04;
                    }
                }
                'b_181e90: {
                    c.cycles += 35;
                    c.g[S0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x13b8));
                    c.g[V1][0] = c.hi[0];
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    call_ptr(c, 0x00317670, 0x00181e18)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x0039d860, 0x00181e28)?;
                    c.mtc1(23, 0);
                    c.cvt_s_w(0, 0);
                    c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5a18));
                    c.g[S1][0] = c.g[V0][0];
                    c.mul_s(12, 0, 12);
                    call_ptr(c, 0x00413af8, 0x00181e40)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x1d40));
                    c.g[A0][0] = c.g[FP][0];
                    call_ptr(c, 0x00417828, 0x00181e50)?;
                    c.g[A1][0] = c.g[FP][0];
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003a0c50, 0x00181e5c)?;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317670, 0x00181e64)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00181e74)?;
                    c.g[A2][0] = 0x7;
                    c.g[V1][0] = 0x37;
                    c.div(0, 23, 6);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x80), c.g[V1][0]);
                    c.g[A0][0] = c.g[V0][0];
                    if c.g[A2][0] == 0u64 {
                        break 'b_181e90;
                    } else {
                        break 'b_181e90;
                    }
                }
                c.cycles += 23;
                c.g[A1][0] = c.lo[0];
                call_ptr(c, 0x0039c428, 0x00181e9c)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.g[A1][0] = c.g[S5][0];
                c.g[A2][0] = c.g[S4][0];
                c.g[A3][0] = 0u64;
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7c));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xb0));
                call_ptr(c, 0x001a0508, 0x00181eb8)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x160));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) use crate::game::sound::bankmanager::tests::oc762_install_fakes;

    use crate::difftest::fill;

    use crate::difftest::DATA;

    // -----------------------------------------------------------------
    // Frontend states.

    // ---------------------------------------------------- front-end states

    // ------------------------------------------------------------ stick input

    use crate::difftest::fakes::covered;

    pub(crate) use crate::game::worldpainter::worldpainterman::tests::oc762_machine;

    /// Forced results: 16 words per callee (one per call of that callee).
    pub(crate) const OC762_FORCE: u32 = DATA + 0x30_0000;

    pub(crate) fn oc762_id(addr: u32) -> u32 {
        (addr >> 2) & 0xffff
    }

    /// Make the `nth` call (from 0) of the callee at `addr` return `v` in `v0`
    /// (any value, 0 included; stored +3 so 0 means "not forced").
    pub(crate) fn oc762_force(c: &mut Cpu, addr: u32, nth: u32, v: u32) {
        c.bus.write32(
            OC762_FORCE + oc762_id(addr) * 0x40 + nth * 4,
            v.wrapping_add(3),
        );
    }

    /// Fixture objects, clear of the fake log and of the pointers the fakes
    /// return (DATA..DATA+0x40000).
    pub(crate) const FX_SELF_2: u32 = DATA + 0x21_0000;

    /// `cFEStateCharSelect_UpdateAttributeBars`: stats from the (forced)
    /// accessors (negative, zero, small, large); per iteration the two UI
    /// lookups answer zero or a pointer (forced), so the text/bar update is
    /// skipped or done; fakes unwind at any call.
    #[test]
    fn cfe_state_char_select_update_attribute_bars_matches() {
        oc762_install_fakes();
        covered(
            ssx3_ee::s02::f_00181bd0__generated,
            cfe_state_char_select_update_attribute_bars,
            300,
            &|c, seed| {
                let mut r = oc762_machine(c, seed, 0x0018_1bd0, 30);
                fill(c, &mut r, FX_SELF_2, 0x40);
                let stats = [-5i32, 0, 7, 40, 99, 130];
                for (k, a) in [
                    0x0014_8bc8u32,
                    0x0014_8c68,
                    0x0014_8b78,
                    0x0014_8cb8,
                    0x0014_8d58,
                    0x0014_8d08,
                    0x0014_8c18,
                ]
                .into_iter()
                .enumerate()
                {
                    let v = stats[((seed as usize) / 2 + k * 3) % 6];
                    oc762_force(c, a, 0, v as u32);
                }
                for nth in 0..14u32 {
                    if r.next_u32() % 4 == 0 {
                        oc762_force(c, 0x0039_d860, nth, 0);
                    }
                }
                c.g[A0][0] = sx(FX_SELF_2);
            },
        );
    }

    pub(crate) const OC800_ENG: u32 = DATA + 0x2b_0000;
}
