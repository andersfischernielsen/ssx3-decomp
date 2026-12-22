//! `movieplayer` (misc), native (cluster n32, list `list-n32-misc-movieplayer-1`):
//! `MCManager_v01` (0x0023cf38) and `MCManager_State07_Check` (0x0023f698).
//!
//! Both functions are held out of `TYPED` under Rule 4 (private guest-stack scratch written by
//! legacy callees and passed on to another legacy callee); the old register-level bodies stay in
//! `ssx3-game`. The typed bodies and boundary tests are kept below in `held`/`tests` for the
//! record:
//!
//! - `MCManager_v01` (0x0023cf38): state 0xf builds the save file name through three callee-written
//!   UTF-16 stack buffers: `MCManager_GetSaveTypeTag` (0x241d40) writes the 4-unit type tag into
//!   `frame+0x00..frame+0x07` (mode 0/1) or `frame+0x200..frame+0x207` (mode 2),
//!   `MCManager_GetProductCode` (0x241aa0) writes the 13-unit product code into
//!   `frame+0x200..frame+0x219` (mode 0/1) or `frame+0x00..frame+0x19` (mode 2), and
//!   `UStr_FromAscii_2` (0x2c2540) widens `"%s-%s%04d"` (11 units) at `frame+0x400..frame+0x415`;
//!   the body then passes those buffers on to `UStr_Sprintf` (0x2c26d0), which consumes them. The
//!   buffers are lent with sizes 0x100/0x200 (`frame+0x00..frame+0x1ff`,
//!   `frame+0x200..frame+0x3ff`) and the remaining `frame+0x400..frame+0x5ff` before the saved
//!   `ra` at `frame+0x600`. Exact frontier: `frame+0x00..frame+0x5ff` (the three scratch buffer
//!   spans; current callee writes are the smaller ranges above).
//! - `MCManager_State07_Check` (0x0023f698): the slot-name loop in the allowed-save path calls card
//!   vtable slot 0x70 (`cPS2MemCard_GetStatusString`, 0x2c6128) with `a2 = frame+0x00`, which
//!   writes up to 32 UTF-16 units plus the terminator (`frame+0x00..frame+0x41`), and then passes
//!   that buffer on to `UStr_Cmp` (0x3dbdb0). Exact frontier: `frame+0x00..frame+0x41`.
//!
//! No cycles are charged, guest saved-register spills and register leftovers are not reproduced
//! (the held test-only bodies reproduce only the old frame size needed for the scratch
//! pointers), and no kernel service is used. Floats: the two ramp words in `MCManager_v01` and
//! the two ramp words in `MCManager_State07_Check` are raw 32-bit copies (no FPU arithmetic).

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name). Both functions are held under Rule 4;
/// see the module documentation.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

// --- Held typed bodies (Rule 4; test-only for the record). ------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use crate::abi::{arg, arg64};
    use crate::call::{gcall, gvcall, Unwound};
    use crate::events::{deliver_event_here, event_due};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    type R<T> = Result<T, Unwound>;

    // --- Guest functions still called by address. ---------------------------------------------

    pub(crate) const SET_MODE: u32 = 0x0023_d570;
    pub(crate) const REQUEST_CARD_INFO: u32 = 0x0023_fb20;
    pub(crate) const READ_CURRENT_DIR_INFO: u32 = 0x0024_1fb0;
    pub(crate) const BUILD_SAVE_TITLE: u32 = 0x0023_cdb0;
    pub(crate) const GET_SAVE_TYPE_TAG: u32 = 0x0024_1d40;
    pub(crate) const GET_PRODUCT_CODE: u32 = 0x0024_1aa0;
    pub(crate) const USTR_FROM_ASCII: u32 = 0x002c_2540;
    pub(crate) const USTR_SPRINTF: u32 = 0x002c_26d0;
    pub(crate) const POLL_CARD_STATUS: u32 = 0x0024_1cd8;
    pub(crate) const SET_STATE_NO_CARD: u32 = 0x0023_eb50;
    pub(crate) const RETURN_TO_SLOT_STATE: u32 = 0x0024_2050;
    pub(crate) const USTR_CMP: u32 = 0x003d_bdb0;

    // --- MCManager layout and fixed data. -----------------------------------------------------

    pub(crate) const STATE: u32 = 0x130;
    pub(crate) const RAMP: u32 = 0x110;
    pub(crate) const RAMP_STEP: u32 = 0x114;
    pub(crate) const WAIT: u32 = 0x108;
    pub(crate) const SAVE: u32 = 0xbc;
    pub(crate) const DELETE: u32 = 0xc0;
    pub(crate) const CARD_CHANGED: u32 = 0xc8;
    pub(crate) const FILE_CURSOR: u32 = 0xf8;
    pub(crate) const SAVE_OK: u32 = 0xcc;
    pub(crate) const DELETE_OK: u32 = 0xd4;
    pub(crate) const SAVE_MODE: u32 = 0xb4;
    pub(crate) const CHECK_CARD: u32 = 0x338;
    pub(crate) const SELECTED: u32 = 0x428;
    pub(crate) const CURR_CHECK: u32 = 0x42c;
    pub(crate) const CARD: u32 = 0x434;
    pub(crate) const CARD_STATUS: u32 = 0x43c;
    pub(crate) const MSG: u32 = 0x748;
    pub(crate) const CB_SAVE_PRESSED: u32 = 0x64;
    pub(crate) const CB_DELETE_PRESSED: u32 = 0x68;
    pub(crate) const DEVICE_PLUGGED_IN: u32 = 0x350;
    pub(crate) const DEVICE_SIZE: u32 = 0xe0;
    pub(crate) const SAVE_NAME: u32 = 0x134;
    pub(crate) const TITLE: u32 = 0x234;
    pub(crate) const CURRENT_NAME: u32 = 0x276;

    pub(crate) const NAME_FORMAT: u32 = 0x0047_c178;
    pub(crate) const ICON_PATH: u32 = 0x0047_c188;
    pub(crate) const V01_ENTRY: u32 = 0x0023_cf38;
    pub(crate) const V01_END: u32 = 0x0023_d570;
    pub(crate) const V01_JUMP_TABLE: u32 = 0x0047_c1a0;
    pub(crate) const S07_NAME_LOOP: u32 = 0x0023_f8ec;

    // Card vtable byte offsets.
    pub(crate) const VT_REQUEST_INFO: u32 = 0x28;
    pub(crate) const VT_LIST_DIR: u32 = 0x38;
    pub(crate) const VT_FORMAT: u32 = 0x40;
    pub(crate) const VT_DELETE_FILE: u32 = 0x50;
    pub(crate) const VT_BUSY: u32 = 0x58;
    pub(crate) const VT_SLOT_NAME: u32 = 0x70;
    pub(crate) const VT_FREE_SPACE: u32 = 0xa0;
    pub(crate) const VT_SAVE_SIZE: u32 = 0xb8;
    pub(crate) const VT_QUERY_C8: u32 = 0xc8;
    pub(crate) const VT_PLAYING: u32 = 0x118;
    pub(crate) const VT_ICON: u32 = 0x138;
    pub(crate) const VT_STATUS_BIT1_A: u32 = 0x198;
    pub(crate) const VT_CAN_SAVE: u32 = 0x1a8;
    pub(crate) const VT_CAN_LOAD: u32 = 0x1b8;
    pub(crate) const VT_STATUS_BIT4: u32 = 0x1d0;
    pub(crate) const VT_STATUS_BIT1_B: u32 = 0x1d8;
    pub(crate) const VT_QUERY_208: u32 = 0x208;
    pub(crate) const VT_QUERY_210: u32 = 0x210;
    pub(crate) const VT_FILE_EXISTS: u32 = 0x218;

    // --- Small helpers. -----------------------------------------------------------------------

    #[inline]
    fn rd32(c: &mut Cpu, a: u32) -> u32 {
        c.lw(a) as u32
    }

    #[inline]
    fn wr32(c: &mut Cpu, a: u32, v: u32) {
        c.sw(a, v as u64);
    }

    fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let stack = c.g[SP][0];
        let base = (stack as u32).wrapping_sub(bytes);
        c.g[SP][0] = sx(base);
        let r = f(c, base);
        if r.is_ok() {
            c.g[SP][0] = stack;
        }
        r
    }

    fn call(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
        gcall(c, target, args)?;
        Ok(c.g[V0][0])
    }

    fn callback(c: &mut Cpu, this: u32, off: u32) -> R<u64> {
        let target = rd32(c, this.wrapping_add(off));
        call(c, target, &[])
    }

    fn card_call(c: &mut Cpu, this: u32, off: u32, args: &[u32]) -> R<u64> {
        let card = rd32(c, this.wrapping_add(CARD));
        gvcall(c, card, 0, off / 8, args)?;
        Ok(c.g[V0][0])
    }

    /// The manager's state notifier: its table sits inline at `*(this + MSG)` (`+8` delta,
    /// `+0xc` function), called with `(this + delta, code)`.
    fn report(c: &mut Cpu, this: u32, key: u32, code: u32) -> R<u64> {
        let msg = rd32(c, this.wrapping_add(key));
        let delta = c.lh(msg.wrapping_add(8)) as u32;
        let target = rd32(c, msg.wrapping_add(0xc));
        call(c, target, &[this.wrapping_add(delta), code])
    }

    fn gp_addr(c: &Cpu, off: u32) -> u32 {
        (c.g[GP][0] as u32).wrapping_sub(off)
    }

    fn gp_flag(c: &mut Cpu, value: u32) {
        let a = gp_addr(c, 0x478);
        wr32(c, a, value);
    }

    fn gp_word(c: &mut Cpu, off: u32) -> u32 {
        let a = gp_addr(c, off);
        rd32(c, a)
    }

    fn set_ramp(c: &mut Cpu, this: u32, value: u32, step: u32) {
        wr32(c, this.wrapping_add(RAMP), value);
        wr32(c, this.wrapping_add(RAMP_STEP), step);
    }

    fn record(c: &mut Cpu, this: u32, state: u32) {
        wr32(c, this.wrapping_add(STATE), state);
    }

    fn callback_record(c: &mut Cpu, this: u32, off: u32, state: u32) -> R<u64> {
        let v = callback(c, this, off)?;
        record(c, this, state);
        Ok(v)
    }

    fn callback_clear(c: &mut Cpu, this: u32, off: u32, state: u32) -> R<u64> {
        let v = callback(c, this, off)?;
        gp_flag(c, 0);
        record(c, this, state);
        Ok(v)
    }

    fn callback_ramp(c: &mut Cpu, this: u32, off: u32, step_off: u32, state: u32) -> R<u64> {
        let v = callback(c, this, off)?;
        let step = gp_word(c, step_off);
        set_ramp(c, this, 0x3f80_0000, step);
        record(c, this, state);
        Ok(v)
    }

    fn card_record(c: &mut Cpu, this: u32, off: u32, args: &[u32], state: u32) -> R<u64> {
        let v = card_call(c, this, off, args)?;
        record(c, this, state);
        Ok(v)
    }

    fn wait_record(c: &mut Cpu, this: u32, off: u32, state: u32) -> R<u64> {
        wr32(c, this.wrapping_add(WAIT), 0x3c);
        let v = callback(c, this, off)?;
        record(c, this, state);
        Ok(v)
    }

    /// State 0xf of `MCManager_v01`: save-name formatting through the three scratch buffers.
    fn v01_state0f(c: &mut Cpu, this: u32, sp: u32, state: u32) -> R<u64> {
        let mode = rd32(c, this.wrapping_add(SAVE_MODE));
        let dest = this.wrapping_add(SAVE_NAME);
        let fmt = sp.wrapping_add(0x400);
        let base = sp;
        let code = sp.wrapping_add(0x200);
        if mode == 0 {
            let _ = call(c, GET_SAVE_TYPE_TAG, &[this, 0, base, 0x100])?;
            let _ = call(c, USTR_FROM_ASCII, &[fmt, NAME_FORMAT])?;
        } else if mode != 2 {
            let _ = call(c, GET_SAVE_TYPE_TAG, &[this, 1, base, 0x100])?;
            let _ = call(c, USTR_FROM_ASCII, &[fmt, NAME_FORMAT])?;
        } else {
            let _ = call(c, USTR_FROM_ASCII, &[fmt, NAME_FORMAT])?;
            let _ = call(c, GET_PRODUCT_CODE, &[base, 0x200])?;
            let _ = call(c, GET_SAVE_TYPE_TAG, &[this, 2, code, 0x200])?;
        }
        if mode != 2 {
            let _ = call(c, GET_PRODUCT_CODE, &[code, 0x100])?;
            let cursor = rd32(c, this.wrapping_add(FILE_CURSOR)).wrapping_add(1);
            let _ = gcall(c, USTR_SPRINTF, [dest, fmt, code, base, cursor])?;
        } else {
            let _ = gcall(c, USTR_SPRINTF, [dest, fmt, base, code, 1])?;
        }
        let _ = card_call(c, this, VT_ICON, &[ICON_PATH])?;
        gp_flag(c, 1);
        wr32(c, this.wrapping_add(VT_PLAYING), 1);
        let v = card_call(c, this, VT_PLAYING, &[dest])?;
        record(c, this, state);
        Ok(v)
    }

    /// `void MCManager_v01(MCManager* self, int state)` (0x0023cf38).
    pub(crate) fn mc_manager_v01(c: &mut Cpu, this: u32, state: u64) -> R<u64> {
        let st = state as u32;
        with_stack(c, 0x660, |c, sp| {
            if !(1..=0x38).contains(&st) {
                record(c, this, st);
                return Ok(0);
            }
            loop {
                let block = rd32(
                    c,
                    V01_JUMP_TABLE.wrapping_add(st.wrapping_sub(1).wrapping_mul(4)),
                );
                let out = match block {
                    V01_ENTRY => {
                        if event_due(c) {
                            deliver_event_here(c, V01_ENTRY);
                        }
                        continue;
                    }
                    0x0023_cf84 => {
                        gp_flag(c, 0);
                        let _ = call(c, SET_MODE, &[this, 1])?;
                        wr32(c, this.wrapping_add(0xc4), 0);
                        wr32(c, this.wrapping_add(0xfc), 0xffff_ffff);
                        wr32(c, this.wrapping_add(SAVE), 0);
                        wr32(c, this.wrapping_add(DELETE), 0);
                        record(c, this, st);
                        u64::MAX
                    }
                    0x0023_cfac => {
                        wr32(c, this.wrapping_add(CARD_CHANGED), 0);
                        let selected = rd32(c, this.wrapping_add(SELECTED));
                        let _ = call(c, REQUEST_CARD_INFO, &[this, selected])?;
                        wr32(c, this.wrapping_add(CHECK_CARD), 1);
                        record(c, this, st);
                        1
                    }
                    0x0023_cfc4 => {
                        let selected = rd32(c, this.wrapping_add(SELECTED));
                        wr32(c, this.wrapping_add(CURR_CHECK), selected);
                        let _ = call(c, READ_CURRENT_DIR_INFO, &[this])?;
                        let can = card_call(c, this, VT_CAN_SAVE, &[])?;
                        if can == 0 {
                            let curr = rd32(c, this.wrapping_add(CURR_CHECK));
                            let prod = curr.wrapping_mul(DEVICE_SIZE as u32);
                            let a = this.wrapping_add(prod).wrapping_add(DEVICE_PLUGGED_IN);
                            wr32(c, a, 0);
                        }
                        callback(c, this, 0x90)?
                    }
                    0x0023_d01c => {
                        wr32(c, this.wrapping_add(CARD_CHANGED), 0);
                        let busy = card_call(c, this, VT_BUSY, &[])?;
                        if busy != 0 {
                            report(c, this, MSG, 0x35)?
                        } else {
                            let buf = this.wrapping_add(0x1b4);
                            let v = card_call(c, this, VT_LIST_DIR, &[buf])?;
                            record(c, this, st);
                            v
                        }
                    }
                    0x0023_d074 => callback(c, this, 0x94)?,
                    0x0023_d088 => {
                        let step = gp_word(c, 0x5148);
                        wr32(c, this.wrapping_add(WAIT), 0x5a);
                        set_ramp(c, this, 0x3f80_0000, step);
                        record(c, this, st);
                        0x5a
                    }
                    0x0023_d0a0 => {
                        let busy = card_call(c, this, VT_BUSY, &[])?;
                        if busy != 0 {
                            record(c, this, st);
                            busy
                        } else {
                            let check = rd32(c, this.wrapping_add(CHECK_CARD));
                            if check != 0 {
                                record(c, this, st);
                                sx(check)
                            } else {
                                let selected = rd32(c, this.wrapping_add(SELECTED));
                                let _ = card_call(c, this, VT_REQUEST_INFO, &[selected])?;
                                wr32(c, this.wrapping_add(CHECK_CARD), 1);
                                record(c, this, st);
                                1
                            }
                        }
                    }
                    0x0023_d0f4 => {
                        wr32(c, this.wrapping_add(DELETE), 1);
                        let step = gp_word(c, 0x5144);
                        set_ramp(c, this, 0x3f80_0000, step);
                        let v = callback(c, this, 0x54)?;
                        record(c, this, st);
                        v
                    }
                    0x0023_d120 => {
                        wr32(c, this.wrapping_add(CARD_CHANGED), 0);
                        let buf = this.wrapping_add(0x1b4);
                        card_record(c, this, VT_LIST_DIR, &[buf], st)?
                    }
                    0x0023_d13c => {
                        gp_flag(c, 1);
                        let _ = card_call(c, this, VT_FORMAT, &[])?;
                        let step = gp_word(c, 0x5140);
                        set_ramp(c, this, 0x3f80_0000, step);
                        wr32(c, this.wrapping_add(WAIT), 0x78);
                        record(c, this, st);
                        0x78
                    }
                    0x0023_d17c => {
                        gp_flag(c, 1);
                        let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
                        let v = call(c, BUILD_SAVE_TITLE, &[this, cursor])?;
                        wr32(c, this.wrapping_add(0x10c), 0);
                        wr32(c, this.wrapping_add(0xe4), 0);
                        wr32(c, this.wrapping_add(WAIT), 0);
                        record(c, this, st);
                        v
                    }
                    0x0023_d198 => {
                        wr32(c, this.wrapping_add(WAIT), 0);
                        record(c, this, st);
                        0x0047_c1a0
                    }
                    0x0023_d1a0 => {
                        wr32(c, this.wrapping_add(DELETE), 1);
                        let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
                        gp_flag(c, 1);
                        card_record(c, this, VT_DELETE_FILE, &[cursor], st)?
                    }
                    0x0023_d1bc => v01_state0f(c, this, sp, st)?,
                    0x0023_d2f8 => wait_record(c, this, 0, st)?,
                    0x0023_d304 => {
                        let step = gp_word(c, 0x513c);
                        set_ramp(c, this, 0x3f80_0000, step);
                        let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
                        let title = this.wrapping_add(TITLE);
                        let _ = card_call(c, this, VT_SLOT_NAME, &[cursor, title])?;
                        wr32(c, this.wrapping_add(0x10c), 0);
                        wr32(c, this.wrapping_add(0xe8), 0x4d);
                        let v = callback(c, this, 0x14)?;
                        record(c, this, st);
                        v
                    }
                    0x0023_d354 => wait_record(c, this, 0x18, st)?,
                    0x0023_d36c => {
                        wr32(c, this.wrapping_add(DELETE), 1);
                        gp_flag(c, 1);
                        wr32(c, this.wrapping_add(WAIT), 0x3c);
                        let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
                        card_record(c, this, VT_DELETE_FILE, &[cursor], st)?
                    }
                    0x0023_d3a4 => {
                        wr32(c, this.wrapping_add(DELETE), 0);
                        gp_flag(c, 0);
                        record(c, this, st);
                        0x0047_c1a0
                    }
                    0x0023_d3ac => {
                        wr32(c, this.wrapping_add(DELETE), 0);
                        let v = callback(c, this, 0x34)?;
                        gp_flag(c, 0);
                        record(c, this, st);
                        v
                    }
                    0x0023_d3c4 => {
                        gp_flag(c, 0);
                        wr32(c, this.wrapping_add(0xdc), 1);
                        wr32(c, this.wrapping_add(0xfc), 0xffff_ffff);
                        record(c, this, st);
                        1
                    }
                    0x0023_d3dc => callback_ramp(c, this, 0x48, 0x5138, st)?,
                    0x0023_d3e4 => callback_clear(c, this, 0x4c, st)?,
                    0x0023_d3ec => callback_ramp(c, this, 0x44, 0x5138, st)?,
                    0x0023_d410 => callback_clear(c, this, 0x10, st)?,
                    0x0023_d418 => callback_record(c, this, 0x60, st)?,
                    0x0023_d42c => callback_record(c, this, 0x5c, st)?,
                    0x0023_d440 => callback_record(c, this, 0x3c, st)?,
                    0x0023_d454 => {
                        let v = callback(c, this, 0x24)?;
                        wr32(c, this.wrapping_add(WAIT), 0);
                        record(c, this, st);
                        v
                    }
                    0x0023_d468 => callback_record(c, this, 0x40, st)?,
                    0x0023_d47c => callback_record(c, this, 0x8c, st)?,
                    0x0023_d490 => callback_clear(c, this, 0x48, st)?,
                    0x0023_d498 => {
                        gp_flag(c, 1);
                        let step = gp_word(c, 0x5134);
                        set_ramp(c, this, 0x3f80_0000, step);
                        wr32(c, this.wrapping_add(WAIT), 0x78);
                        card_record(c, this, VT_FORMAT, &[], st)?
                    }
                    0x0023_d4dc => callback_clear(c, this, 0x4c, st)?,
                    0x0023_d4e4 => callback_clear(c, this, 0x50, st)?,
                    0x0023_d4ec => callback_clear(c, this, 0x54, st)?,
                    0x0023_d4f4 => {
                        gp_flag(c, 1);
                        let step = gp_word(c, 0x5130);
                        set_ramp(c, this, 0x3f80_0000, step);
                        wr32(c, this.wrapping_add(WAIT), 0x3c);
                        wr32(c, this.wrapping_add(0x438), 0);
                        record(c, this, st);
                        1
                    }
                    0x0023_d520 => callback_record(c, this, 0x58, st)?,
                    0x0023_d534 => callback_clear(c, this, 0xa0, st)?,
                    0x0023_d53c => callback_clear(c, this, 0xa8, st)?,
                    0x0023_d548 => {
                        gp_flag(c, 0);
                        record(c, this, st);
                        0x0047_c1a0
                    }
                    0x0023_d54c => {
                        record(c, this, st);
                        0x0047_c1a0
                    }
                    _ => {
                        c.g[A0][0] = sx(block);
                        c.jump_out(block, V01_ENTRY, V01_END);
                        c.g[V0][0]
                    }
                };
                return Ok(out);
            }
        })
    }

    // --- MCManager_State07_Check (0x0023f698). ------------------------------------------------

    enum S07End {
        Return(u64),
        Report(u32),
        DeleteCheck,
    }

    fn s07_delete_check(c: &mut Cpu, this: u32) -> R<u64> {
        let hook = rd32(c, this.wrapping_add(CB_DELETE_PRESSED));
        let v = call(c, hook, &[])?;
        if v == 0 {
            return Ok(v);
        }
        let delete_ok = rd32(c, this.wrapping_add(DELETE_OK));
        if delete_ok != 0 {
            let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
            let title = this.wrapping_add(TITLE);
            let _ = card_call(c, this, VT_SLOT_NAME, &[cursor, title])?;
            return report(c, this, MSG, 0x18);
        }
        Ok(sx(delete_ok))
    }

    fn s07_body(c: &mut Cpu, this: u32) -> R<S07End> {
        if rd32(c, this.wrapping_add(0x128)) != 0 && rd32(c, this.wrapping_add(CARD_CHANGED)) != 0 {
            return Ok(S07End::Report(0x38));
        }
        let ready = call(c, POLL_CARD_STATUS, &[this])?;
        let cb = rd32(c, this.wrapping_add(CB_SAVE_PRESSED));
        let h = call(c, cb, &[])?;
        if h == 0 && ready != 0 {
            let flags = rd32(c, this.wrapping_add(CARD_STATUS));
            if flags & 8 != 0 {
                let v = call(c, SET_STATE_NO_CARD, &[this])?;
                return Ok(S07End::Return(v));
            }
            if flags & 0x10 != 0 {
                return Ok(S07End::Report(0x27));
            }
            if flags & 2 != 0 {
                return Ok(S07End::Report(0x30));
            }
            if flags & 1 != 0 {
                return Ok(S07End::Report(5));
            }
            if flags & 4 != 0 {
                return Ok(S07End::Report(0x17));
            }
        }
        if rd32(c, this.wrapping_add(CARD_CHANGED)) != 0 {
            wr32(c, this.wrapping_add(CARD_CHANGED), 0);
            let v = call(c, RETURN_TO_SLOT_STATE, &[this])?;
            return Ok(S07End::Return(v));
        }
        let h6c = rd32(c, this.wrapping_add(0x6c));
        if call(c, h6c, &[])? != 0 {
            return Ok(S07End::Report(1));
        }
        let cb2 = rd32(c, this.wrapping_add(CB_SAVE_PRESSED));
        if call(c, cb2, &[])? == 0 {
            return Ok(S07End::DeleteCheck);
        }
        let save_ok = rd32(c, this.wrapping_add(SAVE_OK));
        let step = gp_word(c, 0x5124);
        wr32(c, this.wrapping_add(RAMP), 0x3f80_0000);
        wr32(c, this.wrapping_add(RAMP_STEP), step);
        if save_ok == 0 {
            let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
            let q = card_call(c, this, VT_QUERY_208, &[cursor])?;
            if q != 0 {
                let _ = report(c, this, MSG, 0x16)?;
                return Ok(S07End::DeleteCheck);
            }
            let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
            let q = card_call(c, this, VT_QUERY_210, &[cursor])?;
            if q != 0 {
                let _ = report(c, this, MSG, 0x17)?;
                return Ok(S07End::DeleteCheck);
            }
            let can = card_call(c, this, VT_CAN_SAVE, &[])?;
            if can == 0 {
                let _ = report(c, this, MSG, 0x14)?;
            }
            return Ok(S07End::DeleteCheck);
        }
        for (slot, want) in [
            (VT_CAN_LOAD, true),
            (VT_STATUS_BIT4, true),
            (VT_STATUS_BIT1_A, false),
            (VT_STATUS_BIT1_B, false),
        ] {
            let r = card_call(c, this, slot, &[])?;
            if (r != 0) != want {
                return Ok(S07End::Report(0xa));
            }
        }
        let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
        let used = card_call(c, this, VT_FILE_EXISTS, &[cursor])?;
        if used == 0 {
            let size = card_call(c, this, VT_SAVE_SIZE, &[])?;
            let free = card_call(c, this, VT_FREE_SPACE, &[])?;
            let mut full = (free as i64) < (size as i64);
            if !full {
                let room = card_call(c, this, VT_QUERY_C8, &[])?;
                full = room == 0;
            }
            if full {
                return Ok(S07End::Report(0x15));
            }
        }
        let mut s0 = 0u32;
        loop {
            let exists = card_call(c, this, VT_FILE_EXISTS, &[s0])?;
            if exists != 0 {
                let sp = c.g[SP][0] as u32;
                let _ = card_call(c, this, VT_SLOT_NAME, &[s0, sp])?;
                let cmp = call(c, USTR_CMP, &[this.wrapping_add(CURRENT_NAME), sp])?;
                if cmp == 0 {
                    let cur = rd32(c, this.wrapping_add(FILE_CURSOR));
                    if s0 != cur {
                        return Ok(S07End::Report(0x37));
                    }
                }
            }
            s0 = s0.wrapping_add(1);
            if s0 >= 6 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, S07_NAME_LOOP);
            }
        }
        let cursor = rd32(c, this.wrapping_add(FILE_CURSOR));
        let exists = card_call(c, this, VT_FILE_EXISTS, &[cursor])?;
        if exists != 0 {
            let title = this.wrapping_add(TITLE);
            let _ = card_call(c, this, VT_SLOT_NAME, &[cursor, title])?;
            return Ok(S07End::Report(9));
        }
        let _ = report(c, this, MSG, 0xd)?;
        Ok(S07End::DeleteCheck)
    }

    /// `void MCManager_State07_Check(MCManager* self)` (0x0023f698).
    pub(crate) fn mc_manager_state07_check(c: &mut Cpu, this: u32) -> R<u64> {
        with_stack(c, 0x230, |c, _sp| {
            let check = rd32(c, this.wrapping_add(CHECK_CARD));
            if check != 0 {
                return Ok(sx(check));
            }
            match s07_body(c, this)? {
                S07End::Return(v) => Ok(v),
                S07End::Report(code) => report(c, this, MSG, code),
                S07End::DeleteCheck => s07_delete_check(c, this),
            }
        })
    }

    // --- Adapters. ----------------------------------------------------------------------------

    fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    pub(crate) fn a_mc_manager_v01(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = mc_manager_v01(c, arg(c, 0), arg64(c, 1));
        done_u64(c, ra, r);
    }

    pub(crate) fn a_mc_manager_state07_check(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = mc_manager_state07_check(c, arg(c, 0));
        done_u64(c, ra, r);
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `movieplayer`).
    const GATE: u32 = DATA + 0x4ae0;
    const MAGIC: u32 = 0x5e32_003f;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CALLS: u32 = F + 0x10;
    const UNWIND_AT: u32 = F + 0x14;
    const SCRIPT_N: u32 = F + 0x18;
    const POLL_RET: u32 = F + 0x20;
    const SET_RET: u32 = F + 0x28;
    const RETURN_SLOT_RET: u32 = F + 0x30;
    const BUILD_RET: u32 = F + 0x38;
    const SCRIPT: u32 = F + 0x100;
    const SCRIPT_MAX: u32 = 64;

    const THIS: u32 = F + 0x1000;
    const CARD_OBJ: u32 = F + 0x2000;
    const CARD_VT: u32 = F + 0x2200;
    const MSG_OBJ: u32 = F + 0x2400;

    const RET_ZERO: u32 = 0x001a_8828;
    const RET_ONE: u32 = 0x001c_5dd0;
    const SCRIPT_TARGET: u32 = 0x002c_4480;
    const NAME_TARGET: u32 = 0x002c_6128;

    const ENTRY_V01: u32 = 0x0023_cf38;
    const ENTRY_S07: u32 = 0x0023_f698;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn slot(c: &mut Cpu, vt: u32, off: u32, target: u32) {
        c.bus.write16(vt.wrapping_add(off), 0);
        c.bus.write32(vt.wrapping_add(off + 4), target);
    }

    fn set_script(c: &mut Cpu, vals: &[u64]) {
        c.bus.write32(SCRIPT_N, 0);
        for (i, v) in vals.iter().enumerate() {
            if (i as u32) < SCRIPT_MAX {
                c.bus.write64(SCRIPT.wrapping_add(8 * i as u32), *v);
            }
        }
    }

    fn wide_write(c: &mut Cpu, dst: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write16(dst.wrapping_add(2 * i as u32), *b as u16);
        }
        c.bus.write16(dst.wrapping_add(2 * s.len() as u32), 0);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn unwind_now(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CALLS);
        c.bus.write32(CALLS, n + 1);
        if c.bus.read32(UNWIND_AT) == n {
            c.g[V0][0] = 0x1357_9bdf_2468_ace0;
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            true
        } else {
            false
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_card_script(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_card_script),
                ssx3_ee::s08::f_002c4480__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let n = c.bus.read32(SCRIPT_N);
        let v = if n < SCRIPT_MAX {
            c.bus.read64(SCRIPT.wrapping_add(8 * n))
        } else {
            0
        };
        c.bus.write32(SCRIPT_N, n + 1);
        answer(c, v);
    }

    fn fake_card_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_card_name),
                ssx3_ee::s08::f_002c6128__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let slot_idx = c.g[A1][0] as u32;
        let dst = c.g[A2][0] as u32;
        let unit = (b'A' as u16).wrapping_add((slot_idx & 7) as u16);
        c.bus.write16(dst, unit);
        c.bus.write16(dst.wrapping_add(2), 0);
        answer(c, sx(dst));
    }

    fn fake_poll_card_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_poll_card_status),
                ssx3_ee::s06::f_00241cd8__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let v = c.bus.read64(POLL_RET);
        answer(c, v);
    }

    fn fake_set_state_no_card(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_state_no_card),
                ssx3_ee::s06::f_0023eb50__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let v = c.bus.read64(SET_RET);
        answer(c, v);
    }

    fn fake_return_to_slot_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_return_to_slot_state),
                ssx3_ee::s06::f_00242050__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let v = c.bus.read64(RETURN_SLOT_RET);
        answer(c, v);
    }

    fn fake_build_save_title(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_save_title),
                ssx3_ee::s06::f_0023cdb0__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let v = c.bus.read64(BUILD_RET);
        answer(c, v);
    }

    fn fake_set_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_mode),
                ssx3_ee::s06::f_0023d570__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        answer(c, 0);
    }

    fn fake_request_card_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_request_card_info),
                ssx3_ee::s06::f_0023fb20__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        answer(c, 0);
    }

    fn fake_read_current_dir_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_read_current_dir_info),
                ssx3_ee::s06::f_00241fb0__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        answer(c, 0);
    }

    fn fake_get_save_type_tag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_save_type_tag),
                ssx3_ee::s06::f_00241d40__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let mode = c.g[A1][0];
        let dst = c.g[A2][0] as u32;
        match mode {
            0 => wide_write(c, dst, b"REP"),
            1 => wide_write(c, dst, b"GAM"),
            2 => wide_write(c, dst, b"SET"),
            _ => {}
        }
        answer(c, sx(dst));
    }

    fn fake_get_product_code(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_product_code),
                ssx3_ee::s06::f_00241aa0__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        wide_write(c, dst, b"BASLUS-20772");
        answer(c, sx(dst));
    }

    fn fake_ustr_from_ascii(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ustr_from_ascii),
                ssx3_ee::s08::f_002c2540__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let mut i = 0u32;
        loop {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write16(dst.wrapping_add(2 * i), b as u16);
            if b == 0 || i >= 63 {
                break;
            }
            i += 1;
        }
        c.bus.write16(dst.wrapping_add(2 * i), 0);
        answer(c, sx(dst));
    }

    fn fake_ustr_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ustr_sprintf),
                ssx3_ee::s08::f_002c26d0__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let fmt = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let t0 = c.g[T0][0] as u32;
        let units = [
            c.bus.read16(fmt),
            b'-' as u16,
            c.bus.read16(a2),
            b'-' as u16,
            c.bus.read16(a3),
            b'-' as u16,
            (t0 & 0xff) as u16,
            0,
        ];
        for (i, u) in units.iter().enumerate() {
            c.bus.write16(dst.wrapping_add(2 * i as u32), *u);
        }
        answer(c, sx(dst));
    }

    fn fake_ustr_cmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ustr_cmp),
                ssx3_ee::s14::f_003dbdb0__generated,
            );
        }
        if unwind_now(c) {
            return;
        }
        let a = c.g[A0][0] as u32;
        let b = c.g[A1][0] as u32;
        let mut diff = 0i32;
        for i in 0..64u32 {
            let ua = c.bus.read16(a.wrapping_add(2 * i)) as i32;
            let ub = c.bus.read16(b.wrapping_add(2 * i)) as i32;
            if ua != ub {
                diff = ua - ub;
                break;
            }
            if ua == 0 {
                break;
            }
        }
        answer(c, sx(diff as u32));
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023D570),
                fake_set_mode,
                prev_cell(fake_set_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023FB20),
                fake_request_card_info,
                prev_cell(fake_request_card_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00241FB0),
                fake_read_current_dir_info,
                prev_cell(fake_read_current_dir_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023CDB0),
                fake_build_save_title,
                prev_cell(fake_build_save_title),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00241D40),
                fake_get_save_type_tag,
                prev_cell(fake_get_save_type_tag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00241AA0),
                fake_get_product_code,
                prev_cell(fake_get_product_code),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2540),
                fake_ustr_from_ascii,
                prev_cell(fake_ustr_from_ascii),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C26D0),
                fake_ustr_sprintf,
                prev_cell(fake_ustr_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00241CD8),
                fake_poll_card_status,
                prev_cell(fake_poll_card_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023EB50),
                fake_set_state_no_card,
                prev_cell(fake_set_state_no_card),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00242050),
                fake_return_to_slot_state,
                prev_cell(fake_return_to_slot_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DBDB0),
                fake_ustr_cmp,
                prev_cell(fake_ustr_cmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4480),
                fake_card_script,
                prev_cell(fake_card_script),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6128),
                fake_card_name,
                prev_cell(fake_card_name),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(SCRIPT_N, 0);
        arm(c);
        r
    }

    fn record_result(c: &mut Cpu) {
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                record_result(c);
            }
            fn $new(c: &mut Cpu) {
                ($adm)(c);
                record_result(c);
            }
        };
    }

    pair!(
        old_v01,
        new_v01,
        ssx3_ee::s06::f_0023cf38__generated,
        a_mc_manager_v01
    );
    pair!(
        old_s07,
        new_s07,
        ssx3_ee::s06::f_0023f698__generated,
        a_mc_manager_state07_check
    );

    // --- MCManager_v01. -----------------------------------------------------------------------

    const V01_EXTRA: [(u32, u32); 9] = [
        (3, 1),
        (3, 2),
        (0xf, 2),
        (0xf, 1),
        (0x32, 1),
        (0x33, 1),
        (0xffff_ffff, 0),
        (0x8000_0000, 0),
        (0x21, 1),
    ];

    const V01_CASES: u32 = 0x3a + 9;

    fn v01_case(i: u32) -> (u32, u32) {
        if i < 0x3a {
            (i, 0)
        } else {
            V01_EXTRA[(i - 0x3a) as usize]
        }
    }

    const V01_CALLBACKS: [u32; 22] = [
        0x00, 0x10, 0x14, 0x18, 0x24, 0x34, 0x3c, 0x40, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x5c,
        0x60, 0x8c, 0x90, 0x94, 0xa0, 0xa8, 0xac,
    ];

    /// Held `MCManager_v01` boundary against the generated twin. Branches: every jump-table state
    /// 1..=0x38 plus out-of-range (0, 0x39, -1, 0x80000000), noncanonical high state bits, the
    /// unknown-block jump_out (state 0x21 with its table word changed to 0x4800), state 3 busy /
    /// check pending / idle, state 0x32 CAN_SAVE true/false (including full-64-bit nonzero and
    /// the device plugged-in clear), state 0x33 busy/idle, state 0xf save modes 0/1/2, non-empty
    /// callback returns, unwind at the first or second fake call on some seeds. Frontier:
    /// `frame+0x00..frame+0x5ff`. Not reached: the jump-table entry pointing back at 0x23cf38
    /// itself.
    #[test]
    fn mc_manager_v01_held_boundary() {
        const SEEDS: u32 = V01_CASES * 4;
        fakes::boundary(old_v01, new_v01, SEEDS, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V01);
            elf_image(c);
            let (st, variant) = v01_case(seed % V01_CASES);
            let rep = seed / V01_CASES;
            if rep == 3 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
            for i in 0..7u32 {
                let a = GAME_GP.wrapping_sub(0x5130 + 4 * i);
                c.bus.write32(a, (r.next_u32() & !7) | i);
            }
            c.bus.write32(GAME_GP.wrapping_sub(0x478), r.next_u32() | 1);
            fill(c, &mut r, THIS, 0x800 / 4);
            fill(c, &mut r, CARD_OBJ, 0x100 / 4);
            fill(c, &mut r, CARD_VT, 0x260 / 4);
            for off in [
                VT_REQUEST_INFO,
                VT_LIST_DIR,
                VT_FORMAT,
                VT_DELETE_FILE,
                VT_BUSY,
                VT_PLAYING,
                VT_ICON,
                VT_CAN_SAVE,
            ] {
                slot(c, CARD_VT, off, SCRIPT_TARGET);
            }
            slot(c, CARD_VT, VT_SLOT_NAME, NAME_TARGET);
            put32(c, CARD_OBJ, CARD_VT);
            c.bus.write16(MSG_OBJ + 8, 0);
            put32(c, MSG_OBJ + 0xc, RET_ONE);
            put32(c, THIS + CARD, CARD_OBJ);
            put32(c, THIS + MSG, MSG_OBJ);
            for (i, off) in V01_CALLBACKS.iter().enumerate() {
                let t = if i % 2 == 0 { RET_ZERO } else { RET_ONE };
                put32(c, THIS + *off, t);
            }
            put32(c, THIS + SELECTED, r.next_u32() % 4);
            put32(c, THIS + FILE_CURSOR, r.next_u32() % 100);
            put32(
                c,
                THIS + SAVE_MODE,
                if variant == 2 {
                    2
                } else if variant == 1 {
                    1
                } else {
                    0
                },
            );
            put32(c, THIS + CHECK_CARD, 0);
            put64(
                c,
                BUILD_RET,
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            );
            let full = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let nz = if rep == 1 { 1u64 << 32 } else { 1u64 };
            let mut vals: Vec<u64> = Vec::new();
            match (st, variant) {
                (3, 0) => vals.push(nz),
                (3, 1) => {
                    vals.push(0);
                    put32(c, THIS + CHECK_CARD, 0x8000_0000);
                }
                (3, 2) => {
                    vals.push(0);
                    vals.push(full);
                }
                (0x32, 0) => vals.push(nz),
                (0x32, 1) => {
                    vals.push(0);
                    vals.push(full);
                }
                (0x33, 0) => vals.push(nz),
                (0x33, 1) => {
                    vals.push(0);
                    vals.push(full);
                }
                (0xf, _) => {
                    vals.push(full);
                    vals.push(full);
                }
                (6, _) | (0xb, _) | (0xe, _) | (0x19, _) | (0x28, _) => vals.push(full),
                _ => {}
            }
            if st == 0x21 && variant == 1 {
                put32(c, 0x0047_c1a0u32.wrapping_add(4 * (0x21 - 1)), 0x4800);
            }
            set_script(c, &vals);
            c.g[A0][0] = sx(THIS);
            let high = (r.next_u32() as u64) << 32;
            c.g[A1][0] = high | st as u64;
        });
    }

    // --- MCManager_State07_Check. -------------------------------------------------------------

    /// Held `MCManager_State07_Check` boundary against the generated twin. Branches: early
    /// CHECK_CARD return with sign-extended v0; 0x38 report; poll flags (no card, 0x27, 0x30, 5,
    /// 0x17, none) with ready/hook gating; changed-card return; hook 0x6c report 1; delete hook
    /// quiet/pressed with DELETE_OK 0/nonzero; save-not-allowed (0x16, 0x17, 0x14, no report);
    /// allowed probes failing at each of the four slots (0xa); save-size/free-space full and room
    /// check (0x15); name loop free / nonmatching / matching cursor / clash (0x37); final cursor
    /// free (0xd) or used (9); the scratch name buffer is written by the card slot 0x70 fake and
    /// compared by the UStr_Cmp fake; unwind at the first or second fake call on some seeds.
    /// Frontier: `frame+0x00..frame+0x41`.
    #[test]
    fn mc_manager_state07_check_held_boundary() {
        const SCENARIOS: u32 = 25;
        const SEEDS: u32 = SCENARIOS * 5;
        fakes::boundary(old_s07, new_s07, SEEDS, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_S07);
            elf_image(c);
            let scenario = seed % SCENARIOS;
            let rep = seed / SCENARIOS;
            if rep == 4 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
            put32(c, GAME_GP.wrapping_sub(0x5124), (r.next_u32() & !3) | 1);
            fill(c, &mut r, THIS, 0x800 / 4);
            fill(c, &mut r, CARD_OBJ, 0x100 / 4);
            fill(c, &mut r, CARD_VT, 0x260 / 4);
            for off in [
                VT_STATUS_BIT1_A,
                VT_CAN_SAVE,
                VT_CAN_LOAD,
                VT_STATUS_BIT4,
                VT_STATUS_BIT1_B,
                VT_QUERY_208,
                VT_QUERY_210,
                VT_FILE_EXISTS,
                VT_FREE_SPACE,
                VT_SAVE_SIZE,
                VT_QUERY_C8,
            ] {
                slot(c, CARD_VT, off, SCRIPT_TARGET);
            }
            slot(c, CARD_VT, VT_SLOT_NAME, NAME_TARGET);
            put32(c, CARD_OBJ, CARD_VT);
            c.bus.write16(MSG_OBJ + 8, 0);
            put32(c, MSG_OBJ + 0xc, RET_ONE);
            put32(c, THIS + CARD, CARD_OBJ);
            put32(c, THIS + MSG, MSG_OBJ);
            put32(c, THIS + CB_SAVE_PRESSED, RET_ZERO);
            put32(c, THIS + CB_DELETE_PRESSED, RET_ZERO);
            put32(c, THIS + 0x6c, RET_ZERO);
            put32(c, THIS + CHECK_CARD, 0);
            put32(c, THIS + 0x128, 0);
            put32(c, THIS + CARD_CHANGED, 0);
            put32(c, THIS + CARD_STATUS, 0);
            put32(c, THIS + SAVE_OK, 1);
            put32(c, THIS + DELETE_OK, 0);
            put32(c, THIS + FILE_CURSOR, 0);
            c.bus.write16(THIS + CURRENT_NAME, b'Z' as u16);
            c.bus.write16(THIS + CURRENT_NAME + 2, 0);
            put32(c, THIS + RAMP, r.next_u32() | 1);
            put32(c, THIS + RAMP_STEP, r.next_u32() | 1);
            put64(c, POLL_RET, 0);
            put64(c, SET_RET, 0);
            put64(c, RETURN_SLOT_RET, 0);
            let full = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let mut vals: Vec<u64> = Vec::new();
            match scenario {
                0 => put32(c, THIS + CHECK_CARD, 0x8000_0001),
                1 => {
                    put32(c, THIS + 0x128, 1);
                    put32(c, THIS + CARD_CHANGED, 1);
                }
                2 => {
                    put32(c, THIS + 0x128, 1);
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CARD_STATUS, 8);
                    put64(c, SET_RET, full);
                }
                3 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CARD_STATUS, 0x10);
                }
                4 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CARD_STATUS, 2);
                }
                5 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CARD_STATUS, 1);
                }
                6 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CARD_STATUS, 4);
                }
                7 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CARD_CHANGED, 1);
                    put64(c, RETURN_SLOT_RET, full);
                }
                8 => {
                    put64(c, POLL_RET, 0);
                    put32(c, THIS + 0x6c, RET_ONE);
                }
                9 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + SAVE_OK, 0);
                    vals.push(1);
                }
                10 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + SAVE_OK, 0);
                    put32(c, THIS + CB_DELETE_PRESSED, RET_ONE);
                    put32(c, THIS + DELETE_OK, 0);
                    vals.extend_from_slice(&[0, 1]);
                }
                11 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + SAVE_OK, 0);
                    put32(c, THIS + CB_DELETE_PRESSED, RET_ONE);
                    put32(c, THIS + DELETE_OK, 1);
                    put32(c, THIS + FILE_CURSOR, 2);
                    vals.extend_from_slice(&[0, 0, 1]);
                }
                12 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + SAVE_OK, 0);
                    vals.extend_from_slice(&[0, 0, 0]);
                }
                13 => put64(c, POLL_RET, 0),
                14 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    vals.push(0);
                }
                15 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    vals.extend_from_slice(&[1, 0]);
                }
                16 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    vals.extend_from_slice(&[1, 1, 1]);
                }
                17 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    vals.extend_from_slice(&[1, 1, 0, 1]);
                }
                18 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + FILE_CURSOR, 2);
                    vals.extend_from_slice(&[1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1]);
                }
                19 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + FILE_CURSOR, 2);
                    vals.extend_from_slice(&[1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
                }
                20 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    vals.extend_from_slice(&[1, 1, 0, 0, 0, 1, 0]);
                }
                21 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    vals.extend_from_slice(&[1, 1, 0, 0, 0, 1, 1, 0]);
                }
                22 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + FILE_CURSOR, 1);
                    c.bus.write16(THIS + CURRENT_NAME, b'A' as u16);
                    vals.extend_from_slice(&[1, 1, 0, 0, 0, 1, 1, 1, 1]);
                }
                23 => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + FILE_CURSOR, 0);
                    c.bus.write16(THIS + CURRENT_NAME, b'A' as u16);
                    vals.extend_from_slice(&[1, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 1]);
                }
                _ => {
                    put64(c, POLL_RET, 1);
                    put32(c, THIS + CB_SAVE_PRESSED, RET_ONE);
                    put32(c, THIS + FILE_CURSOR, 1);
                    vals.extend_from_slice(&[1, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0]);
                }
            }
            set_script(c, &vals);
            c.g[A0][0] = sx(THIS);
        });
    }
}
