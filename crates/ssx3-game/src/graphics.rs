//! Deferred draw bucket lookup and state interning.
use crate::abi;
use crate::events::deliver_event_here;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `DeferManBucket *DeferMan_FindBucket(DeferMan *man, uint hash, uint key1,
/// uint pass, uint key2)` (0x395000): walk the bucket chain for
/// `(key1, key2)` in slot `man + 0x678a0 + pass*4`, returning the matching
/// node (or 0 when absent). A found node is moved to the head of the chain.
pub fn defer_man_find_bucket(c: &mut Cpu) {
    c.cycles += 9;
    c.g[A3][0] &= 0xff;
    c.g[V0][0] = 0x6_0000;
    c.g[A3][0] = sx((c.g[A3][0] as u32) << 2);
    c.g[V0][0] |= 0x78a0;
    c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[T3][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[V0][0] = Addr(c.g[T3][0] as u32).lw(c);
    let empty = c.g[V0][0] == 0;
    c.g[V0][0] = 0x6_0000;
    if empty {
        c.cycles += 2;
        c.g[V0][0] = 0;
        abi::ret(c);
        return;
    }
    c.cycles += 3;
    c.g[T4][0] = 0x1;
    c.g[V0][0] |= 0x78a0;
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
    'l_395030: loop {
        // Search one node's key pair.
        c.cycles += 5;
        c.g[V1][0] = Addr(c.g[T3][0] as u32).lw(c);
        c.g[T2][0] = 0;
        c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x14).lw(c);
        let has_next = c.g[V0][0] != 0;
        c.g[T1][0] = c.g[V1][0];
        if !has_next {
            c.cycles += 3;
            c.g[V0][0] = Addr(c.g[T1][0] as u32).off(0x4).lw(c);
            c.g[V1][0] = 0;
            if c.g[V0][0] != c.g[A2][0] {
                c.cycles += 1;
                c.g[T2][0] = c.g[T4][0];
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr(c.g[T1][0] as u32).off(0x8).lw(c);
                c.g[T2][0] = c.g[T4][0];
                if c.g[V0][0] == c.g[T0][0] {
                    c.cycles += 4;
                    c.g[V0][0] = Addr(c.g[T1][0] as u32).lw(c);
                    c.g[V1][0] = c.g[T4][0];
                    c.g[V0][0] ^= c.g[A1][0];
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = 0;
                    }
                    c.cycles += 1;
                    c.g[T2][0] = c.g[T4][0];
                }
            }
            c.cycles += 1;
            if c.g[V1][0] == 0 {
                c.g[T2][0] = 0;
            }
        }
        c.cycles += 2;
        if c.g[T2][0] == 0 {
            c.g[V0][0] = Addr(c.g[T1][0] as u32).off(0x1c).lw(c);
            c.cycles += 2;
            let more = c.g[V0][0] != 0;
            c.g[T3][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1c));
            if more {
                if c.cycles >= c.next_event {
                    c.pc = 0x0039_5030;
                    deliver_event_here(c, c.pc);
                }
                continue 'l_395030;
            }
            c.cycles += 2;
            c.g[V0][0] = 0;
            abi::ret(c);
            return;
        }
        c.cycles += 4;
        c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
        c.g[V0][0] = Addr(c.g[A3][0] as u32).lw(c);
        if c.g[T1][0] != c.g[V0][0] {
            c.g[A0][0] = Addr(c.g[T1][0] as u32).off(0x1c).lw(c);
            c.cycles += 6;
            c.g[V0][0] = c.g[T1][0];
            c.sw(c.g[T3][0] as u32, c.g[A0][0]);
            c.g[V1][0] = Addr(c.g[A3][0] as u32).lw(c);
            c.sw((c.g[T1][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
            c.sw(c.g[A3][0] as u32, c.g[T1][0]);
        } else {
            c.cycles += 2;
            c.g[V0][0] = c.g[T1][0];
        }
        abi::ret(c);
        return;
    }
}

/// `DeferManRecord *DeferMan_InternState(DeferMan *man, void *state,
/// int pass)` (0x394ed0): dedupe a state record. Look for a bucket whose
/// four-word state matches; on a hit, relink it to the head and return it,
/// otherwise insert a fresh record at `man+0x51480`.
pub fn defer_man_intern_state(c: &mut Cpu) {
    c.cycles += 10;
    c.g[A3][0] = c.g[A2][0] & 0xff;
    c.g[V0][0] = 0x6_0000;
    c.g[V1][0] = sx((c.g[A3][0] as u32) << 2);
    c.g[V0][0] |= 0x74a0;
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[T2][0] = c.g[A0][0];
    c.g[T1][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[V0][0] = Addr(c.g[T1][0] as u32).lw(c);
    let empty = c.g[V0][0] == 0;
    c.g[T3][0] = c.g[A1][0];
    if !empty {
        c.cycles += 4;
        c.g[V0][0] = 0x6_0000;
        c.g[T5][0] = c.g[V1][0];
        c.g[V0][0] |= 0x74a0;
        c.g[T4][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[V0][0] as u32));
        'l_394f08: loop {
            c.cycles += 4;
            c.g[A2][0] = Addr(c.g[T1][0] as u32).lw(c);
            c.g[T0][0] = 0;
            c.g[A1][0] = c.g[T3][0];
            c.g[A0][0] = c.g[A2][0];
            // Compare up to four words of the state record.
            let all_match = 'compare: loop {
                c.cycles += 4;
                c.g[V1][0] = Addr(c.g[A0][0] as u32).lw(c);
                c.g[V0][0] = Addr(c.g[A1][0] as u32).lw(c);
                let mismatch = c.g[V1][0] != c.g[V0][0];
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                if mismatch {
                    c.cycles += 2;
                    c.g[V0][0] = 0;
                    break 'compare false;
                }
                c.cycles += 4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                let more = c.g[T0][0] < 0x4;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4));
                if more {
                    if c.cycles >= c.next_event {
                        c.pc = 0x0039_4f18;
                        deliver_event_here(c, c.pc);
                    }
                    continue 'compare;
                }
                c.cycles += 1;
                c.g[V0][0] = 0x1;
                break 'compare true;
            };
            c.cycles += 2;
            c.g[A1][0] = sx((c.g[T4][0] as u32).wrapping_add(c.g[T5][0] as u32));
            if !all_match {
                c.cycles += 3;
                c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x14).lw(c);
                let more = c.g[V0][0] != 0;
                c.g[T1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x14));
                if more {
                    if c.cycles >= c.next_event {
                        c.pc = 0x0039_4f08;
                        deliver_event_here(c, c.pc);
                    }
                    continue 'l_394f08;
                }
                break 'l_394f08;
            }
            c.cycles += 3;
            c.g[V0][0] = Addr(c.g[A1][0] as u32).lw(c);
            if c.g[A2][0] != c.g[V0][0] {
                c.g[A0][0] = Addr(c.g[A2][0] as u32).off(0x14).lw(c);
                c.cycles += 6;
                c.g[V0][0] = c.g[A2][0];
                c.sw(c.g[T1][0] as u32, c.g[A0][0]);
                c.g[V1][0] = Addr(c.g[A1][0] as u32).lw(c);
                c.sw((c.g[A2][0] as u32).wrapping_add(0x14), c.g[V1][0]);
                c.sw(c.g[A1][0] as u32, c.g[A2][0]);
            } else {
                c.cycles += 2;
                c.g[V0][0] = c.g[A2][0];
            }
            abi::ret(c);
            return;
        }
    }
    // Insert a fresh record.
    c.cycles += 31;
    c.g[V1][0] = 0x5_0000;
    c.g[A1][0] = 0x18;
    c.g[V1][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.g[A2][0] = 0x5_0000;
    c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x1480).lw(c);
    c.g[A0][0] = 0x6_0000;
    c.g[A2][0] |= 0x1484;
    c.g[A0][0] |= 0x74a0;
    c.mult(0, A1, V0, A1);
    c.g[A3][0] = sx((c.g[A3][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
    c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    c.sw((c.g[V1][0] as u32).wrapping_add(0x1480), c.g[V0][0]);
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A2][0] as u32));
    c.g[A1][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A1][0] as u32));
    c.ldl(2, (c.g[T3][0] as u32).wrapping_add(0x7));
    c.ldr(2, c.g[T3][0] as u32);
    c.ldl(3, (c.g[T3][0] as u32).wrapping_add(0xf));
    c.ldr(3, (c.g[T3][0] as u32).wrapping_add(0x8));
    c.g[A2][0] = Addr(c.g[T3][0] as u32).off(0x10).lw(c);
    c.sdl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
    c.sdr(2, c.g[A1][0] as u32);
    c.sdl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
    c.sdr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
    c.sw((c.g[A1][0] as u32).wrapping_add(0x10), c.g[A2][0]);
    c.g[V1][0] = Addr(c.g[A0][0] as u32).lw(c);
    c.g[V0][0] = c.g[A1][0];
    c.sw((c.g[A1][0] as u32).wrapping_add(0x14), c.g[V1][0]);
    c.sw(c.g[A0][0] as u32, c.g[A1][0]);
    abi::ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{check, scramble, Rng, DATA};

    /// Build one `DeferMan_FindBucket` scenario; the bucket slot is
    /// `DATA + 0x678a0 + pass*4`, the chain link lives at node+0x1c.
    fn find_bucket_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x1122_3344 ^ seed as u64);
        scramble(c, &mut r);
        c.g[A0][0] = DATA as u64;
        let pass = (seed % 4) as u32;
        let head_loc = DATA + 0x678a0 + pass * 4;
        let n0 = DATA + 0x1000;
        let n1 = DATA + 0x1200;
        let hash = r.next_u32() & 0x7fff_ffff;
        let k1 = r.next_u32() & 0x7fff_ffff;
        let k2 = r.next_u32() & 0x7fff_ffff;
        c.g[A1][0] = hash as u64;
        c.g[A2][0] = k1 as u64;
        c.g[A3][0] = pass as u64;
        c.g[T0][0] = k2 as u64;
        match seed % 6 {
            0 => {} // empty slot (head remains 0)
            1 => {
                c.bus.write32(head_loc, n0);
                c.bus.write32(n0, hash);
                c.bus.write32(n0 + 4, k1 ^ 1);
                c.bus.write32(n0 + 8, k2);
                c.bus.write32(n0 + 0x14, 0);
                c.bus.write32(n0 + 0x1c, 0);
            }
            2 => {
                c.bus.write32(head_loc, n0);
                c.bus.write32(n0, hash);
                c.bus.write32(n0 + 4, k1);
                c.bus.write32(n0 + 8, k2 ^ 1);
                c.bus.write32(n0 + 0x14, 0);
                c.bus.write32(n0 + 0x1c, 0);
            }
            3 => {
                c.bus.write32(head_loc, n0);
                c.bus.write32(n0, hash ^ 1);
                c.bus.write32(n0 + 4, k1);
                c.bus.write32(n0 + 8, k2);
                c.bus.write32(n0 + 0x14, 0);
                c.bus.write32(n0 + 0x1c, 0);
            }
            4 => {
                c.bus.write32(head_loc, n0);
                c.bus.write32(n0, hash);
                c.bus.write32(n0 + 4, k1);
                c.bus.write32(n0 + 8, k2);
                c.bus.write32(n0 + 0x14, 0);
                c.bus.write32(n0 + 0x1c, 0);
            }
            _ => {
                // n1 does not match; its link sends the walk to n0, which
                // does — so the found node is relinked to the head.
                c.bus.write32(head_loc, n1);
                c.bus.write32(n1, hash ^ 2);
                c.bus.write32(n1 + 4, k1 ^ 2);
                c.bus.write32(n1 + 8, k2 ^ 2);
                c.bus.write32(n1 + 0x14, 0);
                c.bus.write32(n1 + 0x1c, n0);
                c.bus.write32(n0, hash);
                c.bus.write32(n0 + 4, k1);
                c.bus.write32(n0 + 8, k2);
                c.bus.write32(n0 + 0x14, 0);
                c.bus.write32(n0 + 0x1c, 0);
            }
        }
    }

    #[test]
    fn defer_man_find_bucket_matches() {
        check(
            ssx3_ee::s13::f_00395000,
            defer_man_find_bucket,
            600,
            &find_bucket_setup,
        );
    }

    /// Write a four-word node plus its chain link.
    fn write_node(c: &mut Cpu, at: u32, words: [u32; 4], next: u32) {
        for i in 0..4 {
            c.bus.write32(at + i * 4, words[i as usize]);
        }
        c.bus.write32(at + 0x14, next);
    }

    /// Build one `DeferMan_InternState` scenario; the bucket slot is
    /// `DATA + 0x674a0 + pass*4`, the chain link lives at node+0x14, and the
    /// four state words are compared against the node's first four words.
    fn intern_state_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x5566_7788 ^ seed as u64);
        scramble(c, &mut r);
        c.g[A0][0] = DATA as u64;
        let state = DATA + 0x2000;
        c.g[A1][0] = state as u64;
        let pass = (seed % 4) as u32;
        c.g[A2][0] = pass as u64;
        let head_loc = DATA + 0x674a0 + pass * 4;
        let n0 = DATA + 0x3000;
        let n1 = DATA + 0x3100;
        let w: [u32; 4] = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
        for i in 0..4 {
            c.bus.write32(state + i * 4, w[i as usize]);
        }
        match seed % 4 {
            0 => {} // empty slot -> insert
            1 => {
                c.bus.write32(head_loc, n0);
                write_node(c, n0, [w[0] ^ 1, w[1], w[2], w[3]], 0);
            }
            2 => {
                c.bus.write32(head_loc, n0);
                write_node(c, n0, w, 0); // match, and n0 is the head -> early return
            }
            _ => {
                // n1 does not match, n0 does: relink n0 to the head.
                c.bus.write32(head_loc, n1);
                write_node(c, n1, [w[0] ^ 2, w[1] ^ 2, w[2] ^ 2, w[3] ^ 2], n0);
                write_node(c, n0, w, 0);
            }
        }
    }

    #[test]
    fn defer_man_intern_state_matches() {
        check(
            ssx3_ee::s13::f_00394ed0,
            defer_man_intern_state,
            600,
            &intern_state_setup,
        );
    }
}
