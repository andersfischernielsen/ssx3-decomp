//! DirtySDK lobby lists, hashes, text, ciphers, and connection utilities.

use crate::abi::addu;
use crate::abi::r32;
use crate::abi::ret;
use crate::abi::set_word;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;
use callee::*;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x003e_f090, ds_timezone, "ds_timezone"),
    (0x003e_fba0, utf8_translate_to_8_bit, "Utf8TranslateTo8Bit"),
    (0x003f_3748, lobby_decrypt_string, "Lobby_DecryptString"),
    (0x003f_4118, net_conn_shutdown, "NetConnShutdown"),
];

pub(crate) mod callee {
    use super::{ee, Callee};
    pub(super) use crate::game::dirtysock::buddyapi::callee::{
        DIRTY_RPC_CALL, DIRTY_RPC_INIT_REQUEST,
    };

    pub(crate) const NET_CONN_DISCONNECT: Callee = Callee {
        addr: 0x003f_40b8,
        f: ee::s14::NetConnDisconnect,
    };

    pub(crate) const LOBBY_CIPHER_INIT: Callee = Callee {
        addr: 0x003f_33b0,
        f: ee::s14::Lobby_CipherInit,
    };

    pub(crate) const LOBBY_CIPHER_APPLY: Callee = Callee {
        addr: 0x003f_3530,
        f: ee::s14::Lobby_CipherApply,
    };

    pub(crate) const UTF8_DECODE_CODE_PT: Callee = Callee {
        addr: 0x003e_f640,
        f: ee::s14::Utf8_DecodeCodePt,
    };

    pub(crate) const UTF8_TRANSLATE_CODE_PT: Callee = Callee {
        addr: 0x003e_f770,
        f: ee::s14::Utf8_TranslateCodePt,
    };

    pub(crate) const SCE_SCF_GET_GMT_FROM_RTC: Callee = Callee {
        addr: 0x0040_bfd8,
        f: ee::s15::sceScfGetGMTfromRTC,
    };

    pub(crate) const SCE_SCF_GET_LOCAL_TIME_FROM_RTC: Callee = Callee {
        addr: 0x0040_bfe0,
        f: ee::s15::sceScfGetLocalTimefromRTC,
    };
}

pub(crate) const NET_CONN_OPEN_GP: u32 = 0x1ab0;

pub(crate) const NET_CONN_HANDLE_GP: u32 = 0x1ab4;

pub(crate) const NET_RPC_SERVICE: u64 = u32::from_be_bytes(*b"netw") as u64;

pub(crate) const NET_RPC_DESTROY: u64 = u32::from_be_bytes(*b"dest") as u64;

pub(crate) const CIPHER_STRING_FRAME: u32 = 0x1b0;

pub(crate) const CIPHER_STRING_S0: u32 = 0x1a0;

pub(crate) const CIPHER_STRING_S1: u32 = 0x190;

pub(crate) const CIPHER_STRING_S2: u32 = 0x180;

pub(crate) const CIPHER_STRING_S3: u32 = 0x170;

pub(crate) const CIPHER_STRING_S4: u32 = 0x160;

pub(crate) const CIPHER_STRING_S5: u32 = 0x150;

pub(crate) const CIPHER_STRING_S6: u32 = 0x140;

pub(crate) const CIPHER_STRING_S7: u32 = 0x130;

pub(crate) const CIPHER_STRING_RA: u32 = 0x120;

pub(crate) const CIPHER_STRING_BYTE: u32 = 0x110;

pub(crate) const CIPHER_FIRST_PRINTABLE: u32 = b' ' as u32;

pub(crate) const CIPHER_STRING_ALPHABET: u64 = 96;

pub(crate) const CIPHER_STRING_BIAS: u32 = 0x40;

pub(crate) const CIPHER_STRING_TERMINATOR: u64 = 0x7f;

pub(crate) const CIPHER_DECRYPT_HEAD: u32 = 0x003f_37c0;

pub(crate) const NET_RPC_SHORT_FRAME: u32 = 0x30;

pub(crate) const NET_RPC_SHORT_SAVED_RA: u32 = 0x20;

pub(crate) const NET_RPC_REQUEST: u32 = 0x10;

pub(crate) const RPC_HAS_REPLY: u32 = 0;

pub(crate) const RPC_REPLY_OUT: u32 = 8;

pub(crate) const RPC_CALL_FLAGS: u64 = 1;

pub(crate) fn net_conn_gp(c: &Cpu, offset: u32) -> Addr {
    Addr(r32(c, GP)).off(offset)
}

/// Shuts down the network connection and releases its RPC service.
pub fn net_conn_shutdown(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 4;
        let frame = Frame::open(c, NET_RPC_SHORT_FRAME);
        c.g[V0][0] = net_conn_gp(c, NET_CONN_OPEN_GP).lw(c);
        frame.save_ra(c, NET_RPC_SHORT_SAVED_RA);
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            c.g[V0][0] = u64::MAX;
        } else {
            c.cycles += 23;
            NET_CONN_DISCONNECT.call(c, 0x003f_4130)?;
            net_conn_request(c, frame, NET_RPC_DESTROY, 0x003f_4148)?;
            c.g[V1][0] = RPC_CALL_FLAGS;
            c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
            net_conn_no_result(c, frame, 0x003f_4178)?;
            net_conn_gp(c, NET_CONN_OPEN_GP).sw(c, 0);
            c.g[V0][0] = 0;
        }
        c.cycles += 3;
        frame.restore_ra(c, NET_RPC_SHORT_SAVED_RA);
        frame.close(c);
        Ok(())
    });
}

pub(crate) fn net_conn_request(
    c: &mut Cpu,
    frame: Frame,
    command: u64,
    return_pc: u32,
) -> crate::call::Flow {
    c.g[A1][0] = NET_RPC_SERVICE;
    c.g[A2][0] = command;
    c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
    DIRTY_RPC_INIT_REQUEST.call(c, return_pc)
}

pub(crate) fn net_conn_no_result(c: &mut Cpu, frame: Frame, return_pc: u32) -> crate::call::Flow {
    c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V1][0]);
    c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
    c.sw(frame.at(c, RPC_REPLY_OUT), 0);
    c.g[A1][0] = RPC_CALL_FLAGS;
    for reg in [A3, T0, T1, T2, T3] {
        c.g[reg][0] = 0;
    }
    DIRTY_RPC_CALL.call(c, return_pc)
}

/// Decodes a lobby string up to its terminator or the destination limit.
pub fn lobby_decrypt_string(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, CIPHER_STRING_FRAME);
        frame.save(c, S6, CIPHER_STRING_S6);
        frame.save(c, S3, CIPHER_STRING_S3);
        c.g[S6][0] = c.g[A1][0];
        frame.save(c, S4, CIPHER_STRING_S4);
        c.g[A1][0] = c.g[A3][0];
        c.g[S3][0] = c.g[A0][0];
        c.g[S4][0] = c.g[A2][0];
        frame.save(c, S1, CIPHER_STRING_S1);
        c.g[A2][0] = c.g[T0][0];
        frame.save(c, S0, CIPHER_STRING_S0);
        c.g[A3][0] = c.g[T1][0];
        frame.save(c, S2, CIPHER_STRING_S2);
        c.g[A0][0] = c.g[SP][0];
        frame.save(c, S5, CIPHER_STRING_S5);
        c.g[S1][0] = 0;
        frame.save(c, S7, CIPHER_STRING_S7);
        frame.save_ra(c, CIPHER_STRING_RA);
        c.sb(frame.at(c, CIPHER_STRING_BYTE), 0);
        LOBBY_CIPHER_INIT.call(c, 0x003f_3798)?;

        c.g[V0][0] = sx(r32(c, S6).wrapping_sub(1));
        if (c.g[V0][0] as i64) > 0 {
            c.cycles += 3;
            c.g[S0][0] = c.lbu(r32(c, S4));
            let empty = c.g[S0][0] == 0;
            c.g[S1][0] = 1;
            if !empty {
                c.cycles += 4;
                c.g[S5][0] = c.g[V0][0];
                c.g[S2][0] = CIPHER_STRING_ALPHABET;
                c.g[S7][0] = CIPHER_STRING_TERMINATOR;
                loop {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx(frame.at(c, CIPHER_STRING_BYTE));
                    c.g[A2][0] = 1;
                    LOBBY_CIPHER_APPLY.call(c, 0x003f_37d0)?;
                    c.g[V1][0] = c.lbu(frame.at(c, CIPHER_STRING_BYTE));
                    c.cycles += 11;
                    c.divu(0, V1, S2);
                    c.g[V0][0] = c.hi[0];
                    c.g[V0][0] = sx(r32(c, V0).wrapping_sub(CIPHER_STRING_BIAS));
                    c.g[V0][0] = sx(r32(c, S0).wrapping_sub(r32(c, V0)));
                    c.div(0, V0, S2);
                    c.g[V1][0] = c.hi[0];
                    c.g[V1][0] = sx(r32(c, V1).wrapping_add(CIPHER_FIRST_PRINTABLE));
                    c.g[V0][0] = c.g[V1][0] as u8 as i8 as i64 as u64;
                    let terminator = c.g[V0][0] == c.g[S7][0];
                    c.sb(r32(c, S3), c.g[V1][0]);
                    if terminator {
                        break;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = u64::from((c.g[S1][0] as i64) < (c.g[S5][0] as i64));
                    let room = c.g[V0][0] != 0;
                    c.g[S3][0] = sx(r32(c, S3).wrapping_add(1));
                    if !room {
                        break;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = addu(c.g[S4][0], c.g[S1][0]);
                    c.g[S0][0] = c.lbu(r32(c, V0));
                    let more = c.g[S0][0] != 0;
                    c.g[S1][0] = sx(r32(c, S1).wrapping_add(1));
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, CIPHER_DECRYPT_HEAD);
                    }
                }
            }
            c.cycles += 1;
        }
        c.g[V0][0] = u64::from((c.g[S1][0] as i64) < (c.g[S6][0] as i64));
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            c.sb(r32(c, S3), 0);
        }
        lobby_cipher_string_restore(c, frame);
        Ok(())
    });
}

pub(crate) fn lobby_cipher_string_restore(c: &mut Cpu, frame: Frame) {
    c.cycles += 12;
    frame.restore(c, S0, CIPHER_STRING_S0);
    c.g[V0][0] = 0;
    frame.restore(c, S1, CIPHER_STRING_S1);
    frame.restore(c, S2, CIPHER_STRING_S2);
    frame.restore(c, S3, CIPHER_STRING_S3);
    frame.restore(c, S4, CIPHER_STRING_S4);
    frame.restore(c, S5, CIPHER_STRING_S5);
    frame.restore(c, S6, CIPHER_STRING_S6);
    frame.restore(c, S7, CIPHER_STRING_S7);
    frame.restore_ra(c, CIPHER_STRING_RA);
    frame.close(c);
}

// The first 64 bytes of the frame hold the decoded block. The next 19
// words hold constants and one pre-addition that the EE compiler spilled.

// These splits preserve the compiler's two stores and intervening reload
// when it assembles a round constant out of its two halfwords.

#[cfg(test)]
pub(crate) const LOBBY_CIPHER_INITIALIZED_GP: u32 = 0x1aac;

#[cfg(test)]
pub(crate) const UTF8_TRANSLATION_END: u32 = 4;

#[cfg(test)]
pub(crate) const UTF8_TRANSLATION_BYTES: u32 = 8;

#[cfg(test)]
pub(crate) const UTF8_TRANSLATION_ROW: u64 = 12;

pub(crate) const UTF8_TERMINATOR_BYTES: u32 = 1;

pub(crate) const UTF8_TRANSLATE_TO_8_BIT_HEAD: u32 = 0x003e_fbf8;

/// Convert UTF-8 into the lobby's single-byte encoding, with an optional replacement byte.
pub fn utf8_translate_to_8_bit(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x90);
        c.g[A3][0] = sx(r32(c, A3) << 24);
        frame.save(c, S0, 0x80);
        frame.save(c, S1, 0x70);
        c.g[S0][0] = 0;
        frame.save(c, S2, 0x60);
        c.g[S1][0] = 0;
        frame.save(c, S3, 0x50);
        c.g[S2][0] = c.g[A2][0];
        frame.save(c, S4, 0x40);
        c.g[S3][0] = sx(r32(c, A1).wrapping_sub(UTF8_TERMINATOR_BYTES));
        frame.save(c, S5, 0x30);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S6, 0x20);
        c.g[S5][0] = c.g[T0][0];
        frame.save_ra(c, 0x10);
        c.g[V0][0] = Addr(r32(c, S2)).lb(c);
        let empty = c.g[V0][0] == 0;
        c.g[S6][0] = sx((r32(c, A3) as i32 >> 24) as u32);
        let mut need_terminator_pointer = true;
        if !empty {
            c.cycles += 2;
            let no_room = c.g[S3][0] as i64 <= 0;
            c.g[V1][0] = addu(c.g[S4][0], c.g[S0][0]);
            if no_room {
                need_terminator_pointer = false;
            } else {
                c.cycles += 1;
                c.g[A0][0] = c.g[SP][0];
                loop {
                    c.cycles += 13;
                    c.g[A1][0] = addu(c.g[S2][0], c.g[S1][0]);
                    callee::UTF8_DECODE_CODE_PT.call(c, 0x003e_fc00)?;
                    c.g[A2][0] = Addr(r32(c, SP)).lhu(c);
                    c.g[S1][0] = addu(c.g[S1][0], c.g[V0][0]);
                    c.g[A0][0] = addu(c.g[S4][0], c.g[S0][0]);
                    c.g[A1][0] = c.g[S5][0];
                    c.g[A3][0] = c.g[S6][0];
                    callee::UTF8_TRANSLATE_CODE_PT.call(c, 0x003e_fc18)?;
                    c.g[V1][0] = addu(c.g[S2][0], c.g[S1][0]);
                    c.g[S0][0] = addu(c.g[S0][0], c.g[V0][0]);
                    c.g[V0][0] = Addr(r32(c, V1)).lb(c);
                    let end = c.g[V0][0] == 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < c.g[S3][0] as i64) as u64;
                    if end {
                        break;
                    }
                    c.cycles += 2;
                    let room = c.g[V0][0] != 0;
                    c.g[A0][0] = c.g[SP][0];
                    if !room {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, UTF8_TRANSLATE_TO_8_BIT_HEAD);
                    }
                }
            }
        }
        if need_terminator_pointer {
            c.cycles += 1;
            c.g[V1][0] = addu(c.g[S4][0], c.g[S0][0]);
        }
        c.cycles += 12;
        c.g[V0][0] = addu(c.g[S0][0], 1);
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore(c, S6, 0x20);
        frame.restore_ra(c, 0x10);
        Addr(r32(c, V1)).sb(c, 0);
        frame.close(c);
        Ok(())
    });
}

pub(crate) const DS_TIMEZONE_GP: u32 = 0x19a4;

pub(crate) const DS_TIMEZONE_UNSET: u64 = u64::MAX;

pub(crate) const DS_RTC_SECOND: u32 = 1;

pub(crate) const DS_RTC_MINUTE: u32 = 2;

pub(crate) const DS_RTC_HOUR: u32 = 3;

pub(crate) const DS_RTC_DAY: u32 = 5;

pub(crate) const DS_RTC_MONTH: u32 = 6;

pub(crate) const DS_RTC_YEAR: u32 = 7;

pub(crate) const DS_RTC_DAY_OF_TEST_DATE: u64 = 2;

pub(crate) const DS_RTC_MONTH_YEAR_OF_TEST_DATE: u64 = 1;

pub(crate) const DECIMAL_BASE: u64 = 10;

pub(crate) const BCD_NIBBLE_BITS: u32 = 4;

pub(crate) const BCD_NIBBLE_MASK: u64 = 0xf;

pub(crate) const DS_SECONDS_PER_MINUTE: u64 = 60;

pub(crate) const DS_SECONDS_PER_HOUR: u64 = 60 * DS_SECONDS_PER_MINUTE;

pub(crate) const DS_SECONDS_PER_DAY: u64 = 24 * DS_SECONDS_PER_HOUR;

pub(crate) const DS_TIMEZONE_FRAME_BYTES: u32 = 0x90;

pub(crate) const DS_TIMEZONE_SAVED_RA: u32 = 0x10;

pub(crate) const DS_TIMEZONE_SAVED_REGISTERS: [(usize, u32); 7] = [
    (S0, 0x80),
    (S1, 0x70),
    (S2, 0x60),
    (S3, 0x50),
    (S4, 0x40),
    (S5, 0x30),
    (S6, 0x20),
];

/// Returns the cached DirtySDK time-zone offset in seconds, deriving it from
/// the difference between the local and GMT conversion of a fixed RTC date.
pub fn ds_timezone(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, DS_TIMEZONE_FRAME_BYTES);
        c.g[V1][0] = Addr(r32(c, GP)).off(DS_TIMEZONE_GP).lw(c);
        for (reg, offset) in DS_TIMEZONE_SAVED_REGISTERS {
            frame.save(c, reg, offset);
        }
        c.g[V0][0] = DS_TIMEZONE_UNSET;
        let cold = c.g[V1][0] == c.g[V0][0];
        frame.save_ra(c, DS_TIMEZONE_SAVED_RA);
        if cold {
            c.cycles += 73;
            let rtc = Addr(r32(c, SP));
            rtc.sd(c, 0);
            c.g[S2][0] = DS_RTC_MONTH_YEAR_OF_TEST_DATE;
            c.g[S4][0] = DS_RTC_DAY_OF_TEST_DATE;
            c.g[A0][0] = c.g[SP][0];
            rtc.off(DS_RTC_DAY).sb(c, c.g[S4][0]);
            c.g[S1][0] = DECIMAL_BASE;
            rtc.off(DS_RTC_MONTH).sb(c, c.g[S2][0]);
            c.g[S3][0] = DS_SECONDS_PER_DAY;
            rtc.off(DS_RTC_YEAR).sb(c, c.g[S2][0]);
            callee::SCE_SCF_GET_GMT_FROM_RTC.call(c, 0x003e_f0ec)?;

            let rtc = Addr(r32(c, SP));
            c.g[S5][0] = DS_SECONDS_PER_HOUR;
            c.g[A1][0] = rtc.off(DS_RTC_DAY).lbu(c);
            c.g[S6][0] = DS_SECONDS_PER_MINUTE;
            c.g[A2][0] = rtc.off(DS_RTC_HOUR).lbu(c);
            c.g[A0][0] = c.g[SP][0];
            c.g[A3][0] = rtc.off(DS_RTC_MINUTE).lbu(c);
            set_word(c, S0, r32(c, A1) >> BCD_NIBBLE_BITS);
            set_word(c, V1, r32(c, A2) >> BCD_NIBBLE_BITS);
            c.mult(0, S0, S0, S1);
            set_word(c, V0, r32(c, A3) >> BCD_NIBBLE_BITS);
            c.mult(0, V1, V1, S1);
            c.mult(0, V0, V0, S1);
            c.g[T0][0] = rtc.off(DS_RTC_SECOND).lbu(c);
            c.g[A1][0] &= BCD_NIBBLE_MASK;
            c.g[A2][0] &= BCD_NIBBLE_MASK;
            c.g[S0][0] = addu(c.g[S0][0], c.g[A1][0]);
            c.g[A3][0] &= BCD_NIBBLE_MASK;
            c.g[V1][0] = addu(c.g[V1][0], c.g[A2][0]);
            set_word(c, A1, r32(c, T0) >> BCD_NIBBLE_BITS);
            c.g[V0][0] = addu(c.g[V0][0], c.g[A3][0]);
            c.mult(0, V1, V1, S5);
            c.mult(0, S0, S0, S3);
            c.g[T0][0] &= BCD_NIBBLE_MASK;
            c.mult(0, V0, V0, S6);
            rtc.sd(c, 0);
            c.mult(0, A1, A1, S1);
            rtc.off(DS_RTC_DAY).sb(c, c.g[S4][0]);
            rtc.off(DS_RTC_YEAR).sb(c, c.g[S2][0]);
            c.g[S0][0] = addu(c.g[S0][0], c.g[V1][0]);
            rtc.off(DS_RTC_MONTH).sb(c, c.g[S2][0]);
            c.g[S0][0] = addu(c.g[S0][0], c.g[V0][0]);
            c.g[A1][0] = addu(c.g[A1][0], c.g[T0][0]);
            c.g[S0][0] = addu(c.g[S0][0], c.g[A1][0]);
            callee::SCE_SCF_GET_LOCAL_TIME_FROM_RTC.call(c, 0x003e_f174)?;

            let rtc = Addr(r32(c, SP));
            c.g[V1][0] = rtc.off(DS_RTC_DAY).lbu(c);
            c.g[A2][0] = rtc.off(DS_RTC_HOUR).lbu(c);
            c.g[T0][0] = rtc.off(DS_RTC_MINUTE).lbu(c);
            set_word(c, V0, r32(c, V1) >> BCD_NIBBLE_BITS);
            set_word(c, A1, r32(c, A2) >> BCD_NIBBLE_BITS);
            c.mult(0, V0, V0, S1);
            set_word(c, A0, r32(c, T0) >> BCD_NIBBLE_BITS);
            c.mult(0, A1, A1, S1);
            c.mult(0, A0, A0, S1);
            c.g[V1][0] &= BCD_NIBBLE_MASK;
            c.g[A3][0] = rtc.off(DS_RTC_SECOND).lbu(c);
            c.g[A2][0] &= BCD_NIBBLE_MASK;
            c.g[V0][0] = addu(c.g[V0][0], c.g[V1][0]);
            c.g[T0][0] &= BCD_NIBBLE_MASK;
            c.g[A1][0] = addu(c.g[A1][0], c.g[A2][0]);
            set_word(c, V1, r32(c, A3) >> BCD_NIBBLE_BITS);
            c.mult(0, V0, V0, S3);
            c.mult(0, A1, A1, S5);
            c.g[A0][0] = addu(c.g[A0][0], c.g[T0][0]);
            c.g[A3][0] &= BCD_NIBBLE_MASK;
            c.mult(0, A0, A0, S6);
            c.mult(0, V1, V1, S1);
            c.g[V0][0] = addu(c.g[V0][0], c.g[A1][0]);
            c.g[V0][0] = addu(c.g[V0][0], c.g[A0][0]);
            c.g[V1][0] = addu(c.g[V1][0], c.g[A3][0]);
            c.g[V0][0] = addu(c.g[V0][0], c.g[V1][0]);
            set_word(c, V0, r32(c, V0).wrapping_sub(r32(c, S0)));
            Addr(r32(c, GP)).off(DS_TIMEZONE_GP).sw(c, c.g[V0][0]);
        }
        c.cycles += 11;
        c.g[V0][0] = Addr(r32(c, GP)).off(DS_TIMEZONE_GP).lw(c);
        for (reg, offset) in DS_TIMEZONE_SAVED_REGISTERS {
            frame.restore(c, reg, offset);
        }
        frame.restore_ra(c, DS_TIMEZONE_SAVED_RA);
        frame.close(c);
        Ok(())
    });
}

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
    use crate::difftest::check_paths_lohi;
    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fresh;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    pub(crate) fn net_clock_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut rng = Rng(0x1fbed47c ^ u64::from(seed));
        scramble(c, &mut rng);
        c.pc = entry;
        c.g[GP][0] = sx(GAME_GP);
        rng
    }

    driven!(generated_net_conn_idle, ee::s14::f_003f42a0__generated);

    driven!(generated_net_conn_sleep, ee::s14::f_003f41b8__generated);

    #[test]
    fn net_conn_shutdown_matches() {
        check_paths(
            ee::s14::f_003f4118__generated,
            net_conn_shutdown,
            8,
            &[8, 188],
            &|c, seed| {
                net_clock_fixture(c, seed, 0x003f_4118);
                c.bus.write32(GAME_GP + NET_CONN_OPEN_GP, seed % 2);
                c.bus.write32(GAME_GP + NET_CONN_HANDLE_GP, seed / 2);
            },
        );
    }

    driven!(generated_net_conn_status, ee::s14::f_003f3cc0__generated);

    driven!(generated_socket_lookup_sync, ee::s14::f_003f3ab8__generated);

    pub(crate) const CIPHER_TEST_INPUT: u32 = DATA + 0x300;

    pub(crate) const CIPHER_TEST_OUTPUT: u32 = DATA + 0x400;

    pub(crate) const CIPHER_DECRYPT_ENTRY: u32 = 0x003f_3748;

    pub(crate) fn lobby_cipher_string_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let rng = net_clock_fixture(c, seed, entry);
        elf_image(c);
        // Each call initializes its own permutation. Keep the one-time
        // process-wide padding initializer out of the per-string fixtures.
        c.bus.write32(GAME_GP + LOBBY_CIPHER_INITIALIZED_GP, 1);
        c.g[A0][0] = sx(CIPHER_TEST_OUTPUT);
        c.g[A1][0] = u64::from(seed % 5);
        c.g[A2][0] = sx(CIPHER_TEST_INPUT);
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        for offset in 0..8 {
            c.bus.write8(CIPHER_TEST_OUTPUT + offset, 0xa5);
        }
        rng
    }

    pub(crate) fn lobby_decrypt_string_fixture(c: &mut Cpu, seed: u32) -> Rng {
        let rng = lobby_cipher_string_fixture(c, seed, CIPHER_DECRYPT_ENTRY);
        // With the identity permutation the first keystream byte is zero.
        // A DEL input therefore reaches the decoded end-marker branch.
        let input = [b"\0\0", b"\x7f\0", b"A\0", b"AB"][seed as usize / 5 % 4];
        for (offset, &byte) in input.iter().enumerate() {
            c.bus.write8(CIPHER_TEST_INPUT + offset as u32, byte);
        }
        c.bus.write8(CIPHER_TEST_INPUT + 2, 0);
        rng
    }

    #[test]
    fn lobby_decrypt_string_matches() {
        check_paths_lohi(
            ee::s14::f_003f3748__generated,
            lobby_decrypt_string,
            20,
            &[1856, 1860, 1922, 1925, 1929, 1990, 1994],
            &|c, seed| {
                lobby_decrypt_string_fixture(c, seed);
            },
        );
    }

    driven!(
        generated_lobby_decrypt_string,
        ee::s14::f_003f3748__generated
    );

    driven!(hand_lobby_decrypt_string, lobby_decrypt_string);

    #[test]
    fn lobby_decrypt_string_events() {
        check_events(
            generated_lobby_decrypt_string,
            hand_lobby_decrypt_string,
            9,
            &|c, seed| {
                let mut rng = lobby_decrypt_string_fixture(c, 19);
                let mode = schedule(c, &mut rng, seed, CIPHER_DECRYPT_ENTRY);
                if mode != Events::Off {
                    c.next_event = c.cycles + 1910;
                }
                mode
            },
        );
    }

    driven!(
        generated_lobby_encrypt_string,
        ee::s14::f_003f35d0__generated
    );

    pub(crate) const TEXT_OUTPUT: u32 = DATA + 0x2000;

    pub(crate) const TEXT_INPUT: u32 = DATA + 0x3000;

    pub(crate) const TEXT_TABLE: u32 = DATA + 0x4000;

    pub(crate) fn fill_bytes(c: &mut Cpu, address: u32, bytes: &[u8]) {
        for (offset, &byte) in bytes.iter().enumerate() {
            c.bus.write8(address + offset as u32, byte);
        }
    }

    pub(crate) fn prepare_text(c: &mut Cpu, pc: u32, seed: u32) -> Rng {
        let mut rng = Rng(0x4221_4ab8_c95d_cb03 ^ seed as u64);
        scramble(c, &mut rng);
        c.g[GP][0] = sx(GAME_GP);
        c.pc = pc;
        fill_bytes(c, TEXT_OUTPUT, &[0xcd; 96]);
        rng
    }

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

    pub(crate) const UTF8_TEST_MAP_BYTES: u32 = TEXT_TABLE + 0x100;

    pub(crate) fn utf8_translation_table(c: &mut Cpu) {
        c.bus.write32(TEXT_TABLE, b'A' as u32);
        c.bus
            .write32(TEXT_TABLE + UTF8_TRANSLATION_END, b'B' as u32);
        c.bus
            .write32(TEXT_TABLE + UTF8_TRANSLATION_BYTES, UTF8_TEST_MAP_BYTES);
        let row = TEXT_TABLE + UTF8_TRANSLATION_ROW as u32;
        c.bus.write32(row, 0xa2);
        c.bus.write32(row + UTF8_TRANSLATION_END, 0xa2);
        c.bus
            .write32(row + UTF8_TRANSLATION_BYTES, UTF8_TEST_MAP_BYTES + 2);
        c.bus
            .write32(row + UTF8_TRANSLATION_ROW as u32 + UTF8_TRANSLATION_END, 0);
        fill_bytes(c, UTF8_TEST_MAP_BYTES, &[0x31, 0xff, 0xf3]);
    }

    pub(crate) fn utf8_byte_string_fixture(c: &mut Cpu, entry: u32, seed: u32) -> Rng {
        let rng = prepare_text(c, entry, seed);
        let input: &[u8] = match seed % 8 {
            0 => b"\0",
            1 => b"A\0",
            2 => b"\xc2\xa2\0",
            3 => b"\xe2\x82\xac\0",
            4 => b"\xf0\x9f\x99\x82A\0",
            5 => b"A\xc2\xa2z\0",
            6 => b"Z\0",
            _ => b"AB\0",
        };
        fill_bytes(c, TEXT_INPUT, input);
        c.g[A0][0] = sx(TEXT_OUTPUT);
        c.g[A1][0] = sx([96, 1, 2, 3][(seed / 8 % 4) as usize]);
        c.g[A2][0] = sx(TEXT_INPUT);
        c.g[A3][0] = [0, 0xff][(seed / 32 % 2) as usize];
        c.g[T0][0] = sx(TEXT_TABLE);
        rng
    }

    pub(crate) fn utf8_translate_to_8_bit_fixture(c: &mut Cpu, seed: u32) -> Rng {
        let rng = utf8_byte_string_fixture(c, 0x003e_fba0, seed);
        utf8_translation_table(c);
        rng
    }

    #[test]
    fn utf8_translate_to_8_bit_matches() {
        check_paths(
            ee::s14::f_003efba0__generated,
            utf8_translate_to_8_bit,
            64,
            &[32, 33, 92, 111, 112, 114, 94],
            &|c, seed| {
                utf8_translate_to_8_bit_fixture(c, seed);
            },
        );
    }

    driven!(
        utf8_translate_to_8_bit_generated_driven,
        ee::s14::f_003efba0__generated
    );

    driven!(utf8_translate_to_8_bit_hand_driven, utf8_translate_to_8_bit);

    #[test]
    fn utf8_translate_to_8_bit_events() {
        check_events(
            utf8_translate_to_8_bit_generated_driven,
            utf8_translate_to_8_bit_hand_driven,
            6,
            &|c, seed| {
                let mut rng = utf8_translate_to_8_bit_fixture(c, 7);
                let mode = schedule(c, &mut rng, seed, 0x003e_fba0);
                if mode != Events::Off {
                    c.next_event = c.cycles + 80;
                }
                mode
            },
        );
    }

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
    fn ds_timezone_matches() {
        check_paths_lohi(
            ee::s14::f_003ef090__generated,
            ds_timezone,
            8,
            &[23, 762],
            &|c, seed| {
                scramble(c, &mut Rng(u64::from(seed)));
                c.pc = 0x003e_f090;
                let cached = [u32::MAX, 0, 3_600, (-18_000_i32) as u32][(seed % 4) as usize];
                c.bus.write32(r32(c, GP) + DS_TIMEZONE_GP, cached);
                // Select the SDK's precached development-kit settings path.
                c.bus.write8(0x0045_3400, b'0');
                c.bus.write8(0x0045_3404, b'T');
                c.bus.write8(0x0045_33fe, 0);
            },
        );
    }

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
        let find = OVERRIDES.iter().find(|row| row.0 == 0x003e_b090).unwrap().1;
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
