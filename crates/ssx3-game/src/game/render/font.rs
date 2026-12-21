//! `src/render/font.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::fe::feasyncfile::gp_7 as gp;

pub(crate) use crate::game::fe::feasyncfile::p as p_5;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_29f8,
        font_draw_text_centered_f,
        "Font_DrawTextCenteredF",
    ),
    (0x0039_2b40, font_draw_text_right_f, "Font_DrawTextRightF"),
];

/// `DeferMan` layout (offsets from the `DeferMan*`).
pub(crate) mod defer {

    /// Bucket chain heads, one word per pass (`FindBucket`).
    pub const BUCKETS: u32 = 0x6_78a0;

    /// State record chain heads, one word per pass (`InternState`).
    pub const STATE_HEADS: u32 = 0x6_74a0;

    /// The state record pool: `+0x1480` count, records from `+0x1484`.
    pub const STATE_POOL: u32 = 0x5_0000;

    pub const STATE_POOL_COUNT: u32 = 0x1480;

    pub const STATE_POOL_RECORDS: u32 = 0x5_1484;

    pub const STATE_RECORD_SIZE: u32 = 0x18;

    /// Bucket node: keys at +0/+4/+8, "not a leaf" at +0x14, next at +0x1c.
    pub const NODE_SKIP: u32 = 0x14;

    pub const NODE_NEXT: u32 = 0x1c;

    /// State record: four compared words, a fifth, next at +0x14.
    pub const STATE_NEXT: u32 = 0x14;
}

/// One saved view (`sPtView`).
pub(crate) mod vw {}

/// `FXTrail` (font flash trail) fields: the count, the `{x,y,z}` cursor, and
/// the two endpoint times.
pub(crate) mod trail {

    pub const COUNT: u32 = 0x8;

    pub const START: u32 = 0xa0;

    pub const END: u32 = 0xa4;
}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Deferred draw buckets.

/// `DeferManBucket *DeferMan_FindBucket(DeferMan *man, uint hash, uint key1,
/// uint pass, uint key2)` (0x395000): walk the chain of pass `pass & 0xff`
/// for the leaf bucket with keys `(hash, key1, key2)`; a hit is moved to the
/// head of the chain and returned, otherwise 0. Nodes with +0x14 set are
/// never matched.
pub fn defer_man_find_bucket(c: &mut Cpu) {
    c.cycles += 9;
    let man = abi::arg(c, 0);
    let slot_off = (abi::arg(c, 3) & 0xff) << 2;
    let head_slot = man.wrapping_add(defer::BUCKETS + slot_off);
    c.g[A3][0] = slot_off as u64;
    c.g[T3][0] = sx(head_slot);
    if Addr(head_slot).lw(c) == 0 {
        c.cycles += 2;
        c.g[V0][0] = 0;
        abi::ret(c);
        return;
    }
    c.cycles += 3;
    c.g[T4][0] = 1;
    c.g[A0][0] = sx(man.wrapping_add(defer::BUCKETS));
    loop {
        // t3: the link being followed; a1/a2/t0: the keys.
        let link = r32(c, T3);
        c.cycles += 5;
        let node = Addr(link).lw(c);
        let n = Addr(node as u32);
        let skip = n.off(defer::NODE_SKIP).lw(c);
        // (v1 as the compare chain leaves it, hit)
        let (v1, hit) = if skip != 0 {
            (node, false)
        } else {
            let key1 = n.off(4).lw(c);
            if key1 != c.g[A2][0] {
                c.cycles += 5;
                (0, false)
            } else {
                let key2 = n.off(8).lw(c);
                if key2 != c.g[T0][0] {
                    c.cycles += 7;
                    (0, false)
                } else {
                    c.cycles += 12;
                    let same = n.lw(c) == c.g[A1][0];
                    (same as u64, same)
                }
            }
        };
        c.cycles += 2;
        c.g[V1][0] = v1;
        c.g[T1][0] = node;
        c.g[T2][0] = hit as u64;
        if !hit {
            let next = n.off(defer::NODE_NEXT).lw(c);
            c.cycles += 2;
            c.g[T3][0] = sx((node as u32).wrapping_add(defer::NODE_NEXT));
            if next != 0 {
                if event_due(c) {
                    c.g[V0][0] = next;
                    deliver_event_here(c, 0x0039_5030);
                }
                continue;
            }
            c.cycles += 2;
            c.g[V0][0] = 0;
            abi::ret(c);
            return;
        }
        // Hit: unlink it and push it on the head of the chain.
        c.cycles += 4;
        let head_slot = r32(c, A0).wrapping_add(r32(c, A3));
        c.g[A3][0] = sx(head_slot);
        if node != Addr(head_slot).lw(c) {
            let next = n.off(defer::NODE_NEXT).lw(c);
            c.cycles += 6;
            c.g[A0][0] = next;
            Addr(link).sw(c, next);
            let old_head = Addr(head_slot).lw(c);
            c.g[V1][0] = old_head;
            n.off(defer::NODE_NEXT).sw(c, old_head);
            Addr(head_slot).sw(c, node);
        } else {
            c.cycles += 2;
        }
        c.g[V0][0] = node;
        abi::ret(c);
        return;
    }
}

/// `DeferStateRecord *DeferMan_InternState(DeferMan *man, const u32 state[5],
/// int pass)` (0x394ed0): share equal draw states. Look in the chain of
/// pass `pass & 0xff` for a record whose first four words equal `state`;
/// a hit is moved to the head and returned. Otherwise take the next pool
/// record, copy the five words into it, push it on the chain and return it.
pub fn defer_man_intern_state(c: &mut Cpu) {
    c.cycles += 10;
    let man = abi::arg(c, 0);
    let pass = c.g[A2][0] & 0xff;
    let slot_off = (pass as u32) << 2;
    let first_link = man.wrapping_add(defer::STATE_HEADS + slot_off);
    c.g[A3][0] = pass;
    c.g[V1][0] = slot_off as u64;
    c.g[T2][0] = c.g[A0][0];
    c.g[T3][0] = c.g[A1][0];
    c.g[T1][0] = sx(first_link);
    if Addr(first_link).lw(c) != 0 {
        c.cycles += 4;
        c.g[T5][0] = slot_off as u64;
        c.g[T4][0] = sx(man.wrapping_add(defer::STATE_HEADS));
        if intern_state_find(c) {
            return;
        }
    }
    intern_state_insert(c);
}

/// The chain walk of `DeferMan_InternState`: true when it found (and
/// returned) a record. Registers: t1 the link, t3 the state, t4 + t5 the
/// head slot.
pub(crate) fn intern_state_find(c: &mut Cpu) -> bool {
    loop {
        c.cycles += 4;
        let link = r32(c, T1);
        let rec = Addr(link).lw(c);
        c.g[A2][0] = rec;
        // Compare the four state words: a0/a1 walk record and state, t0
        // counts (both cursors stop on a difference).
        let mut rec_at = rec;
        let mut state_at = c.g[T3][0];
        let mut count = 0u64;
        let mut word;
        let same = loop {
            c.cycles += 4;
            word = Addr(rec_at as u32).lw(c);
            let want = Addr(state_at as u32).lw(c);
            count = sx((count as u32).wrapping_add(1));
            if word != want {
                c.cycles += 2;
                break false;
            }
            c.cycles += 4;
            state_at = sx((state_at as u32).wrapping_add(4));
            rec_at = sx((rec_at as u32).wrapping_add(4));
            if count < 4 {
                if event_due(c) {
                    c.g[V0][0] = 1;
                    c.g[V1][0] = word;
                    c.g[T0][0] = count;
                    c.g[A0][0] = rec_at;
                    c.g[A1][0] = state_at;
                    deliver_event_here(c, 0x0039_4f18);
                    (count, rec_at, state_at) = (c.g[T0][0], c.g[A0][0], c.g[A1][0]);
                }
                continue;
            }
            c.cycles += 1;
            break true;
        };
        c.cycles += 2;
        let head_slot = r32(c, T4).wrapping_add(r32(c, T5));
        c.g[V1][0] = word;
        c.g[T0][0] = count;
        c.g[A0][0] = rec_at;
        c.g[A1][0] = sx(head_slot);
        let r = Addr(rec as u32);
        if !same {
            c.cycles += 3;
            let next = r.off(defer::STATE_NEXT).lw(c);
            c.g[V0][0] = next;
            c.g[T1][0] = sx((rec as u32).wrapping_add(defer::STATE_NEXT));
            if next != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x0039_4f08);
                }
                continue;
            }
            return false;
        }
        // Hit: move it to the head of the chain.
        c.cycles += 3;
        if rec != Addr(head_slot).lw(c) {
            let next = r.off(defer::STATE_NEXT).lw(c);
            c.cycles += 6;
            c.g[A0][0] = next;
            Addr(link).sw(c, next);
            let old_head = Addr(head_slot).lw(c);
            c.g[V1][0] = old_head;
            r.off(defer::STATE_NEXT).sw(c, old_head);
            Addr(head_slot).sw(c, rec);
        } else {
            c.cycles += 2;
        }
        c.g[V0][0] = rec;
        abi::ret(c);
        return true;
    }
}

/// The miss path of `DeferMan_InternState`: take pool record `count++`,
/// copy the five state words (the first four as two unaligned doublewords:
/// records are 0x18 bytes from +0x51484), push it on the chain.
pub(crate) fn intern_state_insert(c: &mut Cpu) {
    c.cycles += 31;
    let man = r32(c, T2);
    let state = r32(c, T3);
    let pool = man.wrapping_add(defer::STATE_POOL);
    let count_at = pool.wrapping_add(defer::STATE_POOL_COUNT);
    let count = Addr(count_at).lw(c);
    let rec_off = abi::mult(c, count as u32, defer::STATE_RECORD_SIZE);
    let slot_off = r32(c, A3) << 2;
    Addr(count_at).sw(c, sx((count as u32).wrapping_add(1)));
    let head_slot = man.wrapping_add(defer::STATE_HEADS).wrapping_add(slot_off);
    let rec = man.wrapping_add(rec_off.wrapping_add(defer::STATE_POOL_RECORDS));
    let s = Addr(state);
    let words01 = s.read_u64_unaligned(c);
    let words23 = s.off(8).read_u64_unaligned(c);
    let word4 = s.off(0x10).lw(c);
    Addr(rec).write_u64_unaligned(c, words01);
    Addr(rec).off(8).write_u64_unaligned(c, words23);
    Addr(rec).off(0x10).sw(c, word4);
    let old_head = Addr(head_slot).lw(c);
    Addr(rec).off(defer::STATE_NEXT).sw(c, old_head);
    Addr(head_slot).sw(c, sx(rec));
    c.g[V0][0] = sx(rec);
    c.g[V1][0] = old_head;
    c.g[A0][0] = sx(head_slot);
    c.g[A1][0] = sx(rec);
    c.g[A2][0] = word4;
    c.g[A3][0] = sx(slot_off);
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Font / flash trails.

/// `void FXTrail_Reset(FXTrail *trail)` (0x392d18): clear the trail's count,
/// its `{x,y,z}` cursor and the two endpoint times.
pub fn fx_trail_reset(c: &mut Cpu) {
    c.cycles += 15;
    let frame = Frame::open(c, 0x10);
    // The original builds a zeroed {x,y,z} on the stack and moves it to the
    // trail as one doubleword; keep the same stack traffic and registers.
    let tmp = frame.at(c, 0);
    Addr(tmp).sw(c, 0);
    Addr(tmp + 4).sw(c, 0);
    Addr(tmp + 8).sw(c, 0);
    let trail = abi::arg(c, 0);
    // (+0xc cleared too, before the copy.)
    c.sw(trail.wrapping_add(0xc), 0);
    c.ldl(V0, tmp + 7);
    c.ldr(V0, tmp);
    c.g[V1][0] = Addr(tmp + 8).lw(c);
    c.sdl(V0, trail.wrapping_add(7));
    c.sdr(V0, trail);
    c.sw(trail.wrapping_add(trail::COUNT), c.g[V1][0]);
    c.sw(trail.wrapping_add(trail::END), 0);
    c.sw(trail.wrapping_add(trail::START), 0);
    frame.close(c);
}

// ---------------------------------------------------------------------------
// FX trail.

// ---------------------------------------------------------------------------
// Graphics manager / font helpers.

// ---------------------------------------------------------------------------
// Fonts and HUD.

/// `Font_DrawTextCenteredF(font, fmt, ap, x, y)` 0x3929f8: format and draw a
/// centred string.
pub fn font_draw_text_centered_f(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x40);
        let font = abi::arg64(c, 0);
        let fmt = abi::arg64(c, 1);
        let ap = abi::arg64(c, 2);
        c.g[V0][0] = Addr(gp(c, 0xda0)).lw(c);
        frame.save(c, S0, 0x20);
        c.swc1(21, p_5(sp(c), 0x38));
        c.g[S0][0] = font;
        c.swc1(20, p_5(sp(c), 0x30));
        c.g[A0][0] = sp(c) as u64;
        frame.save_ra(c, 0x10);
        c.mov_s(20, 12);
        c.mov_s(21, 13);
        c.sw(sp(c), c.g[V0][0]);
        c.g[A1][0] = fmt;
        c.g[A2][0] = ap;
        call_ptr(c, 0x0031_91c0, 0x0039_2a28)?;
        c.g[A1][0] = Addr(sp(c)).lw(c);
        c.mov_s(12, 20);
        c.mov_s(13, 21);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0039_2908, 0x0039_2a3c)?;
        c.g[A0][0] = sp(c) as u64;
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x0039_2a48)?;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        c.lwc1(21, p_5(sp(c), 0x38));
        c.lwc1(20, p_5(sp(c), 0x30));
        frame.close(c);
        Ok(())
    })
}

/// `Font_DrawTextRightF(font, fmt, ap, x, y)` 0x392b40: format and draw a
/// right-aligned string.
pub fn font_draw_text_right_f(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x40);
        let font = abi::arg64(c, 0);
        let fmt = abi::arg64(c, 1);
        let ap = abi::arg64(c, 2);
        c.g[V0][0] = Addr(gp(c, 0xda0)).lw(c);
        frame.save(c, S0, 0x20);
        c.swc1(21, p_5(sp(c), 0x38));
        c.g[S0][0] = font;
        c.swc1(20, p_5(sp(c), 0x30));
        c.g[A0][0] = sp(c) as u64;
        frame.save_ra(c, 0x10);
        c.mov_s(20, 12);
        c.mov_s(21, 13);
        c.sw(sp(c), c.g[V0][0]);
        c.g[A1][0] = fmt;
        c.g[A2][0] = ap;
        call_ptr(c, 0x0031_91c0, 0x0039_2b70)?;
        c.g[A1][0] = Addr(sp(c)).lw(c);
        c.mov_s(12, 20);
        c.mov_s(13, 21);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0039_2a60, 0x0039_2b84)?;
        c.g[A0][0] = sp(c) as u64;
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x0039_2b90)?;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        c.lwc1(21, p_5(sp(c), 0x38));
        c.lwc1(20, p_5(sp(c), 0x30));
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Rendering and fonts.

// ---------------------------------------------------------------------------
// Fonts.

// ---------------------------------------------------------------------------
// 0x396128 TexMan_InvalidateBound

// ---------------------------------------------------------------------------
// PS2GraphicsMan_TryAcquireFrame (0x395f60, font.cpp)

// ---------------------------------------------------------------------------
// Font_MeasureTextW (0x3921f0)

// ---------------------------------------------------------------------------
// Font_DrawTextW (0x391e30)

// ---------------------------------------------------------------------------
// Small wrappers and leaves

// ---------------------------------------------------------------------------
// Font_FindLineBreak

pub(crate) mod gmesh {}

// ---------------------------------------------------------------------------
// Renderer_StaticInitDestroy: the static objects of the renderer unit.

// ---------------------------------------------------------------------------
// PS2GraphicsMan fields (besides `GM_*` in `game::render::particle`).

// ---------------------------------------------------------------------------
// Constructor and destructor.

// ---------------------------------------------------------------------------
// Small accessors.

// ---------------------------------------------------------------------------
// PS2GraphicsMan_v33 (0x395750): view matrix from a position and angles.

pub(crate) mod font_res {}

pub(crate) mod glyph {}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_lohi;

    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;

    use crate::difftest::fakes;

    use crate::difftest::fill;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::SP;

    pub(crate) use crate::game::ai::control::handplantcontrol::tests::SEEDS_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::globals_4 as globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_3 as w;

    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ as OBJ_2;
    pub(crate) use crate::game::fe::feasyncfile::tests::OBJ2;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ DeferMan

    /// The chain of a random pass for `DeferMan_FindBucket`: `n` nodes from
    /// DATA+0x1000 (0x40 apart); the searched keys in a1/a2/t0. Node `hit`
    /// matches; the others differ in one key, are skipped (+0x14 set) or
    /// are random.
    pub(crate) fn bucket_chain(c: &mut Cpu, r: &mut Rng, n: u32, hit: Option<u32>) {
        let man = DATA;
        let pass = r.next_u32();
        let (hash, key1, key2) = (r.next_u32(), r.next_u32(), r.next_u32());
        c.g[A0][0] = sx(man);
        c.g[A1][0] = sx(hash);
        c.g[A2][0] = sx(key1);
        c.g[A3][0] = (r.next_u32() as u64) << 32 | pass as u64;
        c.g[T0][0] = sx(key2);
        let node = |i: u32| DATA + 0x1000 + i * 0x40;
        let slot_at = man + defer::BUCKETS + (pass & 0xff) * 4;
        c.bus.write32(slot_at, if n == 0 { 0 } else { node(0) });
        for i in 0..n {
            let at = node(i);
            fill(c, r, at, 0x10);
            let (mut h, mut k1, mut k2, mut skip) = (hash, key1, key2, 0);
            if hit != Some(i) {
                match r.next_u32() % 5 {
                    0 => h ^= 1 << (r.next_u32() % 32),
                    1 => k1 = r.next_u32(),
                    2 => k2 = r.next_u32(),
                    3 => skip = r.next_u32() | 1,
                    _ => (h, k1, k2) = (r.next_u32(), r.next_u32(), r.next_u32()),
                }
            }
            c.bus.write32(at, h);
            c.bus.write32(at + 4, k1);
            c.bus.write32(at + 8, k2);
            c.bus.write32(at + defer::NODE_SKIP, skip);
            c.bus.write32(
                at + defer::NODE_NEXT,
                if i + 1 < n { node(i + 1) } else { 0 },
            );
        }
    }

    #[test]
    fn defer_man_find_bucket_matches() {
        check(
            ssx3_ee::s13::f_00395000__generated,
            defer_man_find_bucket,
            300,
            &|c, seed| {
                let mut r = Rng(0x3950_0000 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                let n = [0, 1, 2, 3, 5, 8][(seed % 6) as usize];
                let hit = if n == 0 || seed % 7 == 0 {
                    None
                } else {
                    Some(r.next_u32() % n)
                };
                bucket_chain(c, &mut r, n, hit);
            },
        );
        check_events(
            ssx3_ee::s13::f_00395000__generated,
            defer_man_find_bucket,
            90,
            &|c, seed| {
                let mut r = Rng(0x3950_e000 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                let events = schedule(c, &mut r, seed, 0x0039_5000);
                let n = 4 + r.next_u32() % 6;
                let hit = if seed % 4 == 0 {
                    None
                } else {
                    Some(n - 1 - r.next_u32() % 2)
                };
                bucket_chain(c, &mut r, n, hit);
                events
            },
        );
    }

    /// The state chain of a random pass for `DeferMan_InternState`: `n`
    /// records from DATA+0x1000 (0x20 apart), the state at DATA+0x800 or
    /// +0x804 (unaligned doublewords), the pool count random. Record `hit`
    /// equals the state; others share a prefix of 0..3 words or are random.
    pub(crate) fn state_chain(c: &mut Cpu, r: &mut Rng, n: u32, hit: Option<u32>) {
        let man = DATA;
        let pass = r.next_u32();
        let state = DATA + 0x800 + 4 * (r.next_u32() % 2);
        fill(c, r, state, 5);
        c.g[A0][0] = sx(man);
        c.g[A1][0] = sx(state);
        c.g[A2][0] = (r.next_u32() as u64) << 32 | pass as u64;
        let count = r.next_u32() % 64;
        c.bus
            .write32(man + defer::STATE_POOL + defer::STATE_POOL_COUNT, count);
        let rec = |i: u32| DATA + 0x1000 + i * 0x20;
        let slot_at = man + defer::STATE_HEADS + (pass & 0xff) * 4;
        c.bus.write32(slot_at, if n == 0 { 0 } else { rec(0) });
        for i in 0..n {
            let at = rec(i);
            fill(c, r, at, 8);
            if hit == Some(i) || r.next_u32() % 2 == 0 {
                let words = if hit == Some(i) { 4 } else { r.next_u32() % 4 };
                for w in 0..words {
                    let v = c.bus.read32(state + 4 * w);
                    c.bus.write32(at + 4 * w, v);
                }
            }
            c.bus.write32(
                at + defer::STATE_NEXT,
                if i + 1 < n { rec(i + 1) } else { 0 },
            );
        }
    }

    #[test]
    fn defer_man_intern_state_matches() {
        check_lohi(
            ssx3_ee::s13::f_00394ed0__generated,
            defer_man_intern_state,
            300,
            &|c, seed| {
                let mut r = Rng(0x394e_d000 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                let n = [0, 1, 2, 3, 5, 8][(seed % 6) as usize];
                let hit = if n == 0 || seed % 7 == 0 {
                    None
                } else {
                    Some(r.next_u32() % n)
                };
                state_chain(c, &mut r, n, hit);
            },
        );
        check_events(
            ssx3_ee::s13::f_00394ed0__generated,
            defer_man_intern_state,
            90,
            &|c, seed| {
                let mut r = Rng(0x394e_e000 ^ (seed as u64) << 16);
                scramble(c, &mut r);
                let events = schedule(c, &mut r, seed, 0x0039_4ed0);
                let n = 3 + r.next_u32() % 5;
                let hit = if seed % 4 == 0 {
                    None
                } else {
                    Some(n - 1 - r.next_u32() % 2)
                };
                state_chain(c, &mut r, n, hit);
                events
            },
        );
    }

    // --------------------------------------------------------- font FX trails

    #[test]
    fn fx_trail_reset_matches() {
        check(
            ee::s13::f_00392d18__generated,
            fx_trail_reset,
            SEEDS_2,
            &|c, seed| {
                let mut r = Rng(0x0039_2d18 ^ seed as u64);
                scramble(c, &mut r);
                let trail = DATA + 0x1000;
                c.g[A0][0] = trail as u64;
                // Old contents the reset must clear: the {x,y,z} cursor, the two
                // endpoint times, and the scratch doubleword on the stack.
                fill(c, &mut r, trail, 3);
                fill(c, &mut r, trail + 0xa0, 2);
                fill(c, &mut r, SP - 0x10, 4);
            },
        );
    }

    // ------------------------------------------------------------ FX trail

    #[test]
    fn font_draw_text_centered_f_matches() {
        check(
            ee::s13::f_003929f8__generated,
            font_draw_text_centered_f,
            20,
            &|c, seed| {
                fakes::machine(c, seed, 0x3929f8, 0);
                globals(c);
                // The empty-string sentinel: the local BXString's destructor then
                // skips the refcount path.
                w(c, GAME_GP + 0xda0, 0x0048_dcd4);
                c.g[A0][0] = OBJ_2 as u64;
                c.g[A1][0] = OBJ2 as u64;
                c.g[A2][0] = 0;
                w(c, OBJ2, 0);
                c.f[12] = if seed % 2 == 0 {
                    0x3f80_0000
                } else {
                    0xc000_0000
                };
                c.f[13] = 0x4040_0000;
            },
        );
    }

    #[test]
    fn font_draw_text_right_f_matches() {
        check(
            ee::s13::f_00392b40__generated,
            font_draw_text_right_f,
            20,
            &|c, seed| {
                fakes::machine(c, seed, 0x392b40, 0);
                globals(c);
                w(c, GAME_GP + 0xda0, 0x0048_dcd4);
                c.g[A0][0] = OBJ_2 as u64;
                c.g[A1][0] = OBJ2 as u64;
                c.g[A2][0] = 0;
                w(c, OBJ2, 0);
                c.f[12] = if seed % 2 == 0 {
                    0x3f80_0000
                } else {
                    0xc000_0000
                };
                c.f[13] = 0x4040_0000;
            },
        );
    }

    // --------------------------------------------------------- rendering

    // -------------------------------------------------------------------- fonts

    use crate::difftest::events::driven;

    driven!(renderer_init_gen_driven, ee::s13::f_00393048__generated);

    // -- Constructor and destructor -----------------------------------------

    driven!(gen_ps2_graphics_man_ctor, ee::s13::f_00395288__generated);

    // -- Small accessors -----------------------------------------------------

    // -- v33 ---------------------------------------------------------------

    pub(crate) const FX_NAME: u32 = DATA + 0x21_5000;

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }
}
