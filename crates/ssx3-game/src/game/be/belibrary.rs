//! `src/be/belibrary.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::be::beintmission::lw;

pub(crate) use crate::game::fe::feasyncfile::lw as lw_4;

pub(crate) use crate::game::fe::ovtemplatepausemenu::p;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_ae60,
        beb_bolt_int_get_rider_bolt_states,
        "BEBoltInt_GetRiderBoltStates",
    ),
    (
        0x0014_add8,
        bolt_int_get_rider_bolt_state,
        "BEBoltInt_GetRiderBoltState",
    ),
    (
        0x0014_afb0,
        bolt_int_set_bolt_equipped,
        "BEBoltInt_SetBoltEquipped",
    ),
    (
        0x0014_b1b0,
        bolt_int_char_record_call_52368,
        "BEBoltInt_CharRecordCall52368",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// BEBoltInt_SumEquippedBoltValue (0x0014b478).

/// The character bolt database and the equipped-bolt flags table.
pub(crate) mod bolts {}

// ---------------------------------------------------------------------------
// Bolt database.

/// The shared body of `Bolts_GetCharBolts`/`_2`: if the character's bolt count
/// is positive, resolve the bolt array at `record + 0xa4` through its stride
/// (0x38) and add the base read at `db + 4`; otherwise return 0.
pub(crate) fn char_bolts_pointer(c: &mut Cpu) {
    c.cycles += 5;
    c.g[A1][0] = sx(abi::arg(c, 1) << 2);
    let record = abi::arg(c, 0).wrapping_add(c.g[A1][0] as u32);
    c.g[V0][0] = sx(record);
    let count = Addr(record).off(0x2c).lw(c);
    c.g[V1][0] = c.g[V0][0];
    if (count as i64) <= 0 {
        c.cycles += 2;
        c.g[V0][0] = 0;
        abi::ret(c);
        return;
    }
    c.cycles += 6;
    c.g[A1][0] = 0x38;
    c.g[V0][0] = Addr(record).off(0xa4).lw(c);
    c.g[A0][0] = Addr(abi::arg(c, 0)).off(0x4).lw(c);
    let index = abi::mult(c, c.g[V0][0] as u32, 0x38);
    c.g[V0][0] = sx(index);
    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
    abi::ret(c);
}

/// The base of the per-bolt record table.
pub(crate) const BOLT_RECORDS: u32 = 0x004a_0000;

/// Offset of the per-bolt record table within its base.
pub(crate) const BOLT_RECORDS_OFF: u32 = 0x6ca8;

/// `BELibrary_GetInstance` (0x14dc80, `cBE_getBE`): the lazily built BE library
/// singleton at `gp-0x1f04`. Once built (the hot path) it saves `s0`/`s1`/`ra`
/// in its 0x30 frame, reloads the slot and returns it; the one-time
/// construction (null slot: allocation, constructor, sub-singletons) runs the
/// generated body from its start (nothing has been charged or written yet).
pub fn be_library_get_instance(c: &mut Cpu) {
    let slot = (c.g[GP][0] as u32).wrapping_sub(0x1f04);
    if c.lw(slot) == 0 {
        return be_library_get_instance_build(c);
    }
    c.cycles += 12;
    let frame = (c.g[SP][0] as u32).wrapping_sub(0x30);
    c.sq(16, frame.wrapping_add(0x20));
    c.sq(17, frame.wrapping_add(0x10));
    c.sd(frame, c.g[RA][0]);
    c.g[V0][0] = c.lw(slot);
    c.pc = c.g[RA][0] as u32;
}

/// Native body of `BELibrary_GetInstance` (0x14dc80), whole body (the construction path), converted from the generated code (registers,
/// cycles and calls as the original).
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn be_library_get_instance_build(c: &mut Cpu) {
    guest(c, |c| {
        'b_14dd30: {
            c.cycles += 6;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f04));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
            let t = c.g[V0][0] != 0u64;
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            if t {
                break 'b_14dd30;
            } else {
                c.cycles += 38;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = 0x4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1200));
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                c.g[RA][0] = sx(0x0014dcb4);
                c.g[S0][0] = 0x530000;
                call_ptr(c, 0x00317d70, 0x0014dcb4)?;
                c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8a8));
                c.g[A1][0] = 0x460000;
                c.g[A2][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x59c8));
                c.g[A3][0] = 0u64;
                c.g[A0][0] = 0x1;
                c.g[RA][0] = sx(0x0014dcd4);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f04), c.g[V0][0]);
                call_ptr(c, 0x00317d70, 0x0014dcd4)?;
                c.g[RA][0] = sx(0x0014dcdc);
                c.g[A0][0] = c.g[V0][0];
                Callee {
                    addr: 0x00149860,
                    f: ee::s01::BELibrary_ctor,
                }
                .call(c, 0x0014dcdc)?;
                c.g[A0][0] = 0u64;
                c.g[RA][0] = sx(0x0014dce8);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1ef8), c.g[V0][0]);
                Callee {
                    addr: 0x00156570,
                    f: ee::s01::BEPreRace_GetInstance,
                }
                .call(c, 0x0014dce8)?;
                c.g[A0][0] = 0x1;
                c.g[RA][0] = sx(0x0014dcf4);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8a8), c.g[V0][0]);
                Callee {
                    addr: 0x00153088,
                    f: ee::s01::BERace_GetInstance,
                }
                .call(c, 0x0014dcf4)?;
                c.g[A0][0] = 0x2;
                c.g[RA][0] = sx(0x0014dd00);
                c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                Callee {
                    addr: 0x00156338,
                    f: ee::s01::BEPostRace_GetInstance,
                }
                .call(c, 0x0014dd00)?;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1efc), 0u64);
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8a8));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x0014dd20);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0014dd20)?;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f04));
                c.g[V0][0] = 0x1;
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f00), c.g[V0][0]);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1ea0), c.g[A0][0]);
                break 'b_14dd30;
            }
        }
        c.cycles += 6;
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f04));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Singleton accessors: each keeps a lazily allocated singleton in a gp-relative
// slot (the address is the gp offset). They return the instance pointer.

// ---------------------------------------------------------------------------
// Bolt interface: thin forwarding wrappers around the rider character/profile
// accessors.

pub(crate) const BOLT_GET_BOLT_STATES: Callee = Callee {
    addr: 0x0014_ae28,
    f: ssx3_ee::s01::f_0014ae28,
};

pub(crate) const EA_MEM_COPY: u32 = 0x003e_6574;

/// `void BEBoltInt_GetRiderBoltStates(BEBoltInt *self, int rider, int *out)`
/// (0x14ae60): `BEBoltInt_GetBoltStates(self, profile, char, out)`.
pub fn beb_bolt_int_get_rider_bolt_states(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0];
        Callee {
            addr: 0x0014_ac70,
            f: ssx3_ee::s01::f_0014ac70,
        }
        .call(c, 0x0014_ae80)?;
        c.g[A2][0] = lw(c, c.g[SP][0] as u32);
        c.g[A0][0] = c.g[S0][0];
        c.g[A3][0] = c.g[S1][0];
        c.g[A1][0] = c.g[V0][0];
        BOLT_GET_BOLT_STATES.call(c, 0x0014_ae94)?;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Bolt-on scene graph.

// ---------------------------------------------------------------------------
// Table and pool helpers.

// ---------------------------------------------------------------------------
// `Bolts_FindFirstChild` (0x14d558): find the bolt entry whose 16-bit key
// matches (`key == -1` or a null lookup table falls back to a linear scan)
// and return the entry's target pointer, or null.

// ---------------------------------------------------------------------------
// `Bolts_IndexTable3ByChar` (0x0014c3c8) / `Bolts_IndexTable4ByChar`
// (0x0014c488): clear a per-character index table and rebuild it from the
// character bytes, keeping the first occurrence of each character.

/// `Bolts_LoadDB(self)` (0x14c6a0): load the bolts database (read the file,
/// release the old one, index the four tables by character), then set bit 4
/// of every bolt entry's flags.
pub fn bolts_load_db(c: &mut Cpu) {
    const FREE_DB: Callee = Callee {
        addr: 0x0014_d240,
        f: ee::s01::Bolts_FreeDB,
    };
    const READ_FILE: Callee = Callee {
        addr: 0x0014_be70,
        f: ee::s01::Bolts_ReadFile,
    };
    const INDEX1: Callee = Callee {
        addr: 0x0014_c2b0,
        f: ee::s01::Bolts_IndexBoltsByChar,
    };
    const INDEX2: Callee = Callee {
        addr: 0x0014_c320,
        f: ee::s01::Bolts_IndexTable2ByChar,
    };
    const INDEX3: Callee = Callee {
        addr: 0x0014_c3c8,
        f: ee::s01::Bolts_IndexTable3ByChar,
    };
    const INDEX4: Callee = Callee {
        addr: 0x0014_c488,
        f: ee::s01::Bolts_IndexTable4ByChar,
    };

    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        let this = abi::arg(c, 0);
        frame.save(c, 17, 0x10);
        frame.save(c, 16, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = lw_4(c, p(this, 0x10));
        if c.g[V0][0] == 0 {
            c.cycles += 15;
            c.g[S0][0] = lw_4(c, p(this, 4));
            c.g[S0][0] = (c.g[S0][0] < 1) as u64;
            c.g[A0][0] = c.g[S1][0];
            FREE_DB.call(c, 0x0014_c6cc)?;
            c.g[A0][0] = c.g[S1][0];
            READ_FILE.call(c, 0x0014_c6d4)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX1.call(c, 0x0014_c6dc)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX2.call(c, 0x0014_c6e4)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX3.call(c, 0x0014_c6ec)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX4.call(c, 0x0014_c6f4)?;
            let skip = c.g[S0][0] != 0;
            if !skip {
                c.cycles += 7;
                c.g[V0][0] = 0x004a_0000;
                c.g[A0][0] = 0;
                c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6ca8));
                c.g[T4][0] = 0x9b50;
                c.g[T2][0] = 0xf88;
                c.mult(0, T0, A0, T4);
                'outer: loop {
                    c.cycles += 4;
                    c.g[V1][0] = 0;
                    c.g[T1][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
                    c.mult(0, A0, V1, T2);
                    loop {
                        c.cycles += 6;
                        c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T3][0] as u32));
                        c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = lw_4(c, p(c.g[V0][0] as u32, 0x28c));
                        let empty = (c.g[V1][0] as i64) <= 0;
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        if !empty {
                            c.cycles += 2;
                            c.g[A1][0] = c.g[V1][0];
                            c.g[A3][0] = 0xffff_ffff_ffff_ffef;
                            loop {
                                c.cycles += 4;
                                c.g[V1][0] = c.lhu(p(c.g[A0][0] as u32, 2));
                                c.g[V0][0] = c.g[V1][0] & 4;
                                let has4 = c.g[V0][0] != 0;
                                c.g[V0][0] = c.g[V1][0] | 0x10;
                                if !has4 {
                                    c.cycles += 1;
                                    c.g[V0][0] = c.g[V1][0] & c.g[A3][0];
                                }
                                c.cycles += 4;
                                c.sh(p(c.g[A0][0] as u32, 2), c.g[V0][0]);
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(1));
                                let more = c.g[A1][0] != 0;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(4));
                                if !more {
                                    break;
                                }
                                if event_due(c) {
                                    deliver_event_here(c, 0x0014_c748);
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[V1][0] = c.g[A2][0];
                        c.g[V0][0] = ((c.g[V1][0] as i64) < 10) as u64;
                        let more = c.g[V0][0] != 0;
                        c.mult(0, A0, V1, T2);
                        if !more {
                            c.cycles += 4;
                            c.g[A0][0] = c.g[T1][0];
                            c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
                            if c.g[V0][0] != 0 {
                                c.mult(0, T0, A0, T4);
                                if event_due(c) {
                                    deliver_event_here(c, 0x0014_c718);
                                }
                                continue 'outer;
                            }
                            c.cycles += 1;
                            break 'outer;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0014_c728);
                        }
                    }
                }
            }
            c.lq(16, frame.at(c, 0x20));
        } else {
            c.lq(16, frame.at(c, 0x20));
        }
        c.cycles += 4;
        frame.restore(c, 17, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Bolts free-db.

// ---------------------------------------------------------------------------
// BE_GetRiderAltCharacter (0x14a0b0)

// ---------------------------------------------------------------------------
// BEBoltInt_GetBoltTextureName (0x14b988)

#[cfg(test)]
pub(crate) const BOLT_PROFILE_LIB: u32 = 0x004a_6ca8;

/// Bytes per profile and per character record.
pub(crate) const BOLT_PROFILE_STRIDE: u32 = 0x9b50;

pub(crate) const BOLT_CHARACTER_STRIDE: u32 = 0x0f88;

/// Character record fields: the bolt lookup pointer, the bolt table.
pub(crate) const BOLT_LOOKUP_PTR: u32 = 0x288;

pub(crate) const BOLT_TABLE: u32 = 0x290;

/// The 525-entry bolt table, 4 bytes each.
pub(crate) const BOLT_TABLE_BYTES: u32 = 0x834;

/// `BEBoltInt_GetRiderProfileAndChar` (0x14ac70).
pub(crate) const BOLT_CALL_RIDER_PROFILE_AND_CHAR: Callee = Callee {
    addr: 0x0014_ac70,
    f: ee::s01::BEBoltInt_GetRiderProfileAndChar,
};

/// `BEBoltInt_GetBoltState` (0x14ada8).
pub(crate) const BOLT_CALL_GET_BOLT_STATE: Callee = Callee {
    addr: 0x0014_ada8,
    f: ee::s01::BEBoltInt_GetBoltState,
};

/// `BE_SetCharProfileBoltEquipped` (0x151c90).
pub(crate) const BOLT_CALL_SET_CHAR_EQUIPPED: Callee = Callee {
    addr: 0x0015_1c90,
    f: ee::s01::BE_SetCharProfileBoltEquipped,
};

/// `BE_EnsureDefaultBoltsEquipped` (0x1521f0).
pub(crate) const BOLT_CALL_ENSURE_DEFAULTS: Callee = Callee {
    addr: 0x0015_21f0,
    f: ee::s01::BE_EnsureDefaultBoltsEquipped,
};

/// `BE_ValidateExclusiveBolts` (0x1520e8).
pub(crate) const BOLT_CALL_VALIDATE_EXCLUSIVE: Callee = Callee {
    addr: 0x0015_20e8,
    f: ee::s01::BE_ValidateExclusiveBolts,
};

/// `BE_TestCharProfileBoltFlags` (0x152368).
pub(crate) const BOLT_CALL_TEST_FLAGS: Callee = Callee {
    addr: 0x0015_2368,
    f: ee::s01::BE_TestCharProfileBoltFlags,
};

/// `memcpy` (0x3e6574), reached through the function table.
pub(crate) const BOLT_MEMCPY: u32 = 0x003e_6574;

/// `BEBoltInt_GetRiderBoltState(self, rider, slot)` (0x14add8): the bolt
/// state address of a rider's current profile and character.
pub fn bolt_int_get_rider_bolt_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A2][0];
        c.g[A2][0] = c.g[SP][0];
        Addr(sp(c)).sw(c, 0);
        BOLT_CALL_RIDER_PROFILE_AND_CHAR.call(c, 0x0014_adfc)?;
        c.g[A2][0] = Addr(sp(c)).lw(c);
        c.g[A0][0] = c.g[S0][0];
        c.g[A3][0] = c.g[S1][0];
        c.g[A1][0] = c.g[V0][0];
        BOLT_CALL_GET_BOLT_STATE.call(c, 0x0014_ae10)?;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// `BEBoltInt_SetBoltEquipped(self, profile, character, slot, on)`
/// (0x14afb0): set or clear the equipped flag (0x10) of a bolt in a
/// character record, validate the bolt set, and restore the saved bolt table
/// when the change is refused. Returns 1 when the change stuck.
pub fn bolt_int_set_bolt_equipped(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        c.g[V0][0] = 0xf88;
        c.g[V1][0] = 0x9b50;
        let character = c.g[A2][0] as u32;
        c.g[A2][0] = sx(abi::mult(c, character, BOLT_CHARACTER_STRIDE));
        let profile = c.g[A1][0] as u32;
        c.g[A1][0] = sx(abi::mult(c, profile, BOLT_PROFILE_STRIDE));
        let frame = Frame::open(c, 0x8a0);
        c.g[V0][0] = sx(0x004a_0000u32.wrapping_add(0x6ca8));
        frame.save(c, S1, 0x880);
        frame.save(c, S0, 0x890);
        c.g[S1][0] = c.g[A3][0];
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
        frame.save(c, S2, 0x870);
        frame.save(c, S3, 0x860);
        c.g[S2][0] = c.g[T0][0];
        frame.save_ra(c, 0x850);
        c.g[V1][0] = c.g[SP][0];
        c.g[A3][0] = 0x20c;
        c.g[A0][0] = u64::MAX;
        c.g[S0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A2][0] as u32));
        c.g[V0][0] = u64::MAX;
        // The local table of 525 (id, flags) pairs starts as all unused.
        loop {
            c.cycles += 7;
            let entry = c.g[V1][0] as u32;
            let unused_id = c.g[A0][0];
            Addr(entry).sh(c, unused_id);
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(1));
            Addr(entry.wrapping_add(2)).sh(c, 0);
            let more = c.g[A3][0] != c.g[V0][0];
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0014_b000);
            }
        }
        // Save the character's bolt table, apply the change, validate.
        let applied: bool = 'applied: {
            c.cycles += 11;
            c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(BOLT_TABLE));
            c.g[A0][0] = c.g[SP][0];
            c.g[S3][0] = c.g[A1][0];
            c.g[A2][0] = BOLT_TABLE_BYTES as u64;
            call_ptr(c, BOLT_MEMCPY, 0x0014_b030)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[A2][0] = c.g[S2][0];
            BOLT_CALL_SET_CHAR_EQUIPPED.call(c, 0x0014_b040)?;
            let set_ok = c.g[V0][0] != 0;
            c.g[V0][0] = sx((c.g[S1][0] as u32) << 1);
            if !set_ok {
                break 'applied false;
            }
            // The table slot of the bolt: the lookup gives its index (or -1).
            c.cycles += 5;
            c.g[V1][0] = Addr((c.g[S0][0] as u32).wrapping_add(BOLT_LOOKUP_PTR)).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = Addr(c.g[V0][0] as u32).lh(c);
            let unknown = (c.g[V0][0] as i64) < 0;
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            if unknown {
                c.cycles += 1;
                c.g[A1][0] = 0;
            } else {
                c.cycles += 3;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(BOLT_TABLE));
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            }
            // Set or clear the equipped flag (0x10) of the entry.
            c.cycles += 2;
            let clear = c.g[S2][0] == 0;
            c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(2)).lhu(c);
            if clear {
                c.cycles += 1;
                c.g[V0][0] &= 0xffef;
            } else {
                c.cycles += 2;
                c.g[V0][0] |= 0x10;
            }
            c.cycles += 5;
            let flags = c.g[V0][0];
            Addr((c.g[A1][0] as u32).wrapping_add(2)).sh(c, flags);
            c.g[A0][0] = c.g[S0][0];
            BOLT_CALL_ENSURE_DEFAULTS.call(c, 0x0014_b08c)?;
            let ensured = c.g[V0][0] != 0;
            c.g[A0][0] = c.g[S0][0];
            if !ensured {
                break 'applied false;
            }
            c.cycles += 5;
            Addr(sp(c).wrapping_add(0x840)).sw(c, 0);
            c.g[A1][0] = sx(sp(c).wrapping_add(0x840));
            BOLT_CALL_VALIDATE_EXCLUSIVE.call(c, 0x0014_b0a0)?;
            let validated = c.g[V0][0] != 0;
            c.g[V0][0] = Addr(sp(c).wrapping_add(0x840)).lw(c);
            if !validated {
                break 'applied false;
            }
            c.cycles += 2;
            let no_count = c.g[V0][0] == 0;
            c.g[V0][0] = 1;
            if no_count {
                break 'applied true;
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S0][0];
            BOLT_CALL_ENSURE_DEFAULTS.call(c, 0x0014_b0b8)?;
            let ensured_again = c.g[V0][0] != 0;
            c.g[V0][0] = 1;
            ensured_again
        };
        if applied {
            c.g[V0][0] = 1;
        } else {
            // Refused: put the saved bolt table back and report 0.
            c.cycles += 5;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = BOLT_TABLE_BYTES as u64;
            call_ptr(c, BOLT_MEMCPY, 0x0014_b0d0)?;
            c.g[V0][0] = 0;
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x880);
        frame.restore(c, S0, 0x890);
        frame.restore(c, S2, 0x870);
        frame.restore(c, S3, 0x860);
        frame.restore_ra(c, 0x850);
        frame.close(c);
        Ok(())
    });
}

/// `BEBoltInt_CharRecordCall52368(self, rider, a2, a3)` (0x14b1b0): the rider's
/// character record, tested for bolt flags (`BE_TestCharProfileBoltFlags`).
pub fn bolt_int_char_record_call_52368(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A2][0];
        c.g[S1][0] = c.g[A3][0];
        c.g[A2][0] = c.g[SP][0];
        frame.save_ra(c, 0x10);
        Addr(sp(c)).sw(c, 0);
        BOLT_CALL_RIDER_PROFILE_AND_CHAR.call(c, 0x0014_b1d4)?;
        c.g[A0][0] = Addr(sp(c)).lw(c);
        c.g[A1][0] = 0xf88;
        c.g[A2][0] = 0x9b50;
        c.g[V1][0] = 0x004a_0000;
        let character = c.g[A0][0] as u32;
        c.g[A0][0] = sx(abi::mult(c, character, 0xf88));
        let profile = c.g[V0][0] as u32;
        c.g[V0][0] = sx(abi::mult(c, profile, BOLT_PROFILE_STRIDE));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6ca8));
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        BOLT_CALL_TEST_FLAGS.call(c, 0x0014_b204)?;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_lohi;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    /// Call a generated helper as a setup step (arguments in a0..t1).
    pub(crate) fn load(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA,
            "setup call {addr:#x} did not return"
        );
        c.g[V0][0]
    }

    /// The main heap's arena over 256 KiB of test RAM, so constructors and
    /// destructors that allocate or free take their normal path.
    pub(crate) fn alloc_ready(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[GP][0] = GAME_GP as u64;
        load(
            c,
            0x0031_ff60,
            ssx3_ee::s10::f_0031ff60,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
        c.bus.write32(GAME_GP + 0xdd8, 1); // size-class pools ready
    }

    pub(crate) const SRC: u32 = DATA + 0x4000;

    // ---------------------------------------------------------------- tables

    use crate::difftest::fakes;

    use crate::difftest::fakes::LOG_COUNT;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate of the fakes below: they act only in a machine whose RAM holds
    /// `OC431_MAGIC` here (other units' tests run the real callees).
    pub(crate) const OC431_CTRL: u32 = DATA + 0xf_f000;

    pub(crate) const OC431_MAGIC: u32 = 0x4f43_3431;

    /// Fixture objects live above the area the fakes' default results point into
    /// (`DATA..DATA + 0x40000`).
    pub(crate) const OC431_BASE: u32 = DATA + 0x4_0000;

    /// Make fake call `n` (counted from 0 over all fakes of the run) return `v`
    /// in v0 (also 0 and negative values, which `LOG_RESULTS` cannot do).
    pub(crate) fn oc431_force(c: &mut Cpu, n: u32, v: u32) {
        c.bus.write32(OC431_CTRL + 0x20 + 8 * n, 1);
        c.bus.write32(OC431_CTRL + 0x24 + 8 * n, v);
    }

    /// Effects some fakes have on the caller's data (what the real callee
    /// would change that the caller then reads).
    pub(crate) fn oc431_post(c: &mut Cpu, addr: u32, a0: u32) {
        match addr {
            // InputParser_NextToken: the parser's "more input" word (+0x98).
            0x0032_1af0 => {
                let v = c.bus.read32(OC431_CTRL + 4);
                c.bus.write32(a0.wrapping_add(0x98), v);
            }
            // InputParser_ParseStatement consumes the input.
            0x0032_30e0 => c.bus.write32(a0.wrapping_add(0x98), 0),
            // EAFile_QueueOpen: the file does not open.
            0x003d_d4e8 => c.g[V0][0] = 0,
            _ => {}
        }
    }

    /// A fake callee: log the call like `fakes::fake`, then apply forced
    /// results and the fake's data effects (unless the call unwound).
    pub(crate) fn oc431_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let n = c.bus.read32(LOG_COUNT);
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        if c.bus.read32(OC431_CTRL + 0x20 + 8 * n) != 0 {
            c.g[V0][0] = sx(c.bus.read32(OC431_CTRL + 0x24 + 8 * n));
        }
        oc431_post(c, addr, a0);
    }

    /// Calls to addresses outside the function table (vtable slots pointing
    /// at `FAKE`) are fake callees too.
    pub(crate) fn oc431_miss(c: &mut Cpu, target: u32) {
        oc431_fake_call(c, target)
    }

    macro_rules! oc431_fake {
        ($fake:ident, $prev:ident, $addr:expr, $generated:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC431_CTRL) != OC431_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                oc431_fake_call(c, $addr)
            }
        };
    }

    oc431_fake!(
        oc431_fake_00317d70,
        OC431_PREV_00317D70,
        0x0031_7d70,
        ee::s10::f_00317d70__generated
    );

    oc431_fake!(
        oc431_fake_00317e30,
        OC431_PREV_00317E30,
        0x0031_7e30,
        ee::s10::f_00317e30__generated
    );

    oc431_fake!(
        oc431_fake_00317e98,
        OC431_PREV_00317E98,
        0x0031_7e98,
        ee::s10::f_00317e98__generated
    );

    oc431_fake!(
        oc431_fake_001172e0,
        OC431_PREV_001172E0,
        0x0011_72e0,
        ee::s00::f_001172e0__generated
    );

    oc431_fake!(
        oc431_fake_00117540,
        OC431_PREV_00117540,
        0x0011_7540,
        ee::s00::f_00117540__generated
    );

    oc431_fake!(
        oc431_fake_001033f8,
        OC431_PREV_001033F8,
        0x0010_33f8,
        ee::s00::f_001033f8__generated
    );

    oc431_fake!(
        oc431_fake_00314aa0,
        OC431_PREV_00314AA0,
        0x0031_4aa0,
        ee::s10::f_00314aa0__generated
    );

    oc431_fake!(
        oc431_fake_00321af0,
        OC431_PREV_00321AF0,
        0x0032_1af0,
        ee::s10::f_00321af0__generated
    );

    oc431_fake!(
        oc431_fake_003230e0,
        OC431_PREV_003230E0,
        0x0032_30e0,
        ee::s10::f_003230e0__generated
    );

    oc431_fake!(
        oc431_fake_00224da0,
        OC431_PREV_00224DA0,
        0x0022_4da0,
        ee::s05::f_00224da0__generated
    );

    oc431_fake!(
        oc431_fake_00224df0,
        OC431_PREV_00224DF0,
        0x0022_4df0,
        ee::s05::f_00224df0__generated
    );

    oc431_fake!(
        oc431_fake_0022d478,
        OC431_PREV_0022D478,
        0x0022_d478,
        ee::s05::f_0022d478__generated
    );

    oc431_fake!(
        oc431_fake_0022d598,
        OC431_PREV_0022D598,
        0x0022_d598,
        ee::s05::f_0022d598__generated
    );

    oc431_fake!(
        oc431_fake_0038ac50,
        OC431_PREV_0038AC50,
        0x0038_ac50,
        ee::s12::f_0038ac50__generated
    );

    oc431_fake!(
        oc431_fake_0015cd80,
        OC431_PREV_0015CD80,
        0x0015_cd80,
        ee::s01::f_0015cd80__generated
    );

    oc431_fake!(
        oc431_fake_0015d698,
        OC431_PREV_0015D698,
        0x0015_d698,
        ee::s01::f_0015d698__generated
    );

    oc431_fake!(
        oc431_fake_001619a8,
        OC431_PREV_001619A8,
        0x0016_19a8,
        ee::s01::f_001619a8__generated
    );

    oc431_fake!(
        oc431_fake_0015dfd8,
        OC431_PREV_0015DFD8,
        0x0015_dfd8,
        ee::s01::f_0015dfd8__generated
    );

    oc431_fake!(
        oc431_fake_00168fe8,
        OC431_PREV_00168FE8,
        0x0016_8fe8,
        ee::s02::f_00168fe8__generated
    );

    oc431_fake!(
        oc431_fake_00176d68,
        OC431_PREV_00176D68,
        0x0017_6d68,
        ee::s02::f_00176d68__generated
    );

    oc431_fake!(
        oc431_fake_0027d2e8,
        OC431_PREV_0027D2E8,
        0x0027_d2e8,
        ee::s07::f_0027d2e8__generated
    );

    oc431_fake!(
        oc431_fake_0027d170,
        OC431_PREV_0027D170,
        0x0027_d170,
        ee::s07::f_0027d170__generated
    );

    oc431_fake!(
        oc431_fake_0027d688,
        OC431_PREV_0027D688,
        0x0027_d688,
        ee::s07::f_0027d688__generated
    );

    oc431_fake!(
        oc431_fake_00281a50,
        OC431_PREV_00281A50,
        0x0028_1a50,
        ee::s07::f_00281a50__generated
    );

    oc431_fake!(
        oc431_fake_00283440,
        OC431_PREV_00283440,
        0x0028_3440,
        ee::s07::f_00283440__generated
    );

    oc431_fake!(
        oc431_fake_00283200,
        OC431_PREV_00283200,
        0x0028_3200,
        ee::s07::f_00283200__generated
    );

    oc431_fake!(
        oc431_fake_00283088,
        OC431_PREV_00283088,
        0x0028_3088,
        ee::s07::f_00283088__generated
    );

    oc431_fake!(
        oc431_fake_00281e80,
        OC431_PREV_00281E80,
        0x0028_1e80,
        ee::s07::f_00281e80__generated
    );

    oc431_fake!(
        oc431_fake_00283798,
        OC431_PREV_00283798,
        0x0028_3798,
        ee::s07::f_00283798__generated
    );

    oc431_fake!(
        oc431_fake_00275828,
        OC431_PREV_00275828,
        0x0027_5828,
        ee::s07::f_00275828__generated
    );

    oc431_fake!(
        oc431_fake_0027bfd0,
        OC431_PREV_0027BFD0,
        0x0027_bfd0,
        ee::s07::f_0027bfd0__generated
    );

    oc431_fake!(
        oc431_fake_002805b8,
        OC431_PREV_002805B8,
        0x0028_05b8,
        ee::s07::f_002805b8__generated
    );

    oc431_fake!(
        oc431_fake_00283450,
        OC431_PREV_00283450,
        0x0028_3450,
        ee::s07::f_00283450__generated
    );

    oc431_fake!(
        oc431_fake_00277f08,
        OC431_PREV_00277F08,
        0x0027_7f08,
        ee::s07::f_00277f08__generated
    );

    oc431_fake!(
        oc431_fake_0016c098,
        OC431_PREV_0016C098,
        0x0016_c098,
        ee::s02::f_0016c098__generated
    );

    oc431_fake!(
        oc431_fake_0016c628,
        OC431_PREV_0016C628,
        0x0016_c628,
        ee::s02::f_0016c628__generated
    );

    oc431_fake!(
        oc431_fake_0015dc18,
        OC431_PREV_0015DC18,
        0x0015_dc18,
        ee::s01::f_0015dc18__generated
    );

    oc431_fake!(
        oc431_fake_00328f28,
        OC431_PREV_00328F28,
        0x0032_8f28,
        ee::s10::f_00328f28__generated
    );

    oc431_fake!(
        oc431_fake_003284b8,
        OC431_PREV_003284B8,
        0x0032_84b8,
        ee::s10::f_003284b8__generated
    );

    oc431_fake!(
        oc431_fake_00317e50,
        OC431_PREV_00317E50,
        0x0031_7e50,
        ee::s10::f_00317e50__generated
    );

    oc431_fake!(
        oc431_fake_0014c2b0,
        OC431_PREV_0014C2B0,
        0x0014_c2b0,
        ee::s01::f_0014c2b0__generated
    );

    oc431_fake!(
        oc431_fake_0014c320,
        OC431_PREV_0014C320,
        0x0014_c320,
        ee::s01::f_0014c320__generated
    );

    oc431_fake!(
        oc431_fake_0014c3c8,
        OC431_PREV_0014C3C8,
        0x0014_c3c8,
        ee::s01::f_0014c3c8__generated
    );

    oc431_fake!(
        oc431_fake_0014c488,
        OC431_PREV_0014C488,
        0x0014_c488,
        ee::s01::f_0014c488__generated
    );

    oc431_fake!(
        oc431_fake_0014c7a0,
        OC431_PREV_0014C7A0,
        0x0014_c7a0,
        ee::s01::f_0014c7a0__generated
    );

    oc431_fake!(
        oc431_fake_003e3208,
        OC431_PREV_003E3208,
        0x003e_3208,
        ee::s14::f_003e3208__generated
    );

    oc431_fake!(
        oc431_fake_003e32f8,
        OC431_PREV_003E32F8,
        0x003e_32f8,
        ee::s14::f_003e32f8__generated
    );

    oc431_fake!(
        oc431_fake_003e34e8,
        OC431_PREV_003E34E8,
        0x003e_34e8,
        ee::s14::f_003e34e8__generated
    );

    oc431_fake!(
        oc431_fake_003ddfa8,
        OC431_PREV_003DDFA8,
        0x003d_dfa8,
        ee::s14::f_003ddfa8__generated
    );

    oc431_fake!(
        oc431_fake_003dd4e8,
        OC431_PREV_003DD4E8,
        0x003d_d4e8,
        ee::s14::f_003dd4e8__generated
    );

    oc431_fake!(
        oc431_fake_003a6e98,
        OC431_PREV_003A6E98,
        0x003a_6e98,
        ee::s13::f_003a6e98__generated
    );

    oc431_fake!(
        oc431_fake_003a7a20,
        OC431_PREV_003A7A20,
        0x003a_7a20,
        ee::s13::f_003a7a20__generated
    );

    oc431_fake!(
        oc431_fake_003a7c88,
        OC431_PREV_003A7C88,
        0x003a_7c88,
        ee::s13::f_003a7c88__generated
    );

    oc431_fake!(
        oc431_fake_003a82c8,
        OC431_PREV_003A82C8,
        0x003a_82c8,
        ee::s13::f_003a82c8__generated
    );

    oc431_fake!(
        oc431_fake_003aad98,
        OC431_PREV_003AAD98,
        0x003a_ad98,
        ee::s13::f_003aad98__generated
    );

    oc431_fake!(
        oc431_fake_00318260,
        OC431_PREV_00318260,
        0x0031_8260,
        ee::s10::f_00318260__generated
    );

    oc431_fake!(
        oc431_fake_003182d8,
        OC431_PREV_003182D8,
        0x0031_82d8,
        ee::s10::f_003182d8__generated
    );

    oc431_fake!(
        oc431_fake_00318630,
        OC431_PREV_00318630,
        0x0031_8630,
        ee::s10::f_00318630__generated
    );

    oc431_fake!(
        oc431_fake_003186d0,
        OC431_PREV_003186D0,
        0x0031_86d0,
        ee::s10::f_003186d0__generated
    );

    oc431_fake!(
        oc431_fake_00326150,
        OC431_PREV_00326150,
        0x0032_6150,
        ee::s10::f_00326150__generated
    );

    oc431_fake!(
        oc431_fake_00326430,
        OC431_PREV_00326430,
        0x0032_6430,
        ee::s10::f_00326430__generated
    );

    oc431_fake!(
        oc431_fake_00326478,
        OC431_PREV_00326478,
        0x0032_6478,
        ee::s10::f_00326478__generated
    );

    oc431_fake!(
        oc431_fake_00417828,
        OC431_PREV_00417828,
        0x0041_7828,
        ee::s15::f_00417828__generated
    );

    pub(crate) fn oc431_install() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc431_fake_00317d70,
            &OC431_PREV_00317D70,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc431_fake_00317e30,
            &OC431_PREV_00317E30,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc431_fake_00317e98,
            &OC431_PREV_00317E98,
        );
        fakes::hook(
            addr_of_mut!(ee::s00::OVERRIDE_001172E0),
            oc431_fake_001172e0,
            &OC431_PREV_001172E0,
        );
        fakes::hook(
            addr_of_mut!(ee::s00::OVERRIDE_00117540),
            oc431_fake_00117540,
            &OC431_PREV_00117540,
        );
        fakes::hook(
            addr_of_mut!(ee::s00::OVERRIDE_001033F8),
            oc431_fake_001033f8,
            &OC431_PREV_001033F8,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00314AA0),
            oc431_fake_00314aa0,
            &OC431_PREV_00314AA0,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00321AF0),
            oc431_fake_00321af0,
            &OC431_PREV_00321AF0,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003230E0),
            oc431_fake_003230e0,
            &OC431_PREV_003230E0,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00224DA0),
            oc431_fake_00224da0,
            &OC431_PREV_00224DA0,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00224DF0),
            oc431_fake_00224df0,
            &OC431_PREV_00224DF0,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D478),
            oc431_fake_0022d478,
            &OC431_PREV_0022D478,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022D598),
            oc431_fake_0022d598,
            &OC431_PREV_0022D598,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038AC50),
            oc431_fake_0038ac50,
            &OC431_PREV_0038AC50,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0015CD80),
            oc431_fake_0015cd80,
            &OC431_PREV_0015CD80,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0015D698),
            oc431_fake_0015d698,
            &OC431_PREV_0015D698,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_001619A8),
            oc431_fake_001619a8,
            &OC431_PREV_001619A8,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0015DFD8),
            oc431_fake_0015dfd8,
            &OC431_PREV_0015DFD8,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_00168FE8),
            oc431_fake_00168fe8,
            &OC431_PREV_00168FE8,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_00176D68),
            oc431_fake_00176d68,
            &OC431_PREV_00176D68,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0027D2E8),
            oc431_fake_0027d2e8,
            &OC431_PREV_0027D2E8,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0027D170),
            oc431_fake_0027d170,
            &OC431_PREV_0027D170,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0027D688),
            oc431_fake_0027d688,
            &OC431_PREV_0027D688,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00281A50),
            oc431_fake_00281a50,
            &OC431_PREV_00281A50,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00283440),
            oc431_fake_00283440,
            &OC431_PREV_00283440,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00283200),
            oc431_fake_00283200,
            &OC431_PREV_00283200,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00283088),
            oc431_fake_00283088,
            &OC431_PREV_00283088,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00281E80),
            oc431_fake_00281e80,
            &OC431_PREV_00281E80,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00283798),
            oc431_fake_00283798,
            &OC431_PREV_00283798,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00275828),
            oc431_fake_00275828,
            &OC431_PREV_00275828,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0027BFD0),
            oc431_fake_0027bfd0,
            &OC431_PREV_0027BFD0,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002805B8),
            oc431_fake_002805b8,
            &OC431_PREV_002805B8,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00283450),
            oc431_fake_00283450,
            &OC431_PREV_00283450,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00277F08),
            oc431_fake_00277f08,
            &OC431_PREV_00277F08,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C098),
            oc431_fake_0016c098,
            &OC431_PREV_0016C098,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C628),
            oc431_fake_0016c628,
            &OC431_PREV_0016C628,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0015DC18),
            oc431_fake_0015dc18,
            &OC431_PREV_0015DC18,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328F28),
            oc431_fake_00328f28,
            &OC431_PREV_00328F28,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003284B8),
            oc431_fake_003284b8,
            &OC431_PREV_003284B8,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc431_fake_00317e50,
            &OC431_PREV_00317E50,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C2B0),
            oc431_fake_0014c2b0,
            &OC431_PREV_0014C2B0,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C320),
            oc431_fake_0014c320,
            &OC431_PREV_0014C320,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C3C8),
            oc431_fake_0014c3c8,
            &OC431_PREV_0014C3C8,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C488),
            oc431_fake_0014c488,
            &OC431_PREV_0014C488,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C7A0),
            oc431_fake_0014c7a0,
            &OC431_PREV_0014C7A0,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E3208),
            oc431_fake_003e3208,
            &OC431_PREV_003E3208,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E32F8),
            oc431_fake_003e32f8,
            &OC431_PREV_003E32F8,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E34E8),
            oc431_fake_003e34e8,
            &OC431_PREV_003E34E8,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DDFA8),
            oc431_fake_003ddfa8,
            &OC431_PREV_003DDFA8,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DD4E8),
            oc431_fake_003dd4e8,
            &OC431_PREV_003DD4E8,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A6E98),
            oc431_fake_003a6e98,
            &OC431_PREV_003A6E98,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A7A20),
            oc431_fake_003a7a20,
            &OC431_PREV_003A7A20,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A7C88),
            oc431_fake_003a7c88,
            &OC431_PREV_003A7C88,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A82C8),
            oc431_fake_003a82c8,
            &OC431_PREV_003A82C8,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AAD98),
            oc431_fake_003aad98,
            &OC431_PREV_003AAD98,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318260),
            oc431_fake_00318260,
            &OC431_PREV_00318260,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003182D8),
            oc431_fake_003182d8,
            &OC431_PREV_003182D8,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318630),
            oc431_fake_00318630,
            &OC431_PREV_00318630,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003186D0),
            oc431_fake_003186d0,
            &OC431_PREV_003186D0,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00326150),
            oc431_fake_00326150,
            &OC431_PREV_00326150,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00326430),
            oc431_fake_00326430,
            &OC431_PREV_00326430,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00326478),
            oc431_fake_00326478,
            &OC431_PREV_00326478,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc431_fake_00417828,
            &OC431_PREV_00417828,
        );
    }

    /// A test machine: scrambled registers, game-like gp, fake callees
    /// armed, `pc` at the function's entry, unwinding at one of `calls` fake
    /// calls in a third of the seeds.
    pub(crate) fn oc431_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc431_install();
        let r = machine(c, seed, salt, calls);
        c.hooks.miss = oc431_miss;
        c.pc = entry;
        c.bus.write32(OC431_CTRL, OC431_MAGIC);
        r
    }

    // -----------------------------------------------------------------------
    // Leaves.

    /// Fixture of the file loaders: the file queue never opens the file
    /// (`EAFile_QueueOpen` fake returns 0), so every load returns 0 and its
    /// buffer is the fixture's.
    pub(crate) const OC431_PATH: u32 = OC431_BASE + 0x100;

    /// Gate for the fake of `BE_SetCharProfileBoltEquipped` (the installed
    /// slot): the fake runs only while this word holds `SET_MAGIC`; the next
    /// word is its result (bit 0).
    pub(crate) const SET_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const SET_MAGIC: u32 = 0x5e7b_0457;

    /// The fake of `BE_SetCharProfileBoltEquipped`: a forced result, gate off
    /// runs the body the slot held.
    pub(crate) fn oc457_set_equipped_fake(c: &mut Cpu) {
        if c.bus.read32(SET_GATE) != SET_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(oc457_set_equipped_fake),
                ee::s01::f_00151c90__generated,
            );
        }
        c.g[V0][0] = (c.bus.read32(SET_GATE + 4) & 1) as u64;
        c.cycles += 9;
        abi::ret(c);
    }

    /// Hooks the fake into the installed slot (once per process).
    pub(crate) fn oc457_install_fakes() {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00151C90),
            oc457_set_equipped_fake,
            crate::difftest::fakes::prev_cell(oc457_set_equipped_fake),
        );
    }

    /// The character record of (profile, character) in the profile library.
    pub(crate) fn oc457_record(profile: u32, character: u32) -> u32 {
        BOLT_PROFILE_LIB + profile * BOLT_PROFILE_STRIDE + character * BOLT_CHARACTER_STRIDE
    }

    #[test]
    fn bolt_int_get_rider_bolt_state_matches() {
        check(
            ssx3_ee::s01::f_0014add8__generated,
            bolt_int_get_rider_bolt_state,
            80,
            &|c, seed| {
                let _ = machine(c, seed, 0xadd8, 0);
                c.g[A1][0] = (seed % 4) as u64;
                c.g[A2][0] = (seed % 9) as u64;
            },
        );
    }

    #[test]
    fn bolt_int_set_bolt_equipped_matches() {
        oc457_install_fakes();
        check_lohi(
            ssx3_ee::s01::f_0014afb0__generated,
            bolt_int_set_bolt_equipped,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0xafb0, 0);
                let profile = seed % 2;
                let character = seed % 3;
                let slot = seed % 5;
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = profile as u64;
                c.g[A2][0] = character as u64;
                c.g[A3][0] = slot as u64;
                c.g[T0][0] = (seed % 2) as u64;
                c.bus.write32(SET_GATE, SET_MAGIC);
                c.bus
                    .write32(SET_GATE + 4, if seed % 4 == 0 { 0 } else { 1 });
                let rec = oc457_record(profile, character);
                c.bus.write32(rec + BOLT_LOOKUP_PTR, DATA + 0x2000);
                let index: i16 = if seed % 7 == 0 { -1 } else { (seed % 4) as i16 };
                c.bus.write16(DATA + 0x2000 + 2 * slot, index as u16);
                fill(c, &mut r, rec + BOLT_TABLE, 0x40);
            },
        );
    }

    #[test]
    fn bolt_int_char_record_call_52368_matches() {
        check(
            ssx3_ee::s01::f_0014b1b0__generated,
            bolt_int_char_record_call_52368,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0xb1b0, 0);
                c.g[A1][0] = (seed % 4) as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    /// `BELibrary_GetInstance` with the singleton built (the hot path): any
    /// instance pointer, random stack and return address. (The one-time
    /// construction runs the generated body itself.)
    #[test]
    fn be_library_get_instance_matches() {
        check(
            ee::s01::f_0014dc80__generated,
            be_library_get_instance,
            64,
            &|c, seed| {
                let mut r = machine(c, seed, 0x14dc80, 0);
                c.bus.write32(GAME_GP - 0x1f04, r.next_u32() | 1);
                c.pc = 0x0014_dc80;
            },
        );
    }

    /// Gate word of the oc1528 fakes (their own word and magic), the per-call
    /// "result is zero" mask (bit n = the n-th logged call), the result of the
    /// session count call, and the size / buffer the faked file loader returns.
    pub(crate) const OC1528_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1528_MAGIC: u32 = 0x1528_c0de;

    pub(crate) const OC1528_ZERO: u32 = OC1528_CTRL + 4;

    pub(crate) const OC1528_COUNT: u32 = OC1528_CTRL + 8;

    pub(crate) const OC1528_SIZE: u32 = OC1528_CTRL + 12;

    pub(crate) const OC1528_BUF: u32 = OC1528_CTRL + 16;

    /// Fixture area (above the pool allocator and arena regions, below the control words).
    pub(crate) const OC1528_BASE: u32 = DATA + 0x9_0000;

    /// A gated fake call: logs the registers like `fakes::fake` and then
    /// shapes the result: the session count, the faked file loader (size
    /// through `a1`, buffer in `v0`), otherwise zero when the call's mask bit
    /// is set (a random non-zero pointer otherwise).
    pub(crate) fn oc1528_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let a1 = c.g[A1][0] as u32;
        fakes::fake(c, addr, ra);
        match addr {
            0x0026_2598 => c.g[V0][0] = c.bus.read32(OC1528_COUNT) as u64,
            0x003e_1a70 => {
                let size = c.bus.read32(OC1528_SIZE);
                c.bus.write32(a1, size);
                c.g[V0][0] = c.bus.read32(OC1528_BUF) as u64;
            }
            _ => {
                if n < 32 && (c.bus.read32(OC1528_ZERO) >> n) & 1 != 0 {
                    c.g[V0][0] = 0;
                }
            }
        }
    }

    /// Gated fakes for every callee with an override slot: with the gate word
    /// set they run `oc1528_fake_call`, with it clear they run what the slot held.
    macro_rules! oc1528_fakes {
        ($($fake:ident, $slot:path, $gen:path, $addr:expr;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1528_CTRL) != OC1528_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc1528_fake_call(c, $addr, ra);
                }
            )*

            pub(crate) fn oc1528_hooks() {
                $(
                    fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
                )*
            }
        };
    }

    oc1528_fakes! {
        oc1528_fake_loadsizez, ee::s14::OVERRIDE_003E1A70, ee::s14::f_003e1a70__generated, 0x003e_1a70;
        oc1528_fake_str_ctor, ee::s10::OVERRIDE_00318350, ee::s10::f_00318350__generated, 0x0031_8350;
        oc1528_fake_add_world, ee::s02::OVERRIDE_0017A830, ee::s02::f_0017a830__generated, 0x0017_a830;
        oc1528_fake_strcpy, ee::s15::OVERRIDE_004166F4, ee::s15::f_004166f4__generated, 0x0041_66f4;
        oc1528_fake_str_dtor, ee::s10::OVERRIDE_00318260, ee::s10::f_00318260__generated, 0x0031_8260;
        oc1528_fake_free, ee::s06::OVERRIDE_002523A8, ee::s06::f_002523a8__generated, 0x0025_23a8;
        oc1528_fake_fill_buy, ee::s03::OVERRIDE_0019B598, ee::s03::f_0019b598__generated, 0x0019_b598;
        oc1528_fake_fill_equip, ee::s03::OVERRIDE_0019B518, ee::s03::f_0019b518__generated, 0x0019_b518;
        oc1528_fake_set_buy, ee::s03::OVERRIDE_0019BA60, ee::s03::f_0019ba60__generated, 0x0019_ba60;
        oc1528_fake_set_equip, ee::s03::OVERRIDE_0019B7E0, ee::s03::f_0019b7e0__generated, 0x0019_b7e0;
        oc1528_fake_ui_a, ee::s13::OVERRIDE_003A0C28, ee::s13::f_003a0c28__generated, 0x003a_0c28;
        oc1528_fake_ui_b, ee::s13::OVERRIDE_003A0E90, ee::s13::f_003a0e90__generated, 0x003a_0e90;
        oc1528_fake_sess_init, ee::s06::OVERRIDE_00260F80, ee::s06::f_00260f80__generated, 0x0026_0f80;
        oc1528_fake_sess_ready, ee::s06::OVERRIDE_00261460, ee::s06::f_00261460__generated, 0x0026_1460;
        oc1528_fake_sess_start, ee::s06::OVERRIDE_002613C8, ee::s06::f_002613c8__generated, 0x0026_13c8;
        oc1528_fake_sess_cfg, ee::s06::OVERRIDE_0025B800, ee::s06::f_0025b800__generated, 0x0025_b800;
        oc1528_fake_sess_count, ee::s07::OVERRIDE_00262598, ee::s07::f_00262598__generated, 0x0026_2598;
        oc1528_fake_sess_name, ee::s07::OVERRIDE_002625C8, ee::s07::f_002625c8__generated, 0x0026_25c8;
        oc1528_fake_sess_flag, ee::s07::OVERRIDE_00262400, ee::s07::f_00262400__generated, 0x0026_2400;
        oc1528_fake_sess_has, ee::s07::OVERRIDE_00263128, ee::s07::f_00263128__generated, 0x0026_3128;
        oc1528_fake_sess_msgs, ee::s07::OVERRIDE_00262A38, ee::s07::f_00262a38__generated, 0x0026_2a38;
        oc1528_fake_sess_add, ee::s07::OVERRIDE_00261EF8, ee::s07::f_00261ef8__generated, 0x0026_1ef8;
        oc1528_fake_get_be, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, 0x0014_dc80;
        oc1528_fake_get_iface, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, 0x0014_dd58;
        oc1528_fake_ustr_copy, ee::s08::OVERRIDE_002C2540, ee::s08::f_002c2540__generated, 0x002c_2540;
        oc1528_fake_hash, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated, 0x0031_7670;
        oc1528_fake_sprintf, ee::s08::OVERRIDE_002C26D0, ee::s08::f_002c26d0__generated, 0x002c_26d0;
        oc1528_fake_text_id, ee::s13::OVERRIDE_003A0C50, ee::s13::f_003a0c50__generated, 0x003a_0c50;
        oc1528_fake_text_ustr, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated, 0x003a_1000;
        oc1528_fake_loc_name, ee::s01::OVERRIDE_00144C60, ee::s01::f_00144c60__generated, 0x0014_4c60;
    }

    // ---- Bolts_BuildChildTables ------------------------------------------

    /// Magic word a gate holds while its fake is on (the machine's RAM).
    pub(crate) const OC1535_MAGIC: u32 = 0x1535_c0de;
}
