//! DirtySDK lobby lists, hashes, text, ciphers, and connection utilities.

use crate::abi::ret;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

pub(crate) mod callee {}

// The first 64 bytes of the frame hold the decoded block. The next 19
// words hold constants and one pre-addition that the EE compiler spilled.

// These splits preserve the compiler's two stores and intervening reload
// when it assembles a round constant out of its two halfwords.

/// Returns the DirtySDK clock stub's zero wall-clock time.
pub fn ds_timeinsecs(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0;
    ret(c);
}

// ---------------------------------------------------------------------------
// ds_timetosecs

// Small lobby allocators and event forwarding.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::check_paths;

    use crate::difftest::elf_image;

    use crate::difftest::events::driven;

    use crate::difftest::fresh;

    use crate::difftest::DATA;
    use crate::difftest::Rng;
    use crate::difftest::scramble;

    use ssx3_ee as ee;

    driven!(generated_net_conn_idle, ee::s14::f_003f42a0__generated);

    driven!(generated_net_conn_sleep, ee::s14::f_003f41b8__generated);

    driven!(generated_net_conn_status, ee::s14::f_003f3cc0__generated);

    driven!(generated_socket_lookup_sync, ee::s14::f_003f3ab8__generated);

    driven!(
        generated_lobby_decrypt_string,
        ee::s14::f_003f3748__generated
    );

    driven!(
        generated_lobby_encrypt_string,
        ee::s14::f_003f35d0__generated
    );

    driven!(
        lobby_cipher_apply_generated_driven,
        ee::s14::f_003f3530__generated
    );

    driven!(
        lobby_cipher_init_generated_driven,
        ee::s14::f_003f33b0__generated
    );

    driven!(
        crypt_md5_final_generated_driven,
        ee::s14::f_003f31f8__generated
    );

    driven!(
        crypt_md5_update_generated_driven,
        ee::s14::f_003f3128__generated
    );

    driven!(
        lobby_hash_memory_ranges_generated_driven,
        ee::s14::f_003efd30__generated
    );

    driven!(
        lobby_parse_hex_generated_driven,
        ee::s14::f_003efc68__generated
    );

    driven!(
        utf8_translate_to_8_bit_generated_driven,
        ee::s14::f_003efba0__generated
    );

    driven!(
        utf8_encode_from_8_bit_generated_driven,
        ee::s14::f_003efaf8__generated
    );

    driven!(
        utf8_decode_to_ucs2_generated_driven,
        ee::s14::f_003efa48__generated
    );

    driven!(
        utf8_encode_from_ucs2_generated_driven,
        ee::s14::f_003ef9b8__generated
    );

    driven!(
        utf8_str_len_generated_driven,
        ee::s14::f_003ef940__generated
    );

    driven!(
        utf8_replace_generated_driven,
        ee::s14::f_003ef828__generated
    );

    driven!(
        utf8_translate_code_pt_generated_driven,
        ee::s14::f_003ef770__generated
    );

    driven!(
        utf8_get_seq_len_generated_driven,
        ee::s14::f_003ef600__generated
    );

    driven!(
        lobby_merge_sort_generated_driven,
        ee::s14::f_003ef210__generated
    );

    #[test]
    fn ds_timeinsecs_matches() {
        check_paths(
            ee::s14::f_003ef088__generated,
            ds_timeinsecs,
            8,
            &[2],
            &|c, seed| {
                scramble(c, &mut Rng(u64::from(seed)));
                c.pc = 0x003e_f088;
            },
        );
    }

    driven!(ds_timetosecs_gen_driven, ee::s14::f_003eb090__generated);

    // Every year that a reply may name, with the first and the last second of each month, both
    // sides of the end of a signed count, and dates that do not exist.
    #[test]
    fn ds_timetosecs_ends_for_late_dates() {
        use crate::game::misc::tests::libm_machine;
        const TIME: u32 = DATA + 0x400;
        const DAY: u32 = 86400;
        let find = crate::overrides()
            .into_iter()
            .rev()
            .find(|row| row.0 == 0x003e_b090)
            .unwrap()
            .1;
        let mut c = fresh();
        libm_machine(&mut c, 0, 0x3eb0);
        elf_image(&mut c);
        c.next_event = u64::MAX;
        let mut search = |time: [u32; 6]| {
            for (i, word) in time.into_iter().enumerate() {
                c.bus.write32(TIME + 4 * i as u32, word);
            }
            c.g[A0][0] = TIME.into();
            c.g[RA][0] = 0x0040_0000;
            c.pc = 0x003e_b090;
            find(&mut c);
            assert_eq!(c.pc, 0x0040_0000);
            c.g[V0][0]
        };
        let mut start = 0u32;
        for year in 1970..2100 {
            let leap = year % 4 == 0;
            for (month, days) in [
                31,
                28 + u32::from(leap),
                31,
                30,
                31,
                30,
                31,
                31,
                30,
                31,
                30,
                31,
            ]
            .into_iter()
            .enumerate()
            {
                let [month, year] = [month as u32, year - 1900];
                let end = start + days * DAY - 1;
                assert_eq!(search([0, 0, 0, 1, month, year]), start.into());
                assert_eq!(search([59, 59, 23, days, month, year]), end.into());
                assert_eq!(search([61, 0, 0, 1, month, year]), 0);
                if days < 31 {
                    assert_eq!(search([0, 0, 0, 31, month, year]), 0);
                }
                start = end + 1;
            }
        }
        assert_eq!(search([7, 14, 3, 19, 0, 138]), 0x7fff_ffff);
        assert_eq!(search([8, 14, 3, 19, 0, 138]), 0x8000_0000);
        // The last second there is, and times before the first and after the last.
        assert_eq!(search([15, 28, 6, 7, 1, 206]), 0xffff_ffff);
        assert_eq!(search([16, 28, 6, 7, 1, 206]), 0);
        assert_eq!(search([0, 0, 0, 1, 0, 207]), 0);
        assert_eq!(search([59, 59, 23, 31, 11, 69]), 0);
        assert_eq!(search([0, 0, 0, 1, 0, 69]), 0);
    }

    // ------------------------------------------------------------------
    // `Lobby_MemAlloc` (0x2591e8), `Lobby_MemFree` (0x259210).

    // ------------------------------------------------------------------
    // `Lobby_HashStrCmpNoCase` (0x3eeab8).

    driven!(gen_hash_str_cmp_no_case, ee::s14::f_003eeab8__generated);
}
