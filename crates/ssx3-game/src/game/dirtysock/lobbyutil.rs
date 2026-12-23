//! DirtySDK lobby lists, hashes, text, ciphers, and connection utilities.

use crate::abi::addu;
use crate::abi::r32;
use crate::abi::ret;
use crate::abi::set_word;
use crate::call;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::Unwound;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
#[cfg(test)]
use crate::game::dirtysock::buddyapi::DIRTY_RPC_STATE;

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
    (0x003e_f210, lobby_merge_sort, "Lobby_MergeSort"),
    (0x003e_fba0, utf8_translate_to_8_bit, "Utf8TranslateTo8Bit"),
    (
        0x003e_fd30,
        lobby_hash_memory_ranges,
        "Lobby_HashMemoryRanges",
    ),
    (0x003f_35d0, lobby_encrypt_string, "Lobby_EncryptString"),
    (0x003f_3748, lobby_decrypt_string, "Lobby_DecryptString"),
    (0x003f_3b18, net_conn_startup, "NetConnStartup"),
    (0x003f_3bc8, net_conn_query, "NetConnQuery"),
    (0x003f_3c50, net_conn_connect, "NetConnConnect"),
    (0x003f_3cc0, net_conn_status, "NetConnStatus"),
    (0x003f_3f78, net_conn_mac, "NetConnMAC"),
    (0x003f_40b8, net_conn_disconnect, "NetConnDisconnect"),
    (0x003f_4118, net_conn_shutdown, "NetConnShutdown"),
    (0x003e_b090, ds_timetosecs, "ds_timetosecs"),
];

pub(crate) mod callee {
    use super::{ee, Callee};
    pub(super) use crate::game::dirtysock::buddyapi::callee::{
        DIRTY_RPC_CALL, DIRTY_RPC_INIT_REQUEST, LOBBY_MEM_ALLOC, LOBBY_MEM_FREE,
    };
    pub(super) use crate::game::lib::libc::callee::MEMCPY;

    pub(crate) const NET_CONN_DISCONNECT: Callee = Callee {
        addr: 0x003f_40b8,
        f: ee::s14::NetConnDisconnect,
    };

    pub(crate) const NET_CONN_STATUS: Callee = Callee {
        addr: 0x003f_3cc0,
        f: ee::s14::NetConnStatus,
    };

    pub(crate) const DIRTY_RPC_IS_STARTED: Callee = Callee {
        addr: 0x003f_5470,
        f: ee::s14::DirtyRpc_IsStarted,
    };

    pub(crate) const DIRTY_RPC_STARTUP: Callee = Callee {
        addr: 0x003f_5000,
        f: ee::s14::DirtyRpc_Startup,
    };

    pub(crate) const DIRTY_RPC_INIT_IOP: Callee = Callee {
        addr: 0x003f_4d68,
        f: ee::s14::DirtyRpc_InitIop,
    };

    pub(crate) const LOBBY_CIPHER_INIT: Callee = Callee {
        addr: 0x003f_33b0,
        f: ee::s14::Lobby_CipherInit,
    };

    pub(crate) const LOBBY_CIPHER_APPLY: Callee = Callee {
        addr: 0x003f_3530,
        f: ee::s14::Lobby_CipherApply,
    };

    pub(crate) const CRYPT_MD5_INIT: Callee = Callee {
        addr: 0x003f_30f0,
        f: ee::s14::CryptMD5_Init,
    };

    pub(crate) const CRYPT_MD5_UPDATE: Callee = Callee {
        addr: 0x003f_3128,
        f: ee::s14::CryptMD5_Update,
    };

    pub(crate) const CRYPT_MD5_FINAL: Callee = Callee {
        addr: 0x003f_31f8,
        f: ee::s14::CryptMD5_Final,
    };

    pub(crate) const LOBBY_PARSE_HEX_RANGE: Callee = Callee {
        addr: 0x003e_fcd8,
        f: ee::s14::Lobby_ParseHexRange,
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

    pub(crate) use crate::game::dirtysock::tags::callee::DS_SECSTOTIME;
}

pub(crate) const NET_CONN_OPEN_GP: u32 = 0x1ab0;

pub(crate) const NET_CONN_HANDLE_GP: u32 = 0x1ab4;

pub(crate) const NET_RPC_SERVICE: u64 = u32::from_be_bytes(*b"netw") as u64;

pub(crate) const NET_RPC_STOP: u64 = u32::from_be_bytes(*b"shut") as u64;

pub(crate) const NET_RPC_DESTROY: u64 = u32::from_be_bytes(*b"dest") as u64;

pub(crate) const NET_RPC_CREATE: u64 = u32::from_be_bytes(*b"crea") as u64;

pub(crate) const NET_RPC_START: u64 = u32::from_be_bytes(*b"star") as u64;

pub(crate) const NET_RPC_LIST: u64 = u32::from_be_bytes(*b"list") as u64;

pub(crate) const NET_RPC_STAT: u64 = u32::from_be_bytes(*b"stat") as u64;

pub(crate) const NET_RPC_TAG: u64 = u32::from_be_bytes(*b"1731") as u64;

pub(crate) const NET_RPC_REPLY_WORD: u32 = 0x20;

pub(crate) const NET_RPC_STATUS_WORD: u32 = NET_RPC_REPLY_WORD + 4;

pub(crate) const RPC_CALL_FLAGS_OUTPUT: u64 = 5;

pub(crate) const RPC_NUL_TERMINATED: u64 = u64::MAX;

pub(crate) const RPC_QUERY_ENTRY_SHIFT: u32 = 8;

pub(crate) const NET_CONN_STATUS_ENTRY: u32 = 0x003f_3cc0;

pub(crate) const NET_CONN_STATUS_BROADBAND_HEAD: u32 = 0x003f_3dc0;

pub(crate) const NET_CONN_STATUS_END: u32 = 0x003f_3f74;

pub(crate) const NET_CONN_STATUS_FRAME: u32 = 0x80;

pub(crate) const NET_CONN_STATUS_SAVED_RA: u32 = 0x30;

pub(crate) const NET_CONN_STATUS_SAVED_S0: u32 = 0x70;

pub(crate) const NET_CONN_STATUS_SAVED_S1: u32 = 0x60;

pub(crate) const NET_CONN_STATUS_SAVED_S2: u32 = 0x50;

pub(crate) const NET_CONN_STATUS_SAVED_S3: u32 = 0x40;

pub(crate) const NET_STATUS_OPEN: u64 = u32::from_be_bytes(*b"open") as u64;

pub(crate) const NET_STATUS_ONLINE: u64 = u32::from_be_bytes(*b"onln") as u64;

pub(crate) const NET_STATUS_CONNECTION: u64 = u32::from_be_bytes(*b"conn") as u64;

pub(crate) const NET_STATUS_HOST: u64 = u32::from_be_bytes(*b"host") as u64;

pub(crate) const NET_STATUS_ADDRESS: u64 = u32::from_be_bytes(*b"addr") as u64;

pub(crate) const NET_STATUS_MAC: u64 = u32::from_be_bytes(*b"macx") as u64;

pub(crate) const NET_STATUS_BROADBAND: u64 = u32::from_be_bytes(*b"bbnd") as u64;

pub(crate) const NET_STATUS_TYPE: u64 = u32::from_be_bytes(*b"type") as u64;

pub(crate) const NET_STATUS_BROADBAND_BIT: u32 = 2;

pub(crate) const HIGH_HALF_MASK: u32 = 0xffff_0000;

pub(crate) const SELECTOR_PREFIX_MASK: u64 = HIGH_HALF_MASK as u64;

pub(crate) const NET_MAC_CACHE_BASE: u64 = 0x0045_0000;

pub(crate) const NET_MAC_CACHE_OFFSET: u32 = 0x12e8;

pub(crate) const NET_MAC_REPLY_SIZE: u64 = 16;

pub(crate) const NET_MAC_HEX_BASE: u32 = 0x0049_7028;

pub(crate) const NET_MAC_NIBBLE_MASK: u64 = 0xf;

pub(crate) const NET_MAC_PREFIX: u64 = b'$' as u64;

pub(crate) const NET_MAC_FRAME: u32 = 0x50;

pub(crate) const NET_MAC_SAVED_RA: u32 = 0x10;

pub(crate) const NET_MAC_SAVED_S0: u32 = 0x40;

pub(crate) const NET_MAC_SAVED_S1: u32 = 0x30;

pub(crate) const NET_MAC_SAVED_S2: u32 = 0x20;

#[cfg(test)]
pub(crate) const LOOKUP_STATUS: u32 = 0;

#[cfg(test)]
pub(crate) const LOOKUP_ADDRESS: u32 = 4;

#[cfg(test)]
pub(crate) const LOOKUP_SIZE: u32 = 0x5c;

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

pub(crate) const CIPHER_STRING_STREAM_BYTE: u32 = CIPHER_STRING_BYTE + 1;

pub(crate) const CIPHER_PADDING_STATE: u32 = 0x0051_eef8;

pub(crate) const CIPHER_PADDING_BANK: u64 = 0x0052_0000;

pub(crate) const CIPHER_PADDING_KEY: u32 = 0x0049_7018;

pub(crate) const CIPHER_PADDING_MASK: u64 = 0x3f;

pub(crate) const CIPHER_FIRST_PRINTABLE: u32 = b' ' as u32;

pub(crate) const CIPHER_PRINTABLE_COUNT: u64 = 95;

pub(crate) const CIPHER_STRING_ALPHABET: u64 = 96;

pub(crate) const CIPHER_STRING_BIAS: u32 = 0x40;

pub(crate) const CIPHER_STRING_TERMINATOR: u64 = 0x7f;

pub(crate) const CIPHER_ENCRYPT_HEAD: u32 = 0x003f_3670;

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

/// Requests that the current network connection be disconnected.
pub fn net_conn_disconnect(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, NET_RPC_SHORT_FRAME);
        frame.save_ra(c, NET_RPC_SHORT_SAVED_RA);
        net_conn_request(c, frame, NET_RPC_STOP, 0x003f_40d8)?;
        c.g[V1][0] = RPC_CALL_FLAGS;
        c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
        net_conn_no_result(c, frame, 0x003f_4108)?;
        frame.restore_ra(c, NET_RPC_SHORT_SAVED_RA);
        c.g[V0][0] = 0;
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

/// Returns the cached hexadecimal address of the network adapter.
pub fn net_conn_mac(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, NET_MAC_FRAME);
        frame.save(c, S2, NET_MAC_SAVED_S2);
        c.g[S2][0] = NET_MAC_CACHE_BASE;
        frame.save(c, S1, NET_MAC_SAVED_S1);
        let cached = Addr(r32(c, S2)).off(NET_MAC_CACHE_OFFSET);
        c.g[V0][0] = cached.lb(c);
        c.g[S1][0] = sx(cached.0);
        frame.save(c, S0, NET_MAC_SAVED_S0);
        frame.save_ra(c, NET_MAC_SAVED_RA);
        if c.g[V0][0] == 0 {
            c.cycles += 64;
            c.g[A0][0] = NET_STATUS_MAC;
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = NET_MAC_REPLY_SIZE;
            NET_CONN_STATUS.call(c, 0x003f_3fb0)?;
            net_conn_mac_format(c, frame);
        }
        c.cycles += 7;
        c.g[V0][0] = c.g[S1][0];
        frame.restore(c, S0, NET_MAC_SAVED_S0);
        frame.restore(c, S1, NET_MAC_SAVED_S1);
        frame.restore(c, S2, NET_MAC_SAVED_S2);
        frame.restore_ra(c, NET_MAC_SAVED_RA);
        frame.close(c);
        Ok(())
    });
}

pub(crate) fn net_conn_mac_format(c: &mut Cpu, frame: Frame) {
    // The conversion leaves the low nibbles in temporaries and the high
    // nibbles in the argument registers after consulting the guest table.
    c.g[V1][0] = c.lbu(frame.at(c, 0));
    c.g[V0][0] = sx(NET_MAC_HEX_BASE);
    c.g[A0][0] = c.lbu(frame.at(c, 1));
    c.g[T1][0] = c.g[V1][0] & NET_MAC_NIBBLE_MASK;
    c.g[A1][0] = c.lbu(frame.at(c, 2));
    c.g[V1][0] = sx(r32(c, V1) >> 4);
    c.g[A2][0] = c.lbu(frame.at(c, 3));
    c.g[V1][0] = addu(c.g[V1][0], c.g[V0][0]);
    c.g[T2][0] = c.g[A0][0] & NET_MAC_NIBBLE_MASK;
    c.g[A3][0] = c.lbu(frame.at(c, 4));
    c.g[T1][0] = addu(c.g[T1][0], c.g[V0][0]);
    c.g[T3][0] = c.g[A1][0] & NET_MAC_NIBBLE_MASK;
    c.g[S0][0] = c.lbu(r32(c, V1));
    c.g[A0][0] = sx(r32(c, A0) >> 4);
    c.g[T0][0] = c.lbu(frame.at(c, 5));
    c.g[A0][0] = addu(c.g[A0][0], c.g[V0][0]);
    c.g[T2][0] = addu(c.g[T2][0], c.g[V0][0]);
    c.g[T4][0] = c.g[A2][0] & NET_MAC_NIBBLE_MASK;
    c.g[V1][0] = c.lbu(r32(c, T1));
    c.g[A1][0] = sx(r32(c, A1) >> 4);
    c.g[T3][0] = addu(c.g[T3][0], c.g[V0][0]);
    c.g[A1][0] = addu(c.g[A1][0], c.g[V0][0]);
    c.g[T5][0] = c.g[A3][0] & NET_MAC_NIBBLE_MASK;
    c.g[T7][0] = c.lbu(r32(c, A0));
    c.g[A2][0] = sx(r32(c, A2) >> 4);
    c.g[T1][0] = c.lbu(r32(c, T2));
    c.g[A2][0] = addu(c.g[A2][0], c.g[V0][0]);
    c.g[T4][0] = addu(c.g[T4][0], c.g[V0][0]);
    c.g[T6][0] = c.g[T0][0] & NET_MAC_NIBBLE_MASK;
    c.g[A0][0] = c.lbu(r32(c, A1));
    c.g[A3][0] = sx(r32(c, A3) >> 4);
    c.g[T2][0] = c.lbu(r32(c, T3));
    c.g[A3][0] = addu(c.g[A3][0], c.g[V0][0]);
    c.g[T5][0] = addu(c.g[T5][0], c.g[V0][0]);
    c.g[A1][0] = c.lbu(r32(c, A2));
    c.g[T3][0] = c.lbu(r32(c, T4));
    c.g[T0][0] = sx(r32(c, T0) >> 4);
    c.g[T6][0] = addu(c.g[T6][0], c.g[V0][0]);
    c.g[T0][0] = addu(c.g[T0][0], c.g[V0][0]);
    c.g[A2][0] = c.lbu(r32(c, A3));
    c.g[V0][0] = NET_MAC_PREFIX;
    c.g[T4][0] = c.lbu(r32(c, T5));
    c.g[A3][0] = c.lbu(r32(c, T0));
    c.g[T5][0] = c.lbu(r32(c, T6));
    c.sb(Addr(r32(c, S2)).off(NET_MAC_CACHE_OFFSET).0, c.g[V0][0]);
    let digits = [S0, V1, T7, T1, A0, T2, A1, T3, A2, T4, A3, T5];
    let cached = Addr(r32(c, S1));
    for (index, reg) in digits.into_iter().enumerate() {
        c.sb(cached.off(index as u32 + 1).0, c.g[reg][0]);
    }
    cached.off(digits.len() as u32 + 1).sb(c, 0);
}

/// Gets the connection state or issues a DirtyRPC status query for the selector.
pub fn net_conn_status(c: &mut Cpu) {
    guest(c, |c| {
        let frame = match c.pc {
            NET_CONN_STATUS_ENTRY => {
                c.cycles += 12;
                let frame = Frame::open(c, NET_CONN_STATUS_FRAME);
                frame.save(c, S0, NET_CONN_STATUS_SAVED_S0);
                c.g[V0][0] = NET_STATUS_OPEN;
                frame.save(c, S2, NET_CONN_STATUS_SAVED_S2);
                c.g[S0][0] = c.g[A0][0];
                frame.save(c, S3, NET_CONN_STATUS_SAVED_S3);
                c.g[S2][0] = c.g[A1][0];
                frame.save(c, S1, NET_CONN_STATUS_SAVED_S1);
                c.g[S3][0] = c.g[A2][0];
                frame.save_ra(c, NET_CONN_STATUS_SAVED_RA);
                net_conn_status_query(c, frame)?;
                frame
            }
            NET_CONN_STATUS_BROADBAND_HEAD => {
                let frame = Frame {
                    size: NET_CONN_STATUS_FRAME,
                };
                net_conn_status_reply(c, frame);
                frame
            }
            pc => {
                c.jump_out(pc, NET_CONN_STATUS_ENTRY, NET_CONN_STATUS_END);
                return Ok(());
            }
        };
        c.cycles += 7;
        frame.restore(c, S0, NET_CONN_STATUS_SAVED_S0);
        frame.restore(c, S1, NET_CONN_STATUS_SAVED_S1);
        frame.restore(c, S2, NET_CONN_STATUS_SAVED_S2);
        frame.restore(c, S3, NET_CONN_STATUS_SAVED_S3);
        frame.restore_ra(c, NET_CONN_STATUS_SAVED_RA);
        frame.close(c);
        Ok(())
    });
}

pub(crate) fn net_conn_status_reply(c: &mut Cpu, frame: Frame) {
    c.cycles += 2;
    c.g[V0][0] = c.lw(frame.at(c, NET_RPC_REPLY_WORD));
}

pub(crate) fn net_conn_status_query(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    if c.g[S0][0] == c.g[V0][0] {
        c.cycles += 2;
        c.g[V0][0] = net_conn_gp(c, NET_CONN_OPEN_GP).lw(c);
        return Ok(());
    }

    c.cycles += 4;
    c.g[V0][0] = NET_STATUS_ONLINE;
    if c.g[S0][0] == c.g[V0][0] {
        c.cycles += 23;
        net_conn_request(c, frame, NET_RPC_STAT, 0x003f_3d20)?;
        net_conn_status_word_call(c, frame, NET_RPC_REPLY_WORD, NET_STATUS_HOST);
        dirty_rpc_clear_extra_args(c);
        DIRTY_RPC_CALL.call(c, 0x003f_3d58)?;
        c.g[V0][0] = c.lw(frame.at(c, NET_RPC_REPLY_WORD));
        c.g[V0][0] = u64::from(c.g[V0][0] != 0);
        return Ok(());
    }

    c.cycles += 3;
    c.g[V0][0] = NET_STATUS_CONNECTION;
    if c.g[S0][0] == c.g[V0][0] {
        c.cycles += 20;
        net_conn_request(c, frame, NET_RPC_STAT, 0x003f_3d88)?;
        c.g[V1][0] = sx(frame.at(c, NET_RPC_REPLY_WORD));
        c.g[V0][0] = RPC_CALL_FLAGS;
        c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
        c.g[A3][0] = NET_STATUS_CONNECTION & SELECTOR_PREFIX_MASK;
        c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V0][0]);
        c.g[T2][0] = c.g[S2][0];
        c.sw(frame.at(c, RPC_REPLY_OUT), c.g[V1][0]);
        c.g[T3][0] = c.g[S3][0];
        c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
        c.g[A1][0] = RPC_CALL_FLAGS_OUTPUT;
        c.g[A3][0] = NET_STATUS_CONNECTION;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        DIRTY_RPC_CALL.call(c, 0x003f_3dc0)?;
        net_conn_status_reply(c, frame);
        return Ok(());
    }

    c.cycles += 3;
    let host = c.g[S0][0] == NET_STATUS_HOST;
    c.g[V0][0] = NET_STATUS_ADDRESS & SELECTOR_PREFIX_MASK;
    if host {
        c.cycles += 16;
        net_conn_request(c, frame, NET_RPC_STAT, 0x003f_3dec)?;
        net_conn_status_word_call(c, frame, NET_RPC_STATUS_WORD, NET_STATUS_HOST);
        return net_conn_status_host_or_address(c, frame);
    }

    c.cycles += 3;
    c.g[V0][0] = NET_STATUS_ADDRESS;
    if c.g[S0][0] == c.g[V0][0] {
        c.cycles += 15;
        net_conn_request(c, frame, NET_RPC_STAT, 0x003f_3e38)?;
        net_conn_status_word_call(c, frame, NET_RPC_STATUS_WORD, NET_STATUS_ADDRESS);
        return net_conn_status_host_or_address(c, frame);
    }

    c.cycles += 3;
    c.g[V0][0] = NET_STATUS_MAC;
    let mac = c.g[S0][0] == c.g[V0][0];
    c.g[S1][0] = NET_STATUS_BROADBAND & SELECTOR_PREFIX_MASK;
    if mac {
        c.cycles += 21;
        net_conn_request(c, frame, NET_RPC_STAT, 0x003f_3e9c)?;
        c.g[V1][0] = RPC_CALL_FLAGS;
        c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
        c.g[A3][0] = NET_STATUS_MAC & SELECTOR_PREFIX_MASK;
        c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V1][0]);
        c.g[T2][0] = c.g[S2][0];
        c.g[T3][0] = c.g[S3][0];
        c.sw(frame.at(c, RPC_REPLY_OUT), 0);
        c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
        c.g[A1][0] = RPC_CALL_FLAGS_OUTPUT;
        c.g[A3][0] = NET_STATUS_MAC;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        DIRTY_RPC_CALL.call(c, 0x003f_3ed0)?;
        c.g[V0][0] = 0;
        return Ok(());
    }

    c.cycles += 3;
    c.g[S1][0] = NET_STATUS_BROADBAND;
    c.g[V0][0] = NET_STATUS_TYPE & SELECTOR_PREFIX_MASK;
    if c.g[S0][0] != c.g[S1][0] {
        c.cycles += 3;
        c.g[V0][0] = u64::MAX;
        if c.g[S0][0] != NET_STATUS_TYPE {
            return Ok(());
        }
    }
    c.cycles += 22;
    net_conn_request(c, frame, NET_RPC_STAT, 0x003f_3f08)?;
    c.g[V1][0] = RPC_CALL_FLAGS;
    c.g[V0][0] = sx(frame.at(c, NET_RPC_REPLY_WORD));
    c.g[A3][0] = NET_STATUS_TYPE & SELECTOR_PREFIX_MASK;
    c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
    c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V1][0]);
    c.g[T2][0] = c.g[S2][0];
    c.sw(frame.at(c, RPC_REPLY_OUT), c.g[V0][0]);
    c.g[T3][0] = c.g[S3][0];
    c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
    c.g[A1][0] = RPC_CALL_FLAGS;
    c.g[A3][0] = NET_STATUS_TYPE;
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    DIRTY_RPC_CALL.call(c, 0x003f_3f40)?;
    let broadband = c.g[S0][0] == c.g[S1][0];
    c.g[V0][0] = c.lw(frame.at(c, NET_RPC_REPLY_WORD));
    if broadband {
        c.cycles += 4;
        c.g[V0][0] = u64::from((r32(c, V0) >> NET_STATUS_BROADBAND_BIT) & 1);
        c.sw(frame.at(c, NET_RPC_REPLY_WORD), c.g[V0][0]);
        if back_edge_unwinds(c, NET_CONN_STATUS_BROADBAND_HEAD) {
            return Err(Unwound);
        }
        net_conn_status_reply(c, frame);
    }
    Ok(())
}

pub(crate) fn net_conn_status_word_call(
    c: &mut Cpu,
    frame: Frame,
    reply_offset: u32,
    selector: u64,
) {
    c.g[V1][0] = sx(frame.at(c, reply_offset));
    c.g[V0][0] = RPC_CALL_FLAGS;
    c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
    c.g[A3][0] = selector & SELECTOR_PREFIX_MASK;
    c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V0][0]);
    c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
    c.sw(frame.at(c, RPC_REPLY_OUT), c.g[V1][0]);
    c.g[A1][0] = RPC_CALL_FLAGS;
    c.g[A3][0] = selector;
}

/// Zero the extra argument registers `DirtyRpc_Call` reads (t0-t3).
pub(crate) fn dirty_rpc_clear_extra_args(c: &mut Cpu) {
    for reg in [T0, T1, T2, T3] {
        c.g[reg][0] = 0;
    }
}

pub(crate) fn net_conn_status_host_or_address(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    c.cycles += 7;
    dirty_rpc_clear_extra_args(c);
    DIRTY_RPC_CALL.call(c, 0x003f_3e70)?;
    c.g[V0][0] = c.lw(frame.at(c, NET_RPC_STATUS_WORD));
    Ok(())
}

/// Passes a connection string to the network RPC start command.
pub fn net_conn_connect(c: &mut Cpu) {
    const CONNECT_FRAME: u32 = 0x50;
    const CONNECT_SAVED_S0: u32 = 0x40;
    const CONNECT_SAVED_RA: u32 = 0x30;
    guest(c, |c| {
        c.cycles += 28;
        let frame = Frame::open(c, CONNECT_FRAME);
        frame.save(c, S0, CONNECT_SAVED_S0);
        frame.save_ra(c, CONNECT_SAVED_RA);
        c.g[S0][0] = c.g[A0][0];
        net_conn_request(c, frame, NET_RPC_START, 0x003f_3c78)?;
        c.g[V1][0] = sx(frame.at(c, NET_RPC_REPLY_WORD));
        c.g[V0][0] = RPC_CALL_FLAGS;
        c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
        c.g[T0][0] = c.g[S0][0];
        c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V0][0]);
        c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
        c.sw(frame.at(c, RPC_REPLY_OUT), c.g[V1][0]);
        c.g[A1][0] = RPC_CALL_FLAGS;
        c.g[A3][0] = 0;
        c.g[T1][0] = RPC_NUL_TERMINATED;
        c.g[T2][0] = 0;
        c.g[T3][0] = 0;
        DIRTY_RPC_CALL.call(c, 0x003f_3cac)?;
        c.g[V0][0] = c.lw(frame.at(c, NET_RPC_REPLY_WORD));
        frame.restore(c, S0, CONNECT_SAVED_S0);
        frame.restore_ra(c, CONNECT_SAVED_RA);
        frame.close(c);
        Ok(())
    });
}

/// Requests the network connection list into the caller's entry buffer.
pub fn net_conn_query(c: &mut Cpu) {
    const QUERY_FRAME: u32 = 0x70;
    const QUERY_SAVED_S0: u32 = 0x60;
    const QUERY_SAVED_S1: u32 = 0x50;
    const QUERY_SAVED_S2: u32 = 0x40;
    const QUERY_SAVED_RA: u32 = 0x30;
    guest(c, |c| {
        c.cycles += 34;
        let frame = Frame::open(c, QUERY_FRAME);
        frame.save(c, S1, QUERY_SAVED_S1);
        frame.save(c, S2, QUERY_SAVED_S2);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S0, QUERY_SAVED_S0);
        c.g[S2][0] = c.g[A2][0];
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, QUERY_SAVED_RA);
        net_conn_request(c, frame, NET_RPC_LIST, 0x003f_3c00)?;
        c.g[V1][0] = sx(frame.at(c, NET_RPC_REPLY_WORD));
        c.g[V0][0] = RPC_CALL_FLAGS;
        c.g[A2][0] = net_conn_gp(c, NET_CONN_HANDLE_GP).lw(c);
        c.g[T0][0] = c.g[S0][0];
        c.g[T2][0] = c.g[S1][0];
        c.g[T3][0] = sx(r32(c, S2) << RPC_QUERY_ENTRY_SHIFT);
        c.sw(frame.at(c, RPC_HAS_REPLY), c.g[V0][0]);
        c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
        c.sw(frame.at(c, RPC_REPLY_OUT), c.g[V1][0]);
        c.g[A1][0] = RPC_CALL_FLAGS_OUTPUT;
        c.g[A3][0] = 0;
        c.g[T1][0] = RPC_NUL_TERMINATED;
        DIRTY_RPC_CALL.call(c, 0x003f_3c34)?;
        c.g[V0][0] = c.lw(frame.at(c, NET_RPC_REPLY_WORD));
        frame.restore(c, S0, QUERY_SAVED_S0);
        frame.restore(c, S1, QUERY_SAVED_S1);
        frame.restore(c, S2, QUERY_SAVED_S2);
        frame.restore_ra(c, QUERY_SAVED_RA);
        frame.close(c);
        Ok(())
    });
}

/// Starts DirtyRPC if needed and opens the network service.
pub fn net_conn_startup(c: &mut Cpu) {
    const STARTUP_FRAME: u32 = 0x50;
    const STARTUP_SAVED_S0: u32 = 0x40;
    const STARTUP_SAVED_S1: u32 = 0x30;
    const STARTUP_SAVED_RA: u32 = 0x20;
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, STARTUP_FRAME);
        c.g[V0][0] = net_conn_gp(c, NET_CONN_OPEN_GP).lw(c);
        frame.save(c, S1, STARTUP_SAVED_S1);
        frame.save(c, S0, STARTUP_SAVED_S0);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, STARTUP_SAVED_RA);
        if c.g[V0][0] == 0 {
            c.cycles += 4;
            DIRTY_RPC_IS_STARTED.call(c, 0x003f_3b44)?;
            let started = (c.g[V0][0] as i64) > 0;
            c.g[A1][0] = NET_RPC_SERVICE & SELECTOR_PREFIX_MASK;
            if !started {
                c.cycles += 5;
                c.g[A0][0] = 0;
                DIRTY_RPC_STARTUP.call(c, 0x003f_3b54)?;
                DIRTY_RPC_INIT_IOP.call(c, 0x003f_3b5c)?;
                c.g[A1][0] = NET_RPC_SERVICE & SELECTOR_PREFIX_MASK;
            }
            c.cycles += 21;
            // The same register value is stored below as the call's flags and as the open state.
            c.g[S0][0] = RPC_CALL_FLAGS;
            net_conn_request(c, frame, NET_RPC_CREATE, 0x003f_3b78)?;
            c.g[V1][0] = sx(net_conn_gp(c, NET_CONN_HANDLE_GP).0);
            c.g[A3][0] = NET_RPC_TAG & SELECTOR_PREFIX_MASK;
            c.sw(frame.at(c, RPC_REPLY_OUT), c.g[V1][0]);
            c.g[T0][0] = c.g[S1][0];
            c.sw(frame.at(c, RPC_HAS_REPLY), c.g[S0][0]);
            c.g[A0][0] = sx(frame.at(c, NET_RPC_REQUEST));
            c.g[A1][0] = RPC_CALL_FLAGS;
            c.g[A2][0] = 0;
            c.g[A3][0] = NET_RPC_TAG;
            c.g[T1][0] = RPC_NUL_TERMINATED;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0;
            DIRTY_RPC_CALL.call(c, 0x003f_3bac)?;
            c.sw(net_conn_gp(c, NET_CONN_OPEN_GP).0, c.g[S0][0]);
            c.g[V0][0] = 0;
        } else {
            c.cycles += 2;
            c.g[V0][0] = u64::MAX;
        }
        c.cycles += 5;
        frame.restore(c, S0, STARTUP_SAVED_S0);
        frame.restore(c, S1, STARTUP_SAVED_S1);
        frame.restore_ra(c, STARTUP_SAVED_RA);
        frame.close(c);
        Ok(())
    });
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

/// Encodes a lobby string, padding the fixed-width destination after the input ends.
pub fn lobby_encrypt_string(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 39;
        let frame = Frame::open(c, CIPHER_STRING_FRAME);
        frame.save(c, S0, CIPHER_STRING_S0);
        frame.save(c, S1, CIPHER_STRING_S1);
        c.g[S0][0] = CIPHER_PADDING_BANK;
        frame.save(c, S2, CIPHER_STRING_S2);
        c.g[S1][0] = c.g[A3][0];
        frame.save(c, S3, CIPHER_STRING_S3);
        c.g[S2][0] = c.g[T0][0];
        frame.save(c, S4, CIPHER_STRING_S4);
        c.g[S3][0] = c.g[T1][0];
        frame.save(c, S5, CIPHER_STRING_S5);
        c.g[S4][0] = c.g[A2][0];
        frame.save(c, S6, CIPHER_STRING_S6);
        c.g[S5][0] = c.g[A1][0];
        frame.save(c, S7, CIPHER_STRING_S7);
        c.g[S6][0] = c.g[A0][0];
        c.g[A0][0] = c.g[SP][0];
        frame.save_ra(c, CIPHER_STRING_RA);
        c.sb(frame.at(c, CIPHER_STRING_STREAM_BYTE), 0);
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S2][0];
        c.g[A3][0] = c.g[S3][0];
        c.g[S7][0] = c.g[S0][0];
        LOBBY_CIPHER_INIT.call(c, 0x003f_3630)?;
        c.g[S0][0] =
            sx(r32(c, S0).wrapping_sub((CIPHER_PADDING_BANK as u32) - CIPHER_PADDING_STATE));
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S2][0];
        c.g[A3][0] = sx(0u32.wrapping_sub(r32(c, S3)));
        c.g[A0][0] = c.g[S0][0];
        LOBBY_CIPHER_INIT.call(c, 0x003f_3648)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = sx(CIPHER_PADDING_KEY);
        c.g[A2][0] = u64::MAX;
        c.g[A3][0] = u64::MAX;
        LOBBY_CIPHER_INIT.call(c, 0x003f_3660)?;
        c.g[V0][0] = u64::from((c.g[S5][0] as i64) < 2);
        c.g[S1][0] = CIPHER_STRING_TERMINATOR;
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            c.g[S0][0] = CIPHER_STRING_ALPHABET;
            lobby_encrypt_string_bytes(c, frame)?;
        }
        c.cycles += 2;
        if (c.g[S5][0] as i64) > 0 {
            c.sb(r32(c, S6), 0);
        }
        lobby_cipher_string_restore(c, frame);
        Ok(())
    });
}

pub(crate) fn lobby_encrypt_string_bytes(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    loop {
        c.cycles += 2;
        if c.g[S4][0] == 0 {
            c.cycles += 9;
            c.g[A0][0] =
                sx(r32(c, S7).wrapping_sub((CIPHER_PADDING_BANK as u32) - CIPHER_PADDING_STATE));
            c.g[A1][0] = sx(frame.at(c, CIPHER_STRING_BYTE));
            c.g[A2][0] = 1;
            LOBBY_CIPHER_APPLY.call(c, 0x003f_3688)?;
            c.g[V0][0] = c.lbu(frame.at(c, CIPHER_STRING_BYTE));
            c.g[V0][0] &= CIPHER_PADDING_MASK;
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(CIPHER_FIRST_PRINTABLE));
            c.sb(frame.at(c, CIPHER_STRING_BYTE), c.g[V0][0]);
        } else {
            c.g[V0][0] = c.lbu(r32(c, S4));
            c.cycles += 4;
            c.g[S4][0] = sx(r32(c, S4).wrapping_add(1));
            c.g[V1][0] = c.g[V0][0];
            c.sb(frame.at(c, CIPHER_STRING_BYTE), c.g[V0][0]);
            if c.g[V1][0] == 0 {
                c.g[S4][0] = 0;
            }
        }
        c.cycles += 5;
        c.g[V0][0] = c.lbu(frame.at(c, CIPHER_STRING_BYTE));
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(CIPHER_FIRST_PRINTABLE));
        c.g[V0][0] = u64::from(c.g[V0][0] < CIPHER_PRINTABLE_COUNT);
        if c.g[V0][0] == 0 {
            c.sb(frame.at(c, CIPHER_STRING_BYTE), c.g[S1][0]);
        }
        c.cycles += 8;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx(frame.at(c, CIPHER_STRING_STREAM_BYTE));
        c.g[A2][0] = 1;
        c.g[S5][0] = sx(r32(c, S5).wrapping_sub(1));
        LOBBY_CIPHER_APPLY.call(c, 0x003f_36d4)?;
        c.g[V0][0] = c.lbu(frame.at(c, CIPHER_STRING_STREAM_BYTE));
        c.cycles += 12;
        c.g[A0][0] = c.lbu(frame.at(c, CIPHER_STRING_BYTE));
        c.divu(0, V0, S0);
        c.g[A1][0] = u64::from((c.g[S5][0] as i64) < 2);
        c.g[V1][0] = c.hi[0];
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(CIPHER_STRING_BIAS));
        c.g[A0][0] = addu(c.g[A0][0], c.g[V1][0]);
        c.div(0, A0, S0);
        c.g[V0][0] = c.hi[0];
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(CIPHER_FIRST_PRINTABLE));
        c.sb(r32(c, S6), c.g[V0][0]);
        let more = c.g[A1][0] == 0;
        c.g[S6][0] = sx(r32(c, S6).wrapping_add(1));
        if !more {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, CIPHER_ENCRYPT_HEAD);
        }
    }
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
pub(crate) const MD5_DIGEST_BYTES: u64 = 16;

pub(crate) const LOBBY_HASH_MINIMUM_GP: u32 = 0x19a8;

pub(crate) const LOBBY_HASH_LIMIT_GP: u32 = 0x19ac;

pub(crate) const LOBBY_HASH_START: u32 = 0x60;

pub(crate) const LOBBY_HASH_END: u32 = 0x64;

pub(crate) const LOBBY_HASH_NEXT_RANGE: u32 = 0x003e_fd88;

/// Hash the range description around each parsed span that falls within the game's permitted memory.
pub fn lobby_hash_memory_ranges(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S0, 0xc0);
        frame.save(c, S2, 0xa0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S3, 0x90);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S4, 0x80);
        c.g[S3][0] = c.g[A2][0];
        frame.save(c, S1, 0xb0);
        c.g[A0][0] = c.g[SP][0];
        frame.save_ra(c, 0x70);
        c.g[S4][0] = c.g[A3][0];
        callee::CRYPT_MD5_INIT.call(c, 0x003e_fd64)?;
        c.g[S1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = c.g[S2][0];
        callee::CRYPT_MD5_UPDATE.call(c, 0x003e_fd78)?;
        let has_ranges = c.g[S1][0] != 0;
        c.g[A1][0] = c.g[S1][0];
        if has_ranges {
            c.cycles += 2;
            c.g[A0][0] = c.g[S0][0];
            loop {
                c.cycles += 6;
                c.g[A1][0] = sx(frame.at(c, LOBBY_HASH_START));
                c.g[A2][0] = sx(frame.at(c, LOBBY_HASH_END));
                callee::LOBBY_PARSE_HEX_RANGE.call(c, 0x003e_fd94)?;
                c.g[A1][0] = Addr(frame.at(c, LOBBY_HASH_START)).lw(c);
                let missing_start = c.g[A1][0] == 0;
                c.g[S0][0] = c.g[V0][0];
                if missing_start {
                    break;
                }
                c.cycles += 3;
                c.g[A2][0] = Addr(frame.at(c, LOBBY_HASH_END)).lw(c);
                let missing_end = c.g[A2][0] == 0;
                c.g[V0][0] = Addr(r32(c, GP)).off(LOBBY_HASH_MINIMUM_GP).lw(c);
                if missing_end {
                    break;
                }
                c.cycles += 3;
                c.g[V0][0] = (c.g[A1][0] < c.g[V0][0]) as u64;
                let below_minimum = c.g[V0][0] != 0;
                c.g[V0][0] = Addr(r32(c, GP)).off(LOBBY_HASH_LIMIT_GP).lw(c);
                if !below_minimum {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[A2][0] < c.g[V0][0]) as u64;
                    let below_limit = c.g[V0][0] != 0;
                    c.g[V0][0] = (c.g[A1][0] < c.g[A2][0]) as u64;
                    if below_limit {
                        c.cycles += 2;
                        let ascending = c.g[V0][0] != 0;
                        c.g[A0][0] = c.g[SP][0];
                        if ascending {
                            c.cycles += 2;
                            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(r32(c, A1)));
                            callee::CRYPT_MD5_UPDATE.call(c, 0x003e_fdd4)?;
                        }
                    }
                }
                c.cycles += 2;
                let more = c.g[S0][0] != 0;
                c.g[A0][0] = c.g[S0][0];
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, LOBBY_HASH_NEXT_RANGE);
                }
            }
            c.cycles += 1;
            c.g[A1][0] = c.g[S1][0];
        }
        c.cycles += 15;
        c.g[A2][0] = c.g[S2][0];
        c.g[A0][0] = c.g[SP][0];
        callee::CRYPT_MD5_UPDATE.call(c, 0x003e_fdec)?;
        c.g[A1][0] = c.g[S3][0];
        c.g[A2][0] = c.g[S4][0];
        c.g[A0][0] = c.g[SP][0];
        callee::CRYPT_MD5_FINAL.call(c, 0x003e_fdfc)?;
        frame.restore(c, S0, 0xc0);
        frame.restore(c, S1, 0xb0);
        frame.restore(c, S2, 0xa0);
        frame.restore(c, S3, 0x90);
        frame.restore(c, S4, 0x80);
        frame.restore_ra(c, 0x70);
        frame.close(c);
        Ok(())
    });
}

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

pub(crate) const LOBBY_SORT_FRAME: u32 = 0x1d00;

pub(crate) const LOBBY_SORT_STACK_COUNT_LIMIT: i64 = 512;

pub(crate) const LOBBY_SORT_STACK_ITEM_BYTES: i64 = 1024;

pub(crate) const LOBBY_SORT_INDEX_BYTES: u64 = 4;

pub(crate) const LOBBY_SORT_POINTERS: u32 = 0x800;

pub(crate) const LOBBY_SORT_POINTERS_ALT: u32 = LOBBY_SORT_POINTERS + LOBBY_SORT_INDEX_BYTES as u32;

pub(crate) const LOBBY_SORT_STACK_POINTERS: u32 = 0x810;

pub(crate) const LOBBY_SORT_STACK_POINTERS_ALT: u32 = 0x1010;

pub(crate) const LOBBY_SORT_STACK_ITEM: u32 = 0x1810;

pub(crate) const LOBBY_SORT_USER: u32 = 0x1c10;

pub(crate) const LOBBY_SORT_ITEMS: u32 = 0x1c14;

pub(crate) const LOBBY_SORT_COUNT: u32 = 0x1c18;

pub(crate) const LOBBY_SORT_COMPARE: u32 = 0x1c1c;

pub(crate) const LOBBY_SORT_RUN_LENGTHS: u32 = 0x1c20;

pub(crate) const LOBBY_SORT_ITEM_SCRATCH: u32 = 0x1c24;

pub(crate) const LOBBY_SORT_PASS: u32 = 0x1c28;

pub(crate) const LOBBY_SORT_STACK_SCRATCH: u32 = 0x1c2c;

pub(crate) const LOBBY_SORT_SAVE_RUN_SUM: u32 = 0x1c30;

pub(crate) const LOBBY_SORT_SAVE_NEXT_PAIR: u32 = 0x1c40;

pub(crate) const LOBBY_SORT_SAVE_POINTERS: u32 = 0x1c50;

pub(crate) const LOBBY_SORT_SAVE_RA: u32 = 0x1c60;

pub(crate) const LOBBY_SORT_SAVE_FP: u32 = 0x1c70;

pub(crate) const LOBBY_SORT_SAVE_S7: u32 = 0x1c80;

pub(crate) const LOBBY_SORT_SAVE_S6: u32 = 0x1c90;

pub(crate) const LOBBY_SORT_SAVE_S5: u32 = 0x1ca0;

pub(crate) const LOBBY_SORT_SAVE_S4: u32 = 0x1cb0;

pub(crate) const LOBBY_SORT_SAVE_S3: u32 = 0x1cc0;

pub(crate) const LOBBY_SORT_SAVE_S2: u32 = 0x1cd0;

pub(crate) const LOBBY_SORT_SAVE_S1: u32 = 0x1ce0;

pub(crate) const LOBBY_SORT_SAVE_S0: u32 = 0x1cf0;

pub(crate) const LOBBY_SORT_SCAN_RUN: u32 = 0x003e_f308;

pub(crate) const LOBBY_SORT_MERGE_PASS: u32 = 0x003e_f370;

pub(crate) const LOBBY_SORT_MERGE_PAIR: u32 = 0x003e_f3c8;

pub(crate) const LOBBY_SORT_PICK_ENTRY: u32 = 0x003e_f3e8;

pub(crate) const LOBBY_SORT_ADVANCE_RIGHT: u32 = 0x003e_f438;

pub(crate) const LOBBY_SORT_MOVE_ENTRY: u32 = 0x003e_f4d0;

pub(crate) const LOBBY_SORT_ROTATE_ENTRY: u32 = 0x003e_f518;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LobbySortMergeStage {
    Pass,
    Pair,
    PickEntry,
    AdvanceRight,
}

/// Stably merge the lobby list's sorted runs, then move each record into its new slot.
pub fn lobby_merge_sort(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame {
            size: LOBBY_SORT_FRAME,
        };
        match c.pc {
            0x003e_f210 => lobby_sort_start(c),
            LOBBY_SORT_SCAN_RUN => lobby_sort_scan(c, frame),
            LOBBY_SORT_MERGE_PASS => lobby_sort_merge(c, frame, LobbySortMergeStage::Pass),
            LOBBY_SORT_MERGE_PAIR => lobby_sort_merge(c, frame, LobbySortMergeStage::Pair),
            LOBBY_SORT_PICK_ENTRY => lobby_sort_merge(c, frame, LobbySortMergeStage::PickEntry),
            LOBBY_SORT_ADVANCE_RIGHT => {
                lobby_sort_merge(c, frame, LobbySortMergeStage::AdvanceRight)
            }
            LOBBY_SORT_MOVE_ENTRY => lobby_sort_permute(c, frame, false),
            LOBBY_SORT_ROTATE_ENTRY => lobby_sort_permute(c, frame, true),
            pc => {
                c.jump_out(pc, 0x003e_f210, 0x003e_f5fc);
                Ok(())
            }
        }
    });
}

pub(crate) fn lobby_sort_start(c: &mut Cpu) -> Flow {
    c.cycles += 18;
    let frame = Frame::open(c, LOBBY_SORT_FRAME);
    Addr(frame.at(c, LOBBY_SORT_COUNT)).sw(c, c.g[A2][0]);
    frame.save(c, FP, LOBBY_SORT_SAVE_FP);
    frame.save(c, S0, LOBBY_SORT_SAVE_S0);
    c.g[FP][0] = c.g[A3][0];
    frame.save(c, S1, LOBBY_SORT_SAVE_S1);
    c.g[V0][0] = ((c.g[A2][0] as i64) < 2) as u64;
    frame.save(c, S2, LOBBY_SORT_SAVE_S2);
    frame.save(c, S3, LOBBY_SORT_SAVE_S3);
    frame.save(c, S4, LOBBY_SORT_SAVE_S4);
    frame.save(c, S5, LOBBY_SORT_SAVE_S5);
    frame.save(c, S6, LOBBY_SORT_SAVE_S6);
    frame.save(c, S7, LOBBY_SORT_SAVE_S7);
    frame.save_ra(c, LOBBY_SORT_SAVE_RA);
    Addr(frame.at(c, LOBBY_SORT_USER)).sw(c, c.g[A0][0]);
    Addr(frame.at(c, LOBBY_SORT_ITEMS)).sw(c, c.g[A1][0]);
    let trivial = c.g[V0][0] != 0;
    Addr(frame.at(c, LOBBY_SORT_COMPARE)).sw(c, c.g[T0][0]);
    if trivial {
        c.cycles += 1;
        frame.restore(c, S0, LOBBY_SORT_SAVE_S0);
        lobby_sort_return(c, frame);
        return Ok(());
    }

    c.cycles += 3;
    c.g[V0][0] = ((c.g[A2][0] as i64) < LOBBY_SORT_STACK_COUNT_LIMIT) as u64;
    let stack_runs = c.g[V0][0] != 0;
    c.g[V0][0] = sx(frame.at(c, LOBBY_SORT_STACK_POINTERS));
    if stack_runs {
        c.cycles += 5;
        c.g[V1][0] = sx(frame.at(c, LOBBY_SORT_STACK_POINTERS_ALT));
        Addr(frame.at(c, LOBBY_SORT_POINTERS)).sw(c, c.g[V0][0]);
        Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).sw(c, c.g[SP][0]);
        Addr(frame.at(c, LOBBY_SORT_POINTERS_ALT)).sw(c, c.g[V1][0]);
    } else {
        c.cycles += 11;
        c.g[V0][0] = Addr(frame.at(c, LOBBY_SORT_COUNT)).lw(c);
        c.g[S0][0] = sx(r32(c, V0).wrapping_mul(LOBBY_SORT_INDEX_BYTES as u32));
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, callee::LOBBY_MEM_ALLOC.addr, 0x003e_f288)?;
        Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).sw(c, c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, callee::LOBBY_MEM_ALLOC.addr, 0x003e_f294)?;
        Addr(frame.at(c, LOBBY_SORT_POINTERS)).sw(c, c.g[V0][0]);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, callee::LOBBY_MEM_ALLOC.addr, 0x003e_f2a0)?;
        Addr(frame.at(c, LOBBY_SORT_POINTERS_ALT)).sw(c, c.g[V0][0]);
    }

    c.cycles += 3;
    c.g[V0][0] = ((c.g[FP][0] as i64) <= LOBBY_SORT_STACK_ITEM_BYTES) as u64;
    let stack_item = c.g[V0][0] != 0;
    c.g[V1][0] = sx(frame.at(c, LOBBY_SORT_STACK_ITEM));
    if stack_item {
        c.cycles += 3;
        Addr(frame.at(c, LOBBY_SORT_ITEM_SCRATCH)).sw(c, c.g[V1][0]);
        Addr(frame.at(c, LOBBY_SORT_STACK_SCRATCH)).sw(c, c.g[V1][0]);
    } else {
        c.cycles += 5;
        c.g[A0][0] = c.g[FP][0];
        call_ptr(c, callee::LOBBY_MEM_ALLOC.addr, 0x003e_f2c4)?;
        c.g[A0][0] = sx(frame.at(c, LOBBY_SORT_STACK_ITEM));
        Addr(frame.at(c, LOBBY_SORT_ITEM_SCRATCH)).sw(c, c.g[V0][0]);
        Addr(frame.at(c, LOBBY_SORT_STACK_SCRATCH)).sw(c, c.g[A0][0]);
    }

    c.cycles += 12;
    c.g[V0][0] = Addr(frame.at(c, LOBBY_SORT_ITEMS)).lw(c);
    c.g[V1][0] = Addr(frame.at(c, LOBBY_SORT_ITEMS)).lw(c);
    c.g[S3][0] = Addr(frame.at(c, LOBBY_SORT_POINTERS)).lw(c);
    c.lo[0] = c.g[V0][0];
    c.g[V0][0] = Addr(frame.at(c, LOBBY_SORT_COUNT)).lw(c);
    c.g[S0][0] = addu(c.g[V1][0], c.g[FP][0]);
    Addr(r32(c, S3)).sw(c, c.g[V1][0]);
    c.madd(0, S1, V0, FP);
    c.g[S6][0] = Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).lw(c);
    c.g[V0][0] = 1;
    let has_next_item = c.g[S0][0] != c.g[S1][0];
    Addr(r32(c, S6)).sw(c, c.g[V0][0]);
    if has_next_item {
        c.cycles += 2;
        c.g[S2][0] = 1;
        c.g[A1][0] = Addr(r32(c, S3)).lw(c);
        lobby_sort_scan(c, frame)
    } else {
        lobby_sort_after_scan(c, frame)
    }
}

pub(crate) fn lobby_sort_scan(c: &mut Cpu, frame: Frame) -> Flow {
    loop {
        c.cycles += 6;
        c.g[A2][0] = c.g[S0][0];
        c.g[T1][0] = Addr(frame.at(c, LOBBY_SORT_COMPARE)).lw(c);
        let compare = r32(c, T1);
        c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_USER)).lw(c);
        call_ptr(c, compare, 0x003e_f318)?;
        if c.g[V0][0] as i64 > 0 {
            c.g[S6][0] = addu(c.g[S6][0], LOBBY_SORT_INDEX_BYTES);
            c.cycles += 1;
            Addr(r32(c, S6)).sw(c, c.g[S2][0]);
        } else {
            c.cycles += 4;
            c.g[V0][0] = Addr(r32(c, S6)).lw(c);
            c.g[V0][0] = addu(c.g[V0][0], 1);
            Addr(r32(c, S6)).sw(c, c.g[V0][0]);
        }
        c.cycles += 5;
        c.g[S3][0] = addu(c.g[S3][0], LOBBY_SORT_INDEX_BYTES);
        Addr(r32(c, S3)).sw(c, c.g[S0][0]);
        c.g[S0][0] = addu(c.g[S0][0], c.g[FP][0]);
        if c.g[S0][0] == c.g[S1][0] {
            break;
        }
        c.g[A1][0] = Addr(r32(c, S3)).lw(c);
        if back_edge_unwinds(c, LOBBY_SORT_SCAN_RUN) {
            return Err(Unwound);
        }
    }
    lobby_sort_after_scan(c, frame)
}

pub(crate) fn lobby_sort_after_scan(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 7;
    c.g[S6][0] = addu(c.g[S6][0], LOBBY_SORT_INDEX_BYTES);
    Addr(r32(c, S6)).off(LOBBY_SORT_INDEX_BYTES as u32).sw(c, 0);
    Addr(r32(c, S6)).sw(c, 0);
    c.g[V1][0] = Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).lw(c);
    c.g[V0][0] = Addr(r32(c, V1)).off(LOBBY_SORT_INDEX_BYTES as u32).lw(c);
    let multiple_runs = c.g[V0][0] != 0;
    c.g[A3][0] = 0;
    if multiple_runs {
        c.cycles += 3;
        c.g[T0][0] = sx(frame.at(c, LOBBY_SORT_POINTERS));
        c.g[V0][0] = c.g[A3][0] & 1;
        lobby_sort_merge(c, frame, LobbySortMergeStage::Pass)
    } else {
        lobby_sort_begin_permutation(c, frame)
    }
}

pub(crate) fn lobby_sort_merge(c: &mut Cpu, frame: Frame, mut stage: LobbySortMergeStage) -> Flow {
    loop {
        let mut has_pair = true;
        if stage == LobbySortMergeStage::Pass {
            c.cycles += 21;
            c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).lw(c);
            c.g[V1][0] = sx(r32(c, V0) << 2);
            c.g[S6][0] = Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).lw(c);
            c.g[A1][0] = Addr(r32(c, A0)).lw(c);
            c.g[V1][0] = addu(c.g[T0][0], c.g[V1][0]);
            c.g[V0][0] ^= 1;
            c.g[S3][0] = Addr(r32(c, V1)).lw(c);
            c.g[A2][0] = Addr(r32(c, A0)).off(LOBBY_SORT_INDEX_BYTES as u32).lw(c);
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[V1][0] = sx(r32(c, A1) << 2);
            c.g[V0][0] = addu(c.g[T0][0], c.g[V0][0]);
            c.g[S0][0] = addu(c.g[S3][0], c.g[V1][0]);
            c.g[A0][0] = sx(r32(c, A2) << 2);
            c.g[S1][0] = Addr(r32(c, V0)).lw(c);
            c.g[A3][0] = addu(c.g[A3][0], 1);
            c.g[S4][0] = addu(c.g[S0][0], c.g[A0][0]);
            Addr(frame.at(c, LOBBY_SORT_PASS)).sw(c, c.g[A3][0]);
            c.g[S5][0] = addu(c.g[S6][0], 2 * LOBBY_SORT_INDEX_BYTES);
            c.g[S2][0] = c.g[S3][0];
            has_pair = c.g[A1][0] != 0;
            c.g[S7][0] = c.g[S0][0];
            if has_pair {
                c.cycles += 1;
                stage = LobbySortMergeStage::Pair;
            }
        }

        while has_pair {
            lobby_sort_merge_pair(c, frame, stage)?;
            c.cycles += 13;
            c.g[S3][0] = c.g[S4][0];
            c.g[S6][0] = addu(c.g[S6][0], LOBBY_SORT_INDEX_BYTES);
            c.g[S2][0] = c.g[S3][0];
            c.g[A1][0] = Addr(r32(c, S5)).lw(c);
            c.g[S5][0] = c.g[A3][0];
            c.g[A2][0] = Addr(r32(c, S5)).lw(c);
            c.g[V0][0] = sx(r32(c, A1) << 2);
            c.g[S0][0] = addu(c.g[S3][0], c.g[V0][0]);
            c.g[S5][0] = addu(c.g[S5][0], LOBBY_SORT_INDEX_BYTES);
            c.g[V0][0] = sx(r32(c, A2) << 2);
            c.g[S7][0] = c.g[S0][0];
            has_pair = c.g[A1][0] != 0;
            c.g[S4][0] = addu(c.g[S0][0], c.g[V0][0]);
            if has_pair && back_edge_unwinds(c, LOBBY_SORT_MERGE_PAIR) {
                return Err(Unwound);
            }
            stage = LobbySortMergeStage::Pair;
        }

        c.cycles += 7;
        Addr(r32(c, S6)).off(LOBBY_SORT_INDEX_BYTES as u32).sw(c, 0);
        c.g[A3][0] = Addr(frame.at(c, LOBBY_SORT_PASS)).lw(c);
        Addr(r32(c, S6)).sw(c, 0);
        c.g[V1][0] = Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).lw(c);
        c.g[V0][0] = Addr(r32(c, V1)).off(LOBBY_SORT_INDEX_BYTES as u32).lw(c);
        let more_passes = c.g[V0][0] != 0;
        c.g[V0][0] = c.g[A3][0] & 1;
        if !more_passes {
            break;
        }
        if back_edge_unwinds(c, LOBBY_SORT_MERGE_PASS) {
            return Err(Unwound);
        }
        stage = LobbySortMergeStage::Pass;
    }
    lobby_sort_begin_permutation(c, frame)
}

pub(crate) fn lobby_sort_merge_pair(c: &mut Cpu, frame: Frame, stage: LobbySortMergeStage) -> Flow {
    let mut advance_right = stage == LobbySortMergeStage::AdvanceRight;
    if stage == LobbySortMergeStage::Pair {
        c.cycles += 3;
        c.g[V1][0] = addu(c.g[A1][0], c.g[A2][0]);
        let left_empty = c.g[S3][0] == c.g[S0][0];
        c.g[A3][0] = addu(c.g[S5][0], LOBBY_SORT_INDEX_BYTES);
        if left_empty {
            c.cycles += 2;
            if c.g[S3][0] == c.g[S4][0] {
                Addr(r32(c, S6)).sw(c, c.g[V1][0]);
                return Ok(());
            }
            c.cycles += 2;
            c.g[V0][0] = Addr(r32(c, S0)).lw(c);
            advance_right = true;
        }
    }

    loop {
        if !advance_right {
            c.cycles += 2;
            let right_nonempty = c.g[S0][0] != c.g[S4][0];
            if right_nonempty {
                c.g[A1][0] = Addr(r32(c, S2)).lw(c);
                c.cycles += 11;
                c.g[A2][0] = Addr(r32(c, S0)).lw(c);
                c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_USER)).lw(c);
                c.g[T1][0] = Addr(frame.at(c, LOBBY_SORT_COMPARE)).lw(c);
                frame.save(c, V1, LOBBY_SORT_SAVE_RUN_SUM);
                frame.save(c, A3, LOBBY_SORT_SAVE_NEXT_PAIR);
                let compare = r32(c, T1);
                frame.save(c, T0, LOBBY_SORT_SAVE_POINTERS);
                call_ptr(c, compare, 0x003e_f418)?;
                frame.restore(c, V1, LOBBY_SORT_SAVE_RUN_SUM);
                frame.restore(c, A3, LOBBY_SORT_SAVE_NEXT_PAIR);
                advance_right = c.g[V0][0] as i64 > 0;
                frame.restore(c, T0, LOBBY_SORT_SAVE_POINTERS);
            }
            if advance_right {
                c.cycles += 1;
                c.g[V0][0] = Addr(r32(c, S0)).lw(c);
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr(r32(c, S2)).lw(c);
                c.g[S2][0] = addu(c.g[S2][0], LOBBY_SORT_INDEX_BYTES);
            }
        }
        if advance_right {
            c.cycles += 1;
            c.g[S0][0] = addu(c.g[S0][0], LOBBY_SORT_INDEX_BYTES);
        }

        c.cycles += 3;
        Addr(r32(c, S1)).sw(c, c.g[V0][0]);
        let left_nonempty = c.g[S2][0] != c.g[S7][0];
        c.g[S1][0] = addu(c.g[S1][0], LOBBY_SORT_INDEX_BYTES);
        if left_nonempty {
            advance_right = false;
            if back_edge_unwinds(c, LOBBY_SORT_PICK_ENTRY) {
                return Err(Unwound);
            }
        } else {
            c.cycles += 2;
            if c.g[S0][0] == c.g[S4][0] {
                break;
            }
            c.g[V0][0] = Addr(r32(c, S0)).lw(c);
            advance_right = true;
            if back_edge_unwinds(c, LOBBY_SORT_ADVANCE_RIGHT) {
                return Err(Unwound);
            }
        }
    }
    c.cycles += 1;
    Addr(r32(c, S6)).sw(c, c.g[V1][0]);
    Ok(())
}

pub(crate) fn lobby_sort_begin_permutation(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 2;
    let already_ordered = c.g[A3][0] == 0;
    c.g[V0][0] = c.g[A3][0] & 1;
    if !already_ordered {
        c.cycles += 7;
        c.g[V1][0] = sx(frame.at(c, LOBBY_SORT_POINTERS));
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_COUNT)).lw(c);
        c.g[V1][0] = addu(c.g[V1][0], c.g[V0][0]);
        c.g[S4][0] = 0;
        let has_items = c.g[A0][0] as i64 > 0;
        c.g[S3][0] = Addr(r32(c, V1)).lw(c);
        if has_items {
            c.cycles += 2;
            c.g[V0][0] = sx(r32(c, S4) << 2);
            return lobby_sort_permute(c, frame, false);
        }
    }
    lobby_sort_free(c, frame)
}

pub(crate) fn lobby_sort_permute(c: &mut Cpu, frame: Frame, mut resume_rotation: bool) -> Flow {
    loop {
        let mut has_entry = true;
        let mut rotate = resume_rotation;
        if !resume_rotation {
            c.cycles += 4;
            c.g[S0][0] = addu(c.g[V0][0], c.g[S3][0]);
            c.g[A1][0] = Addr(r32(c, S0)).lw(c);
            has_entry = c.g[A1][0] != 0;
            c.g[S5][0] = addu(c.g[S4][0], 1);
            if has_entry {
                c.cycles += 5;
                c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_ITEM_SCRATCH)).lw(c);
                c.g[A2][0] = c.g[FP][0];
                call_ptr(c, MEMCPY.addr, 0x003e_f4ec)?;

                c.cycles += 7;
                c.g[V1][0] = Addr(r32(c, S0)).lw(c);
                c.g[T1][0] = Addr(frame.at(c, LOBBY_SORT_ITEMS)).lw(c);
                c.g[V1][0] = sx(r32(c, V1).wrapping_sub(r32(c, T1)));
                c.div(0, V1, FP);
                c.g[S2][0] = c.lo[0];
                rotate = c.g[S2][0] != c.g[S4][0];
                c.g[S0][0] = c.g[S4][0];
                if rotate {
                    c.cycles += 2;
                    c.g[S0][0] = sx(r32(c, S0) << 2);
                }
            }
        }

        if has_entry {
            while rotate {
                c.cycles += 10;
                c.g[S1][0] = sx(r32(c, S2) << 2);
                c.g[S0][0] = addu(c.g[S0][0], c.g[S3][0]);
                c.g[S1][0] = addu(c.g[S1][0], c.g[S3][0]);
                c.g[A0][0] = Addr(r32(c, S0)).lw(c);
                c.g[A2][0] = c.g[FP][0];
                c.g[A1][0] = Addr(r32(c, S1)).lw(c);
                call_ptr(c, MEMCPY.addr, 0x003e_f534)?;
                Addr(r32(c, S0)).sw(c, 0);

                c.cycles += 8;
                c.g[S0][0] = c.g[S2][0];
                c.g[V0][0] = Addr(r32(c, S1)).lw(c);
                c.g[V1][0] = Addr(frame.at(c, LOBBY_SORT_ITEMS)).lw(c);
                c.g[V0][0] = sx(r32(c, V0).wrapping_sub(r32(c, V1)));
                c.div(0, V0, FP);
                c.g[S2][0] = c.lo[0];
                rotate = c.g[S2][0] != c.g[S4][0];
                if rotate {
                    c.g[S0][0] = sx(r32(c, S0) << 2);
                    if back_edge_unwinds(c, LOBBY_SORT_ROTATE_ENTRY) {
                        return Err(Unwound);
                    }
                }
            }

            c.cycles += 7;
            c.g[S0][0] = sx(r32(c, S0) << 2);
            c.g[A1][0] = Addr(frame.at(c, LOBBY_SORT_ITEM_SCRATCH)).lw(c);
            c.g[S0][0] = addu(c.g[S0][0], c.g[S3][0]);
            c.g[A2][0] = c.g[FP][0];
            c.g[A0][0] = Addr(r32(c, S0)).lw(c);
            call_ptr(c, MEMCPY.addr, 0x003e_f578)?;
            Addr(r32(c, S0)).sw(c, 0);
        }

        c.cycles += 5;
        c.g[V1][0] = Addr(frame.at(c, LOBBY_SORT_COUNT)).lw(c);
        c.g[S4][0] = c.g[S5][0];
        c.g[V0][0] = ((c.g[S4][0] as i64) < c.g[V1][0] as i64) as u64;
        let more = c.g[V0][0] != 0;
        c.g[V0][0] = sx(r32(c, S4) << 2);
        if !more {
            break;
        }
        if back_edge_unwinds(c, LOBBY_SORT_MOVE_ENTRY) {
            return Err(Unwound);
        }
        resume_rotation = false;
    }
    lobby_sort_free(c, frame)
}

pub(crate) fn lobby_sort_free(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 3;
    c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_RUN_LENGTHS)).lw(c);
    let heap_runs = c.g[A0][0] != c.g[SP][0];
    c.g[T1][0] = Addr(frame.at(c, LOBBY_SORT_ITEM_SCRATCH)).lw(c);
    if heap_runs {
        c.cycles += 7;
        call_ptr(c, callee::LOBBY_MEM_FREE.addr, 0x003e_f5a4)?;
        c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_POINTERS)).lw(c);
        call_ptr(c, callee::LOBBY_MEM_FREE.addr, 0x003e_f5ac)?;
        c.g[A0][0] = Addr(frame.at(c, LOBBY_SORT_POINTERS_ALT)).lw(c);
        call_ptr(c, callee::LOBBY_MEM_FREE.addr, 0x003e_f5b4)?;
        c.g[T1][0] = Addr(frame.at(c, LOBBY_SORT_ITEM_SCRATCH)).lw(c);
    }
    c.cycles += 3;
    c.g[V0][0] = Addr(frame.at(c, LOBBY_SORT_STACK_SCRATCH)).lw(c);
    let heap_item = c.g[T1][0] != c.g[V0][0];
    frame.restore(c, S0, LOBBY_SORT_SAVE_S0);
    if heap_item {
        c.cycles += 2;
        c.g[A0][0] = c.g[T1][0];
        call_ptr(c, callee::LOBBY_MEM_FREE.addr, 0x003e_f5cc)?;
        c.cycles += 1;
        frame.restore(c, S0, LOBBY_SORT_SAVE_S0);
    }
    lobby_sort_return(c, frame);
    Ok(())
}

pub(crate) fn lobby_sort_return(c: &mut Cpu, frame: Frame) {
    c.cycles += 11;
    frame.restore(c, S1, LOBBY_SORT_SAVE_S1);
    frame.restore(c, S2, LOBBY_SORT_SAVE_S2);
    frame.restore(c, S3, LOBBY_SORT_SAVE_S3);
    frame.restore(c, S4, LOBBY_SORT_SAVE_S4);
    frame.restore(c, S5, LOBBY_SORT_SAVE_S5);
    frame.restore(c, S6, LOBBY_SORT_SAVE_S6);
    frame.restore(c, S7, LOBBY_SORT_SAVE_S7);
    frame.restore(c, FP, LOBBY_SORT_SAVE_FP);
    frame.restore_ra(c, LOBBY_SORT_SAVE_RA);
    frame.close(c);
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

/// `time_t ds_timetosecs(struct tm *t)` (0x3eb090): the seconds for a
/// date/time record, found by bisecting `ds_secstotime` (about 32 rounds;
/// the head checks events).
pub fn ds_timetosecs(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S2, 0x50);
        frame.save(c, S0, 0x70);
        c.g[S2][0] = 0xffff_ffff_ffff_0000;
        frame.save(c, S3, 0x40);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x60);
        c.g[S3][0] = 0;
        frame.save_ra(c, 0x30);
        c.g[S2][0] |= 0xffff;
        c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S2][0] as u32));
        // Every exit below leaves `v0` ready except the converged
        // mismatch, which returns zero as-is.
        let mut shift = true;
        loop {
            c.cycles += 10;
            c.g[A0][0] = c.g[SP][0];
            // From the distance: for a date past 2038-01-19 03:14:07 the sum of the bounds does not
            // fit, and the original never ends.
            let [low, high] = [S3, S2].map(|r| c.g[r][0] as u32);
            c.g[S1][0] = sx(low.wrapping_add(high.wrapping_sub(low) >> 1));
            c.g[A1][0] = c.g[S1][0] << 32;
            c.g[A1][0] >>= 32;
            callee::DS_SECSTOTIME.call(c, 0x003e_b0d4)?;
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
            if c.g[V1][0] == 0 {
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                if c.g[V1][0] == 0 {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    if c.g[V1][0] == 0 {
                        c.cycles += 5;
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                        if c.g[V1][0] == 0 {
                            c.cycles += 5;
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                            if c.g[V1][0] == 0 {
                                c.cycles += 5;
                                c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                                c.g[V0][0] = c.g[S1][0] << 32;
                                if c.g[V1][0] == 0 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            // Mismatch: halve the range toward the target.
            c.cycles += 2;
            // Before the first or after the last second the step would wrap, and the original starts
            // over. There is no such time.
            let at_end = if (c.g[V1][0] as i64) <= 0 {
                u32::MAX
            } else {
                0
            };
            if c.g[S1][0] as u32 == at_end {
                c.g[V0][0] = 0;
                shift = false;
                break;
            }
            if (c.g[V1][0] as i64) <= 0 {
                c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
            } else {
                c.cycles += 1;
                c.g[S2][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
            }
            c.cycles += 3;
            c.g[V0][0] = (c.g[S2][0] < c.g[S3][0]) as u64;
            if c.g[V0][0] == 0 {
                c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S2][0] as u32));
                if event_due(c) {
                    deliver_event_here(c, 0x003e_b0c0);
                }
                continue;
            }
            c.cycles += 2;
            if c.g[V1][0] != 0 {
                c.g[V0][0] = 0;
                shift = false;
                break;
            }
            c.cycles += 1;
            c.g[V0][0] = c.g[S1][0] << 32;
            break;
        }
        if shift {
            c.cycles += 1;
            c.g[V0][0] >>= 32;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore_ra(c, 0x30);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}
// Small lobby allocators and event forwarding.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_paths;
    use crate::difftest::check_paths_lohi;
    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;
    use crate::difftest::fill;
    use crate::difftest::fresh;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use core::ptr::addr_of_mut;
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

    #[test]
    fn net_conn_disconnect_matches() {
        check(
            ee::s14::f_003f40b8__generated,
            net_conn_disconnect,
            8,
            &|c, seed| {
                net_clock_fixture(c, seed, 0x003f_40b8);
                c.bus.write32(GAME_GP + NET_CONN_HANDLE_GP, seed);
            },
        );
    }

    pub(crate) const NET_STATUS_RPC_STARTED_GP: u32 = 0x1ac0;

    pub(crate) const NET_STATUS_TEST_BUFFER: u32 = DATA + 0x100;

    pub(crate) const DIRTY_RPC_COMMANDS_BEGIN: u32 = 0x4d88;

    pub(crate) const DIRTY_RPC_COMMANDS_END: u32 = 0x4d8c;

    pub(crate) fn net_status_no_rpc_commands(c: &mut Cpu) {
        c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_COMMANDS_BEGIN, 0);
        c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_COMMANDS_END, 0);
    }

    #[test]
    fn net_conn_mac_matches() {
        check_paths(
            ee::s14::f_003f3f78__generated,
            net_conn_mac,
            8,
            &[16, 203],
            &|c, seed| {
                let mut rng = net_clock_fixture(c, seed, 0x003f_3f78);
                elf_image(c);
                net_status_no_rpc_commands(c);
                let cache = NET_MAC_CACHE_BASE as u32 + NET_MAC_CACHE_OFFSET;
                fill(c, &mut rng, cache, 4);
                c.bus.write8(cache, if seed % 2 == 0 { 0 } else { b'$' });
                let bytes = frame_addr_for_fixture(c, NET_MAC_FRAME, 0);
                for index in 0..6 {
                    c.bus.write8(bytes + index, (seed * 31 + index * 37) as u8);
                }
            },
        );
    }

    pub(crate) fn frame_addr_for_fixture(c: &Cpu, frame_size: u32, offset: u32) -> u32 {
        r32(c, SP) - frame_size + offset
    }

    pub(crate) fn net_conn_status_fixture(c: &mut Cpu, seed: u32) -> Rng {
        let mut rng = net_clock_fixture(c, seed, NET_CONN_STATUS_ENTRY);
        let selector = [
            NET_STATUS_OPEN,
            NET_STATUS_ONLINE,
            NET_STATUS_CONNECTION,
            NET_STATUS_HOST,
            NET_STATUS_ADDRESS,
            NET_STATUS_MAC,
            NET_STATUS_BROADBAND,
            NET_STATUS_TYPE,
            0,
        ][seed as usize % 9];
        c.g[A0][0] = selector;
        c.g[A1][0] = sx(NET_STATUS_TEST_BUFFER);
        c.g[A2][0] = 16;
        c.bus.write32(GAME_GP + NET_CONN_OPEN_GP, seed / 9);
        c.bus.write32(GAME_GP + NET_CONN_HANDLE_GP, seed / 9 + 1);
        fill(c, &mut rng, NET_STATUS_TEST_BUFFER, 4);
        let result = [0, 4, 0xffff_ffff][seed as usize / 9 % 3];
        let word = frame_addr_for_fixture(c, NET_CONN_STATUS_FRAME, NET_RPC_REPLY_WORD);
        let other = frame_addr_for_fixture(c, NET_CONN_STATUS_FRAME, NET_RPC_STATUS_WORD);
        c.bus.write32(word, result);
        c.bus.write32(other, result.wrapping_add(37));
        rng
    }

    #[test]
    fn net_conn_status_matches() {
        check_paths(
            ee::s14::f_003f3cc0__generated,
            net_conn_status,
            27,
            &[21, 113, 115, 119, 121, 123, 133, 130, 41],
            &|c, seed| {
                net_conn_status_fixture(c, seed);
            },
        );
    }

    driven!(generated_net_conn_status, ee::s14::f_003f3cc0__generated);

    driven!(hand_net_conn_status, net_conn_status);

    #[test]
    fn net_conn_status_events() {
        let setup = |c: &mut Cpu, seed| {
            let mut rng = net_conn_status_fixture(c, 6 + 9 * seed);
            let mode = schedule(c, &mut rng, seed, NET_CONN_STATUS_ENTRY);
            if mode != Events::Off {
                // After the request, during the broadband result rewrite.
                c.next_event = c.cycles + 121;
            }
            mode
        };
        require_lobby_resume(
            ee::s14::f_003f3cc0__generated,
            net_conn_status,
            NET_CONN_STATUS_BROADBAND_HEAD,
            &|c| setup(c, 1),
        );
        check_events(generated_net_conn_status, hand_net_conn_status, 9, &setup);
    }

    #[test]
    fn net_conn_connect_matches() {
        check(
            ee::s14::f_003f3c50__generated,
            net_conn_connect,
            8,
            &|c, seed| {
                net_clock_fixture(c, seed, 0x003f_3c50);
                c.g[A0][0] = sx(DATA);
                c.bus.write32(GAME_GP + NET_CONN_HANDLE_GP, seed);
                let word = frame_addr_for_fixture(c, 0x50, NET_RPC_REPLY_WORD);
                c.bus.write32(word, seed.wrapping_sub(2));
            },
        );
    }

    #[test]
    fn net_conn_query_matches() {
        socket_lookup_install_fakes();
        check(
            ee::s14::f_003f3bc8__generated,
            net_conn_query,
            8,
            &|c, seed| {
                let mut rng = net_clock_fixture(c, seed, 0x003f_3bc8);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(NET_STATUS_TEST_BUFFER);
                c.g[A2][0] = u64::from(seed % 3);
                fill(c, &mut rng, NET_STATUS_TEST_BUFFER, 8);
                c.bus.write32(GAME_GP + NET_CONN_HANDLE_GP, seed);
                let word = frame_addr_for_fixture(c, 0x70, NET_RPC_REPLY_WORD);
                c.bus.write32(word, seed.wrapping_sub(2));
                // `DirtyRpc_Call` only reaches its send path with a registered command, so the
                // call is logged instead, with every register it receives.
                c.bus.write32(RPC_CALL_LOG_GATE, LOOKUP_TEST_MAGIC);
                c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
            },
        );
    }

    pub(crate) const STARTUP_FAKE_GATE: u32 = DATA + 0xf7380;

    pub(crate) const STARTUP_FAKE_MAGIC: u32 = 0x003f_3b18;

    /// Charges the lookup fakes' cycle cost on purpose: both stand in for a short guest call.
    pub(crate) fn startup_fake_call(c: &mut Cpu, address: u32) {
        let cycles = c.cycles;
        let return_pc = r32(c, RA);
        fakes::fake(c, address, return_pc);
        c.cycles = cycles + LOOKUP_FAKE_CYCLES;
    }

    pub(crate) fn startup_fake_dirty_rpc_startup(c: &mut Cpu) {
        if c.bus.read32(STARTUP_FAKE_GATE) != STARTUP_FAKE_MAGIC {
            return fall_back(
                c,
                prev_cell(startup_fake_dirty_rpc_startup),
                ee::s14::f_003f5000__generated,
            );
        }
        startup_fake_call(c, 0x003f_5000);
    }

    pub(crate) fn startup_fake_dirty_rpc_init_iop(c: &mut Cpu) {
        if c.bus.read32(STARTUP_FAKE_GATE) != STARTUP_FAKE_MAGIC {
            return fall_back(
                c,
                prev_cell(startup_fake_dirty_rpc_init_iop),
                ee::s14::f_003f4d68__generated,
            );
        }
        startup_fake_call(c, 0x003f_4d68);
    }

    #[test]
    fn net_conn_startup_matches() {
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003F5000),
            startup_fake_dirty_rpc_startup,
            prev_cell(startup_fake_dirty_rpc_startup),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003F4D68),
            startup_fake_dirty_rpc_init_iop,
            prev_cell(startup_fake_dirty_rpc_init_iop),
        );
        check_paths(
            ee::s14::f_003f3b18__generated,
            net_conn_startup,
            16,
            &[14, 106, 119],
            &|c, seed| {
                net_clock_fixture(c, seed, 0x003f_3b18);
                c.g[A0][0] = sx(DATA);
                c.bus.write32(GAME_GP + NET_CONN_OPEN_GP, seed % 2);
                // Half of the seeds find the RPC service not yet started, which brings it up
                // through `DirtyRpc_Startup` and `DirtyRpc_InitIop`, both faked.
                let started = seed / 8 % 2;
                c.bus.write32(GAME_GP + NET_STATUS_RPC_STARTED_GP, started);
                c.bus.write32(STARTUP_FAKE_GATE, STARTUP_FAKE_MAGIC);
                c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
            },
        );
    }

    pub(crate) const LOOKUP_TEST_GATE: u32 = DATA + 0xf7350;

    pub(crate) const LOOKUP_TEST_ALLOC: u32 = LOOKUP_TEST_GATE + 4;

    pub(crate) const LOOKUP_TEST_STATUS: u32 = LOOKUP_TEST_GATE + 8;

    pub(crate) const LOOKUP_TEST_MAGIC: u32 = u32::from_be_bytes(*b"LOOK");

    pub(crate) const LOOKUP_TEST_OBJECT: u32 = DATA + 0x200;

    pub(crate) const LOOKUP_FAKE_CYCLES: u64 = 4;

    pub(crate) fn lookup_log_call(c: &mut Cpu, address: u32) {
        let cycles = c.cycles;
        let return_pc = r32(c, RA);
        fakes::fake(c, address, return_pc);
        c.cycles = cycles + LOOKUP_FAKE_CYCLES;
    }

    pub(crate) fn lookup_fake_allocate(c: &mut Cpu) {
        if c.bus.read32(LOOKUP_TEST_GATE) != LOOKUP_TEST_MAGIC {
            return fall_back(
                c,
                prev_cell(lookup_fake_allocate),
                ee::s10::f_00317e30__generated,
            );
        }
        lookup_log_call(c, 0x0031_7e30);
        c.g[V0][0] = sx(c.bus.read32(LOOKUP_TEST_ALLOC));
    }

    pub(crate) fn lookup_fake_free(c: &mut Cpu) {
        if c.bus.read32(LOOKUP_TEST_GATE) != LOOKUP_TEST_MAGIC {
            return fall_back(
                c,
                prev_cell(lookup_fake_free),
                ee::s10::f_00317e98__generated,
            );
        }
        lookup_log_call(c, 0x0031_7e98);
    }

    pub(crate) fn lookup_finish_after_memset(c: &mut Cpu) {
        let object = r32(c, A0);
        let called_for_lookup = c.bus.read32(LOOKUP_TEST_GATE) == LOOKUP_TEST_MAGIC
            && object == LOOKUP_TEST_OBJECT
            && r32(c, A2) == LOOKUP_SIZE;
        let return_pc = r32(c, RA);
        fall_back(
            c,
            prev_cell(lookup_finish_after_memset),
            ee::s15::f_00416210__generated,
        );
        if called_for_lookup && c.pc == return_pc {
            let status = c.bus.read32(LOOKUP_TEST_STATUS);
            if status != 0 {
                // Supply the reply an IOP lookup would leave in the object.
                c.bus.write32(object + LOOKUP_STATUS, status);
                c.bus.write32(object + LOOKUP_ADDRESS, 0x7f00_0001);
            }
        }
    }

    pub(crate) const LOOKUP_TEST_PENDING: u32 = LOOKUP_TEST_GATE + 12;

    pub(crate) const LOOKUP_TEST_POLLS: u32 = LOOKUP_TEST_GATE + 16;

    pub(crate) const RPC_CALL_LOG_GATE: u32 = LOOKUP_TEST_GATE + 20;

    pub(crate) const LOOKUP_TEST_EVENT: u32 = LOOKUP_TEST_GATE + 24;

    /// The return address of the status request in `SocketLookup_Done`, the completion poll.
    pub(crate) const LOOKUP_DONE_POLL_RA: u32 = 0x003f_38d0;

    /// Stands in for `DirtyRpc_Call`: with `RPC_CALL_LOG_GATE` set it only logs the call's
    /// registers, so a test can see every argument; with `LOOKUP_TEST_PENDING` set it also answers
    /// the first completion poll with "not yet" (status 0) and every later one with a finished
    /// lookup.
    pub(crate) fn lookup_fake_rpc_call(c: &mut Cpu) {
        let pending = c.bus.read32(LOOKUP_TEST_GATE) == LOOKUP_TEST_MAGIC
            && c.bus.read32(LOOKUP_TEST_PENDING) == 1;
        if !pending && c.bus.read32(RPC_CALL_LOG_GATE) != LOOKUP_TEST_MAGIC {
            return fall_back(
                c,
                prev_cell(lookup_fake_rpc_call),
                ee::s14::f_003f4c68__generated,
            );
        }
        let from_poll = r32(c, RA) == LOOKUP_DONE_POLL_RA;
        lookup_log_call(c, 0x003f_4c68);
        if !pending || !from_poll {
            return;
        }
        let polls = c.bus.read32(LOOKUP_TEST_POLLS);
        c.bus.write32(LOOKUP_TEST_POLLS, polls + 1);
        if polls == 0 {
            c.bus.write32(LOOKUP_TEST_OBJECT + LOOKUP_STATUS, 0);
            if c.bus.read32(LOOKUP_TEST_EVENT) == 1 {
                // Make the event due as the first poll returns, so the retry's own check takes it.
                c.next_event = c.cycles;
            }
        } else {
            c.bus.write32(LOOKUP_TEST_OBJECT + LOOKUP_STATUS, 1);
            c.bus
                .write32(LOOKUP_TEST_OBJECT + LOOKUP_ADDRESS, 0x7f00_0001);
        }
    }

    pub(crate) fn socket_lookup_install_fakes() {
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003F4C68),
            lookup_fake_rpc_call,
            prev_cell(lookup_fake_rpc_call),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            lookup_fake_allocate,
            prev_cell(lookup_fake_allocate),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            lookup_fake_free,
            prev_cell(lookup_fake_free),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416210),
            lookup_finish_after_memset,
            prev_cell(lookup_finish_after_memset),
        );
    }

    driven!(generated_socket_lookup_sync, ee::s14::f_003f3ab8__generated);

    pub(crate) const CIPHER_TEST_INPUT: u32 = DATA + 0x300;

    pub(crate) const CIPHER_TEST_OUTPUT: u32 = DATA + 0x400;

    pub(crate) const CIPHER_DECRYPT_ENTRY: u32 = 0x003f_3748;

    pub(crate) const CIPHER_ENCRYPT_ENTRY: u32 = 0x003f_35d0;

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

    pub(crate) fn lobby_encrypt_string_fixture(c: &mut Cpu, seed: u32) -> Rng {
        let rng = lobby_cipher_string_fixture(c, seed, CIPHER_ENCRYPT_ENTRY);
        match seed / 5 % 4 {
            0 => c.g[A2][0] = 0,
            1 => c.bus.write8(CIPHER_TEST_INPUT, 0),
            2 => {
                c.bus.write8(CIPHER_TEST_INPUT, b'A');
                c.bus.write8(CIPHER_TEST_INPUT + 1, 0xff);
            }
            _ => {
                c.bus.write8(CIPHER_TEST_INPUT, b'A');
                c.bus.write8(CIPHER_TEST_INPUT + 1, b'B');
            }
        }
        c.bus.write8(CIPHER_TEST_INPUT + 2, 0);
        rng
    }

    #[test]
    fn lobby_encrypt_string_matches() {
        // A byte from input costs 71 cycles and a padding byte costs 116.
        // All runs start with the same three cipher initializations.
        const NO_OUTPUT: u64 = 11750;
        const INPUT_BYTE: u64 = 71;
        const PAD_BYTE: u64 = 116;
        const LOOP_ENTRY: u64 = 1;
        check_paths_lohi(
            ee::s14::f_003f35d0__generated,
            lobby_encrypt_string,
            20,
            &[
                NO_OUTPUT,
                NO_OUTPUT + LOOP_ENTRY + INPUT_BYTE,
                NO_OUTPUT + LOOP_ENTRY + PAD_BYTE,
                NO_OUTPUT + LOOP_ENTRY + 2 * INPUT_BYTE,
                NO_OUTPUT + LOOP_ENTRY + INPUT_BYTE + PAD_BYTE,
                NO_OUTPUT + LOOP_ENTRY + 2 * PAD_BYTE,
            ],
            &|c, seed| {
                lobby_encrypt_string_fixture(c, seed);
            },
        );
    }

    driven!(
        generated_lobby_encrypt_string,
        ee::s14::f_003f35d0__generated
    );

    driven!(hand_lobby_encrypt_string, lobby_encrypt_string);

    #[test]
    fn lobby_encrypt_string_events() {
        check_events(
            generated_lobby_encrypt_string,
            hand_lobby_encrypt_string,
            9,
            &|c, seed| {
                let mut rng = lobby_encrypt_string_fixture(c, 19);
                let mode = schedule(c, &mut rng, seed, CIPHER_ENCRYPT_ENTRY);
                if mode != Events::Off {
                    c.next_event = c.cycles + 11800;
                }
                mode
            },
        );
    }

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

    pub(crate) fn lobby_hash_memory_ranges_fixture(c: &mut Cpu, seed: u32) -> Rng {
        let rng = prepare_text(c, 0x003e_fd30, seed);
        let input: &[u8] = match seed % 11 {
            0 => b"",
            1 => b"0:800103\0",
            2 => b"800101:0\0",
            3 => b"8000ff:800102\0",
            4 => b"800103:800110\0",
            5 => b"800103:800102\0",
            6 => b"800101:800104\0",
            7 => b"800101:800104,800105:800107\0",
            // A range starting exactly at the allowed minimum, and an empty one.
            9 => b"800100:800104\0",
            10 => b"800103:800103\0",
            _ => b"800102\0",
        };
        fill_bytes(c, TEXT_INPUT, input);
        fill_bytes(c, DATA + 0x100, b"memory span");
        if seed % 11 == 8 {
            // A missing colon leaves the caller's end slot unchanged.
            c.bus
                .write32(crate::difftest::SP - 0xd0 + LOBBY_HASH_END, DATA + 0x10b);
        }
        c.bus.write32(GAME_GP + LOBBY_HASH_MINIMUM_GP, DATA + 0x100);
        c.bus.write32(GAME_GP + LOBBY_HASH_LIMIT_GP, DATA + 0x110);
        c.g[A0][0] = sx(if input.is_empty() { 0 } else { TEXT_INPUT });
        c.g[A1][0] = (!input.is_empty()) as u64;
        c.g[A2][0] = sx(TEXT_OUTPUT);
        c.g[A3][0] = MD5_DIGEST_BYTES;
        rng
    }

    #[test]
    fn lobby_hash_memory_ranges_matches() {
        check_paths(
            ee::s14::f_003efd30__generated,
            lobby_hash_memory_ranges,
            11,
            &[1909, 2075, 2078, 2194, 2183, 2185, 2228, 2484, 2125],
            &|c, seed| {
                lobby_hash_memory_ranges_fixture(c, seed);
            },
        );
    }

    driven!(
        lobby_hash_memory_ranges_generated_driven,
        ee::s14::f_003efd30__generated
    );

    driven!(
        lobby_hash_memory_ranges_hand_driven,
        lobby_hash_memory_ranges
    );

    #[test]
    fn lobby_hash_memory_ranges_events() {
        check_events(
            lobby_hash_memory_ranges_generated_driven,
            lobby_hash_memory_ranges_hand_driven,
            6,
            &|c, seed| {
                let mut rng = lobby_hash_memory_ranges_fixture(c, 7);
                let mode = schedule(c, &mut rng, seed, 0x003e_fd30);
                if mode != Events::Off {
                    c.next_event = c.cycles + 350;
                }
                mode
            },
        );
    }

    driven!(
        lobby_parse_hex_generated_driven,
        ee::s14::f_003efc68__generated
    );

    pub(crate) fn require_lobby_resume(
        generated: GuestFn,
        hand: GuestFn,
        head: u32,
        setup: &dyn Fn(&mut Cpu) -> Events,
    ) {
        for test in [generated, hand] {
            let mut c = fresh();
            assert_eq!(setup(&mut c), Events::Unwind);
            test(&mut c);
            assert_eq!(c.pc, head | crate::difftest::events::UNWIND);
        }
    }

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

    pub(crate) const LOBBY_SORT_TEST_GATE: u32 = DATA + 0x33000;

    pub(crate) const LOBBY_SORT_TEST_ALLOCATIONS: u32 = LOBBY_SORT_TEST_GATE + 4;

    pub(crate) const LOBBY_SORT_TEST_FREES: u32 = LOBBY_SORT_TEST_GATE + 8;

    pub(crate) const LOBBY_SORT_TEST_MAGIC: u32 = 0xb86d_2e91;

    pub(crate) const LOBBY_SORT_TEST_ITEMS: u32 = DATA + 0x34000;

    pub(crate) const LOBBY_SORT_TEST_HEAP: u32 = DATA + 0x38000;

    pub(crate) const LOBBY_SORT_TEST_ALLOCATION_BYTES: u32 = 0x1000;

    pub(crate) fn lobby_sort_compare(c: &mut Cpu) {
        use crate::difftest::fakes;
        if c.bus.read32(LOBBY_SORT_TEST_GATE) != LOBBY_SORT_TEST_MAGIC {
            fakes::fall_back(
                c,
                fakes::prev_cell(lobby_sort_compare),
                ee::s15::f_004165a8__generated,
            );
            return;
        }
        c.cycles += 1;
        let left = c.bus.read8(r32(c, A1)) as i32;
        let right = c.bus.read8(r32(c, A2)) as i32;
        c.g[V0][0] = sx(left.wrapping_sub(right) as u32);
        ret(c);
    }

    pub(crate) fn lobby_sort_alloc(c: &mut Cpu) {
        use crate::difftest::fakes;
        if c.bus.read32(LOBBY_SORT_TEST_GATE) != LOBBY_SORT_TEST_MAGIC {
            fakes::fall_back(
                c,
                fakes::prev_cell(lobby_sort_alloc),
                ee::s10::f_00317e30__generated,
            );
            return;
        }
        let index = c.bus.read32(LOBBY_SORT_TEST_ALLOCATIONS);
        assert!(index < 4);
        assert!(r32(c, A0) <= LOBBY_SORT_TEST_ALLOCATION_BYTES);
        c.bus.write32(LOBBY_SORT_TEST_ALLOCATIONS, index + 1);
        c.g[V0][0] = sx(LOBBY_SORT_TEST_HEAP + index * LOBBY_SORT_TEST_ALLOCATION_BYTES);
        c.cycles += 1;
        ret(c);
    }

    pub(crate) fn lobby_sort_free_test(c: &mut Cpu) {
        use crate::difftest::fakes;
        if c.bus.read32(LOBBY_SORT_TEST_GATE) != LOBBY_SORT_TEST_MAGIC {
            fakes::fall_back(
                c,
                fakes::prev_cell(lobby_sort_free_test),
                ee::s10::f_00317e98__generated,
            );
            return;
        }
        let index = c.bus.read32(LOBBY_SORT_TEST_FREES);
        assert_eq!(
            r32(c, A0),
            LOBBY_SORT_TEST_HEAP + index * LOBBY_SORT_TEST_ALLOCATION_BYTES
        );
        c.bus.write32(LOBBY_SORT_TEST_FREES, index + 1);
        c.cycles += 1;
        ret(c);
    }

    pub(crate) fn lobby_sort_test_hooks() {
        use crate::difftest::fakes::{hook, prev_cell};
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            lobby_sort_compare,
            prev_cell(lobby_sort_compare),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            lobby_sort_alloc,
            prev_cell(lobby_sort_alloc),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            lobby_sort_free_test,
            prev_cell(lobby_sort_free_test),
        );
    }

    pub(crate) fn lobby_merge_sort_fixture(c: &mut Cpu, seed: u32) -> Rng {
        let mut rng = prepare_text(c, 0x003e_f210, seed);
        let (count, width, keys): (u32, u32, &[u8]) = match seed % 12 {
            0 => (0, 4, &[]),
            1 => (1, 4, &[5]),
            2 => (2, 0, &[3, 1]),
            3 => (2, 4, &[1, 2]),
            4 => (4, 4, &[4, 3, 2, 1]),
            5 => (5, 4, &[1, 4, 2, 5, 6]),
            6 => (3, 4, &[3, 1, 2]),
            7 => (6, 4, &[2, 4, 1, 2, 3, 4]),
            8 => (512, 4, &[2]),
            9 => (2, 1028, &[2, 1]),
            10 => (3, 4, &[3, 2, 1]),
            _ => (6, 4, &[1, 6, 5, 4, 3, 2]),
        };
        for index in 0..count {
            let item = LOBBY_SORT_TEST_ITEMS + index * width;
            let key = keys[index as usize % keys.len()];
            c.bus
                .write32(item, (rng.next_u32() & !0xff) | u32::from(key));
            if width > 4 {
                c.bus.write32(item + width - 4, 0xbad0_0000 | index);
            }
        }
        c.g[A0][0] = sx(DATA);
        c.g[A1][0] = sx(LOBBY_SORT_TEST_ITEMS);
        c.g[A2][0] = sx(count);
        c.g[A3][0] = sx(width);
        c.g[T0][0] = sx(crate::game::lib::libc::callee::STRCMP.addr);
        c.bus.write32(LOBBY_SORT_TEST_GATE, LOBBY_SORT_TEST_MAGIC);
        rng
    }

    #[test]
    fn lobby_merge_sort_matches() {
        lobby_sort_test_hooks();
        check_paths_lohi(
            ee::s14::f_003ef210__generated,
            lobby_merge_sort,
            12,
            &[30, 70, 88, 443],
            &|c, seed| {
                lobby_merge_sort_fixture(c, seed);
            },
        );
    }

    #[test]
    fn lobby_merge_sort_preserves_equal_item_order() {
        lobby_sort_test_hooks();
        let mut c = fresh();
        lobby_merge_sort_fixture(&mut c, 7);
        let original: [u32; 6] =
            std::array::from_fn(|index| c.bus.read32(LOBBY_SORT_TEST_ITEMS + (index as u32) * 4));
        lobby_merge_sort(&mut c);
        let reordered: [u32; 6] =
            std::array::from_fn(|index| c.bus.read32(LOBBY_SORT_TEST_ITEMS + (index as u32) * 4));
        assert_eq!(
            reordered,
            [
                original[2],
                original[0],
                original[3],
                original[4],
                original[1],
                original[5]
            ]
        );
    }

    driven!(
        lobby_merge_sort_generated_driven,
        ee::s14::f_003ef210__generated
    );

    driven!(lobby_merge_sort_hand_driven, lobby_merge_sort);

    #[test]
    fn lobby_merge_sort_events() {
        lobby_sort_test_hooks();
        let cases = [
            (4, 58, LOBBY_SORT_SCAN_RUN),
            (4, 138, LOBBY_SORT_PICK_ENTRY),
            (5, 202, LOBBY_SORT_ADVANCE_RIGHT),
            (4, 162, LOBBY_SORT_MERGE_PAIR),
            (4, 215, LOBBY_SORT_MERGE_PASS),
            (6, 301, LOBBY_SORT_ROTATE_ENTRY),
            (6, 405, LOBBY_SORT_MOVE_ENTRY),
        ];
        let setup = |c: &mut Cpu, seed| {
            let (fixture, delay, _) = cases[(seed / 3) as usize];
            let mut rng = lobby_merge_sort_fixture(c, fixture);
            let mode = schedule(c, &mut rng, seed, 0x003e_f210);
            if mode != Events::Off {
                c.next_event = c.cycles + delay;
            }
            mode
        };
        for (index, &(_, _, head)) in cases.iter().enumerate() {
            require_lobby_resume(
                ee::s14::f_003ef210__generated,
                lobby_merge_sort,
                head,
                &|c| setup(c, index as u32 * 3 + 1),
            );
        }
        check_events(
            lobby_merge_sort_generated_driven,
            lobby_merge_sort_hand_driven,
            3 * cases.len() as u32,
            &setup,
        );
    }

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
    driven!(ds_timetosecs_hand_driven, ds_timetosecs);

    /// Seeds for the date round-trip (independent digits).
    pub(crate) const SEEDS_2: u32 = 64;

    #[test]
    fn ds_timetosecs_matches() {
        use crate::game::misc::tests::libm_machine;
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = libm_machine(c, seed, 0x3eb0);
            c.g[GP][0] = crate::difftest::GAME_GP as u64;
            crate::difftest::elf_image(c);
            // Round-trip date: the seconds the search must find back.
            // (Exact fixed point, so the bisection always converges.
            // Past its first midpoint, 0x7fff_ffff, the original's
            // bisection overflows and never ends, so later dates have
            // their own test. The invalid-interior killer below
            // exhausts the bounds with no exact tuple.)
            let secs = match seed % 10 {
                0 => 0,
                1 => 59,
                2 => 3600,
                3 => 86400,
                4 => 30 * 86400,
                5 => 365 * 86400,
                6 => 366 * 86400,
                7 => r.next_u32() >> 1,
                8 => 0x7fff_ffff,
                _ => 86400,
            };
            c.g[A0][0] = (DATA + 0x400) as u64;
            c.g[A1][0] = secs as u64;
            c.pc = 0x003e_aeb8;
            ee::s14::ds_secstotime(c);
            if seed % 10 == 9 {
                // Invalid interior date: Jan2 1970 with seconds forced
                // to 60. No exact tuple exists, so the bounds exhaust
                // and the search returns 0.
                c.bus.write32(DATA + 0x400, 60);
            }
            c.g[A0][0] = (DATA + 0x400) as u64;
            let mode = schedule(c, &mut r, seed, 0x003e_b090);
            // Deliver-only: suppress VBlank unwinds. The loop calls the
            // match-pc dispatcher `ds_secstotime`, which would unwind
            // mid-call; re-entry restarts this function from the top, so
            // a VBlank inside the callee restarts the whole search
            // instead of resuming it (harness limitation). Events are
            // still delivered at the loop head every ~20k cycles.
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = 1 << 40;
            mode
        };
        check_events(
            ds_timetosecs_gen_driven,
            ds_timetosecs_hand_driven,
            SEEDS_2,
            &setup,
        );
    }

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
