//! `src/sound/bankmanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).


#[cfg(test)]
use crate::abi::ret;
use crate::call::call_ptr;

use crate::call::Flow;
use crate::call::Frame;


































use crate::guest::Addr;
use crate::ps2f::FpuF32;

use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {































}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {

}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {




}



// ---------------------------------------------------------------------------
// Music track-id group predicates. Each returns whether the id lies in one
// contiguous run, and leaves `v0` as the sign-extended `id - first` too.








// ---------------------------------------------------------------------------
// Sound bank manager.










// ---------------------------------------------------------------------------
// Sound.





/// The shared body of the three race-type range checks: is the current race
/// type (the byte at 0x535c12) inside `[lo, hi]`?
pub(crate) fn race_type_in_range(c: &mut Cpu, lo: i64, hi: i64, rets: [u32; 3]) -> Flow {
    c.cycles += 12;
    let frame = Frame::open(c, 0x10);
    frame.save_ra(c, 0);
    call_ptr(c, 0x0014_dc80, rets[0])?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    call_ptr(c, 0x0014_dd58, rets[1])?;
    c.g[V1][0] = 0x530000;
    c.g[V1][0] = Addr(0x0053_5c12).lb(c);
    c.g[V0][0] = ((c.g[V1][0] as i64) < lo) as u64;
    let below = c.g[V0][0] != 0;
    c.g[V0][0] = 0;
    if !below {
        c.cycles += 3;
        c.g[V1][0] = ((c.g[V1][0] as i64) < hi) as u64;
        let inside = c.g[V1][0] != 0;
        c.g[V0][0] = 1;
        if !inside {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}




// ---------------------------------------------------------------------------
// Sound banks.









// ---------------------------------------------------------------------------
// Sound banks.







// ---------------------------------------------------------------------------
// `SSXAudioSystem_OnReplayBegin` (0x0028f200).
//
// `void SSXAudioSystem::OnReplayBegin(self)`: start the replay music unless it
// is already playing.



pub(crate) mod audio_sys {






}

pub(crate) mod audio_callee {













}

pub(crate) mod music {















}








/// An FPU register as a float.
#[inline]
pub(crate) fn fpr(c: &Cpu, n: usize) -> FpuF32 {
    FpuF32(c.f[n])
}













// ---------------------------------------------------------------------------
// SSXAudioSystem_IsTrackGroup4 (0x2a3fe8)




// ---------------------------------------------------------------------------
// SSXAudioSystem_HandleMusicTrigger (0x28d988)




































// 0x002f5298 WorldLightMan_AllocOverlapList: already ported (game/visualfx/worldlightman.rs), skipped.










// SSXAudioSystem fields used by the music-trigger functions (names from the
// C++ reference, bankmanager.cpp).























/// `lw off(gp)`: a word of the game's global block.
pub(crate) fn oc1547_gp_word(c: &mut Cpu, off: u32) -> u64 {
    let a = (c.g[GP][0] as u32).wrapping_add(off);
    Addr(a).lw(c)
}








#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;
    use crate::difftest::fakes;

    pub(crate) use crate::game::fe::fepopupmisc::tests::oc782_install_fakes;




    use crate::difftest::fakes::machine;






    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;































    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::gp_at;


    pub(crate) use crate::game::scripter::ssxscriptengine::tests::SEEDS_4 as SEEDS_3;




    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;



    pub(crate) const SEEDS: u32 = 120;

    /// A per-function RNG (the address keeps the functions' seeds apart).
    pub(crate) fn rng(tag: u32, seed: u32) -> Rng {
        Rng(0x9e37_79b9_7f4a_7c15 ^ ((tag as u64) << 20) ^ seed as u64)
    }

    /// A 64-bit value whose low half is small (indices, ids) and whose upper
    /// half is junk on odd seeds, so 64-bit compares are exercised.
    pub(crate) fn mixed(r: &mut Rng, seed: u32, low: u32) -> u64 {
        if seed % 2 == 0 {
            low as u64
        } else {
            ((r.next_u32() as u64) << 32) | low as u64
        }
    }

    /// An id inside or just outside `[base, base + len)`, with junk in the
    /// upper half on odd seeds.
    pub(crate) fn track_id(c: &mut Cpu, r: &mut Rng, seed: u32, base: u32, len: u32) {
        let id = match seed % 3 {
            0 => base.wrapping_add(seed % len),
            1 => base.wrapping_sub(1 + seed % 4),
            _ => r.next_u32() % 0x40,
        };
        c.g[A1][0] = mixed(r, seed, id);
    }








    // ---------------------------------------------------------------- sound






    // ---------------------------------------------------------------- sound





    /// The BE library singleton: a zeroed dummy so `cBE_getBE` does not build
    /// the real one from disc.
    pub(crate) fn be_library_2(c: &mut Cpu) {
        c.bus.write32(gp_at(-0x1f04), DATA + 0x3f000);
    }


    /// The three race-type queries: the BE library dummy, an empty BE table
    /// (the interface call lands in the fake hook) and every race type.
    pub(crate) fn race_type_test(generated: GuestFn, hand: GuestFn, salt: u64) {
        check(generated, hand, SEEDS_3, &move |c, seed| {
            let _ = machine(c, seed, salt, 0);
            be_library_2(c);
            clear(c, 0x0053_08a8, 0x20);
            c.bus.write8(0x0053_5c12, (seed % 20) as u8);
        });
    }



    // ------------------------------------------------------------------
    // Sound banks.




    // ------------------------------------------------------------- audio/triggers










    pub(crate) const SYS: u32 = DATA + 0x18000;


    // ---------------------------------------------------------- audio and race


    // ------------------------------------------ SSXAudioSystem_UpdatePeakMusic








    // --- SSXAudioSystem_UpdateMusicIntensity -------------------------------



    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;











    pub(crate) use crate::game::fe::festatecharselect::tests::oc762_id;

    pub(crate) use crate::game::fe::festatecharselect::tests::OC762_FORCE;






    use crate::game::sound::soundsys::tests::oc749_fake_body;
    use crate::game::sound::soundsys::tests::oc749_gate;
    use crate::game::sound::soundsys::tests::oc749_install;
    use crate::game::sound::soundsys::tests::oc749_mgr;

    use crate::game::sound::soundsys::tests::oc749_unwind;


    pub(crate) use crate::game::sound::soundsys::tests::oc788_mail;
    pub(crate) use crate::game::sound::soundsys::tests::OC788_CTRL;
    pub(crate) use crate::game::sound::soundsys::tests::OC788_MAGIC;

    pub(crate) use crate::game::worldpainter::worldpainterman::tests::OC762_CTRL;
    pub(crate) use crate::game::worldpainter::worldpainterman::tests::OC762_MAGIC;

    /// Call counters, one word per callee.
    pub(crate) const OC762_COUNT: u32 = DATA + 0x80_0000;

    /// The fake callee: logs the call like `fakes::fake_call`, then returns
    /// the forced result of this call (if any) unless it unwound.
    pub(crate) fn oc762_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let id = oc762_id(addr);
        let nth = c.bus.read32(OC762_COUNT + id * 4);
        c.bus.write32(OC762_COUNT + id * 4, nth + 1);
        let mail = if nth < 16 {
            c.bus.read32(OC762_FORCE + id * 0x40 + nth * 4)
        } else {
            0
        };
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = mail.wrapping_sub(3) as u64;
        }
    }

    macro_rules! oc762_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC762_CTRL) != OC762_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc762_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc762_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc762_fakes!(
        (
            oc762_fake_00317e30,
            OC762_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc762_fake_00317670,
            OC762_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc762_fake_00317e98,
            OC762_PREV_00317E98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            oc762_fake_00417828,
            OC762_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc762_fake_00416210,
            OC762_PREV_00416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x0041_6210
        ),
        (
            oc762_fake_00413af8,
            OC762_PREV_00413AF8,
            ee::s15::OVERRIDE_00413AF8,
            ee::s15::f_00413af8__generated,
            0x0041_3af8
        ),
        (
            oc762_fake_0014dc80,
            OC762_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc762_fake_0014dd58,
            OC762_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc762_fake_00148bc8,
            OC762_PREV_00148BC8,
            ee::s01::OVERRIDE_00148BC8,
            ee::s01::f_00148bc8__generated,
            0x0014_8bc8
        ),
        (
            oc762_fake_00148c68,
            OC762_PREV_00148C68,
            ee::s01::OVERRIDE_00148C68,
            ee::s01::f_00148c68__generated,
            0x0014_8c68
        ),
        (
            oc762_fake_00148b78,
            OC762_PREV_00148B78,
            ee::s01::OVERRIDE_00148B78,
            ee::s01::f_00148b78__generated,
            0x0014_8b78
        ),
        (
            oc762_fake_00148cb8,
            OC762_PREV_00148CB8,
            ee::s01::OVERRIDE_00148CB8,
            ee::s01::f_00148cb8__generated,
            0x0014_8cb8
        ),
        (
            oc762_fake_00148d58,
            OC762_PREV_00148D58,
            ee::s01::OVERRIDE_00148D58,
            ee::s01::f_00148d58__generated,
            0x0014_8d58
        ),
        (
            oc762_fake_00148d08,
            OC762_PREV_00148D08,
            ee::s01::OVERRIDE_00148D08,
            ee::s01::f_00148d08__generated,
            0x0014_8d08
        ),
        (
            oc762_fake_00148c18,
            OC762_PREV_00148C18,
            ee::s01::OVERRIDE_00148C18,
            ee::s01::f_00148c18__generated,
            0x0014_8c18
        ),
        (
            oc762_fake_0039d860,
            OC762_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc762_fake_0039c428,
            OC762_PREV_0039C428,
            ee::s13::OVERRIDE_0039C428,
            ee::s13::f_0039c428__generated,
            0x0039_c428
        ),
        (
            oc762_fake_003a0c70,
            OC762_PREV_003A0C70,
            ee::s13::OVERRIDE_003A0C70,
            ee::s13::f_003a0c70__generated,
            0x003a_0c70
        ),
        (
            oc762_fake_00398798,
            OC762_PREV_00398798,
            ee::s13::OVERRIDE_00398798,
            ee::s13::f_00398798__generated,
            0x0039_8798
        ),
        (
            oc762_fake_001a0508,
            OC762_PREV_001A0508,
            ee::s03::OVERRIDE_001A0508,
            ee::s03::f_001a0508__generated,
            0x001a_0508
        ),
        (
            oc762_fake_003e6448,
            OC762_PREV_003E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc762_fake_003e6574,
            OC762_PREV_003E6574,
            ee::s14::OVERRIDE_003E6574,
            ee::s14::f_003e6574__generated,
            0x003e_6574
        ),
        (
            oc762_fake_002b4a20,
            OC762_PREV_002B4A20,
            ee::s08::OVERRIDE_002B4A20,
            ee::s08::f_002b4a20__generated,
            0x002b_4a20
        ),
        (
            oc762_fake_002b21e0,
            OC762_PREV_002B21E0,
            ee::s08::OVERRIDE_002B21E0,
            ee::s08::f_002b21e0__generated,
            0x002b_21e0
        ),
        (
            oc762_fake_002c03a8,
            OC762_PREV_002C03A8,
            ee::s08::OVERRIDE_002C03A8,
            ee::s08::f_002c03a8__generated,
            0x002c_03a8
        ),
        (
            oc762_fake_0028b830,
            OC762_PREV_0028B830,
            ee::s07::OVERRIDE_0028B830,
            ee::s07::f_0028b830__generated,
            0x0028_b830
        ),
        (
            oc762_fake_0028a728,
            OC762_PREV_0028A728,
            ee::s07::OVERRIDE_0028A728,
            ee::s07::f_0028a728__generated,
            0x0028_a728
        ),
        (
            oc762_fake_0028b320,
            OC762_PREV_0028B320,
            ee::s07::OVERRIDE_0028B320,
            ee::s07::f_0028b320__generated,
            0x0028_b320
        ),
    );


    // -- SSXAudioSystem_PlayMusic ---------------------------------------------





    /// Gate word of this module's callee fakes (the machine's own RAM, away
    /// from the pool and the fakes' call log at DATA+0x100000). Results and
    /// the unwind index come from the `oc749` control block.
    pub(crate) const OC772_CTRL: u32 = DATA + 0x22_0000;

    pub(crate) const OC772_MAGIC: u32 = 0x0772_0772;

    macro_rules! oc772_fakes {
        ($($fake:ident = $addr:expr, $shard:ident :: $slot:ident / $gen:ident;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC772_CTRL) != OC772_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::$shard::$gen);
                    }
                    if oc749_unwind(c) {
                        return;
                    }
                    oc749_fake_body(c, $addr);
                    ret(c);
                }
            )*
            pub(crate) fn oc772_install() {
                oc749_install();
                $(
                    fakes::hook(
                        addr_of_mut!(ee::$shard::$slot),
                        $fake,
                        fakes::prev_cell($fake),
                    );
                )*
            }
        };
    }

    oc772_fakes! {
        oc772_fake_287558 = 0x287558, s07::OVERRIDE_00287558 / f_00287558__generated;
        oc772_fake_28b1b0 = 0x28b1b0, s07::OVERRIDE_0028B1B0 / f_0028b1b0__generated;
        oc772_fake_2b4070 = 0x2b4070, s08::OVERRIDE_002B4070 / f_002b4070__generated;
        oc772_fake_2b49e0 = 0x2b49e0, s08::OVERRIDE_002B49E0 / f_002b49e0__generated;
        oc772_fake_2b4af0 = 0x2b4af0, s08::OVERRIDE_002B4AF0 / f_002b4af0__generated;
        oc772_fake_295028 = 0x295028, s08::OVERRIDE_00295028 / f_00295028__generated;
        oc772_fake_295628 = 0x295628, s08::OVERRIDE_00295628 / f_00295628__generated;
    }

    /// Both gates on (and maybe one fake unwinds).
    pub(crate) fn oc772_gate(c: &mut Cpu, r: &mut Rng) {
        oc749_gate(c, r);
        c.bus.write32(OC772_CTRL, OC772_MAGIC);
    }

    /// A sound manager fixture shared by the voice-pushing functions: the
    /// audio system at `this` (`+0`/`+4`/`+8` the manager and its tables,
    /// `+0x118` the music player whose first word is a second manager).
    pub(crate) fn oc772_voice_system(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let this = DATA + 0x100;
        let p = DATA + 0x400;
        let mgr = DATA + 0x1000;
        let q = DATA + 0x2000;
        c.g[A0][0] = sx(this);
        c.bus.write32(this, mgr);
        c.bus.write32(this + 4, DATA + 0x3000);
        c.bus.write32(this + 8, DATA + 0x3100);
        c.bus.write32(this + 0x118, p);
        c.bus.write32(p, q);
        oc749_mgr(c, r, mgr, DATA + 0x10000, seed % 2);
        oc749_mgr(c, r, q, DATA + 0x14000, (seed / 2) % 3);
        this
    }


    /// Gate word of this module's fakes (clear of the fakes' call log at
    /// `DATA + 0x10_0000` and pointer range `DATA .. DATA + 0x4_0000`); the
    /// word after it is the per-seed mask that picks which result-altering
    /// fake calls return 0 / -1.
    pub(crate) const OC782_CTRL: u32 = DATA + 0x2c_0000;

    pub(crate) const OC782_MAGIC: u32 = 0x4f43_3738 + 2;

    pub(crate) const OC782_OBJ: u32 = DATA + 0x2e_0000;

    /// Scrambled machine with the fakes on, the gate word and per-seed mask,
    /// the BELibrary dummy (gp-0x1f04) and a world (gp-0x848) with the
    /// in-game flag word (+0x84) and a random +0x7c.
    pub(crate) fn oc782_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc782_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(OC782_CTRL, OC782_MAGIC);
        c.bus.write32(OC782_CTRL + 4, r.next_u32());
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f04), OC782_OBJ + 0x8000);
        c.bus
            .write32(GAME_GP.wrapping_sub(0x848), OC782_OBJ + 0x9000);
        c.bus
            .write32(OC782_OBJ + 0x9000 + 0x7c, r.next_u32() & 0xfff0);
        c.bus
            .write32(OC782_OBJ + 0x9000 + 0x84, [0, 1, 2][(seed % 3) as usize]);
        r
    }

    /// Forces the result of the `n`th fake call.
    pub(crate) fn oc782_force(c: &mut Cpu, n: u32, value: u32) {
        c.bus.write32(fakes::LOG_RESULTS + 4 * n, value);
    }



    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox unless it unwound.
    pub(crate) fn oc788_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc788_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = sx(mail.wrapping_sub(3));
        }
    }

    macro_rules! oc788_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC788_CTRL) != OC788_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc788_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc788_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc788_fakes!(
        (
            oc788_fk_14dc80,
            OC788_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc788_fk_14dd58,
            OC788_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc788_fk_14bdb8,
            OC788_PREV_14BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            oc788_fk_14ad28,
            OC788_PREV_14AD28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            oc788_fk_14d448,
            OC788_PREV_14D448,
            ee::s01::OVERRIDE_0014D448,
            ee::s01::f_0014d448__generated,
            0x0014_d448
        ),
        (
            oc788_fk_147488,
            OC788_PREV_147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            oc788_fk_30eb60,
            OC788_PREV_30EB60,
            ee::s10::OVERRIDE_0030EB60,
            ee::s10::f_0030eb60__generated,
            0x0030_eb60
        ),
        (
            oc788_fk_30ec18,
            OC788_PREV_30EC18,
            ee::s10::OVERRIDE_0030EC18,
            ee::s10::f_0030ec18__generated,
            0x0030_ec18
        ),
        (
            oc788_fk_317670,
            OC788_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc788_fk_39d860,
            OC788_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc788_fk_39b960,
            OC788_PREV_39B960,
            ee::s13::OVERRIDE_0039B960,
            ee::s13::f_0039b960__generated,
            0x0039_b960
        ),
        (
            oc788_fk_39e4c0,
            OC788_PREV_39E4C0,
            ee::s13::OVERRIDE_0039E4C0,
            ee::s13::f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            oc788_fk_1a0508,
            OC788_PREV_1A0508,
            ee::s03::OVERRIDE_001A0508,
            ee::s03::f_001a0508__generated,
            0x001a_0508
        ),
        (
            oc788_fk_1a0548,
            OC788_PREV_1A0548,
            ee::s03::OVERRIDE_001A0548,
            ee::s03::f_001a0548__generated,
            0x001a_0548
        ),
        (
            oc788_fk_181ef0,
            OC788_PREV_181EF0,
            ee::s02::OVERRIDE_00181EF0,
            ee::s02::f_00181ef0__generated,
            0x0018_1ef0
        ),
        (
            oc788_fk_29f128,
            OC788_PREV_29F128,
            ee::s08::OVERRIDE_0029F128,
            ee::s08::f_0029f128__generated,
            0x0029_f128
        ),
        (
            oc788_fk_2a4040,
            OC788_PREV_2A4040,
            ee::s08::OVERRIDE_002A4040,
            ee::s08::f_002a4040__generated,
            0x002a_4040
        ),
        (
            oc788_fk_295028,
            OC788_PREV_295028,
            ee::s08::OVERRIDE_00295028,
            ee::s08::f_00295028__generated,
            0x0029_5028
        ),
        (
            oc788_fk_2b1458,
            OC788_PREV_2B1458,
            ee::s08::OVERRIDE_002B1458,
            ee::s08::f_002b1458__generated,
            0x002b_1458
        ),
        (
            oc788_fk_2a3f90,
            OC788_PREV_2A3F90,
            ee::s08::OVERRIDE_002A3F90,
            ee::s08::f_002a3f90__generated,
            0x002a_3f90
        ),
        (
            oc788_fk_2adca0,
            OC788_PREV_2ADCA0,
            ee::s08::OVERRIDE_002ADCA0,
            ee::s08::f_002adca0__generated,
            0x002a_dca0
        ),
        (
            oc788_fk_2b4908,
            OC788_PREV_2B4908,
            ee::s08::OVERRIDE_002B4908,
            ee::s08::f_002b4908__generated,
            0x002b_4908
        ),
        (
            oc788_fk_3d8008,
            OC788_PREV_3D8008,
            ee::s14::OVERRIDE_003D8008,
            ee::s14::f_003d8008__generated,
            0x003d_8008
        ),
        (
            oc788_fk_28def0,
            OC788_PREV_28DEF0,
            ee::s07::OVERRIDE_0028DEF0,
            ee::s07::f_0028def0__generated,
            0x0028_def0
        ),
        (
            oc788_fk_289c18,
            OC788_PREV_289C18,
            ee::s07::OVERRIDE_00289C18,
            ee::s07::f_00289c18__generated,
            0x0028_9c18
        ),
        (
            oc788_fk_252fa0,
            OC788_PREV_252FA0,
            ee::s06::OVERRIDE_00252FA0,
            ee::s06::f_00252fa0__generated,
            0x0025_2fa0
        ),
    );




    /// A game-like object area well above the fakes' pointer results.
    pub(crate) const OC791_OBJ: u32 = DATA + 0x8_0000;

    /// The world / game-module record `gp-0x848` points at.
    pub(crate) const OC791_WORLD: u32 = DATA + 0x9_0000;

    /// Per-machine mask word: bit n (n < 31) forces the n-th fake call to
    /// return 0.
    pub(crate) const OC791_MASK: u32 = DATA + 0x20_0000;

    /// Gate word of the oc791 fakes (a magic value in the machine's RAM).
    pub(crate) const OC791_CTRL: u32 = DATA + 0x21_0000;

    pub(crate) const OC791_MAGIC: u32 = 0x4f43_3739;

    /// The standard fake call, then optionally a zero result.
    pub(crate) fn oc791_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc == ra {
            let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
            let m = c.bus.read32(OC791_MASK);
            if n < 31 && (m >> n) & 1 != 0 {
                c.g[V0][0] = 0;
            }
        }
    }

    macro_rules! oc791_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC791_CTRL) != OC791_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc791_miss(c, $addr);
                }
            )*
            /// Hook the gated fakes on the callee slots (once per process)
            /// and open the gate in this machine.
            pub(crate) fn oc791_install_fakes(c: &mut Cpu) {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
                c.bus.write32(OC791_CTRL, OC791_MAGIC);
            }
        };
    }

    oc791_fakes!(
        (
            oc791_f_14dc80,
            OC791_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc791_f_14dd58,
            OC791_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc791_f_144bc0,
            OC791_PREV_144BC0,
            ee::s01::OVERRIDE_00144BC0,
            ee::s01::f_00144bc0__generated,
            0x0014_4bc0
        ),
        (
            oc791_f_317670,
            OC791_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc791_f_317d70,
            OC791_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc791_f_397cc0,
            OC791_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc791_f_39c870,
            OC791_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc791_f_2a4318,
            OC791_PREV_2A4318,
            ee::s08::OVERRIDE_002A4318,
            ee::s08::f_002a4318__generated,
            0x002a_4318
        ),
        (
            oc791_f_2a4368,
            OC791_PREV_2A4368,
            ee::s08::OVERRIDE_002A4368,
            ee::s08::f_002a4368__generated,
            0x002a_4368
        ),
        (
            oc791_f_2a40e0,
            OC791_PREV_2A40E0,
            ee::s08::OVERRIDE_002A40E0,
            ee::s08::f_002a40e0__generated,
            0x002a_40e0
        ),
        (
            oc791_f_2a4158,
            OC791_PREV_2A4158,
            ee::s08::OVERRIDE_002A4158,
            ee::s08::f_002a4158__generated,
            0x002a_4158
        ),
        (
            oc791_f_2a41c8,
            OC791_PREV_2A41C8,
            ee::s08::OVERRIDE_002A41C8,
            ee::s08::f_002a41c8__generated,
            0x002a_41c8
        ),
        (
            oc791_f_2a4238,
            OC791_PREV_2A4238,
            ee::s08::OVERRIDE_002A4238,
            ee::s08::f_002a4238__generated,
            0x002a_4238
        ),
        (
            oc791_f_3de670,
            OC791_PREV_3DE670,
            ee::s14::OVERRIDE_003DE670,
            ee::s14::f_003de670__generated,
            0x003d_e670
        ),
    );













    /// Random bytes at `a` (words), so loads see varied data.
    pub(crate) fn oc814_fill(c: &mut Cpu, r: &mut crate::difftest::Rng, a: u32, words: u32) {
        for i in 0..words {
            let v = r.next_u32();
            c.bus.write32(a + 4 * i, v);
        }
    }

    /// A pointer in the low half of the data area (offsets up to 0x6300 stay
    /// clear of the fakes' call log at DATA+0x100000).
    pub(crate) fn oc814_base(c: &mut Cpu, r: &mut crate::difftest::Rng) -> u32 {
        let a = DATA + (r.next_u32() & 0x7_fff0);
        oc814_fill(c, r, a, 8);
        a
    }



    pub(crate) fn oc817_leaf_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x817, 0);
        c.g[A0][0] = sx(fakes::ptr(&mut r));
        c.g[RA][0] = sx(0x0020_0000 + 0x10 * seed);
    }

    use crate::difftest::fresh;
    use crate::difftest::run_generated;









    // Fixture objects live in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).




    /// Gate of the `oc1027_fake_*` callees (other tests' machines fall back).
    pub(crate) const OC1027_GATE: u32 = DATA + 0xf_0000;

    pub(crate) const OC1027_MAGIC: u32 = 0x1027_0c0e;

    /// Mailbox: the value (v0) fake number `id` returns, at `RES + 4 * id`.
    pub(crate) const OC1027_RES: u32 = DATA + 0xf_0100;

    macro_rules! oc1027_fakes {
        ($(($name:ident, $id:expr, $slot:path, $gen:path)),* $(,)?) => {
            $(
                pub(crate) fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1027_GATE) != OC1027_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    let (target, ra) = (c.pc, c.g[RA][0] as u32);
                    fakes::fake(c, target, ra);
                    let v = c.bus.read32(OC1027_RES + 4 * $id);
                    c.g[V0][0] = sx(v);
                }
            )*

            /// Hooks the fakes into the callees' override slots (once per
            /// process; with the gate clear they run what the slots held).
            pub(crate) fn oc1027_install_fakes() {
                let slots: &[(*mut fn(&mut Cpu), fn(&mut Cpu))] = &[
                    $((std::ptr::addr_of_mut!($slot), $name as fn(&mut Cpu)),)*
                ];
                for &(slot, fake) in slots {
                    fakes::hook(slot, fake, fakes::prev_cell(fake));
                }
            }
        };
    }

    pub(crate) const F_REPLAY: u32 = 0;

    pub(crate) const F_GAIN: u32 = 1;

    pub(crate) const F_B49C0: u32 = 2;

    pub(crate) const F_B4A08: u32 = 3;

    pub(crate) const F_B3C28: u32 = 4;

    pub(crate) const F_B11B0: u32 = 5;

    pub(crate) const F_A26F0: u32 = 6;

    pub(crate) const F_B1758: u32 = 7;

    pub(crate) const F_A42C8: u32 = 8;

    pub(crate) const F_GETBELIB: u32 = 9;

    pub(crate) const F_14DD58: u32 = 10;

    pub(crate) const F_GETLOC: u32 = 11;

    pub(crate) const F_A1E20: u32 = 12;

    pub(crate) const F_14DC80: u32 = 13;

    pub(crate) const F_LOCKED: u32 = 14;

    pub(crate) const F_A40E0: u32 = 15;

    pub(crate) const F_A4158: u32 = 16;

    pub(crate) const F_B4908: u32 = 17;

    pub(crate) const F_MEMSET: u32 = 18;

    pub(crate) const F_PUSHED: u32 = 19;

    pub(crate) const F_RACEMAN: u32 = 20;

    pub(crate) const F_STOPWIPE: u32 = 21;

    pub(crate) const F_STOPWIPE2: u32 = 22;

    pub(crate) const F_TRICKMETER: u32 = 23;

    pub(crate) const F_LOOPS: u32 = 24;

    pub(crate) const F_D960: u32 = 25;

    pub(crate) const F_CLEARLOOPS: u32 = 26;

    pub(crate) const F_SONGTAG: u32 = 27;

    pub(crate) const F_KILLTIMERS: u32 = 28;

    pub(crate) const F_DEF0: u32 = 29;

    pub(crate) const F_D488: u32 = 30;

    pub(crate) const F_CF98: u32 = 31;

    pub(crate) const F_MISSIONTYPE: u32 = 32;

    pub(crate) const F_ATTACH: u32 = 33;

    oc1027_fakes! {
        (oc1027_fake_replay, F_REPLAY, ee::s07::OVERRIDE_00288AE0, ee::s07::f_00288ae0__generated),
        (oc1027_fake_gain, F_GAIN, ee::s07::OVERRIDE_00287968, ee::s07::f_00287968__generated),
        (oc1027_fake_b49c0, F_B49C0, ee::s08::OVERRIDE_002B49C0, ee::s08::f_002b49c0__generated),
        (oc1027_fake_b4a08, F_B4A08, ee::s08::OVERRIDE_002B4A08, ee::s08::f_002b4a08__generated),
        (oc1027_fake_b3c28, F_B3C28, ee::s08::OVERRIDE_002B3C28, ee::s08::f_002b3c28__generated),
        (oc1027_fake_b11b0, F_B11B0, ee::s08::OVERRIDE_002B11B0, ee::s08::f_002b11b0__generated),
        (oc1027_fake_a26f0, F_A26F0, ee::s08::OVERRIDE_002A26F0, ee::s08::f_002a26f0__generated),
        (oc1027_fake_b1758, F_B1758, ee::s08::OVERRIDE_002B1758, ee::s08::f_002b1758__generated),
        (oc1027_fake_a42c8, F_A42C8, ee::s08::OVERRIDE_002A42C8, ee::s08::f_002a42c8__generated),
        (oc1027_fake_getbelib, F_GETBELIB, ee::s07::OVERRIDE_0028B1E8, ee::s07::f_0028b1e8__generated),
        (oc1027_fake_14dd58, F_14DD58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated),
        (oc1027_fake_getloc, F_GETLOC, ee::s01::OVERRIDE_00144BC0, ee::s01::f_00144bc0__generated),
        (oc1027_fake_a1e20, F_A1E20, ee::s08::OVERRIDE_002A1E20, ee::s08::f_002a1e20__generated),
        (oc1027_fake_14dc80, F_14DC80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated),
        (oc1027_fake_locked, F_LOCKED, ee::s01::OVERRIDE_00146008, ee::s01::f_00146008__generated),
        (oc1027_fake_a40e0, F_A40E0, ee::s08::OVERRIDE_002A40E0, ee::s08::f_002a40e0__generated),
        (oc1027_fake_a4158, F_A4158, ee::s08::OVERRIDE_002A4158, ee::s08::f_002a4158__generated),
        (oc1027_fake_b4908, F_B4908, ee::s08::OVERRIDE_002B4908, ee::s08::f_002b4908__generated),
        (oc1027_fake_memset, F_MEMSET, ee::s15::OVERRIDE_00416210, ee::s15::f_00416210__generated),
        (oc1027_fake_pushed, F_PUSHED, ee::s07::OVERRIDE_002906B8, ee::s07::f_002906b8__generated),
        (oc1027_fake_raceman, F_RACEMAN, ee::s07::OVERRIDE_0028B1D8, ee::s07::f_0028b1d8__generated),
        (oc1027_fake_stopwipe, F_STOPWIPE, ee::s08::OVERRIDE_00296E20, ee::s08::f_00296e20__generated),
        (oc1027_fake_stopwipe2, F_STOPWIPE2, ee::s08::OVERRIDE_00297438, ee::s08::f_00297438__generated),
        (oc1027_fake_trickmeter, F_TRICKMETER, ee::s08::OVERRIDE_0029B3C0, ee::s08::f_0029b3c0__generated),
        (oc1027_fake_loops, F_LOOPS, ee::s08::OVERRIDE_002B46E8, ee::s08::f_002b46e8__generated),
        (oc1027_fake_d960, F_D960, ee::s07::OVERRIDE_0028D960, ee::s07::f_0028d960__generated),
        (oc1027_fake_clearloops, F_CLEARLOOPS, ee::s08::OVERRIDE_002B4708, ee::s08::f_002b4708__generated),
        (oc1027_fake_songtag, F_SONGTAG, ee::s08::OVERRIDE_002B49E0, ee::s08::f_002b49e0__generated),
        (oc1027_fake_killtimers, F_KILLTIMERS, ee::s08::OVERRIDE_002ADDE0, ee::s08::f_002adde0__generated),
        (oc1027_fake_def0, F_DEF0, ee::s07::OVERRIDE_0028DEF0, ee::s07::f_0028def0__generated),
        (oc1027_fake_d488, F_D488, ee::s07::OVERRIDE_0028D488, ee::s07::f_0028d488__generated),
        (oc1027_fake_cf98, F_CF98, ee::s07::OVERRIDE_0028CF98, ee::s07::f_0028cf98__generated),
        (oc1027_fake_missiontype, F_MISSIONTYPE, ee::s01::OVERRIDE_001547A0, ee::s01::f_001547a0__generated),
        (oc1027_fake_attach, F_ATTACH, ee::s08::OVERRIDE_002B4620, ee::s08::f_002b4620__generated),
    }

    /// Open the gate, clear the mailbox.
    pub(crate) fn oc1027_arm(c: &mut Cpu) {
        oc1027_install_fakes();
        c.bus.write32(OC1027_GATE, OC1027_MAGIC);
        for i in 0..40 {
            c.bus.write32(OC1027_RES + 4 * i, 0);
        }
    }

    pub(crate) fn oc1027_ret(c: &mut Cpu, id: u32, v: u32) {
        c.bus.write32(OC1027_RES + 4 * id, v);
    }

    /// The (return address, a1) of every logged fake call: a path signature.
    pub(crate) fn oc1027_sig(c: &mut Cpu) -> Vec<(u32, u64)> {
        let n = c.bus.read32(fakes::LOG_COUNT);
        (0..n)
            .map(|i| {
                let at = fakes::LOG_START + 0x220 * i + 0x10;
                (
                    c.bus.read64(at + 16 * RA as u32) as u32,
                    c.bus.read64(at + 16 * A1 as u32),
                )
            })
            .collect()
    }

    /// Distinct call signatures of the generated body over the seeds (no unwinds).
    pub(crate) fn oc1027_paths(
        genf: fn(&mut Cpu),
        seeds: u32,
        fixture: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            fixture(&mut c, seed);
            c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
            run_generated(&mut c, genf);
            seen.insert(oc1027_sig(&mut c));
        }
        seen.len()
    }

    // ------------------------------------------------ PlayCharacterTune

    /// `PlayCharacterTune(mgr)`: replay off, not mountain radio mode, the
    /// final heat, ranking under 3 and a known character (the jump table of
    /// ten characters) start the character tune.
    pub(crate) fn oc1027_pct_fixture(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1027_0001, 8);
        elf_image(c);
        oc1027_arm(c);
        let mgr = DATA + 0x2_0000;
        let (s3, world, race) = (DATA + 0x1000, DATA + 0x2000, DATA + 0x3000);
        oc1027_ret(c, F_REPLAY, (r.next_u32() % 7 == 0) as u32);
        c.bus.write32(
            mgr + 0x608c,
            if r.next_u32() % 9 == 0 {
                2
            } else {
                r.next_u32() & 1
            },
        );
        c.bus.write32(mgr + 0x508, r.next_u32());
        c.bus.write32(mgr + 0x5558, s3);
        c.bus.write16(s3 + 0x10, (r.next_u32() & 0xf0) as u16);
        c.bus.write32(s3 + 0x14, fakes::FAKE);
        c.bus.write16(s3 + 0x20, (r.next_u32() & 0xf0) as u16);
        c.bus.write32(s3 + 0x24, fakes::FAKE);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0xc0, race);
        c.bus
            .write32(race, if r.next_u32() % 11 == 0 { 1 } else { 3 });
        c.bus.write32(0x0053_6730, r.next_u32() % 4);
        let idx = r.next_u32() % 4;
        c.bus.write32(0x0053_6708, idx);
        c.bus.write32(race + 0x18 + 4 * idx, r.next_u32() % 12);
        c.g[A0][0] = sx(mgr);
        c.pc = 0x0028_cdf8;
    }


    /// The fixture reaches the early exits and several characters' tracks.
    #[test]
    fn ssx_audio_system_play_character_tune_paths() {
        let n = oc1027_paths(ee::s07::f_0028cdf8__generated, 300, &oc1027_pct_fixture);
        assert!(n >= 8, "only {n} paths");
    }

    // ------------------------------------------------ OnMusicCue

    /// `OnMusicCue(mgr, event)`: the cue state in `event+0x1c` (0, 1/2, 3/4/5,
    /// 7) with the announce number in `+0x20`.
    pub(crate) fn oc1027_omc_fixture(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1027_0002, 12);
        elf_image(c);
        oc1027_arm(c);
        let mgr = DATA + 0x2_0000;
        let (ev, loc) = (DATA + 0x1000, DATA + 0x5000);
        fill_words(c, &mut r, mgr + 0x5740, 0x28);
        for i in 0..12 {
            c.bus.write32(mgr + 0x579c + 4 * i, r.next_u32() % 3);
        }
        c.bus.write32(ev + 0x1c, r.next_u32() % 9);
        c.bus.write32(
            ev + 0x20,
            [0xffff_ffff, 5, 0x1234][(r.next_u32() % 3) as usize],
        );
        c.bus.write32(loc, r.next_u32() % 11);
        oc1027_ret(c, F_A42C8, r.next_u32() % 2);
        oc1027_ret(c, F_A1E20, r.next_u32() % 4);
        oc1027_ret(c, F_LOCKED, r.next_u32() % 2);
        oc1027_ret(c, F_A40E0, r.next_u32() % 2);
        oc1027_ret(c, F_A4158, r.next_u32() % 2);
        oc1027_ret(c, F_B4908, r.next_u32());
        oc1027_ret(c, F_GETBELIB, DATA + 0x6000);
        oc1027_ret(c, F_14DD58, DATA + 0x6100);
        oc1027_ret(c, F_GETLOC, loc);
        oc1027_ret(c, F_14DC80, DATA + 0x6200);
        c.g[A0][0] = sx(mgr);
        c.g[A1][0] = sx(ev);
        c.pc = 0x0028_e548;
    }

    pub(crate) fn fill_words(c: &mut Cpu, r: &mut crate::difftest::Rng, at: u32, n: u32) {
        for i in 0..n {
            c.bus.write32(at + 4 * i, r.next_u32());
        }
    }


    /// Every event state and the lock branches are reached.
    #[test]
    fn ssx_audio_system_on_music_cue_paths() {
        let n = oc1027_paths(ee::s07::f_0028e548__generated, 400, &oc1027_omc_fixture);
        assert!(n >= 12, "only {n} paths");
    }

    // ------------------------------------------------ OnMissionEnd

    /// `OnMissionEnd(mgr, mission)`: stops the wipeout and trick sounds, ends
    /// the loops, then picks the big-challenge music by mission audio type.
    pub(crate) fn oc1027_ome_fixture(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1027_0004, 14);
        elf_image(c);
        oc1027_arm(c);
        let mgr = DATA + 0x2_0000;
        let (sobj, pt, pt2, race) = (DATA + 0x1000, DATA + 0x3000, DATA + 0x3100, DATA + 0x4000);
        c.bus.write32(mgr + 0x5558, sobj);
        c.bus.write16(sobj + 0x18, (r.next_u32() & 0xf0) as u16);
        c.bus.write32(sobj + 0x1c, fakes::FAKE);
        c.bus.write16(sobj + 0x20, (r.next_u32() & 0xf0) as u16);
        c.bus.write32(sobj + 0x24, fakes::FAKE);
        c.bus.write32(mgr + 0x118, pt);
        c.bus.write32(pt, pt2);
        c.bus.write32(
            mgr + 0x608c,
            if r.next_u32() % 4 == 0 {
                2
            } else {
                r.next_u32() & 1
            },
        );
        fill_words(c, &mut r, mgr + 0x5fd0, 4);
        oc1027_ret(c, F_RACEMAN, race);
        oc1027_ret(c, F_LOOPS, r.next_u32() % 2);
        oc1027_ret(c, F_D960, r.next_u32() % 2);
        oc1027_ret(c, F_SONGTAG, r.next_u32() % 6);
        oc1027_ret(c, F_MISSIONTYPE, r.next_u32() % 8);
        oc1027_ret(c, F_ATTACH, r.next_u32() % 2);
        oc1027_ret(c, F_14DC80, DATA + 0x6200);
        oc1027_ret(c, F_14DD58, DATA + 0x6100);
        c.g[A0][0] = sx(mgr);
        c.g[A1][0] = sx(r.next_u32());
        c.pc = 0x0029_d6e0;
    }

    /// Several call sequences are taken over the seeds.
    #[test]
    fn ssx_audio_system_on_mission_end_paths() {
        let n = oc1027_paths(ee::s08::f_0029d6e0__generated, 400, &oc1027_ome_fixture);
        assert!(n >= 8, "only {n} paths");
    }























}
