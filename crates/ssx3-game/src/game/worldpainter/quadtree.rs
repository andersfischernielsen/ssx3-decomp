//! `src/worldpainter/quadtree.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Memory card / character conversion.

// ---------------------------------------------------------------------------
// Memory-card port accessors.

// ---------------------------------------------------------------------------
// MemCard and menus.

// ---------------------------------------------------------------------------
// Allocating constructors.

// ---------------------------------------------------------------------------
// cPS2MemCard.

// ---------------------------------------------------------------------------
// Strings.

// ---------------------------------------------------------------------------
// cPS2MemCard request wrappers.

// ---------------------------------------------------------------------------
// Memcards, menus and world.

// ---------------------------------------------------------------------------
// Memory-card port/slot state.

// ---------------------------------------------------------------------------
// Memory card.

// ---------------------------------------------------------------------------
// Memory cards and cameras.

// ---------------------------------------------------------------------------
// PS2 memcard save-name stubs (world-painter module).

// ---------------------------------------------------------------------------
// Memory card.

// ---------------------------------------------------------------------------
// `cPS2MemCard_GetSlotName` (0x2c63f8): format the memory-card slot number
// (n+1) for the card icon, with the slot's free-space suffix when it is one
// of the first two slots.

// ---------------------------------------------------------------------------
// Localisation.

// ---------------------------------------------------------------------------
// Memory card: slot marking.

// ---------------------------------------------------------------------------
// UStr_vsprintf (0x3dc450)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cPS2MemCard_Update (0x2c55d8)

// ---------------------------------------------------------------------------
// LocStringTable_GetStringPtr (0x3dbb68)

// Direct-call targets (the generated function, through its override slot when
// it has one).

// ---------------------------------------------------------------------------
// cPS2MemCard_SetState (0x2c48c0)

// ---------------------------------------------------------------------------
// cPS2MemCard layout used here (the fields the per-frame update names are
// the `MCU_*` constants above).

// ---------------------------------------------------------------------------
// cPS2MemCard_v17 (0x2c64f8)

// ---------------------------------------------------------------------------
// cPS2MemCard_GetStatusString (0x2c6128)

// ---------------------------------------------------------------------------
// cPS2MemCard_Init (0x2c4050)

// ---------------------------------------------------------------------------
// cPS2MemCard_GetFreeSpaceString (0x2c53e0)

// ---------------------------------------------------------------------------
// cPS2MemCard_v54 (0x2d3840)

// ---------------------------------------------------------------------------
// cPS2MemCard_DoDeleteSave (0x2c4410)

// ---------------------------------------------------------------------------
// cPS2MemCard vtable slots the current-port thunks call (gcc 2.9x entries:
// `{ short delta; short; void (*fn)(); }`, 8 bytes each).

// ---------------------------------------------------------------------------
// Current-port getters: `f(this, this->port)`.

// ---------------------------------------------------------------------------
// Save names and the base destructor.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------
    // MemCard and menus.

    // -------------------------------------------------------- memory card

    // -------------------------------------------------------- strings

    driven!(gen_ustr_len_2, ee::s08::f_002c24d0__generated);

    driven!(gen_str_to_lower, ee::s08::f_002c2868__generated);

    // -----------------------------------------------------------------------
    // Memcard request wrappers.

    // ------------------------------------------------------- memcard

    // ------------------------------------------------------------------
    // Memory card.

    // ------------------------------------------------------------- localisation

    /// Write `units` as UTF-16 at `addr`.
    pub(crate) fn put_units(c: &mut Cpu, addr: u32, units: &[u16]) {
        for (i, &u) in units.iter().enumerate() {
            c.bus.write16(addr + 2 * i as u32, u);
        }
    }

    /// The digit table the formatters read (`0`-`9`, `a`-`f` as UTF-16
    /// units).
    fn put_digits(c: &mut Cpu, addr: u32) {
        let units: Vec<u16> = "0123456789abcdef".encode_utf16().collect();
        put_units(c, addr, &units);
    }

    driven!(gen_u_str_format_float, ee::s14::f_003dc068__generated);

    driven!(
        gen_u_str_format_number_field,
        ee::s14::f_003dc148__generated
    );

    fn u_str_format_number_field_setup(c: &mut Cpu, seed: u32) -> crate::difftest::events::Events {
        let mut r = machine(c, seed, 0x3d_c148, 0);
        let flags = [
            0x00u32,
            0x20,
            0x40,
            0x40 | 0x80,
            0x40 | 0x100,
            0x18 | 0x10,
            0x08 | 0x20,
            0x01,
            0x05,
            0x02,
            0x20 | 0x01,
            0x40 | 0x80 | 0x10,
            0x40 | 0x04,
        ];
        let bases = [8u32, 10, 16];
        let doubles = [
            0x0000_0000_0000_0000u64,
            0x3ff0_0000_0000_0000,
            0xbff0_0000_0000_0000,
            0x405e_d2f1_a9fc_9722,
            0xc05e_d2f1_a9fc_9722,
            0x432d_f8b5_5818_0000,
            0x3fe0_0000_0000_0000,
            0xbff0_0000_0000_0001,
        ];
        let flag = flags[seed as usize % flags.len()];
        let base = bases[seed as usize / 12 % 3];
        let width = r.next_u32() % 9;
        let prec = r.next_u32() % 7;
        // Floating-point fields format 0.0 only: other doubles run the
        // game's `fcvt` away on this fixture (cycle budget).
        let dbl = if flag & 0x40 != 0 {
            0
        } else {
            doubles[seed as usize / 36 % doubles.len()]
        };
        put_digits(c, DATA + 0x600);
        for i in 0..64u32 {
            c.bus.write16(DATA + 0x200 + 2 * i, 0xbeef);
        }
        // The write cursor: the field goes to `DATA + 0x200`.
        c.bus.write32(DATA + 0x100, DATA + 0x200);
        c.g[A0][0] = sx(DATA + 0x100);
        c.g[A1][0] = dbl;
        c.g[A2][0] = base as u64;
        c.g[A3][0] = flag as u64;
        c.g[T0][0] = width as u64;
        c.g[T1][0] = prec as u64;
        c.g[T2][0] = sx(DATA + 0x600);
        c.f[12] = dbl as u32;
        c.f[13] = (dbl >> 32) as u32;
        // Nonzero doubles go through `__fixdfsi`/`__cmpdf2`, whose loops would
        // take an unwind mid-call (the test machine cannot resume there):
        // deliver instead.
        let ev = if dbl != 0 && seed % 3 == 1 {
            seed + 1
        } else {
            seed
        };
        schedule(c, &mut r, ev, 0x003d_c148)
    }

    /// The fixture reaches the sign prefixes: `-` (signed, negative) and
    /// `+` (flag 0x1, positive).
    #[test]
    fn u_str_format_number_field_signs() {
        let (mut minus, mut plus) = (0, 0);
        for seed in 0..400u32 {
            let mut c = crate::difftest::fresh();
            u_str_format_number_field_setup(&mut c, seed);
            c.next_event = crate::difftest::CYCLE_BUDGET;
            crate::difftest::run_generated(&mut c, gen_u_str_format_number_field);
            let units: Vec<u16> = (0..64u32)
                .map(|i| c.bus.read16(DATA + 0x200 + 2 * i))
                .collect();
            minus += units.contains(&0x2d) as u32;
            plus += units.contains(&0x2b) as u32;
        }
        assert!(
            minus > 0 && plus > 0,
            "sign prefixes: {minus} `-`, {plus} `+`"
        );
    }

    driven!(gen_u_str_sprintf, ee::s14::f_003dc9f8__generated);

    driven!(gen_u_str_from_escaped_ascii, ee::s14::f_003dca40__generated);

    driven!(gen_u_str_to_escaped_ascii, ee::s14::f_003dcb20__generated);

    driven!(gen_u_str_n_cmp, ee::s14::f_003dbdd0__generated);

    driven!(gen_u_str_cpy, ee::s14::f_003dbe20__generated);

    driven!(gen_u_str_n_cpy_loop, ee::s14::f_003dbe40__generated);

    driven!(gen_u_str_from_ascii, ee::s14::f_003dbe90__generated);

    driven!(
        gen_u_str_substitute_args_wrapper,
        ee::s14::f_003dbed0__generated
    );

    driven!(gen_u_str_substitute_args, ee::s14::f_003dbef0__generated);

    driven!(gen_u_str_format_u_int, ee::s14::f_003dbfd8__generated);

    driven!(gen_u_str_format_int, ee::s14::f_003dc038__generated);

    driven!(set_state_gen_driven, ee::s08::f_002c48c0__generated);

    // -----------------------------------------------------------------------
    // Card-query fakes shared by the tests below.

    // -----------------------------------------------------------------------
    // cPS2MemCard_v17

    driven!(newest_save_generated, ee::s08::f_002c64f8__generated);

    // -----------------------------------------------------------------------
    // cPS2MemCard_GetStatusString

    // -----------------------------------------------------------------------
    // cPS2MemCard_Init

    driven!(init_generated, ee::s08::f_002c4050__generated);

    // -----------------------------------------------------------------------
    // cPS2MemCard_GetFreeSpaceString

    // -----------------------------------------------------------------------
    // cPS2MemCard_v54

    // -----------------------------------------------------------------------
    // cPS2MemCard_DoDeleteSave

    // ----------------------------------------------------------------------
    // QuadTree_Compact.
}
