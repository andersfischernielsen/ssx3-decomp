//! `lobbyapi_6` (dirtysock): `LobbyApi_Update` (0x003e95c8), the per-frame lobby pump.
//!
//! Held out of `TYPED` under Rule 4 (the old register-level body stays in `ssx3-game`; the
//! typed body and boundary test are kept here for the record, not installed):
//! - its private `0x420` frame holds the `ProtoAriesPeek` out-record at `frame+0x360`
//!   (message tag), `frame+0x364` (payload word) and `frame+0x368` (message pointer/length),
//!   written by legacy `ProtoAriesPeek` (0x003f5a70) and read back by typed code throughout
//!   the dispatch loop, then passed across calls (`TagFieldFind`, `TagFieldGetString`,
//!   `TagFieldGetNumber`, `ProtoAriesSend`, `LobbyApi_PopRequest`, `TagFieldSet*`);
//! - the `0x40`-byte `LobbyApi_PopRequest` out-record at `frame+0x110`, written by legacy
//!   `LobbyApi_PopRequest` (0x003e77f0), whose handler pointer at `frame+0x148` and argument
//!   at `frame+0x14c` are read back by typed code and the handler is called;
//! - the 0x200-byte string buffer at `frame+0x160`, written by legacy `TagFieldGetString`
//!   (0x003ed378) and parsed byte-wise by typed code (`'+pop'` room-count list parsing);
//! - the 0x100-byte tag record at `frame+0x000`, built across legacy `TagFieldStrnzcpy` /
//!   `TagFieldSetNumber` / `TagFieldSetAddress` / `TagFieldSetBinary` calls and passed on to
//!   legacy `ProtoAriesSend`;
//! - the 4-word notification record at `frame+0x100`, filled by typed code and lent to the
//!   generic callback, the terminate callback and the popped request handler.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames/saved registers
//! (apart from the scratch frame the stack records live in), event back-edge timing (native
//! code charges no cycles; the checks stay at the old loop heads), stale argument registers
//! for callees that ignore them, and the dead `v0` leftovers of this void pump on its exits.
//! Kernel services: none.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use crate::call::{call_ptr, Unwound, JOB_RA};
    use crate::events::{deliver_event, event_due};
    use crate::guest::Addr;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::Cpu;

    type R<T> = Result<T, Unwound>;

    // --- Guest functions still called by address. ----------------------------------------------

    const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
    const LOBBY_API_TERMINATE: u32 = 0x003e_7f70;
    const LOBBY_API_PROCESS_PINGS: u32 = 0x003e_7c40;
    const TAG_FIELD_STRNZCPY: u32 = 0x003e_bb60;
    const TAG_FIELD_SET_NUMBER: u32 = 0x003e_be40;
    const PROTO_ARIES_SEND: u32 = 0x003f_5910;
    const LOBBY_API_POP_REQUEST: u32 = 0x003e_77f0;
    const PROTO_ARIES_STATUS: u32 = 0x003f_57c8;
    const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
    const TAG_FIELD_GET_ADDRESS: u32 = 0x003e_cff8;
    const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
    const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
    const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
    const LOBBY_API_PING_SERVER: u32 = 0x003e_9590;
    const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
    const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
    const TAG_FIELD_SET_ADDRESS: u32 = 0x003e_bfc8;
    const TAG_FIELD_SET_BINARY: u32 = 0x003e_c300;
    const TAG_FIELD_DECODE_HEX: u32 = 0x003e_d578;
    const TAG_FIELD_GET_FLAGS: u32 = 0x003e_cfb0;
    const TAG_FIELD_GET_DATE: u32 = 0x003e_db08;
    const LOBBY_API_UPDATE_ROOM_COUNT: u32 = 0x003e_7b00;
    const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
    const LOBBY_HASH_POP_ANY: u32 = 0x003e_e9a0;
    const LOBBY_HASH_FIND_INT: u32 = 0x003e_eee8;
    const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
    const LOBBY_LIST_UPDATE: u32 = 0x003e_e3e0;
    const LOBBY_LIST_ADD: u32 = 0x003e_e320;
    const LOBBY_HASH_ADD_INT: u32 = 0x003e_eda0;
    const LOBBY_HASH_DEL_INT: u32 = 0x003e_ef40;
    const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
    const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
    const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
    const LOBBY_API_SORT_LISTS: u32 = 0x003e_7ba0;
    const PROTO_ARIES_RECV: u32 = 0x003f_5c38;
    const PROTO_ARIES_PEEK: u32 = 0x003f_5a70;
    const MEMSET: u32 = 0x0041_6210;
    const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
    const LOBBY_MEM_FREE: u32 = 0x0025_9210;
    const STRCPY: u32 = 0x0041_66f4;
    const SPRINTF: u32 = 0x0041_7828;

    // --- LobbyApi object fields. ---------------------------------------------------------------

    const F_ARIES: u32 = 0x00;
    const F_EVENTS: u32 = 0x08;
    const F_STATE: u32 = 0x0c;
    const F_TICK: u32 = 0x10;
    const F_TICK2: u32 = 0x14;
    const F_SERVER_PING_A: u32 = 0x18;
    const F_SERVER_PING_B: u32 = 0x1c;
    const F_KEY: u32 = 0x24;
    const F_NAME: u32 = 0x134;
    const F_PERS_STR: u32 = 0x174;
    const F_USER_RI: u32 = 0x1b4;
    const F_ROOM: u32 = 0x1b8;
    const F_USER_RF: u32 = 0x1bc;
    const F_USER_STR: u32 = 0x1c0;
    const F_TABLES: u32 = 0x310;
    const F_TABLE_LIST0: u32 = 0x314;
    const F_USER_HASH: u32 = 0x324;
    const F_USER_LIST: u32 = 0x328;
    const F_RANK_HASH: u32 = 0x338;
    const F_RANK_LIST: u32 = 0x33c;
    const F_PEER_PORT: u32 = 0x3b0;
    const F_PEER_HOST: u32 = 0x3b4;
    const F_DOWN_STR: u32 = 0x3b8;
    const F_SESS: u32 = 0x4b8;
    const F_PASS_CODE: u32 = 0x4bc;
    const F_AUTH_FIELD: u32 = 0x4fc;
    const F_DIRECT_ADDR: u32 = 0x500;
    const F_CONNECT_WORD: u32 = 0x504;
    const F_CHAN: u32 = 0x508;
    const F_CONNECT_WORD2: u32 = 0x50c;
    const F_SLOTS: u32 = 0x510;
    const F_CB: u32 = 0x514;
    const F_CB_ARG: u32 = 0x518;
    const F_MSG_CB: u32 = 0x51c;
    const F_MSG_ARG: u32 = 0x520;
    const F_TERM_CB: u32 = 0x52c;
    const F_TERM_ARG: u32 = 0x530;
    const F_PLAY_CB: u32 = 0x534;
    const F_PLAY_ARG: u32 = 0x538;

    // --- Tag keys, formats and four-character codes. ------------------------------------------

    const KEY_NAME: u64 = 0x004a_4880;
    const KEY_EMPTY: u64 = 0x004a_4888;
    const KEY_ADDR: u64 = 0x004a_4890;
    const KEY_MASK: u64 = 0x004a_48e0;
    const KEY_CHAN: u64 = 0x004a_48e8;
    const KEY_TIME: u64 = 0x004a_4908;
    const KEY_DIRECT: u64 = 0x004a_4910;
    const KEY_PORT: u64 = 0x004a_4918;
    const KEY_SESS: u64 = 0x004a_4920;
    const KEY_DOWN: u64 = 0x004a_4928;
    const KEY_SKEY: u64 = 0x004a_4930;
    const KEY_MORE: u64 = 0x004a_4938;
    const KEY_SLOTS: u64 = 0x004a_4940;
    const KEY_PERS: u64 = 0x004a_4948;
    const KEY_SELF: u64 = 0x004a_4950;
    const KEY_HOST: u64 = 0x004a_4958;
    const KEY_OPPO: u64 = 0x004a_4960;
    const KEY_P1: u64 = 0x004a_4968;
    const KEY_P2: u64 = 0x004a_4970;
    const KEY_P3: u64 = 0x004a_4978;
    const KEY_P4: u64 = 0x004a_4980;
    const KEY_AUTH: u64 = 0x004a_4988;
    const KEY_FROM: u64 = 0x004a_4990;
    const KEY_SEED: u64 = 0x004a_4998;
    const KEY_WHEN: u64 = 0x004a_49a0;
    const KEY_F: u64 = 0x004a_49a8;
    const KEY_N: u64 = 0x004a_49b0;
    const KEY_RI: u64 = 0x004a_49b8;
    const KEY_RT: u64 = 0x004a_49c0;
    const KEY_R: u64 = 0x004a_49c8;
    const KEY_RF: u64 = 0x004a_49d0;
    const KEY_I: u64 = 0x004a_49d8;
    const KEY_H: u64 = 0x004a_49e0;
    const KEY_A: u64 = 0x004a_49e8;
    const KEY_T: u64 = 0x004a_49f0;
    const KEY_L: u64 = 0x004a_49f8;
    const KEY_NO: u64 = 0x004a_4a00;
    const KEY_YES: u64 = 0x004a_4a08;
    const KEY_P: u64 = 0x004a_4a10;
    const KEY_DASHES: u32 = 0x004a_4a18;
    const FMT_DEC: u64 = 0x004a_4870;
    const FMT_MS: u64 = 0x004a_4a20;
    const KEY_Z: u64 = 0x004a_4a28;
    const KEY_S: u64 = 0x004a_4a30;
    const KEY_X: u64 = 0x004a_4a38;
    const KEY_D: u64 = 0x004a_4a40;
    const KEY_LIDENT: u64 = 0x004a_4a48;
    const KEY_LCOUNT: u64 = 0x004a_4a50;
    const KEY_IDENT: u64 = 0x004a_4a58;
    const KEY_COUNT: u64 = 0x004a_4a60;
    const KEY_FLAGS: u64 = 0x004a_4a68;
    const FMT_CONNECTING: u64 = 0x0049_5f30;
    const TEXT_PUBLIC_KEY: u64 = 0x0049_5fb0;

    const TAG_OFFL: u64 = 0x6f66_666c;
    const TAG_TERM: u64 = 0x7465_726d;
    const TAG_RDIR: u64 = 0x7264_6972;
    const TAG_ATDIR: u64 = 0x4064_6972;
    const TAG_SKEY: u64 = 0x736b_6579;
    const TAG_SELE: u64 = 0x7365_6c65;
    const TAG_CONN: u64 = 0x636f_6e6e;
    const TAG_IDLE: u64 = 0x6964_6c65;
    const TAG_AUTH: u64 = 0x6175_7468;
    const TAG_ACCT: u64 = 0x6163_6374;
    const TAG_SNAP: u64 = 0x736e_6170;
    const TAG_PERS: u64 = 0x7065_7273;
    const TAG_PSES: u64 = 0x2b73_6573;
    const TAG_PMSG: u64 = 0x2b6d_7367;
    const TAG_PWHO: u64 = 0x2b77_686f;
    const TAG_PROO: u64 = 0x2b72_6f6d;
    const TAG_PPOP: u64 = 0x2b70_6f70;
    const TAG_PUSR: u64 = 0x2b75_7372;
    const TAG_PRNK: u64 = 0x2b72_6e6b;
    const TAG_PSNP: u64 = 0x2b73_6e70;
    const TAG_MOVE: u64 = 0x6d6f_7665;
    const TAG_ROOM: u64 = 0x726f_6f6d;
    const TAG_PNG: u64 = 0x7e70_6e67;
    const TAG_TIME: u64 = 0x7469_6d65;
    const TAG_ADDR: u64 = 0x6164_6472;
    const TAG_CHAT: u64 = 0x6368_6174;
    const TAG_CAST: u64 = 0x6361_7374;
    const TAG_PRIV: u64 = 0x7072_6976;
    const TAG_PLAY: u64 = 0x706c_6179;
    const TAG_LPRT: u64 = 0x6c70_7274;
    const TAG_LADR: u64 = 0x6c61_6472;
    const FE_NOT_AUTH: u64 = 0xffff_ffff_fefe_fefe;

    // --- Helpers. ------------------------------------------------------------------------------

    fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let stack = c.g[SP][0];
        let frame = (stack as u32).wrapping_sub(bytes);
        c.g[SP][0] = sx(frame);
        let r = f(c, frame);
        if r.is_ok() {
            c.g[SP][0] = stack;
        }
        r
    }

    /// Call `target` after writing only the registers the original sets.
    fn call_regs(c: &mut Cpu, target: u32, regs: &[(usize, u64)]) -> R<u64> {
        for &(r, v) in regs {
            c.g[r][0] = v;
        }
        call_ptr(c, target, JOB_RA)?;
        Ok(c.g[V0][0])
    }

    fn call_raw(c: &mut Cpu, target: u32) -> R<u64> {
        call_regs(c, target, &[])
    }

    fn call1(c: &mut Cpu, target: u32, a0: u64) -> R<u64> {
        call_regs(c, target, &[(A0, a0)])
    }

    fn call2(c: &mut Cpu, target: u32, a0: u64, a1: u64) -> R<u64> {
        call_regs(c, target, &[(A0, a0), (A1, a1)])
    }

    fn call3(c: &mut Cpu, target: u32, a0: u64, a1: u64, a2: u64) -> R<u64> {
        call_regs(c, target, &[(A0, a0), (A1, a1), (A2, a2)])
    }

    fn call4(c: &mut Cpu, target: u32, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
        call_regs(c, target, &[(A0, a0), (A1, a1), (A2, a2), (A3, a3)])
    }

    fn tfind(c: &mut Cpu, a0: u64, key: u64) -> R<u64> {
        call2(c, TAG_FIELD_FIND, a0, key)
    }
    fn tgetnum(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
        call2(c, TAG_FIELD_GET_NUMBER, a0, a1)
    }
    fn tgetaddr(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
        call2(c, TAG_FIELD_GET_ADDRESS, a0, a1)
    }
    fn tgetflags(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
        call2(c, TAG_FIELD_GET_FLAGS, a0, a1)
    }
    fn tgetdate(c: &mut Cpu, a0: u64, a1: u64) -> R<u64> {
        call2(c, TAG_FIELD_GET_DATE, a0, a1)
    }
    fn tgetstr(c: &mut Cpu, a0: u64, dst: u64, len: u64, dflt: u64) -> R<u64> {
        call4(c, TAG_FIELD_GET_STRING, a0, dst, len, dflt)
    }

    fn back_edge(c: &mut Cpu, head: u32) -> R<()> {
        if event_due(c) && deliver_event(c, head) {
            return Err(Unwound);
        }
        Ok(())
    }

    /// Copy `bytes` (a multiple of 8) through the old ldl/ldr pair grouping.
    fn copy_qwords(c: &mut Cpu, dst: u32, src: u32, bytes: u32) {
        let mut off = 0u32;
        while off < bytes {
            let q = Addr(src.wrapping_add(off)).read_u64_unaligned(c);
            Addr(dst.wrapping_add(off)).write_u64_unaligned(c, q);
            off += 8;
        }
    }

    /// Copy the 0x138-byte user record (`+usr`), leaving `A3` as the old aligned loop did.
    fn copy_user_record(c: &mut Cpu, dst: u32, src: u32) {
        let last_a3 = c.ld(src.wrapping_add(0x118));
        copy_qwords(c, dst, src, 0x138);
        c.g[A3][0] = last_a3;
        c.g[A2][0] = sx(dst);
    }

    /// Copy the 0xa0+8-byte rank record (`+rnk`), leaving `A3` as the old loop/tail did.
    fn copy_rank_record(c: &mut Cpu, dst: u32, src: u32) {
        let last_a3 = c.ld(src.wrapping_add(0xa0));
        copy_qwords(c, dst, src, 0xa0);
        copy_qwords(c, dst.wrapping_add(0xa0), src.wrapping_add(0xa0), 8);
        c.g[A3][0] = last_a3;
        c.g[A2][0] = sx(dst);
    }

    /// Copy the 0xa0+8-byte snapshot record (`+snp`), leaving `A3` as the old loop did.
    fn copy_snap_record(c: &mut Cpu, dst: u32, src: u32) {
        let last_a3 = c.ld(src.wrapping_add(0x88));
        copy_qwords(c, dst, src, 0xa0);
        copy_qwords(c, dst.wrapping_add(0xa0), src.wrapping_add(0xa0), 8);
        c.g[A3][0] = last_a3;
        c.g[A2][0] = sx(dst);
    }

    enum Next {
        RecvPeek,
        Tail,
    }

    // --- LobbyApi_Update (0x003e95c8), held under Rule 4. --------------------------------------

    /// `void LobbyApi_Update(LobbyApi* api)` (0x3e95c8). The old body is a dispatcher over
    /// server messages; rewritten here as a structured message loop. Kept for the record and
    /// left out of `TYPED` because of the stack out-records listed in the module docs.
    pub fn lobby_api_update(c: &mut Cpu, this: u64) -> R<()> {
        with_frame(c, 0x420, |c, frame| {
            let api_full = this;
            let api = this as u32;

            // Entry 0x95c8: null transport returns at once.
            c.g[A0][0] = c.lw(api.wrapping_add(F_ARIES));
            if c.g[A0][0] == 0 {
                return Ok(());
            }

            // 0x9604: sample the tick, check the connect deadline.
            let s7 = call_raw(c, PROTO_ARIES_TICK)?;
            let mut state = c.lw(api.wrapping_add(F_STATE));
            if state != TAG_OFFL {
                let tick2 = c.lw(api.wrapping_add(F_TICK2));
                let delta = sx((s7 as u32).wrapping_sub(tick2 as u32));
                if tick2 != 0 && (delta as i64) > 5000 {
                    let deadline = c.lw(api.wrapping_add(F_TICK));
                    let sum = sx((deadline as u32).wrapping_add(delta as u32));
                    c.sw(api.wrapping_add(F_TICK), sum);
                }
                let deadline = c.lw(api.wrapping_add(F_TICK));
                let remain = sx((deadline as u32).wrapping_sub(s7 as u32));
                if (remain as i64) < 0 {
                    call3(c, LOBBY_API_TERMINATE, api_full, TAG_TIME, 0x800)?;
                }
                state = c.lw(api.wrapping_add(F_STATE));
            }
            // 0x9670: store the sampled tick; `term` and `offl` leave.
            c.sw(api.wrapping_add(F_TICK2), s7);
            if state == TAG_TERM || state == TAG_OFFL {
                return Ok(());
            }

            // 0x968c: ping traffic, then the peek/dispatch loop.
            call1(c, LOBBY_API_PROCESS_PINGS, api_full)?;
            let handle = c.lw(api.wrapping_add(F_ARIES));
            let a1 = sx(frame.wrapping_add(0x360));
            let a2 = sx(frame.wrapping_add(0x364));
            let a3 = sx(frame.wrapping_add(0x368));
            let mut peek = call4(c, PROTO_ARIES_PEEK, handle, a1, a2, a3)?;
            c.g[A2][0] = peek;

            loop {
                if (peek as i64) < 0 {
                    break;
                }
                back_edge(c, 0x003e_96b0)?;
                // 0x96b0: re-arm the message deadline, test the ping response tag.
                let tag = c.lw(frame.wrapping_add(0x360));
                let timeout = sx((s7 as u32).wrapping_add(0xea60));
                c.sw(api.wrapping_add(F_TICK), timeout);

                let next = if tag == TAG_PNG {
                    // 0x96c8: answer the server ping by echoing its payload with TIME.
                    let last = c.lw(api.wrapping_add(F_SERVER_PING_B));
                    let a2_val = if last == u64::MAX {
                        peek
                    } else {
                        let src = c.lw(frame.wrapping_add(0x368));
                        let f0 = sx(frame);
                        call3(c, TAG_FIELD_STRNZCPY, f0, 0x100, src)?;
                        let last2 = c.lw(api.wrapping_add(F_SERVER_PING_B));
                        call4(c, TAG_FIELD_SET_NUMBER, sx(frame), 0x100, KEY_TIME, last2)?;
                        c.sw(frame.wrapping_add(0x368), sx(frame));
                        u64::MAX
                    };
                    let t0 = a2_val;
                    let h = c.lw(api.wrapping_add(F_ARIES));
                    let ttag = c.lw(frame.wrapping_add(0x360));
                    let tmsg = c.lw(frame.wrapping_add(0x364));
                    let tptr = c.lw(frame.wrapping_add(0x368));
                    call_regs(
                        c,
                        PROTO_ARIES_SEND,
                        &[(T0, t0), (A0, h), (A1, ttag), (A2, tmsg), (A3, tptr)],
                    )?;
                    Next::RecvPeek
                } else {
                    'dispatch: {
                        // 0x9728: fill the notification record, notify the generic callback.
                        let cb = c.lw(api.wrapping_add(F_CB));
                        let tagv = c.lw(frame.wrapping_add(0x360));
                        let m2 = c.lw(frame.wrapping_add(0x364));
                        let m3 = c.lw(frame.wrapping_add(0x368));
                        c.sw(frame.wrapping_add(0x104), tagv);
                        c.sw(frame.wrapping_add(0x108), m2);
                        c.sw(frame.wrapping_add(0x10c), m3);
                        c.sw(frame.wrapping_add(0x100), 0);
                        c.g[A3][0] = cb;
                        if cb != 0 {
                            let cb_arg = c.lw(api.wrapping_add(F_CB_ARG));
                            let f0 = sx(frame.wrapping_add(0x100));
                            call4(c, cb as u32, api_full, f0, cb_arg, cb)?;
                        }
                        // 0x9758: pop the request matching the tag and call its handler.
                        let tagv = c.lw(frame.wrapping_add(0x360));
                        let out = sx(frame.wrapping_add(0x110));
                        call3(c, LOBBY_API_POP_REQUEST, api_full, out, tagv)?;
                        let handler = c.lw(frame.wrapping_add(0x148));
                        let harg = c.lw(frame.wrapping_add(0x14c));
                        c.g[A2][0] = harg;
                        if handler != 0 {
                            let f0 = sx(frame.wrapping_add(0x100));
                            call3(c, handler as u32, api_full, f0, harg)?;
                        }

                        // 0x9780: `rdir` state has a special `@dir` response.
                        let state0 = c.lw(api.wrapping_add(F_STATE));
                        let tagc = c.lw(frame.wrapping_add(0x360));
                        if state0 == TAG_RDIR {
                            if tagc == TAG_ATDIR {
                                // 0x97a4: direct address response.
                                let h = c.lw(api.wrapping_add(F_ARIES));
                                let s1_stat = call2(c, PROTO_ARIES_STATUS, h, TAG_LPRT)?;
                                let h = c.lw(api.wrapping_add(F_ARIES));
                                let v_stat = call2(c, PROTO_ARIES_STATUS, h, TAG_LADR)?;
                                c.sw(api.wrapping_add(F_DIRECT_ADDR), v_stat);
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_DIRECT)?;
                                if f == 0 {
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let fa = tfind(c, out3, KEY_ADDR)?;
                                    let addr = tgetaddr(c, fa, 0)?;
                                    c.sw(api.wrapping_add(F_PEER_HOST), addr);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let fp = tfind(c, out3, KEY_PORT)?;
                                    let port = tgetnum(c, fp, 0)?;
                                    c.sw(api.wrapping_add(F_PEER_PORT), port);
                                }
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fs = tfind(c, out3, KEY_SESS)?;
                                let sess = tgetnum(c, fs, 0)?;
                                c.sw(api.wrapping_add(F_SESS), sess);
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fm = tfind(c, out3, KEY_MASK)?;
                                let dst = sx(api.wrapping_add(F_PASS_CODE));
                                tgetstr(c, fm, dst, 0x40, KEY_EMPTY)?;
                                let h = c.lw(api.wrapping_add(F_ARIES));
                                call1(c, PROTO_ARIES_UNCONNECT, h)?;
                                let host = c.lw(api.wrapping_add(F_PEER_HOST));
                                if host == 0 {
                                    // 0x9910: no host address: record the failure string.
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let fd = tfind(c, out3, KEY_DOWN)?;
                                    let dst = sx(api.wrapping_add(F_DOWN_STR));
                                    tgetstr(c, fd, dst, 0x100, KEY_EMPTY)?;
                                    let ev = c.lw(api.wrapping_add(F_EVENTS));
                                    c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x400));
                                    c.sw(frame.wrapping_add(0x360), 0);
                                } else {
                                    // 0x9880: connect to the direct address.
                                    c.sw(api.wrapping_add(F_STATE), TAG_CONN);
                                    call1(c, LOBBY_API_PING_SERVER, api_full)?;
                                    let a3v = c.lw(api.wrapping_add(F_PEER_PORT));
                                    let a2v = c.lw(api.wrapping_add(F_PEER_HOST));
                                    call4(
                                        c,
                                        LOBBY_API_DEBUG_PRINTF,
                                        api_full,
                                        FMT_CONNECTING,
                                        a2v,
                                        a3v,
                                    )?;
                                    let h = c.lw(api.wrapping_add(F_ARIES));
                                    let host2 = c.lw(api.wrapping_add(F_PEER_HOST));
                                    let port2 = c.lw(api.wrapping_add(F_PEER_PORT));
                                    call3(c, PROTO_ARIES_CONNECT, h, host2, port2)?;
                                    // build the stack tag record: addr/SESS, port/lprt.
                                    let a3s = c.lw(api.wrapping_add(F_DIRECT_ADDR));
                                    c.sb(frame, 0);
                                    call4(
                                        c,
                                        TAG_FIELD_SET_ADDRESS,
                                        sx(frame),
                                        0x100,
                                        KEY_ADDR,
                                        a3s,
                                    )?;
                                    let a3p = s1_stat;
                                    call4(
                                        c,
                                        TAG_FIELD_SET_NUMBER,
                                        sx(frame),
                                        0x100,
                                        KEY_PORT,
                                        a3p,
                                    )?;
                                    let h = c.lw(api.wrapping_add(F_ARIES));
                                    let f0 = sx(frame);
                                    call_regs(
                                        c,
                                        PROTO_ARIES_SEND,
                                        &[
                                            (T0, u64::MAX),
                                            (A0, h),
                                            (A1, TAG_ADDR),
                                            (A2, 0),
                                            (A3, f0),
                                        ],
                                    )?;
                                    break 'dispatch Next::Tail;
                                }
                            } else {
                                c.sw(frame.wrapping_add(0x360), 0);
                            }
                        }

                        // 0x9948: dispatch the peeked message tag chain.
                        let v1 = c.lw(frame.wrapping_add(0x360));

                        // Special tag -1 with out2 -1: request the session key.
                        if v1 == u64::MAX && c.lw(frame.wrapping_add(0x364)) == u64::MAX {
                            // 0x9960: build skey request with the Public Key.
                            c.sb(frame, 0);
                            call_regs(
                                c,
                                TAG_FIELD_SET_BINARY,
                                &[
                                    (T0, 0xa),
                                    (A2, KEY_SKEY),
                                    (A3, TEXT_PUBLIC_KEY),
                                    (A0, sx(frame)),
                                    (A1, 0x100),
                                ],
                            )?;
                            let h = c.lw(api.wrapping_add(F_ARIES));
                            let f0 = sx(frame);
                            call_regs(
                                c,
                                PROTO_ARIES_SEND,
                                &[(T0, u64::MAX), (A0, h), (A1, TAG_SKEY), (A2, 0), (A3, f0)],
                            )?;
                            c.sw(api.wrapping_add(F_CONNECT_WORD), 1);
                            c.sw(api.wrapping_add(F_STATE), TAG_SKEY);
                            c.sw(frame.wrapping_add(0x360), TAG_CONN);
                            c.sw(frame.wrapping_add(0x364), 0);
                        }

                        // 0x99c8: key exchange / list selection responses.
                        let mut tag = c.lw(frame.wrapping_add(0x360));
                        let st = c.lw(api.wrapping_add(F_STATE));
                        if st == TAG_SKEY
                            && (tag == TAG_SKEY || tag == TAG_SELE)
                            && c.lw(frame.wrapping_add(0x364)) == 0
                        {
                            if tag == st {
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fk = tfind(c, out3, KEY_SKEY)?;
                                let dst = sx(api.wrapping_add(F_KEY));
                                call3(c, TAG_FIELD_DECODE_HEX, fk, dst, 0x10)?;
                            }
                            let v_events = c.lw(api.wrapping_add(F_EVENTS));
                            // 0x9a24: state idle, notify terminate callback.
                            let ev2 = sx((v_events as u32) | 1);
                            let tcb = c.lw(api.wrapping_add(F_TERM_CB));
                            c.g[A3][0] = tcb;
                            c.sw(api.wrapping_add(F_EVENTS), ev2);
                            c.sw(api.wrapping_add(F_STATE), TAG_IDLE);
                            c.sw(frame.wrapping_add(0x360), TAG_CONN);
                            c.sw(frame.wrapping_add(0x364), 0);
                            c.sw(api.wrapping_add(F_SERVER_PING_A), s7);
                            if tcb != 0 {
                                let targ = c.lw(api.wrapping_add(F_TERM_ARG));
                                c.sw(frame.wrapping_add(0x104), TAG_CONN);
                                c.sw(frame.wrapping_add(0x100), 3);
                                c.sw(frame.wrapping_add(0x108), 0);
                                c.sw(frame.wrapping_add(0x10c), 0);
                                let f0 = sx(frame.wrapping_add(0x100));
                                call_regs(
                                    c,
                                    tcb as u32,
                                    &[(A3, tcb), (A0, api_full), (A1, f0), (A2, targ)],
                                )?;
                            }
                        }
                        // 0x9a80: auth state check.
                        tag = c.lw(frame.wrapping_add(0x360));
                        let out2 = c.lw(frame.wrapping_add(0x364));
                        if tag == u64::MAX {
                            if out2 == FE_NOT_AUTH {
                                let st = c.lw(api.wrapping_add(F_STATE));
                                if st != TAG_CONN {
                                    call3(c, LOBBY_API_TERMINATE, api_full, FE_NOT_AUTH, 0x800)?;
                                }
                            }
                        }
                        let v0_auth = c.lw(frame.wrapping_add(0x364));
                        if v0_auth == TAG_AUTH {
                            // 0x9ad4: terminate on auth error.
                            call3(c, LOBBY_API_TERMINATE, api_full, TAG_AUTH, 2)?;
                        }
                        // 0x9aec: auth response.
                        let mut v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_AUTH && c.lw(frame.wrapping_add(0x364)) == 0 {
                            let ev = c.lw(api.wrapping_add(F_EVENTS));
                            c.sw(api.wrapping_add(F_STATE), TAG_AUTH);
                            c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 2));
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fnm = tfind(c, out3, KEY_NAME)?;
                            let dst = sx(api.wrapping_add(F_NAME));
                            tgetstr(c, fnm, dst, 0x40, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fa = tfind(c, out3, KEY_ADDR)?;
                            let addr = tgetaddr(c, fa, 0)?;
                            c.sw(api.wrapping_add(F_AUTH_FIELD), addr);
                        }
                        // 0x9b5c: account response.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_ACCT && c.lw(frame.wrapping_add(0x364)) == 0 {
                            let ev = c.lw(api.wrapping_add(F_EVENTS));
                            c.sw(api.wrapping_add(F_STATE), TAG_ACCT);
                            c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 2));
                        }
                        // 0x9b90: snapshot response.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_SNAP {
                            let ctr = c.lw(api.wrapping_add(F_CONNECT_WORD2));
                            let dec = sx((ctr as u32).wrapping_sub(1));
                            c.sw(api.wrapping_add(F_CONNECT_WORD2), dec);
                            if dec == 0 && c.lw(frame.wrapping_add(0x364)) == 0 {
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fc = tfind(c, out3, KEY_CHAN)?;
                                let chan = tgetnum(c, fc, 0)?;
                                c.sw(api.wrapping_add(F_CHAN), chan);
                            }
                        }
                        // 0x9bdc: list selection response.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_SELE && c.lw(frame.wrapping_add(0x364)) == 0 {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fm = tfind(c, out3, KEY_MORE)?;
                            let more = tgetnum(c, fm, 0)?;
                            c.sw(api.wrapping_add(F_CONNECT_WORD), more);
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fsl = tfind(c, out3, KEY_SLOTS)?;
                            let slots = tgetnum(c, fsl, 0)?;
                            c.sw(api.wrapping_add(F_SLOTS), slots);
                        }
                        // 0x9c40: persistent channel response.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PERS && c.lw(frame.wrapping_add(0x364)) == 0 {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fp = tfind(c, out3, KEY_PERS)?;
                            let dst = sx(api.wrapping_add(F_PERS_STR));
                            tgetstr(c, fp, dst, 0x40, KEY_EMPTY)?;
                            c.sw(api.wrapping_add(F_SERVER_PING_A), s7);
                        }

                        // 0x9c88: `+ses` session record.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PSES {
                            let s1 = sx(api.wrapping_add(0x200));
                            call3(c, MEMSET, s1, 0, 0x110)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_NAME)?;
                            let dst = sx(api.wrapping_add(0x200));
                            tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_SELF)?;
                            let dst = sx(api.wrapping_add(0x220));
                            tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_HOST)?;
                            let dst = sx(api.wrapping_add(0x240));
                            tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_OPPO)?;
                            let dst = sx(api.wrapping_add(0x260));
                            tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_P1)?;
                            let dst = sx(api.wrapping_add(0x280));
                            tgetstr(c, f, dst, 0x10, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_P2)?;
                            let dst = sx(api.wrapping_add(0x290));
                            tgetstr(c, f, dst, 0x10, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_P3)?;
                            let dst = sx(api.wrapping_add(0x2a0));
                            tgetstr(c, f, dst, 0x10, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_P4)?;
                            let dst = sx(api.wrapping_add(0x2b0));
                            tgetstr(c, f, dst, 0x10, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_AUTH)?;
                            let dst = sx(api.wrapping_add(0x2d0));
                            tgetstr(c, f, dst, 0x40, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_ADDR)?;
                            let addr = tgetaddr(c, f, 0)?;
                            c.sw(api.wrapping_add(0x2c0), addr);
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_FROM)?;
                            let from = tgetaddr(c, f, 0)?;
                            c.sw(api.wrapping_add(0x2c4), from);
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_SEED)?;
                            let seed = tgetnum(c, f, 0)?;
                            c.sw(api.wrapping_add(0x2c8), seed);
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_WHEN)?;
                            let date = tgetdate(c, f, 0)?;
                            c.sw(api.wrapping_add(0x2cc), date);
                            let ev = c.lw(api.wrapping_add(F_EVENTS));
                            c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x200));
                            let pcb = c.lw(api.wrapping_add(F_PLAY_CB));
                            if pcb != 0 {
                                c.sw(frame.wrapping_add(0x100), 4);
                                c.sw(frame.wrapping_add(0x104), TAG_PLAY);
                                c.sw(frame.wrapping_add(0x108), 0);
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                c.sw(frame.wrapping_add(0x10c), out3);
                                let parg = c.lw(api.wrapping_add(F_PLAY_ARG));
                                let f0 = sx(frame.wrapping_add(0x100));
                                call4(c, pcb as u32, api_full, f0, parg, out3)?;
                            }
                        }

                        // 0x9ec4: `+msg` chat/cast/private message.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PMSG {
                            let mcb = c.lw(api.wrapping_add(F_MSG_CB));
                            if mcb != 0 {
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                c.g[A2][0] = out3;
                                c.sw(frame.wrapping_add(0x100), 1);
                                c.sw(frame.wrapping_add(0x104), TAG_CHAT);
                                c.sw(frame.wrapping_add(0x108), 0);
                                c.sw(frame.wrapping_add(0x10c), out3);
                                let ff = tfind(c, out3, KEY_F)?;
                                let flags = tgetflags(c, ff, 0)?;
                                c.sw(frame.wrapping_add(0x108), flags);
                                if (flags & 4) != 0 {
                                    c.sw(frame.wrapping_add(0x104), TAG_CAST);
                                }
                                let fl = c.lw(frame.wrapping_add(0x108));
                                if (fl & 0x10000) != 0 {
                                    c.sw(frame.wrapping_add(0x104), TAG_PRIV);
                                }
                                let mcb2 = c.lw(api.wrapping_add(F_MSG_CB));
                                let marg = c.lw(api.wrapping_add(F_MSG_ARG));
                                let f0 = sx(frame.wrapping_add(0x100));
                                call3(c, mcb2 as u32, api_full, f0, marg)?;
                            }
                        }

                        // 0x9f64: `+who` user info.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PWHO {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_N)?;
                            let dst = sx(api.wrapping_add(F_PERS_STR));
                            tgetstr(c, f, dst, 0x40, KEY_EMPTY)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_F)?;
                            let flags = tgetflags(c, f, 0)?;
                            c.sw(api.wrapping_add(F_USER_RI), flags);
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_RI)?;
                            let ri = tgetnum(c, f, 0)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_RT)?;
                            let rt = tgetnum(c, f, 0)?;
                            c.g[A2][0] = rt;
                            c.g[A1][0] = ri;
                            if ri != c.lw(api.wrapping_add(F_ROOM)) {
                                c.sw(api.wrapping_add(F_ROOM), ri);
                                call3(c, LOBBY_API_UPDATE_ROOM_COUNT, api_full, ri, rt)?;
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_R)?;
                                let dst = sx(api.wrapping_add(F_USER_STR));
                                tgetstr(c, f, dst, 0x40, KEY_EMPTY)?;
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_RF)?;
                                let rf = tgetflags(c, f, 0)?;
                                c.sw(api.wrapping_add(F_USER_RF), rf);
                                let ev = c.lw(api.wrapping_add(F_EVENTS));
                                c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 8));
                                if c.lw(api.wrapping_add(F_USER_HASH)) != 0 {
                                    loop {
                                        let h = c.lw(api.wrapping_add(F_USER_HASH));
                                        let s1 = call1(c, LOBBY_HASH_POP_ANY, h)?;
                                        if s1 == 0 {
                                            break;
                                        }
                                        let list = c.lw(api.wrapping_add(F_USER_LIST));
                                        back_edge(c, 0x003e_a078)?;
                                        let v = call2(c, LOBBY_LIST_REMOVE, list, s1)?;
                                        call1(c, LOBBY_MEM_FREE, v)?;
                                    }
                                    let ev = c.lw(api.wrapping_add(F_EVENTS));
                                    c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x40));
                                }
                            }
                        }

                        // 0xa0b0: `+roo` room record.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PROO && c.lw(api.wrapping_add(F_TABLES)) != 0 {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fi = tfind(c, out3, KEY_I)?;
                            let s2 = tgetnum(c, fi, u64::MAX)?;
                            if (s2 as i64) >= 0 {
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fnm = tfind(c, out3, KEY_N)?;
                                if fnm == 0 {
                                    let h = c.lw(api.wrapping_add(F_TABLES));
                                    let s1 = call2(c, LOBBY_HASH_FIND_INT, h, s2)?;
                                    if s1 != 0 {
                                        let h = c.lw(api.wrapping_add(F_TABLES));
                                        call2(c, LOBBY_HASH_DEL_INT, h, s2)?;
                                        let l = c.lw(api.wrapping_add(F_TABLE_LIST0));
                                        let v = call2(c, LOBBY_LIST_REMOVE, l, s1)?;
                                        call1(c, LOBBY_MEM_FREE, v)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        let x = sx((ev as u32) | 0x20);
                                        c.sw(api.wrapping_add(F_EVENTS), x);
                                        let _ = c.lw(api.wrapping_add(F_EVENTS));
                                    }
                                    let ev = c.lw(api.wrapping_add(F_EVENTS));
                                    c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x20));
                                } else {
                                    let s4 = call1(c, LOBBY_MEM_ALLOC, 0x68)?;
                                    let s4u = s4 as u32;
                                    call3(c, MEMSET, s4, 0, 0x68)?;
                                    c.sw(s4u, s2);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_N)?;
                                    let dst = sx(s4u.wrapping_add(0x1c));
                                    tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_H)?;
                                    let dst = sx(s4u.wrapping_add(0x3c));
                                    tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_F)?;
                                    let flags = tgetflags(c, f, u64::MAX)?;
                                    c.sw(s4u.wrapping_add(8), flags);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_A)?;
                                    let addr = tgetaddr(c, f, 0)?;
                                    c.sw(s4u.wrapping_add(0x64), addr);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_T)?;
                                    let tv = tgetnum(c, f, 0)?;
                                    c.sw(s4u.wrapping_add(0x10), tv);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_L)?;
                                    let lv = tgetnum(c, f, 0)?;
                                    c.sw(s4u.wrapping_add(0xc), lv);
                                    let tv = c.lw(s4u.wrapping_add(0x10));
                                    let f0 = sx(s4u.wrapping_add(0x14));
                                    call3(c, SPRINTF, f0, FMT_DEC, tv)?;
                                    let flags = c.lw(s4u.wrapping_add(8));
                                    let yes = if (flags & 0x10000) == 0 {
                                        KEY_YES
                                    } else {
                                        KEY_NO
                                    };
                                    let f0 = sx(s4u.wrapping_add(0x18));
                                    call2(c, STRCPY, f0, yes)?;
                                    c.sb(s4u.wrapping_add(0x5c), 0);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let fp = tfind(c, out3, KEY_P)?;
                                    let a2 = tgetnum(c, fp, u64::MAX)?;
                                    c.g[A2][0] = a2;
                                    if a2 == 0 {
                                        let w = c.lw(KEY_DASHES) as u32;
                                        c.sw(s4u.wrapping_add(0x5c), w as u64);
                                    } else if (a2 as i64) > 0 {
                                        let f0 = sx(s4u.wrapping_add(0x5c));
                                        call3(c, SPRINTF, f0, FMT_MS, a2)?;
                                    }
                                    let h = c.lw(api.wrapping_add(F_TABLES));
                                    let id = c.lw(s4u);
                                    let s1 = call2(c, LOBBY_HASH_FIND_INT, h, id)?;
                                    if s1 == 0 {
                                        let l = c.lw(api.wrapping_add(F_TABLE_LIST0));
                                        let node = call2(c, LOBBY_LIST_ADD, l, s4)?;
                                        let h = c.lw(api.wrapping_add(F_TABLES));
                                        let id = c.lw(s4u);
                                        call3(c, LOBBY_HASH_ADD_INT, h, id, node)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x20));
                                    } else {
                                        let l = c.lw(api.wrapping_add(F_TABLE_LIST0));
                                        let s0 = call2(c, LOBBY_LIST_GET_DATA, l, s1)?;
                                        if s0 != 0 {
                                            let ch = c.lb((s0 as u32).wrapping_add(0x5c));
                                            if (ch as i64) >= 48 && (ch as i64) < 58 {
                                                let f0 = sx(s4u.wrapping_add(0x5c));
                                                let f1 = sx((s0 as u32).wrapping_add(0x5c));
                                                call2(c, STRCPY, f0, f1)?;
                                            }
                                        }
                                        call1(c, LOBBY_MEM_FREE, s0)?;
                                        let l = c.lw(api.wrapping_add(F_TABLE_LIST0));
                                        call3(c, LOBBY_LIST_UPDATE, l, s1, s4)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x20));
                                    }
                                }
                            }
                        }

                        // 0xa35c: `+pop` room population list.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PPOP && c.lw(api.wrapping_add(F_TABLES)) != 0 {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fz = tfind(c, out3, KEY_Z)?;
                            let buf = sx(frame.wrapping_add(0x160));
                            tgetstr(c, fz, buf, 0x200, KEY_EMPTY)?;
                            if c.lb(frame.wrapping_add(0x160)) != 0 {
                                let mut p = frame.wrapping_add(0x160);
                                loop {
                                    let mut a2 = c.lbu(p);
                                    let mut s2 = 0u64;
                                    if ((a2.wrapping_sub(0x30)) as u32) < 0xa {
                                        let a1 = 10u64;
                                        loop {
                                            let a0 = a2 & 0xf;
                                            let v1 = sx((s2 as u32).wrapping_mul(a1 as u32));
                                            p = p.wrapping_add(1);
                                            a2 = c.lbu(p);
                                            let more = ((a2.wrapping_sub(0x30)) as u32) < 0xa;
                                            s2 = sx((v1 as u32).wrapping_add(a0 as u32));
                                            if !more {
                                                break;
                                            }
                                            back_edge(c, 0x003e_a3c8)?;
                                        }
                                    }
                                    if s2 == 0 {
                                        break;
                                    }
                                    let ch = c.lb(p);
                                    if ch != 0 {
                                        p = p.wrapping_add(1);
                                    }
                                    let mut a1b = c.lbu(p);
                                    let mut a2v = 0u64;
                                    let t0 = c.lw(api.wrapping_add(F_ROOM));
                                    if ((a1b.wrapping_sub(0x30)) as u32) < 0xa {
                                        let a3 = 10u64;
                                        c.g[A3][0] = a3;
                                        loop {
                                            let a0 = a1b & 0xf;
                                            let v1 = sx((a2v as u32).wrapping_mul(a3 as u32));
                                            p = p.wrapping_add(1);
                                            a1b = c.lbu(p);
                                            let more = ((a1b.wrapping_sub(0x30)) as u32) < 0xa;
                                            a2v = sx((v1 as u32).wrapping_add(a0 as u32));
                                            if !more {
                                                break;
                                            }
                                            back_edge(c, 0x003e_a418)?;
                                        }
                                    }
                                    let ch2 = c.lb(p);
                                    if ch2 != 0 {
                                        p = p.wrapping_add(1);
                                    }
                                    if s2 != t0 {
                                        call3(c, LOBBY_API_UPDATE_ROOM_COUNT, api_full, s2, a2v)?;
                                    }
                                    if c.lb(p) == 0 {
                                        break;
                                    }
                                    let _ = c.lbu(p);
                                    back_edge(c, 0x003e_a3b0)?;
                                }
                            }
                        }

                        // 0xa468: `+usr` user record.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PUSR && c.lw(api.wrapping_add(F_USER_HASH)) != 0 {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fi = tfind(c, out3, KEY_I)?;
                            let s2 = tgetnum(c, fi, u64::MAX)?;
                            if (s2 as i64) >= 0 {
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fnm = tfind(c, out3, KEY_N)?;
                                if fnm == 0 {
                                    let h = c.lw(api.wrapping_add(F_USER_HASH));
                                    let s1 = call2(c, LOBBY_HASH_FIND_INT, h, s2)?;
                                    if s1 != 0 {
                                        let h = c.lw(api.wrapping_add(F_USER_HASH));
                                        call2(c, LOBBY_HASH_DEL_INT, h, s2)?;
                                        let l = c.lw(api.wrapping_add(F_USER_LIST));
                                        let v = call2(c, LOBBY_LIST_REMOVE, l, s1)?;
                                        call1(c, LOBBY_MEM_FREE, v)?;
                                    }
                                } else {
                                    let s4 = call1(c, LOBBY_MEM_ALLOC, 0x138)?;
                                    let s4u = s4 as u32;
                                    call3(c, MEMSET, s4, 0, 0x138)?;
                                    c.sw(s4u, s2);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_N)?;
                                    let dst = sx(s4u.wrapping_add(8));
                                    tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_A)?;
                                    let addr = tgetaddr(c, f, 0)?;
                                    c.sw(s4u.wrapping_add(0x30), addr);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_P)?;
                                    let dst = sx(s4u.wrapping_add(0x28));
                                    tgetstr(c, f, dst, 8, KEY_EMPTY)?;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_F)?;
                                    let flags = tgetflags(c, f, 0)?;
                                    c.sw(s4u.wrapping_add(4), flags);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_S)?;
                                    let dst = sx(s4u.wrapping_add(0x38));
                                    tgetstr(c, f, dst, 0x80, KEY_EMPTY)?;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_R)?;
                                    let rv = tgetnum(c, f, 0)?;
                                    c.sw(s4u.wrapping_add(0x34), rv);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_X)?;
                                    let dst = sx(s4u.wrapping_add(0xb8));
                                    tgetstr(c, f, dst, 0x80, KEY_EMPTY)?;
                                    let h = c.lw(api.wrapping_add(F_USER_HASH));
                                    let id = c.lw(s4u);
                                    let s1 = call2(c, LOBBY_HASH_FIND_INT, h, id)?;
                                    let s4_final = if s1 == 0 {
                                        let l = c.lw(api.wrapping_add(F_USER_LIST));
                                        let node = call2(c, LOBBY_LIST_ADD, l, s4)?;
                                        let h = c.lw(api.wrapping_add(F_USER_HASH));
                                        let id = c.lw(s4u);
                                        call3(c, LOBBY_HASH_ADD_INT, h, id, node)?;
                                        s4u
                                    } else {
                                        let l = c.lw(api.wrapping_add(F_USER_LIST));
                                        let s0 = call2(c, LOBBY_LIST_GET_DATA, l, s1)?;
                                        copy_user_record(c, s0 as u32, s4u);
                                        let l = c.lw(api.wrapping_add(F_USER_LIST));
                                        call3(c, LOBBY_LIST_UPDATE, l, s1, s0)?;
                                        call1(c, LOBBY_MEM_FREE, s4)?;
                                        s0 as u32
                                    };
                                    let flags = c.lw((s4_final).wrapping_add(4));
                                    if (flags & 0x200000) != 0 {
                                        c.sw(api.wrapping_add(F_USER_RI), flags);
                                    }
                                }
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let ft = tfind(c, out3, KEY_T)?;
                                let tv = tgetnum(c, ft, 0)?;
                                let room = c.lw(api.wrapping_add(F_ROOM));
                                call3(c, LOBBY_API_UPDATE_ROOM_COUNT, api_full, room, tv)?;
                                let ev = c.lw(api.wrapping_add(F_EVENTS));
                                c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x40));
                            }
                        }

                        // 0xa790: `+rnk` rank record.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PRNK && c.lw(api.wrapping_add(F_RANK_HASH)) != 0 {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let fd = tfind(c, out3, KEY_D)?;
                            let dval = tgetnum(c, fd, 0)?;
                            if dval == u64::MAX - 1 {
                                loop {
                                    let h = c.lw(api.wrapping_add(F_RANK_HASH));
                                    let s1 = call1(c, LOBBY_HASH_POP_ANY, h)?;
                                    if s1 == 0 {
                                        break;
                                    }
                                    let l = c.lw(api.wrapping_add(F_RANK_LIST));
                                    back_edge(c, 0x003e_a7d8)?;
                                    let v = call2(c, LOBBY_LIST_REMOVE, l, s1)?;
                                    call1(c, LOBBY_MEM_FREE, v)?;
                                }
                                let ev = c.lw(api.wrapping_add(F_EVENTS));
                                c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                            } else {
                                let s2 = call1(c, LOBBY_MEM_ALLOC, 0xa8)?;
                                let s2u = s2 as u32;
                                c.sw(s2u.wrapping_add(4), 0);
                                let s4 = sx(s2u.wrapping_add(8));
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_A)?;
                                let av = tgetnum(c, f, 0)?;
                                c.sw(s2u, av);
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_N)?;
                                tgetstr(c, f, s4, 0x20, KEY_EMPTY)?;
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_S)?;
                                let dst = sx(s2u.wrapping_add(0x28));
                                tgetstr(c, f, dst, 0x80, KEY_EMPTY)?;
                                if (c.lw(s2u) as i64) >= 8192 {
                                    c.sw(s2u, 0x1fff);
                                }
                                let h = c.lw(api.wrapping_add(F_RANK_HASH));
                                let s1 = call2(c, LOBBY_HASH_FIND_STR, h, s4)?;
                                if s1 != 0 {
                                    if (c.lw(s2u) as i64) <= 0 {
                                        let h = c.lw(api.wrapping_add(F_RANK_HASH));
                                        let node = call2(c, LOBBY_HASH_DEL_STR, h, s4)?;
                                        let l = c.lw(api.wrapping_add(F_RANK_LIST));
                                        let v = call2(c, LOBBY_LIST_REMOVE, l, node)?;
                                        call1(c, LOBBY_MEM_FREE, v)?;
                                        call1(c, LOBBY_MEM_FREE, s2)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                                    } else {
                                        let l = c.lw(api.wrapping_add(F_RANK_LIST));
                                        let a2 = call2(c, LOBBY_LIST_GET_DATA, l, s1)?;
                                        c.g[A2][0] = a2;
                                        copy_rank_record(c, a2 as u32, s2u);
                                        let l = c.lw(api.wrapping_add(F_RANK_LIST));
                                        call3(c, LOBBY_LIST_UPDATE, l, s1, a2)?;
                                        call1(c, LOBBY_MEM_FREE, s2)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                                    }
                                } else if (c.lw(s2u) as i64) <= 0 {
                                    call1(c, LOBBY_MEM_FREE, s2)?;
                                    let ev = c.lw(api.wrapping_add(F_EVENTS));
                                    c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                                } else {
                                    let l = c.lw(api.wrapping_add(F_RANK_LIST));
                                    let node = call2(c, LOBBY_LIST_ADD, l, s2)?;
                                    let h = c.lw(api.wrapping_add(F_RANK_HASH));
                                    call3(c, LOBBY_HASH_ADD_STR, h, s4, node)?;
                                    let ev = c.lw(api.wrapping_add(F_EVENTS));
                                    c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                                }
                            }
                        }

                        // 0xaa04: `+snp` snapshot users into the selected channel.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_PSNP {
                            let chan = c.lw(api.wrapping_add(F_CHAN));
                            if (chan as i64) >= 4 && (chan as i64) < 8 {
                                let s6 = 0x14u64;
                                let s5 = sx(api.wrapping_add(F_TABLES));
                                let off = sx((chan as u32).wrapping_mul(s6 as u32));
                                let slot = sx((s5 as u32).wrapping_add(off as u32));
                                let hash = c.lw(slot as u32);
                                if hash != 0 {
                                    let s2 = call1(c, LOBBY_MEM_ALLOC, 0xa8)?;
                                    let s2u = s2 as u32;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_R)?;
                                    let rv = tgetnum(c, f, 0)?;
                                    c.sw(s2u.wrapping_add(4), rv);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_P)?;
                                    let pv = tgetnum(c, f, 0)?;
                                    c.sw(s2u, pv);
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_N)?;
                                    let dst = sx(s2u.wrapping_add(8));
                                    tgetstr(c, f, dst, 0x20, KEY_EMPTY)?;
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let f = tfind(c, out3, KEY_S)?;
                                    let dst = sx(s2u.wrapping_add(0x28));
                                    tgetstr(c, f, dst, 0x80, KEY_EMPTY)?;
                                    if (c.lw(s2u) as i64) >= 8192 {
                                        c.sw(s2u, 0x1fff);
                                    }
                                    let chan2 = c.lw(api.wrapping_add(F_CHAN));
                                    let off2 = sx((chan2 as u32).wrapping_mul(s6 as u32));
                                    let slot2 = sx((s5 as u32).wrapping_add(off2 as u32));
                                    let s4 = sx(s2u.wrapping_add(8));
                                    let hash2 = c.lw(slot2 as u32);
                                    let s1 = call2(c, LOBBY_HASH_FIND_STR, hash2, s4)?;
                                    if s1 != 0 {
                                        let s0base = sx(api.wrapping_add(F_TABLE_LIST0));
                                        let chan3 = c.lw(api.wrapping_add(F_CHAN));
                                        let off3 = sx((chan3 as u32).wrapping_mul(s6 as u32));
                                        let list_at = sx((s0base as u32).wrapping_add(off3 as u32));
                                        let list = c.lw(list_at as u32);
                                        let a2 = call2(c, LOBBY_LIST_GET_DATA, list, s1)?;
                                        c.g[A2][0] = a2;
                                        copy_snap_record(c, a2 as u32, s2u);
                                        let chan4 = c.lw(api.wrapping_add(F_CHAN));
                                        let off4 = sx((chan4 as u32).wrapping_mul(s6 as u32));
                                        let list_at2 =
                                            sx((s0base as u32).wrapping_add(off4 as u32));
                                        let list2 = c.lw(list_at2 as u32);
                                        call3(c, LOBBY_LIST_UPDATE, list2, s1, a2)?;
                                        call1(c, LOBBY_MEM_FREE, s2)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                                    } else {
                                        let chan5 = c.lw(api.wrapping_add(F_CHAN));
                                        let off5 = sx((chan5 as u32).wrapping_mul(s6 as u32));
                                        let slot3 = sx((s5 as u32).wrapping_add(off5 as u32));
                                        let list = c.lw((slot3 as u32).wrapping_add(4));
                                        let node = call2(c, LOBBY_LIST_ADD, list, s2)?;
                                        let hash3 = c.lw(slot3 as u32);
                                        call3(c, LOBBY_HASH_ADD_STR, hash3, s4, node)?;
                                        let ev = c.lw(api.wrapping_add(F_EVENTS));
                                        c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x80));
                                    }
                                }
                            }
                        }

                        // 0xac54: `move` / `room` identifiers.
                        v1 = c.lw(frame.wrapping_add(0x360));
                        if v1 == TAG_MOVE || v1 == TAG_ROOM {
                            if c.lw(frame.wrapping_add(0x364)) == 0 {
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let fl = tfind(c, out3, KEY_LIDENT)?;
                                let s0 = tgetnum(c, fl, u64::MAX)?;
                                if (s0 as i64) >= 0 {
                                    let out3 = c.lw(frame.wrapping_add(0x368));
                                    let fc = tfind(c, out3, KEY_LCOUNT)?;
                                    let count = tgetnum(c, fc, 0)?;
                                    call3(c, LOBBY_API_UPDATE_ROOM_COUNT, api_full, s0, count)?;
                                }
                            }
                        }
                        if v1 == TAG_MOVE {
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_IDENT)?;
                            let id = tgetnum(c, f, 0)?;
                            let out3 = c.lw(frame.wrapping_add(0x368));
                            let f = tfind(c, out3, KEY_COUNT)?;
                            let count = tgetnum(c, f, 0)?;
                            c.g[A2][0] = count;
                            if id != c.lw(api.wrapping_add(F_ROOM)) {
                                c.sw(api.wrapping_add(F_ROOM), id);
                                call3(c, LOBBY_API_UPDATE_ROOM_COUNT, api_full, id, count)?;
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_NAME)?;
                                let dst = sx(api.wrapping_add(F_USER_STR));
                                tgetstr(c, f, dst, 0x40, KEY_EMPTY)?;
                                let out3 = c.lw(frame.wrapping_add(0x368));
                                let f = tfind(c, out3, KEY_FLAGS)?;
                                let fl = tgetflags(c, f, 0)?;
                                c.sw(api.wrapping_add(F_USER_RF), fl);
                                let ev = c.lw(api.wrapping_add(F_EVENTS));
                                c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 8));
                                if c.lw(api.wrapping_add(F_USER_HASH)) != 0 {
                                    loop {
                                        let h = c.lw(api.wrapping_add(F_USER_HASH));
                                        let s1 = call1(c, LOBBY_HASH_POP_ANY, h)?;
                                        if s1 == 0 {
                                            break;
                                        }
                                        let l = c.lw(api.wrapping_add(F_USER_LIST));
                                        back_edge(c, 0x003e_ada0)?;
                                        let v = call2(c, LOBBY_LIST_REMOVE, l, s1)?;
                                        call1(c, LOBBY_MEM_FREE, v)?;
                                    }
                                    let ev = c.lw(api.wrapping_add(F_EVENTS));
                                    c.sw(api.wrapping_add(F_EVENTS), sx((ev as u32) | 0x40));
                                }
                            }
                        }
                        Next::RecvPeek
                    }
                };

                if let Next::Tail = next {
                    break;
                }
                // 0xadd4/0xadd0: drain, then peek the next message.
                let h = c.lw(api.wrapping_add(F_ARIES));
                call_regs(
                    c,
                    PROTO_ARIES_RECV,
                    &[(A0, h), (A1, 0), (A2, 0), (A3, 0), (T0, 0)],
                )?;
                let h = c.lw(api.wrapping_add(F_ARIES));
                let a1 = sx(frame.wrapping_add(0x360));
                let a2 = sx(frame.wrapping_add(0x364));
                let a3 = sx(frame.wrapping_add(0x368));
                peek = call4(c, PROTO_ARIES_PEEK, h, a1, a2, a3)?;
                c.g[A2][0] = peek;
            }

            // 0xae08: sort lists; re-arm the server ping timer when due.
            call1(c, LOBBY_API_SORT_LISTS, api_full)?;
            let ping_a = c.lw(api.wrapping_add(F_SERVER_PING_A));
            if ping_a == 0 {
                return Ok(());
            }
            if s7 < ping_a {
                return Ok(());
            }
            call1(c, LOBBY_API_PING_SERVER, api_full)?;
            let next_ping = sx((s7 as u32).wrapping_add(0x7530));
            c.sw(api.wrapping_add(F_SERVER_PING_A), next_ping);
            Ok(())
        })
    }

    pub fn a_lobby_api_update(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = lobby_api_update(c, crate::abi::arg64(c, 0));
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::a_lobby_api_update;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::Cpu;

    const GATE: u32 = DATA + 0x2810;
    const MAGIC: u32 = 0x5e21_0012;

    const CFG: u32 = DATA + 0x10000;
    const SCRIPT: u32 = DATA + 0x11000;
    const JOURNAL: u32 = DATA + 0x13000;
    const PAYLOAD: u32 = DATA + 0x13080;
    const STR_BUF: u32 = DATA + 0x14000;
    const API: u32 = DATA + 0x15000;
    const ALLOC: u32 = DATA + 0x20000;
    const NODES: u32 = DATA + 0x2c000;
    const CB_TARGET: u32 = DATA + 0x3a000;
    const POP_TARGET: u32 = DATA + 0x3a100;

    const CFG_TICK: u32 = CFG + 0x00;
    const CFG_FIND_SALT: u32 = CFG + 0x04;
    const CFG_SCRIPT_LEN: u32 = CFG + 0x08;
    const CFG_CNT_FIND: u32 = CFG + 0x10;
    const CFG_CNT_NUM: u32 = CFG + 0x14;
    const CFG_CNT_FLAGS: u32 = CFG + 0x18;
    const CFG_CNT_ADDR: u32 = CFG + 0x1c;
    const CFG_CNT_DATE: u32 = CFG + 0x20;
    const CFG_CNT_STR: u32 = CFG + 0x24;
    const CFG_CNT_PEEK: u32 = CFG + 0x28;
    const CFG_CNT_POP: u32 = CFG + 0x2c;
    const CFG_CNT_ALLOC: u32 = CFG + 0x30;
    const CFG_CNT_HASHPOP: u32 = CFG + 0x34;
    const CFG_CNT_FINDINT: u32 = CFG + 0x38;
    const CFG_CNT_FINDSTR: u32 = CFG + 0x3c;
    const CFG_CNT_LISTGET: u32 = CFG + 0x40;
    const CFG_CNT_STATUS: u32 = CFG + 0x44;
    const CFG_CNT_LISTADD: u32 = CFG + 0x48;
    const CFG_CNT_LISTREM: u32 = CFG + 0x4c;

    const CFG_NUM: u32 = CFG + 0x80;
    const CFG_FLAGS: u32 = CFG + 0xa0;
    const CFG_ADDR: u32 = CFG + 0xc0;
    const CFG_DATE: u32 = CFG + 0xe0;
    const CFG_STATUS: u32 = CFG + 0x100;
    const CFG_POP_MODE: u32 = CFG + 0x120;
    const CFG_POP_ARG: u32 = CFG + 0x140;

    const F_ARIES: u32 = 0x00;
    const F_STATE: u32 = 0x0c;
    const F_TICK: u32 = 0x10;
    const F_TICK2: u32 = 0x14;
    const F_SERVER_PING_B: u32 = 0x1c;
    const F_TABLES: u32 = 0x310;
    const F_TABLE_LIST0: u32 = 0x314;
    const F_USER_HASH: u32 = 0x324;
    const F_USER_LIST: u32 = 0x328;
    const F_RANK_HASH: u32 = 0x338;
    const F_RANK_LIST: u32 = 0x33c;
    const F_PEER_PORT: u32 = 0x3b0;
    const F_PEER_HOST: u32 = 0x3b4;
    const F_CHAN: u32 = 0x508;
    const F_CONNECT_WORD2: u32 = 0x50c;
    const F_CB: u32 = 0x514;
    const F_CB_ARG: u32 = 0x518;
    const F_MSG_CB: u32 = 0x51c;
    const F_MSG_ARG: u32 = 0x520;
    const F_TERM_CB: u32 = 0x52c;
    const F_TERM_ARG: u32 = 0x530;
    const F_PLAY_CB: u32 = 0x534;
    const F_PLAY_ARG: u32 = 0x538;
    const F_ROOM: u32 = 0x1b8;

    const TAG_ATDIR: u64 = 0x4064_6972;
    const TAG_SKEY: u64 = 0x736b_6579;
    const TAG_SELE: u64 = 0x7365_6c65;
    const TAG_AUTH: u64 = 0x6175_7468;
    const TAG_ACCT: u64 = 0x6163_6374;
    const TAG_SNAP: u64 = 0x736e_6170;
    const TAG_PERS: u64 = 0x7065_7273;
    const TAG_PSES: u64 = 0x2b73_6573;
    const TAG_PMSG: u64 = 0x2b6d_7367;
    const TAG_PWHO: u64 = 0x2b77_686f;
    const TAG_PROO: u64 = 0x2b72_6f6d;
    const TAG_PPOP: u64 = 0x2b70_6f70;
    const TAG_PUSR: u64 = 0x2b75_7372;
    const TAG_PRNK: u64 = 0x2b72_6e6b;
    const TAG_PSNP: u64 = 0x2b73_6e70;
    const TAG_MOVE: u64 = 0x6d6f_7665;
    const TAG_ROOM: u64 = 0x726f_6f6d;
    const TAG_PNG: u64 = 0x7e70_6e67;
    const TAG_CONN: u64 = 0x636f_6e6e;
    const TAG_TIME: u64 = 0x7469_6d65;
    const TAG_OFFL: u64 = 0x6f66_666c;
    const TAG_IDLE: u64 = 0x6964_6c65;
    const TAG_RDIR: u64 = 0x7264_6972;
    const TAG_TERM: u64 = 0x7465_726d;

    const TAGS: [u64; 20] = [
        TAG_PSES, TAG_PMSG, TAG_PWHO, TAG_PROO, TAG_PPOP, TAG_PUSR, TAG_PRNK, TAG_PSNP, TAG_MOVE,
        TAG_ROOM, TAG_SKEY, TAG_SELE, TAG_AUTH, TAG_ACCT, TAG_SNAP, TAG_PERS, TAG_PNG, TAG_CONN,
        TAG_TIME, TAG_OFFL,
    ];

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fn next_counter(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n.wrapping_add(1));
        n
    }

    gated_fakes! {
        fake_tick s14 OVERRIDE_003F5D88 f_003f5d88__generated |c| {
            let v = c.bus.read32(CFG_TICK);
            answer(c, sx(v));
        };
        fake_terminate s14 OVERRIDE_003E7F70 f_003e7f70__generated |c| answer(c, 0);
        fake_process_pings s14 OVERRIDE_003E7C40 f_003e7c40__generated |c| answer(c, 0);
        fake_strnzcpy s14 OVERRIDE_003EBB60 f_003ebb60__generated |c| answer(c, 0);
        fake_set_number s14 OVERRIDE_003EBE40 f_003ebe40__generated |c| answer(c, 0);
        fake_send s14 OVERRIDE_003F5910 f_003f5910__generated |c| {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            answer(c, 0);
        };
        fake_pop_request s14 OVERRIDE_003E77F0 f_003e77f0__generated |c| {
            let n = next_counter(c, CFG_CNT_POP);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let mode = c.bus.read32(CFG_POP_MODE + 4 * ((n + salt) % 8));
            let arg = c.bus.read32(CFG_POP_ARG + 4 * ((n + salt) % 8));
            let out = c.g[A1][0] as u32;
            let handler = if mode == 0 { 0 } else { POP_TARGET + 4 * ((n + salt) % 4) };
            c.bus.write32(out.wrapping_add(0x38), handler);
            c.bus.write32(out.wrapping_add(0x3c), arg);
            answer(c, 0);
        };
        fake_status s14 OVERRIDE_003F57C8 f_003f57c8__generated |c| {
            let n = next_counter(c, CFG_CNT_STATUS);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_STATUS + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_find s14 OVERRIDE_003EB6D8 f_003eb6d8__generated |c| {
            let n = next_counter(c, CFG_CNT_FIND);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 5) == 0 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1a000 + 4 * (n % 64)));
            }
        };
        fake_get_address s14 OVERRIDE_003ECFF8 f_003ecff8__generated |c| {
            let n = next_counter(c, CFG_CNT_ADDR);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_ADDR + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_get_number s14 OVERRIDE_003ECF30 f_003ecf30__generated |c| {
            let n = next_counter(c, CFG_CNT_NUM);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_NUM + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_get_string s14 OVERRIDE_003ED378 f_003ed378__generated |c| {
            let n = next_counter(c, CFG_CNT_STR);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let dst = c.g[A1][0] as u32;
            let len = c.g[A2][0] as u32;
            let pat: &[u8] = match (n + salt) % 8 {
                5 => &b"x"[..],
                6 | 7 => &b""[..],
                _ => &b"12 34 56 78"[..],
            };
            if len > 0 && dst != 0 {
                let max = (len - 1).min(15) as usize;
                let k = pat.len().min(max);
                for i in 0..k {
                    c.bus.write8(dst + i as u32, pat[i]);
                }
                c.bus.write8(dst + k as u32, 0);
            }
            answer(c, 0);
        };
        fake_unconnect s14 OVERRIDE_003F5738 f_003f5738__generated |c| answer(c, 0);
        fake_ping_server s14 OVERRIDE_003E9590 f_003e9590__generated |c| answer(c, 0);
        fake_debug_printf s14 OVERRIDE_003E76A8 f_003e76a8__generated |c| answer(c, 0);
        fake_connect s14 OVERRIDE_003F5638 f_003f5638__generated |c| answer(c, 0);
        fake_set_address s14 OVERRIDE_003EBFC8 f_003ebfc8__generated |c| answer(c, 0);
        fake_set_binary s14 OVERRIDE_003EC300 f_003ec300__generated |c| {
            c.bus.write64(JOURNAL + 8, c.g[T0][0]);
            answer(c, 0);
        };
        fake_decode_hex s14 OVERRIDE_003ED578 f_003ed578__generated |c| answer(c, 0);
        fake_get_flags s14 OVERRIDE_003ECFB0 f_003ecfb0__generated |c| {
            let n = next_counter(c, CFG_CNT_FLAGS);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_FLAGS + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_get_date s14 OVERRIDE_003EDB08 f_003edb08__generated |c| {
            let n = next_counter(c, CFG_CNT_DATE);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_DATE + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_update_room_count s14 OVERRIDE_003E7B00 f_003e7b00__generated |c| answer(c, 0);
        fake_list_remove s14 OVERRIDE_003EE480 f_003ee480__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTREM);
            answer(c, sx(DATA + 0x1b000 + 4 * (n % 32)));
        };
        fake_hash_pop_any s14 OVERRIDE_003EE9A0 f_003ee9a0__generated |c| {
            let n = next_counter(c, CFG_CNT_HASHPOP);
            if n % 3 == 2 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1c000 + 0x10 * (n % 8)));
            }
        };
        fake_hash_find_int s14 OVERRIDE_003EEEE8 f_003eeee8__generated |c| {
            let n = next_counter(c, CFG_CNT_FINDINT);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 5) == 0 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1d000 + 0x10 * (n % 16)));
            }
        };
        fake_list_get_data s14 OVERRIDE_003EE468 f_003ee468__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTGET);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 11) == 9 {
                answer(c, 0);
            } else {
                let idx = (n + salt) % 8;
                answer(c, sx(NODES + idx * 0x200));
            }
        };
        fake_list_update s14 OVERRIDE_003EE3E0 f_003ee3e0__generated |c| answer(c, 0);
        fake_list_add s14 OVERRIDE_003EE320 f_003ee320__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTADD);
            answer(c, sx(DATA + 0x1e000 + 4 * (n % 32)));
        };
        fake_hash_add_int s14 OVERRIDE_003EEDA0 f_003eeda0__generated |c| answer(c, 0);
        fake_hash_del_int s14 OVERRIDE_003EEF40 f_003eef40__generated |c| answer(c, 0);
        fake_hash_find_str s14 OVERRIDE_003EEC88 f_003eec88__generated |c| {
            let n = next_counter(c, CFG_CNT_FINDSTR);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 5) == 1 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1d400 + 0x10 * (n % 16)));
            }
        };
        fake_hash_add_str s14 OVERRIDE_003EEB30 f_003eeb30__generated |c| answer(c, 0);
        fake_hash_del_str s14 OVERRIDE_003EED08 f_003eed08__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTREM);
            answer(c, sx(DATA + 0x1b400 + 4 * (n % 32)));
        };
        fake_sort_lists s14 OVERRIDE_003E7BA0 f_003e7ba0__generated |c| answer(c, 0);
        fake_recv s14 OVERRIDE_003F5C38 f_003f5c38__generated |c| answer(c, 0);
        fake_peek s14 OVERRIDE_003F5A70 f_003f5a70__generated |c| {
            let n = next_counter(c, CFG_CNT_PEEK);
            let len = c.bus.read32(CFG_SCRIPT_LEN);
            if n >= len {
                answer(c, u64::MAX);
            } else {
                let e = SCRIPT + n * 16;
                let tag = c.bus.read32(e);
                let out2 = c.bus.read32(e + 4);
                let out3 = c.bus.read32(e + 8);
                let res = c.bus.read32(e + 12);
                let a1 = c.g[A1][0] as u32;
                let a2 = c.g[A2][0] as u32;
                let a3 = c.g[A3][0] as u32;
                c.bus.write32(a1, tag);
                c.bus.write32(a2, out2);
                c.bus.write32(a3, out3);
                answer(c, sx(res));
            }
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let len = (c.g[A2][0] as u32).min(0x400);
            for i in 0..len {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, 0);
        };
        fake_alloc s06 OVERRIDE_002591E8 f_002591e8__generated |c| {
            let n = next_counter(c, CFG_CNT_ALLOC);
            answer(c, sx(ALLOC + 0x400 * (n % 12)));
        };
        fake_free s06 OVERRIDE_00259210 f_00259210__generated |c| answer(c, 0);
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            for i in 0..0x100u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
            }
            answer(c, 0);
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let dst = c.g[A0][0] as u32;
            c.bus.write8(dst, b'0');
            c.bus.write8(dst.wrapping_add(1), 0);
            answer(c, 0);
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003e_95c8, 0);
        c.pc = 0x003e_95c8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.g[A0][0] = sx(API);

        // Fixture data.
        fill(c, &mut r, CFG, 0x200 / 4);
        fill(c, &mut r, SCRIPT, 0x100 / 4);
        fill(c, &mut r, JOURNAL, 0x40 / 4);
        fill(c, &mut r, PAYLOAD, 0x80 / 4);
        fill(c, &mut r, STR_BUF, 0x40 / 4);
        fill(c, &mut r, API, 0x560 / 4);
        fill(c, &mut r, ALLOC, 0x4000 / 4);
        fill(c, &mut r, NODES, 0x1000 / 4);
        for i in 0..8u32 {
            let node = NODES + i * 0x200 + 0x5c;
            if i % 2 == 0 {
                c.bus.write8(node, b'1');
                c.bus.write8(node + 1, b'2');
                c.bus.write8(node + 2, 0);
            } else {
                c.bus.write8(node, b'x');
                c.bus.write8(node + 1, 0);
            }
        }
        for (i, b) in b"payload\0".iter().enumerate() {
            c.bus.write8(STR_BUF + i as u32, *b);
        }

        let tick = 10000 + (seed % 7) * 1000;
        put32(c, CFG_TICK, tick);
        put32(c, CFG_FIND_SALT, seed);
        for i in 0..8u32 {
            let j = ((i as usize) + (seed as usize)) % 8;
            put32(
                c,
                CFG_NUM + 4 * i,
                [0u32, 1, 0xffff_ffff, 2, 0x1fff, 0x2000, 0x64, 0xffff_fffe][j],
            );
            put32(
                c,
                CFG_FLAGS + 4 * i,
                [
                    0u32,
                    4,
                    0x10000,
                    0x200000,
                    0x10004,
                    0x20,
                    0xffff_ffff,
                    0x200004,
                ][j],
            );
            put32(
                c,
                CFG_ADDR + 4 * i,
                [0u32, PAYLOAD, 0, STR_BUF, 0x1234, 0, API, 0][j],
            );
            put32(
                c,
                CFG_DATE + 4 * i,
                [
                    0u32,
                    1,
                    0xffff_ffff,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x1234_5678,
                    0,
                    2,
                ][j],
            );
            put32(
                c,
                CFG_STATUS + 4 * i,
                [0u32, 1, 0xffff_ffff, 0x1234, 0, 42, 0x8000_0000, 7][j],
            );
            put32(c, CFG_POP_MODE + 4 * i, [1u32, 0, 1, 1, 0, 1, 1, 0][j]);
            put32(
                c,
                CFG_POP_ARG + 4 * i,
                [
                    0x1111u32,
                    0x2222,
                    0xffff_ffff,
                    0x3333,
                    0,
                    0x4444,
                    0x5555,
                    0x6666,
                ][j],
            );
        }
        for off in [
            CFG_CNT_FIND,
            CFG_CNT_NUM,
            CFG_CNT_FLAGS,
            CFG_CNT_ADDR,
            CFG_CNT_DATE,
            CFG_CNT_STR,
            CFG_CNT_PEEK,
            CFG_CNT_POP,
            CFG_CNT_ALLOC,
            CFG_CNT_HASHPOP,
            CFG_CNT_FINDINT,
            CFG_CNT_FINDSTR,
            CFG_CNT_LISTGET,
            CFG_CNT_STATUS,
            CFG_CNT_LISTADD,
            CFG_CNT_LISTREM,
        ] {
            put32(c, off, 0);
        }

        let state = match seed % 10 {
            0 | 9 => TAG_RDIR,
            1 | 8 => TAG_SKEY,
            2 => TAG_OFFL,
            3 => TAG_TERM,
            4 => TAG_IDLE,
            5 => TAG_CONN,
            6 => TAG_AUTH,
            _ => TAG_ACCT,
        };
        put32(c, API + F_STATE, state as u32);
        put32(
            c,
            API + F_ARIES,
            if seed % 13 == 0 {
                0
            } else {
                0x0012_3456 + seed
            },
        );
        match seed % 6 {
            0 => {
                put32(c, API + F_TICK2, 0);
                put32(c, API + F_TICK, tick + 100);
            }
            1 => {
                put32(c, API + F_TICK2, tick.wrapping_sub(10000));
                put32(c, API + F_TICK, tick);
            }
            2 => {
                put32(c, API + F_TICK2, tick.wrapping_sub(100));
                put32(c, API + F_TICK, tick.wrapping_sub(5));
            }
            3 => {
                put32(c, API + F_TICK2, tick.wrapping_add(100));
                put32(c, API + F_TICK, tick.wrapping_add(50));
            }
            4 => {
                put32(c, API + F_TICK2, tick.wrapping_sub(6000));
                put32(c, API + F_TICK, tick.wrapping_sub(30000));
            }
            _ => {
                put32(c, API + F_TICK2, 0);
                put32(c, API + F_TICK, tick);
            }
        }
        put32(
            c,
            API + F_SERVER_PING_B,
            if seed % 4 == 0 { 0xffff_ffff } else { 0x1234 },
        );
        put32(c, API + F_TABLES, if seed % 7 == 0 { 0 } else { PAYLOAD });
        put32(c, API + F_TABLE_LIST0, NODES);
        put32(
            c,
            API + F_USER_HASH,
            if seed % 9 == 0 { 0 } else { PAYLOAD },
        );
        put32(c, API + F_USER_LIST, NODES);
        put32(
            c,
            API + F_RANK_HASH,
            if seed % 8 == 0 { 0 } else { PAYLOAD },
        );
        put32(c, API + F_RANK_LIST, NODES);
        let chan = [0u32, 1, 4, 5, 6, 7, 8, 3][(seed as usize) % 8];
        put32(c, API + F_CHAN, chan);
        put32(c, API + F_CONNECT_WORD2, (seed / 3) % 3);
        put32(c, API + F_ROOM, (seed / 2) % 4);
        put32(
            c,
            API + F_PEER_HOST,
            if seed % 2 == 0 { 0 } else { 0x0a00_0001 + seed },
        );
        put32(c, API + F_PEER_PORT, 7000 + (seed % 100));
        put32(c, API + F_CB, if seed % 2 == 0 { CB_TARGET } else { 0 });
        put32(c, API + F_CB_ARG, 0x1000 + seed);
        put32(
            c,
            API + F_MSG_CB,
            if seed % 3 == 0 { CB_TARGET + 0x10 } else { 0 },
        );
        put32(c, API + F_MSG_ARG, 0x2000 + seed);
        put32(
            c,
            API + F_TERM_CB,
            if seed % 4 == 1 { CB_TARGET + 0x20 } else { 0 },
        );
        put32(c, API + F_TERM_ARG, 0x3000 + seed);
        put32(
            c,
            API + F_PLAY_CB,
            if seed % 5 == 2 { CB_TARGET + 0x30 } else { 0 },
        );
        put32(c, API + F_PLAY_ARG, 0x4000 + seed);
        if (4..8).contains(&chan) && seed % 2 == 0 {
            let slot = API + F_TABLES + chan * 0x14;
            put32(c, slot, PAYLOAD);
            put32(c, slot + 4, NODES);
        }

        // Message script.
        let n_msgs = 3 + (seed % 4);
        for i in 0..n_msgs {
            let (tag, out2, out3, res) = if state == TAG_RDIR && i == 0 {
                (TAG_ATDIR as u32, 0u32, PAYLOAD, 0u32)
            } else if seed % 5 == 0 && i == n_msgs - 1 {
                let out2 = if seed % 10 == 0 {
                    0xffff_ffffu32
                } else {
                    0xfefe_fefeu32
                };
                (0xffff_ffffu32, out2, PAYLOAD, 0u32)
            } else if seed % 3 == 0 && i == 1 {
                (TAG_PNG as u32, 0u32, STR_BUF, 1u32)
            } else {
                let tag = TAGS[((seed as usize) * 5 + (i as usize) * 7) % TAGS.len()] as u32;
                let out2 = match (seed + i) % 4 {
                    0 => 0u32,
                    1 => 1u32,
                    2 => 0xffff_ffffu32,
                    _ => 0xfefe_fefeu32,
                };
                (tag, out2, PAYLOAD, i % 2)
            };
            let e = SCRIPT + i * 16;
            put32(c, e, tag);
            put32(c, e + 4, out2);
            put32(c, e + 8, out3);
            put32(c, e + 12, res);
        }
        put32(c, CFG_SCRIPT_LEN, n_msgs);

        arm(c);
    }

    #[test]
    fn lobby_api_update_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003e95c8__generated,
            a_lobby_api_update,
            64,
            &|c, seed| setup(c, seed),
        );
    }
}
