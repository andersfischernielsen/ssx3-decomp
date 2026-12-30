//! The SND streaming player (`SNDSTRM_*`, EA sound driver, EE side) as typed Rust
//! (`target/gate/native/n5/list-n5-sndstrm-1.txt`), without registers, guest frames for locals
//! or cycle charges:
//!
//! - the stream records (`Stream*[]` at `0x50a0a0`, the C++ `SNDSTREAMCHANNEL`), their request
//!   nodes (0x28 bytes, `SNDSTREAMREQUEST`) and the packet player's state (`sndpps` at
//!   `0x5157b8`: the callback event queue, the per-instance rings) keep their addresses and
//!   layout, the register-level readers still use them; the field names below follow the C++
//!   (`devvydont-ssx3`, `seg_2B4578.c`) where the old Rust named an offset differently;
//! - callees that are still register-level or typed in another unit are called by address with
//!   `gcall`, also those of this unit (`SNDSTRM_GetStream`, `SNDSTRM_FindRequest`, the packet
//!   player's `GetBufferedBytes`/`GetFreeBlocks`/`PushBlock`, ...), so the override table (and
//!   the tests' fakes) see every call;
//! - the block `SNDSTRM_ParseData` hands to `SNDSTRM_PushBlock` lives in a small guest stack
//!   frame, the only guest stack use;
//! - event delivery inside the loops and the resume points of the old dispatcher-shaped bodies
//!   are not reproduced (native code charges no cycles).
//!
//! Not reproduced on purpose: `v0` of the functions the C++ declares `void`
//! (`ConsumeCallback`, `Service`, `ReleaseBytes`, `RunCallbacks`, `ParseData`,
//! `ReleaseChunkCallback`: the old bodies left whatever the last call returned there), the
//! stale argument registers of callees, LO/HI. `ParseData` with no channels but samples left
//! the old body storing through a stack-garbage pointer; the typed one skips that store.

#[cfg(test)]
const SND_SET_CHANNEL_PARAM6A: u32 = 0x003b_8838;
#[cfg(test)]
const SND_SET_AUX_SEND: u32 = 0x003b_88c8;
#[cfg(test)]
const STREAM_SET_LOW_WATER: u32 = 0x003e_0b28;
use crate::abi::{arg, divu, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

/// The replacements of this unit: (address, register adapter, name).
/// SNDSTRM_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_create(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7818;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_create)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let a = [x0, x1, x2, x3, x4];
        guest_ret(c, |c| create(c, a).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_Close called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_close(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_close)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let id = x0;
        guest_ret(c, |c| close(c, id).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetPrebuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_prebuffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7d80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_prebuffer)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (handle, hold) = (x0, x1);
        guest_ret(c, |c| set_prebuffer(c, handle, hold).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_pitch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_pitch)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, pitch) = (x0, x1);
        guest_ret(c, |c| set_pitch(c, id, pitch).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetChannelParam6a called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_channel_param6a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b80e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_channel_param6a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, param) = (x0, x1);
        guest_ret(c, |c| set_channel_param6a(c, id, param).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_PopBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_pop_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_pop_block)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, reader, len, flag) = (x0, x1, x2, x3);
        let v = pop_block(c, id, reader, len, flag);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_ReleaseBytes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_release_bytes(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_release_bytes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, reader, bytes) = (x0, x1, x2);
        release_bytes(c, slot, reader, bytes);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_FindByChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_find_by_channel(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_find_by_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let key = x0;
        guest_ret(c, |c| find_by_channel(c, key).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_StartPlayback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_start_playback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b68b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_start_playback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let stream = x0;
        guest_ret(c, |c| start_playback(c, stream).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_CalcDataRate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_data_rate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_calc_data_rate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let h = x0;
        let v = calc_data_rate(c, h);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_RetireRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_retire_request(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6a70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_retire_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let handle = x0;
        guest_ret(c, |c| retire_request(c, handle).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_ParseHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_parse_header(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6bd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_parse_header)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, chunk) = (x0, x1);
        guest_ret(c, |c| parse_header(c, slot, chunk).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_ParseData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_parse_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6ea8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_parse_data)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (this, chunk) = (x0, x1);
        guest_ret(c, |c| parse_data(c, this, chunk).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_HandleChunk called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_handle_chunk(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7080;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_handle_chunk)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, chunk) = (x0, x1);
        guest_ret(c, |c| handle_chunk(c, slot, chunk).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_IsPrebuffering called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_is_prebuffering(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b70f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_is_prebuffering)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let stream = x0;
        guest_ret(c, |c| is_prebuffering(c, stream).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_CountOpen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_count_open(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7410;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_count_open)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = count_open(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b78f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_stop)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let id = x0;
        guest_ret(c, |c| stop(c, id).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_FindRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_find_request(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7a70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_find_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let handle = x0;
        guest_ret(c, |c| find_request(c, handle).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_CalcMemSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_mem_size(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7ac8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_calc_mem_size)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (requests, chunks) = (x0, x1);
        guest_ret(c, |c| calc_mem_size(c, requests, chunks).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_CalcMemSizeEx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_mem_size_ex(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7b00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_calc_mem_size_ex)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (requests, chunks) = (x0, x1);
        guest_ret(c, |c| calc_mem_size_ex(c, requests, chunks).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_GetStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_status(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7b48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_status)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, out) = (x0, x1);
        guest_ret(c, |c| get_status(c, id, out).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7e70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, volume) = (x0, x1);
        guest_ret(c, |c| set_volume(c, id, volume).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_FadeVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_fade_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7eb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_fade_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, time, volume) = (x0, x1, x2);
        guest_ret(c, |c| fade_volume(c, id, time, volume).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_GetVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_volume(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7f18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let id = x0;
        guest_ret(c, |c| get_volume(c, id).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetPan called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_pan(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7f60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_pan)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, left, right) = (x0, x1, x2);
        guest_ret(c, |c| set_pan(c, id, left, right).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetFxEnable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_fx_enable(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_fx_enable)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, level) = (x0, x1);
        guest_ret(c, |c| set_fx_enable(c, id, level).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetAuxSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_aux_send(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8050;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_aux_send)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, bus, level) = (x0, x1, x2);
        guest_ret(c, |c| set_aux_send(c, id, bus, level).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SetLowWater called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_set_low_water(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8120;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_set_low_water)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, mark) = (x0, x1);
        guest_ret(c, |c| set_low_water(c, id, mark).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_CalcRingSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_ring_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c65e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_calc_ring_size)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = calc_ring_size(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_CalcSlotMemSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_calc_slot_mem_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c65f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_calc_slot_mem_size)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let frames = x0;
        guest_ret(c, |c| calc_slot_mem_size(c, frames).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_PushBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_push_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6ab8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_push_block)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (slot, block) = (x0, x1);
        let v = push_block(c, slot, block);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_GetFreeBlocks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_free_blocks(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6c28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_free_blocks)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let slot = x0;
        let v = get_free_blocks(c, slot);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_GetBufferedBytes called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_get_buffered_bytes(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_get_buffered_bytes)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let slot = x0;
        let v = get_buffered_bytes(c, slot);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_StopSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_stop_slot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6ce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_stop_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let slot = x0;
        guest_ret(c, |c| stop_slot(c, slot).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_FreeSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_free_slot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6da0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_free_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let slot = x0;
        guest_ret(c, |c| free_slot(c, slot).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_RunCallbacks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_run_callbacks(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7080;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_run_callbacks)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        guest_ret(c, |c| run_callbacks(c).map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_SlotMemStub_ReturnZero called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_stub_3ce198(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce198;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_stub)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, platform_stub());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_QueueFileOffset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_queue_file_offset(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b7e10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_queue_file_offset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, hold, buffer, offset) = (x0, x1, x2, x3);
        guest_ret(c, |c| {
            queue_file_offset(c, id, hold, buffer, offset).map(Some)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_StartChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_start_channel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_start_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (id, format, attr, opts) = (x0, x1, x2, x3);
        guest_ret(c, |c| start_channel(c, id, format, attr, opts).map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_StopSlotUnsupported called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_stop_slot_unsupported(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6ce0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_stop_slot_unsupported)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, stop_slot_unsupported());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_AllocSlotStub_ReturnZero called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_stub_3ce1a0(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce1a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_stub)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, platform_stub());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDSTRM_FreeSlotStub_ReturnZero called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_adapt_platform_stub_3ce1a8(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce1a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(adapt_platform_stub)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, platform_stub());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003c_6ce0,
        adapt_stop_slot_unsupported,
        "SNDSTRM_StopSlotUnsupported",
    ),
    (
        0x003b_7c40,
        adapt_get_request_status,
        "SNDSTRM_GetRequestStatus",
    ),
    (0x003b_7b48, adapt_get_status, "SNDSTRM_GetStatus"),
    (0x003c_6de0, adapt_pop_block, "SNDSTRM_PopBlock"),
    (
        0x003b_6b10,
        adapt_consume_callback,
        "SNDSTRM_ConsumeCallback",
    ),
    (0x003b_71d8, adapt_service, "SNDSTRM_Service"),
    (0x003c_7010, adapt_release_bytes, "SNDSTRM_ReleaseBytes"),
    (0x003b_70f8, adapt_is_prebuffering, "SNDSTRM_IsPrebuffering"),
    (0x003b_7a70, adapt_find_request, "SNDSTRM_FindRequest"),
    (0x003c_7080, adapt_run_callbacks, "SNDSTRM_RunCallbacks"),
    (0x003b_6ea8, adapt_parse_data, "SNDSTRM_ParseData"),
    (0x003b_7e70, adapt_set_volume, "SNDSTRM_SetVolume"),
    (0x003b_7f18, adapt_get_volume, "SNDSTRM_GetVolume"),
    (0x003c_6ab8, adapt_push_block, "SNDSTRM_PushBlock"),
    (0x003c_6c28, adapt_get_free_blocks, "SNDSTRM_GetFreeBlocks"),
    (
        0x003c_6c98,
        adapt_get_buffered_bytes,
        "SNDSTRM_GetBufferedBytes",
    ),
    (0x003b_7080, adapt_handle_chunk, "SNDSTRM_HandleChunk"),
    (
        0x003b_6ad8,
        adapt_release_chunk_callback,
        "SNDSTRM_ReleaseChunkCallback",
    ),
    (0x003b_76e8, adapt_queue_request, "SNDSTRM_QueueRequest"),
    (0x003b_6948, adapt_calc_data_rate, "SNDSTRM_CalcDataRate"),
    (0x003b_6a70, adapt_retire_request, "SNDSTRM_RetireRequest"),
    (0x003c_6760, adapt_start_channel, "SNDSTRM_StartChannel"),
    (0x003b_7f60, adapt_set_pan, "SNDSTRM_SetPan"),
    (0x003b_7d80, adapt_set_prebuffer, "SNDSTRM_SetPrebuffer"),
    (0x003b_7fb8, adapt_set_pitch, "SNDSTRM_SetPitch"),
    (0x003c_6ce8, adapt_stop_slot, "SNDSTRM_StopSlot"),
    (0x003b_68b8, adapt_start_playback, "SNDSTRM_StartPlayback"),
    (0x003c_e378, adapt_find_by_channel, "SNDSTRM_FindByChannel"),
    (0x003b_6bd0, adapt_parse_header, "SNDSTRM_ParseHeader"),
    (0x003b_7eb0, adapt_fade_volume, "SNDSTRM_FadeVolume"),
    (0x003b_80a0, adapt_set_lowpass, "SNDSTRM_SetLowpass"),
    (0x003b_7de8, adapt_queue_file, "SNDSTRM_QueueFile"),
    (
        0x003b_7e10,
        adapt_queue_file_offset,
        "SNDSTRM_QueueFileOffset",
    ),
    (0x003b_7e38, adapt_open_ex, "SNDSTRM_OpenEx"),
    (0x003b_8010, adapt_set_fx_enable, "SNDSTRM_SetFxEnable"),
    (0x003b_69d8, adapt_close_all, "SNDSTRM_CloseAll"),
    (0x003b_7410, adapt_count_open, "SNDSTRM_CountOpen"),
    (0x003b_7838, adapt_close, "SNDSTRM_Close"),
    (0x003b_7ac8, adapt_calc_mem_size, "SNDSTRM_CalcMemSize"),
    (0x003b_7b00, adapt_calc_mem_size_ex, "SNDSTRM_CalcMemSizeEx"),
    (
        0x003b_80e0,
        adapt_set_channel_param6a,
        "SNDSTRM_SetChannelParam6a",
    ),
    (0x003b_8120, adapt_set_low_water, "SNDSTRM_SetLowWater"),
    (0x003c_65e0, adapt_calc_ring_size, "SNDSTRM_CalcRingSize"),
    (
        0x003c_65f0,
        adapt_calc_slot_mem_size,
        "SNDSTRM_CalcSlotMemSize",
    ),
    (0x003c_6620, adapt_alloc_slot, "SNDSTRM_AllocSlot"),
    (0x003c_6da0, adapt_free_slot, "SNDSTRM_FreeSlot"),
    (
        0x003c_e198,
        adapt_platform_stub,
        "SNDSTRM_SlotMemStub_ReturnZero",
    ),
    (
        0x003c_e1a0,
        adapt_platform_stub,
        "SNDSTRM_AllocSlotStub_ReturnZero",
    ),
    (
        0x003c_e1a8,
        adapt_platform_stub,
        "SNDSTRM_FreeSlotStub_ReturnZero",
    ),
    (0x003b_7450, adapt_open, "SNDSTRM_Open"),
    (0x003b_7818, adapt_create, "SNDSTRM_Create"),
    (0x003b_78f8, adapt_stop, "SNDSTRM_Stop"),
    (0x003b_8050, adapt_set_aux_send, "SNDSTRM_SetAuxSend"),
];

// ---------------------------------------------------------------------------
// Layout.

/// The stream records, `Stream*[]` (one per stream slot).
const STREAMS: u32 = 0x0050_a0a0;
/// The sound driver state; the stream count (u8) is at `+0x46`.
const SND_STATE: u32 = 0x0050_a8e8;
#[cfg(test)]
const STATE_STREAM_COUNT: u32 = 0x46;
/// The packet player state (`sndpps`): the callback event count, the events (8 bytes: `u16`
/// kind, `u16` instance, `u32` value) from `+4`, and the instance pointers from `+0x304`.
const PPS: u32 = 0x0051_57b8;
const PPS_EVENTS: u32 = PPS + 4;
const PPS_INSTANCES: u32 = PPS + 0x304;
const PPS_EVENT_SIZE: u32 = 8;

// `SNDSTREAMCHANNEL`.
/// The stream file handle (`streamhandle`, what `StreamFile_*` take).
const ST_FILE: u32 = 0x00;
/// The voice handle (`shandle`).
const ST_VOICE: u32 = 0x04;
/// The packet player instance (`packetinstancehandle`).
const ST_PACKET: u32 = 0x08;
/// The request sequence (`lastsndrequesthandle`, steps of 0x100).
const ST_LAST_HANDLE: u32 = 0x0c;
/// `state` (signed byte): 1 playing, 2 format switch pending.
const ST_STATE: u32 = 0x10;
/// The current and the next sample format (`cursf`, `newsf`: rate u16, channels u8, codec u8).
const ST_CURSF: u32 = 0x14;
const ST_NEWSF: u32 = 0x18;
/// The channel count of the current format (`cursf.channels`).
const ST_CHANNELS: u32 = ST_CURSF + 2;
/// The current and the next sample attributes (`cursa`, `newsa`, 0x68 bytes each) and the
/// `ptsdata[0]` word of the next ones.
const ST_CURSA: u32 = 0x1c;
const ST_NEWSA: u32 = 0x84;
const ST_NEWSA_PTS: u32 = 0x9c;
const ST_SA_SIZE: u32 = 0x68;
/// The play options' volume (`po.vol`, signed byte).
const ST_VOLUME: u32 = 0xec;
/// `allocatedrequests` (head, tail, items), `freerequests` (head, tail, items), `parsingrequest`.
const ST_ALLOCATED: u32 = 0x11c;
const ST_ALLOCATED_ITEMS: u32 = 0x124;
const ST_FREE: u32 = 0x128;
const ST_FREE_ITEMS: u32 = 0x130;
const ST_PARSING: u32 = 0x134;

// `SNDSTREAMREQUEST` (0x28 bytes).
const RQ_NEXT: u32 = 0x00;
/// `streamrequestid`: the file queue's request.
const RQ_FILE_REQUEST: u32 = 0x08;
/// `sndrequesthandle`.
const RQ_HANDLE: u32 = 0x0c;
/// `avgdatarate` (bytes per second).
const RQ_RATE: u32 = 0x10;
/// `currentframe`, `totalframes`, `outstandingframes`.
const RQ_CURRENT: u32 = 0x14;
const RQ_TOTAL: u32 = 0x18;
const RQ_OUTSTANDING: u32 = 0x1c;
/// `holdtime` (the target of `SNDSTRM_IsPrebuffering`, in ms).
const RQ_HOLD: u32 = 0x20;
/// `continuation`: the header was parsed / a block was pushed.
const RQ_CONTINUATION: u32 = 0x24;
/// The data is big-endian (byte-swap the chunk fields).
const RQ_SWAP: u32 = 0x25;
const RQ_SIZE: u32 = 0x28;

// A packet player instance (`SNDPACKETCHAN`).
const PQ_SEQUENCE: u32 = 0x04;
/// Blocks released / read by every reader, the per-reader positions (u32), read indices (u16)
/// and pending counts (u16).
const PQ_WR: u32 = 0x08;
const PQ_RD: u32 = 0x0c;
const PQ_POS: u32 = 0x10;
const PQ_RIDX: u32 = 0x28;
const PQ_CNT: u32 = 0x34;
/// Ring size (s16), release index (u16), submit index (u16).
const PQ_SIZE: u32 = 0x40;
const PQ_WIDX: u32 = 0x44;
const PQ_SUBMIT: u32 = 0x46;
/// The channel whose frames are counted (`masterpacketchan`, signed byte).
const PQ_MASTER: u32 = 0x42;
/// Frames queued and frames on the voices (`totalframes`, `outstandingframes`).
const PQ_BYTES_A: u32 = 0x48;
const PQ_BYTES_B: u32 = 0x4c;
/// Callbacks of the instance: release (`+0x54`), frames (`+0x58`), client data (`+0x5c`).
const PQ_RELEASE_FN: u32 = 0x54;
const PQ_FRAMES_FN: u32 = 0x58;
const PQ_USER: u32 = 0x5c;
/// Channel count (u8).
const PQ_CHANNELS: u32 = 0x62;
/// The ring entries (0x20 bytes: sequence, frames and flag bit 31, one word per channel).
const PQ_ENTRIES: u32 = 0x7c;
const PQ_ENTRY_SIZE_SHIFT: u32 = 5;

// A stream chunk: tag, sample count (+8), per-channel offsets from +0xc.
const CH_SAMPLES: u32 = 0x08;
const CH_OFFSETS: u32 = 0x0c;
/// `SCDl` (sample data) and `SCHl` (stream header).
const TAG_DATA: u32 = 0x6c44_4353;
const TAG_HEADER: u32 = 0x6c48_4353;
/// The file queue's owner tag `SCEl`.
const TAG_QUEUE: u32 = 0x6c45_4353;

/// No room / invalid handle / not supported.
const ERR_FULL: u32 = -13i32 as u32;
const ERR_HANDLE: u32 = -8i32 as u32;
const ERR_UNSUPPORTED: u32 = -15i32 as u32;
/// The buffered bytes of a stream file are capped here before `* 1000`.
const BYTES_CAP: u32 = 0x003d_0900;
/// Chunks taken per service pass when the stream is not playing.
const CHUNKS_PER_PASS: i32 = 8;
/// Rounds of `ConsumeCallback` before the head request is retired unconditionally.
const CONSUME_ROUNDS: u32 = 200;

// Callees.
#[cfg(test)]
const GET_STREAM: u32 = 0x003b_6a38;
#[cfg(test)]
const FIND_REQUEST: u32 = 0x003b_7a70;
#[cfg(test)]
const RETIRE_REQUEST: u32 = 0x003b_6a70;
#[cfg(test)]
const START_PLAYBACK: u32 = 0x003b_68b8;
#[cfg(test)]
const PARSE_HEADER: u32 = 0x003b_6bd0;
#[cfg(test)]
const PARSE_DATA: u32 = 0x003b_6ea8;
#[cfg(test)]
const HANDLE_CHUNK: u32 = 0x003b_7080;
#[cfg(test)]
const IS_PREBUFFERING: u32 = 0x003b_70f8;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
#[cfg(test)]
const SND_SET_VOLUME: u32 = 0x003b_85f0;
#[cfg(test)]
const SND_GET_VOLUME: u32 = 0x003b_86c0;
const UMUL32X32: u32 = 0x003c_6380;
const UDIV64BY32: u32 = 0x003c_64a8;
#[cfg(test)]
const LIST_PUSH_BACK: u32 = 0x003c_62b8;
#[cfg(test)]
const LIST_POP_FRONT: u32 = 0x003c_62e8;
#[cfg(test)]
const PUSH_BLOCK: u32 = 0x003c_6ab8;
#[cfg(test)]
const GET_FREE_BLOCKS: u32 = 0x003c_6c28;
#[cfg(test)]
const GET_BUFFERED_BYTES: u32 = 0x003c_6c98;
#[cfg(test)]
const STOP_SLOT: u32 = 0x003c_6ce8;
const STREAM_QUEUE_RANGE: u32 = 0x003e_0c88;
#[cfg(test)]
const STREAM_QUEUE_FILE: u32 = 0x003e_0d80;
const STREAM_GET_CHUNK: u32 = 0x003e_12e0;
const STREAM_RELEASE_CHUNK: u32 = 0x003e_13e8;
const STREAM_GET_CHANNEL_BYTES: u32 = 0x003e_14c8;
#[cfg(test)]
const STREAM_GET_READ_STATE: u32 = 0x003e_14f8;
#[cfg(test)]
const MEMSET: u32 = 0x0041_6210;

// ---------------------------------------------------------------------------
// Helpers.

fn rw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn ww(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rb(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

fn wb(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

fn rh(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
}

fn wh(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

/// Run a typed body as the register-level function it replaces: `ra` survives the calls the body
/// makes, the result (if any) goes to `v0`, and the function returns. A body that was unwound (a
/// callee that did not come back) leaves the machine as it is.
fn guest_ret(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Result<Option<u32>, Unwound>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Call `f(a0, a1)` with two full 64-bit arguments (`SND_UMul32x32`'s product goes to
/// `SND_UDiv64by32` whole); its 64-bit `v0`.
fn call64(c: &mut Cpu, f: u32, a0: u64, a1: u64) -> Result<u64, Unwound> {
    Ok(icall(c, f, &Args::whole(&[a0, a1, 0, 0]))?.v0)
}

/// Copy `len` bytes (the ranges do not overlap).
fn copy(c: &mut Cpu, dst: u32, src: u32, len: u32) {
    for i in 0..len {
        let b = rb(c, src.wrapping_add(i));
        wb(c, dst.wrapping_add(i), b);
    }
}

/// The packet player instance of a slot (`sndpps.q[slot]`).
fn instance(c: &mut Cpu, slot: u32) -> u32 {
    rw(c, PPS_INSTANCES.wrapping_add(slot << 2))
}

/// A ring entry address: the instance + `idx << 5` (the index as a signed halfword, as the old
/// body shifted it) + the entries' offset.
fn entry_at(q: u32, idx: u16) -> u32 {
    let off = (((idx as u32) << 16) as i32 >> (16 - PQ_ENTRY_SIZE_SHIFT)) as u32;
    q.wrapping_add(off).wrapping_add(PQ_ENTRIES)
}

/// Guest outputs stay live: their stores can alias inputs, and callbacks can change their words.
enum StatusOutput<'a> {
    Owned(&'a mut [u32]),
    Guest(u32),
}

impl StatusOutput<'_> {
    fn write(&mut self, c: &mut Cpu, index: usize, value: u32) {
        match self {
            Self::Owned(words) => words[index] = value,
            Self::Guest(base) => ww(c, base.wrapping_add(4 * index as u32), value),
        }
    }

    fn read(&self, c: &mut Cpu, index: usize) -> u32 {
        match self {
            Self::Owned(words) => words[index],
            Self::Guest(base) => rw(c, base.wrapping_add(4 * index as u32)),
        }
    }
}

// ---------------------------------------------------------------------------
// The functions.

/// `int SNDSTRM_StopSlotUnsupported(void)` (0x3c6ce0): -15, the "not supported" error.
pub fn stop_slot_unsupported() -> u32 {
    ERR_UNSUPPORTED
}

/// `int SNDSTRM_CalcDataRate(const StreamHeader* h)` (0x3b6948): the bytes per second a sound
/// stream consumes: `rate * channels * k >> 8` with `k` the codec's bytes per 256 samples (5:
/// 0x92, 10: 0x88, 4: 0x33, 22: 0x66, 8: 0x200, anything else 0); codecs 16 and 23 return
/// `channels * 8`. The products wrap at 32 bits, the shift is arithmetic.
pub fn calc_data_rate(c: &mut Cpu, h: u32) -> u32 {
    let rate = rh(c, h) as u32;
    let channels = rb(c, h.wrapping_add(2)) as u32;
    let codec = rb(c, h.wrapping_add(3));
    let per_256: u32 = match codec {
        5 => 0x92,
        10 => 0x88,
        4 => 0x33,
        0x16 => 0x66,
        8 => 0x200,
        0x10 | 0x17 => return channels << 3,
        _ => 0,
    };
    (rate.wrapping_mul(channels).wrapping_mul(per_256) as i32 >> 8) as u32
}

/// `void SNDSTRM_ReleaseChunkCallback(void* data)` (0x3b6ad8): the chunk header sits in the word
/// before the data; its first byte is the stream number. Releases the chunk to that stream's
/// file (`StreamFile_ReleaseChunk(file, chunk)`).
pub fn release_chunk_callback(c: &mut Cpu, data: u32) -> Result<(), Unwound> {
    let chunk = rw(c, data.wrapping_sub(4));
    let index = rb(c, chunk) as u32;
    let stream = rw(c, STREAMS.wrapping_add(index << 2));
    let file = rw(c, stream.wrapping_add(ST_FILE));
    gcall(c, STREAM_RELEASE_CHUNK, [file, chunk])?;
    Ok(())
}

/// `void SNDSTRM_ConsumeCallback(?, unsigned n, SndStream *stream)` (0x3b6b10): consume `n`
/// units from the stream's requests: advance the head request (at most what it has outstanding;
/// the rest carries over to the next head), retiring it (`SNDSTRM_RetireRequest`) once its
/// position reaches its end. After 200 rounds the head is retired unconditionally.
pub fn consume_callback(c: &mut Cpu, n: u32, stream: u32) -> Result<(), Unwound> {
    let mut n = n;
    let mut rounds = 0u32;
    loop {
        rounds += 1;
        let req = rw(c, stream.wrapping_add(ST_ALLOCATED));
        if rounds > CONSUME_ROUNDS {
            let owner = rw(c, req.wrapping_add(RQ_HANDLE));
            call_adapt_retire_request(c, owner)?;
            return Ok(());
        }
        let mut carry = 0;
        let outstanding = rw(c, req.wrapping_add(RQ_OUTSTANDING));
        if outstanding < n {
            carry = n - outstanding;
            n -= carry;
        }
        let at = rw(c, req.wrapping_add(RQ_CURRENT)).wrapping_add(n);
        ww(c, req.wrapping_add(RQ_CURRENT), at);
        let left = rw(c, req.wrapping_add(RQ_OUTSTANDING)).wrapping_sub(n);
        ww(c, req.wrapping_add(RQ_OUTSTANDING), left);
        let position = rw(c, req.wrapping_add(RQ_CURRENT));
        let end = rw(c, req.wrapping_add(RQ_TOTAL));
        if position >= end {
            let owner = rw(c, req.wrapping_add(RQ_HANDLE));
            call_adapt_retire_request(c, owner)?;
        }
        if carry == 0 {
            return Ok(());
        }
        n = carry;
    }
}

/// `int SNDSTRM_GetBufferedBytes(int slot)` (0x3c6c98): the frames the packet player instance of
/// `slot` still has to play (queued plus on the voices).
pub fn get_buffered_bytes(c: &mut Cpu, slot: u32) -> u32 {
    let q = instance(c, slot);
    let a = rw(c, q.wrapping_add(PQ_BYTES_A));
    let b = rw(c, q.wrapping_add(PQ_BYTES_B));
    a.wrapping_add(b)
}

/// `int SNDSTRM_GetFreeBlocks(int slot)` (0x3c6c28): the instance's ring size minus one minus the
/// highest pending count of its channels (a signed halfword each, at least 0).
pub fn get_free_blocks(c: &mut Cpu, slot: u32) -> u32 {
    let q = instance(c, slot);
    let channels = rb(c, q.wrapping_add(PQ_CHANNELS)) as u32;
    let mut most = 0i32;
    for i in 0..channels {
        let pending = rh(c, q.wrapping_add(PQ_CNT).wrapping_add(2 * i)) as i16 as i32;
        if pending >= most {
            most = pending;
        }
    }
    let size = rh(c, q.wrapping_add(PQ_SIZE)) as i16 as i32;
    size.wrapping_sub(most).wrapping_sub(1) as u32
}

/// `int SNDSTRM_PushBlock(int slot, Block* block)` (0x3c6ab8): queue a stream block on the
/// instance's ring. Fails with -13 when some channel's pending count has reached the ring size
/// minus one. Otherwise writes the ring entry at the submit index (0x20 bytes each from
/// `+0x7c`): the sequence number (`+0x4`), the block's size word (its low 31 bits and its top
/// bit as the continuation flag) and one word per channel from the block (`+0xc`), advancing
/// every channel's pending count; adds the size to the queued frames (`+0x48`), bumps the
/// sequence number and the submit index (wrapping at the ring size). Returns the sequence
/// number the block got.
pub fn push_block(c: &mut Cpu, slot: u32, block: u32) -> u32 {
    let q = instance(c, slot);
    let channels = rb(c, q.wrapping_add(PQ_CHANNELS)) as u32;
    // Room: every channel's pending count below the last entry.
    for i in 0..channels {
        let pending = rh(c, q.wrapping_add(PQ_CNT).wrapping_add(2 * i)) as i16 as i32;
        let size = rh(c, q.wrapping_add(PQ_SIZE)) as i16 as i32;
        if pending >= size.wrapping_sub(1) {
            return ERR_FULL;
        }
    }
    let entry = entry_at(q, rh(c, q.wrapping_add(PQ_SUBMIT)));
    // The size word and its flag bit, as the block has them.
    let word = rw(c, block.wrapping_add(4));
    ww(c, entry.wrapping_add(4), word);
    let sequence = rw(c, q.wrapping_add(PQ_SEQUENCE));
    ww(c, entry, sequence);
    let mut i = 0;
    while i < rb(c, q.wrapping_add(PQ_CHANNELS)) as u32 {
        let v = rw(c, block.wrapping_add(0xc).wrapping_add(4 * i));
        ww(c, entry.wrapping_add(8).wrapping_add(4 * i), v);
        let at = q.wrapping_add(PQ_CNT).wrapping_add(2 * i);
        let n = rh(c, at).wrapping_add(1);
        wh(c, at, n);
        i += 1;
    }
    let size31 = rw(c, block.wrapping_add(4)) & 0x7fff_ffff;
    let queued = rw(c, q.wrapping_add(PQ_BYTES_A)).wrapping_add(size31);
    ww(c, q.wrapping_add(PQ_BYTES_A), queued);
    let sequence = rw(c, q.wrapping_add(PQ_SEQUENCE));
    ww(c, q.wrapping_add(PQ_SEQUENCE), sequence.wrapping_add(1));
    let submit = rh(c, q.wrapping_add(PQ_SUBMIT)).wrapping_add(1);
    wh(c, q.wrapping_add(PQ_SUBMIT), submit);
    let submit = rh(c, q.wrapping_add(PQ_SUBMIT)) as i16;
    let size = rh(c, q.wrapping_add(PQ_SIZE)) as i16;
    if submit >= size {
        wh(c, q.wrapping_add(PQ_SUBMIT), 0);
    }
    sequence
}

/// `u32 SNDSTRM_PopBlock(int id, int reader, int* len, int* flag)` (0x3c6de0): if every reader
/// has passed the release mark, advance it (and post a "block done" event when the instance asks
/// for one); then pop the reader's next block: its length and flag go to `*len`/`*flag`, the
/// reader advances, and once all readers have passed the read mark the shared frame counters
/// move. Returns the block's value for this reader (0 becomes -1), or 0 when the reader has
/// nothing pending.
pub fn pop_block(c: &mut Cpu, id: u32, reader: u32, len_out: u32, flag_out: u32) -> u32 {
    let q = instance(c, id);
    let readers = rb(c, q.wrapping_add(PQ_CHANNELS)) as u32;
    // Have all readers passed the release mark?
    let mut all_past_wr = true;
    for i in 0..readers {
        let pos = rw(c, q.wrapping_add(PQ_POS).wrapping_add(4 * i));
        let wr = rw(c, q.wrapping_add(PQ_WR));
        if wr >= pos {
            all_past_wr = false;
        }
    }
    if all_past_wr {
        let widx = rh(c, q.wrapping_add(PQ_WIDX));
        let notify = rw(c, q.wrapping_add(PQ_RELEASE_FN));
        let entry = entry_at(q, widx);
        if notify != 0 {
            // Post {type 1, instance, value of reader 0}.
            let count = rw(c, PPS);
            let ev = PPS_EVENTS.wrapping_add(count << 3);
            wh(c, ev, 1);
            wh(c, ev.wrapping_add(2), id as u16);
            let value = rw(c, entry.wrapping_add(8));
            ww(c, ev.wrapping_add(4), value);
            let count = rw(c, PPS).wrapping_add(1);
            ww(c, PPS, count);
        }
        let widx = rh(c, q.wrapping_add(PQ_WIDX)).wrapping_add(1);
        wh(c, q.wrapping_add(PQ_WIDX), widx);
        let wr = rw(c, q.wrapping_add(PQ_WR)).wrapping_add(1);
        ww(c, q.wrapping_add(PQ_WR), wr);
        let widx = rh(c, q.wrapping_add(PQ_WIDX)) as i16;
        let size = rh(c, q.wrapping_add(PQ_SIZE)) as i16;
        if widx >= size {
            wh(c, q.wrapping_add(PQ_WIDX), 0);
        }
    }
    let cnt_at = q.wrapping_add(PQ_CNT).wrapping_add(reader << 1);
    if rh(c, cnt_at) == 0 {
        return 0;
    }
    // Pop the reader's block.
    let ridx_at = q.wrapping_add(PQ_RIDX).wrapping_add(reader << 1);
    let entry = entry_at(q, rh(c, ridx_at));
    let word = rw(c, entry.wrapping_add(4));
    ww(c, len_out, ((word << 1) as i32 >> 1) as u32);
    let word = rw(c, entry.wrapping_add(4));
    ww(c, flag_out, (word as i32 >> 31) as u32);
    let ridx = rh(c, ridx_at).wrapping_add(1);
    wh(c, ridx_at, ridx);
    let pos_at = q.wrapping_add(PQ_POS).wrapping_add(reader << 2);
    let pos = rw(c, pos_at).wrapping_add(1);
    ww(c, pos_at, pos);
    // Have all readers passed the read mark? (stops at the first that has not)
    let mut all_past_rd = true;
    let mut at = q.wrapping_add(PQ_POS);
    let mut seen = 0u32;
    loop {
        let pos = rw(c, at);
        seen = seen.wrapping_add(1);
        let rd = rw(c, q.wrapping_add(PQ_RD));
        if rd >= pos {
            all_past_rd = false;
        }
        at = at.wrapping_add(4);
        if !all_past_rd {
            break;
        }
        let readers = rb(c, q.wrapping_add(PQ_CHANNELS)) as i32;
        if (seen as i32) >= readers {
            break;
        }
    }
    if all_past_rd {
        // Advance the read mark; move the block's frames from queued to playing.
        let rd = rw(c, q.wrapping_add(PQ_RD)).wrapping_add(1);
        ww(c, q.wrapping_add(PQ_RD), rd);
        let len = ((rw(c, entry.wrapping_add(4)) << 1) as i32 >> 1) as u32;
        let a = rw(c, q.wrapping_add(PQ_BYTES_A)).wrapping_sub(len);
        ww(c, q.wrapping_add(PQ_BYTES_A), a);
        let len = ((rw(c, entry.wrapping_add(4)) << 1) as i32 >> 1) as u32;
        let b = rw(c, q.wrapping_add(PQ_BYTES_B)).wrapping_add(len);
        ww(c, q.wrapping_add(PQ_BYTES_B), b);
    }
    // Wrap the read index.
    let ridx = rh(c, ridx_at) as i16;
    let size = rh(c, q.wrapping_add(PQ_SIZE)) as i16;
    if ridx >= size {
        wh(c, ridx_at, 0);
    }
    let pending = rh(c, cnt_at).wrapping_sub(1);
    wh(c, cnt_at, pending);
    let value = rw(c, entry.wrapping_add(8).wrapping_add(reader << 2));
    if value == 0 { u32::MAX } else { value }
}

/// `void SNDSTRM_ReleaseBytes(int slot, int reader, int bytes)` (0x3c7010): when `reader` is the
/// instance's master channel, take `bytes` off the frames on the voices and, if the instance has
/// a frames callback, queue a frames event {0, slot, bytes}. A leaf.
pub fn release_bytes(c: &mut Cpu, slot: u32, reader: u32, bytes: u32) {
    let q = instance(c, slot);
    // The master channel is a signed byte, the argument an int.
    let master = rb(c, q.wrapping_add(PQ_MASTER)) as i8 as i32;
    if reader as i32 != master {
        return;
    }
    let held = rw(c, q.wrapping_add(PQ_BYTES_B)).wrapping_sub(bytes);
    ww(c, q.wrapping_add(PQ_BYTES_B), held);
    let notify = rw(c, q.wrapping_add(PQ_FRAMES_FN));
    let count = rw(c, PPS);
    if notify != 0 {
        let ev = PPS_EVENTS.wrapping_add(count << 3);
        ww(c, ev.wrapping_add(4), bytes);
        wh(c, ev.wrapping_add(2), slot as u16);
        wh(c, ev, 0);
        let count = rw(c, PPS).wrapping_add(1);
        ww(c, PPS, count);
    }
}

/// `void SNDSTRM_RunCallbacks(void)` (0x3c7080): deliver the queued packet player events: kind 0
/// calls the instance's frames callback `fn(id, value, user)`, any other kind its release
/// callback `fn(value, user)`; then empty the queue.
pub fn run_callbacks(c: &mut Cpu) -> Result<(), Unwound> {
    let count = rw(c, PPS) as i32;
    if count > 0 {
        let mut i = 0i32;
        let mut ev = PPS_EVENTS;
        loop {
            let id = rh(c, ev.wrapping_add(2)) as u32;
            let kind = rh(c, ev);
            let q = rw(c, PPS_INSTANCES.wrapping_add(id << 2));
            if kind == 0 {
                let user = rw(c, q.wrapping_add(PQ_USER));
                let f = rw(c, q.wrapping_add(PQ_FRAMES_FN));
                let value = rw(c, ev.wrapping_add(4));
                gcall(c, f, [id, value, user])?;
            } else {
                let user = rw(c, q.wrapping_add(PQ_USER));
                let f = rw(c, q.wrapping_add(PQ_RELEASE_FN));
                let value = rw(c, ev.wrapping_add(4));
                gcall(c, f, [value, user])?;
            }
            let count = rw(c, PPS) as i32;
            i = i.wrapping_add(1);
            ev = ev.wrapping_add(PPS_EVENT_SIZE);
            if i >= count {
                break;
            }
        }
    }
    ww(c, PPS, 0);
    Ok(())
}

/// `int SNDSTRM_GetVolume(int stream)` (0x3b7f18): the volume of the stream's playing sound, or
/// the volume it was started with (signed byte at +0xec) when the sound is no longer playing;
/// -8 for an unknown stream.
pub fn get_volume(c: &mut Cpu, id: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    let volume = crate::snd::call_get_volume(c, voice)?;
    if (volume as i32) < 0 {
        return Ok(rb(c, stream.wrapping_add(ST_VOLUME)) as i8 as i32 as u32);
    }
    Ok(volume)
}

/// `int SNDSTRM_SetVolume(int stream, int volume)` (0x3b7e70): store the stream's volume byte
/// and set the volume of its sound handle (`SND_SetVolume`); 0, or -8 when the stream does not
/// exist.
pub fn set_volume(c: &mut Cpu, id: u32, volume: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wb(c, stream.wrapping_add(ST_VOLUME), volume as u8);
    crate::snd::call_set_volume(c, voice, volume)?;
    Ok(0)
}

/// `SndStrmRequest* SNDSTRM_FindRequest(int handle)` (0x3b7a70): the request with this handle in
/// the request list of its stream (`handle & 0xff`, `SNDSTRM_GetStream`), or 0 for a negative
/// handle, a missing stream or an unknown request.
pub fn find_request(c: &mut Cpu, handle: u32) -> Result<u32, Unwound> {
    if (handle as i32) < 0 {
        return Ok(0);
    }
    let stream = crate::snd_lookup::call_get_stream(c, handle & 0xff)?;
    if stream == 0 {
        return Ok(0);
    }
    let mut req = rw(c, stream.wrapping_add(ST_ALLOCATED));
    while req != 0 {
        if rw(c, req.wrapping_add(RQ_HANDLE)) == handle {
            return Ok(req);
        }
        req = rw(c, req.wrapping_add(RQ_NEXT));
    }
    Ok(0)
}

/// `int SNDSTRM_GetRequestStatus(int handle, SndStrmStatus* st)` (0x3b7c40): fills `st` (four
/// words, cleared first) for a stream request.
///
/// A negative handle, or one whose stream (low byte, `SNDSTRM_GetStream`) does not exist,
/// returns -8. Otherwise returns 0 with `st[0]` the state: 3 when the request is unknown
/// (`SNDSTRM_FindRequest`), 0 when it is not active (`req+0x24`), 2 when it is the stream's
/// current request (`stream+0x11c`) and 1 when it is queued. For active requests `st[1]` and
/// `st[2]` are the position (`req+0x14`) and the length (`req+0x18 - req+0x14`) in milliseconds
/// at the stream's rate (current: `stream+0x14`, queued: `stream+0x18`; 64-bit
/// `x * 1000 / rate` through `SND_UMul32x32` and `SND_UDiv64by32`), and `st[3]` is
/// `req+0x1c * 1000 / rate` (32-bit).
pub fn get_request_status(c: &mut Cpu, handle: u32, st: u32) -> Result<u32, Unwound> {
    request_status(c, handle, &mut StatusOutput::Guest(st))
}

/// A request status, including the exact return code and all four initialized output words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestStatus {
    pub code: u32,
    /// 0 inactive, 1 queued, 2 current, 3 unknown; also 0 when `code` is an error.
    pub state: u32,
    pub position_ms: u32,
    pub remaining_ms: u32,
    pub outstanding_ms: u32,
}

/// Query a request without a guest output buffer. An invalid handle retains four zero words.
pub fn get_request_status_value(c: &mut Cpu, handle: u32) -> Result<RequestStatus, Unwound> {
    let mut words = [0; 4];
    let code = request_status(c, handle, &mut StatusOutput::Owned(&mut words))?;
    Ok(RequestStatus {
        code,
        state: words[0],
        position_ms: words[1],
        remaining_ms: words[2],
        outstanding_ms: words[3],
    })
}

fn request_status(c: &mut Cpu, handle: u32, st: &mut StatusOutput<'_>) -> Result<u32, Unwound> {
    for i in 0..4 {
        st.write(c, i, 0);
    }
    if (handle as i32) < 0 {
        return Ok(ERR_HANDLE);
    }
    let stream = crate::snd_lookup::call_get_stream(c, handle & 0xff)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let req = call_adapt_find_request(c, handle)?;
    if req == 0 {
        st.write(c, 0, 3);
        return Ok(0);
    }
    if rb(c, req.wrapping_add(RQ_CONTINUATION)) == 0 {
        st.write(c, 0, 0);
        return Ok(0);
    }
    let rate = u32::from(if rw(c, stream.wrapping_add(ST_ALLOCATED)) == req {
        st.write(c, 0, 2);
        rh(c, stream.wrapping_add(ST_CURSF))
    } else {
        st.write(c, 0, 1);
        rh(c, stream.wrapping_add(ST_NEWSF))
    });
    // Position and length in milliseconds.
    let position = rw(c, req.wrapping_add(RQ_CURRENT));
    let product = call64(c, UMUL32X32, sx(position), 1000)?;
    let ms = call64(c, UDIV64BY32, product, rate as u64)?;
    st.write(c, 1, ms as u32);
    let end = rw(c, req.wrapping_add(RQ_TOTAL));
    let start = rw(c, req.wrapping_add(RQ_CURRENT));
    let product = call64(c, UMUL32X32, sx(end.wrapping_sub(start)), 1000)?;
    let ms = call64(c, UDIV64BY32, product, rate as u64)?;
    st.write(c, 2, ms as u32);
    let outstanding = rw(c, req.wrapping_add(RQ_OUTSTANDING));
    let (ms, _) = divu(c, outstanding.wrapping_mul(1000), rate);
    st.write(c, 3, ms);
    Ok(0)
}

/// `int SNDSTRM_GetStatus(int id, SNDSTRMStatus* out)` (0x3b7b48): fill `out` with stream
/// `id`'s state, current request id and how many milliseconds of audio are buffered (frames
/// `* 1000 / rate`; when nothing is buffered yet, the file's channel bytes, capped at 0x3d0900,
/// times 1000 over the request's data rate). Returns -8 for an unknown stream, else 0.
pub fn get_status(c: &mut Cpu, id: u32, out: u32) -> Result<u32, Unwound> {
    stream_status(c, id, &mut StatusOutput::Guest(out))
}

/// A stream status, including the exact return code and all three initialized output words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamStatus {
    pub code: u32,
    /// The number of allocated requests.
    pub state: u32,
    pub request_handle: u32,
    pub buffered_ms: u32,
}

/// Query a stream without a guest output buffer. An unknown stream retains three zero words.
pub fn get_status_value(c: &mut Cpu, id: u32) -> Result<StreamStatus, Unwound> {
    let mut words = [0; 3];
    let code = stream_status(c, id, &mut StatusOutput::Owned(&mut words))?;
    Ok(StreamStatus {
        code,
        state: words[0],
        request_handle: words[1],
        buffered_ms: words[2],
    })
}

fn stream_status(c: &mut Cpu, id: u32, out: &mut StatusOutput<'_>) -> Result<u32, Unwound> {
    out.write(c, 2, 0);
    out.write(c, 1, 0);
    out.write(c, 0, 0);
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let state = rw(c, stream.wrapping_add(ST_ALLOCATED_ITEMS));
    out.write(c, 0, state);
    if state == 0 {
        return Ok(0);
    }
    let req = rw(c, stream.wrapping_add(ST_ALLOCATED));
    let handle = rw(c, req.wrapping_add(RQ_HANDLE));
    out.write(c, 1, handle);
    if rh(c, stream.wrapping_add(ST_CURSF)) == 0 {
        return Ok(0);
    }
    // Buffered milliseconds.
    let packet = rw(c, stream.wrapping_add(ST_PACKET));
    let frames = call_adapt_get_buffered_bytes(c, packet)?;
    let rate = u32::from(rh(c, stream.wrapping_add(ST_CURSF)));
    let (ms, _) = divu(c, frames.wrapping_mul(1000), rate);
    out.write(c, 2, ms);
    if ms != 0 {
        return Ok(0);
    }
    // Nothing buffered: from the request's file instead.
    let request = out.read(c, 1);
    let req = call_adapt_find_request(c, request)?;
    if rw(c, req.wrapping_add(RQ_RATE)) == 0 {
        return Ok(0);
    }
    let file = rw(c, stream.wrapping_add(ST_FILE));
    let bytes = gcall(c, STREAM_GET_CHANNEL_BYTES, [file])?;
    let total = rw(c, req.wrapping_add(RQ_RATE));
    let (ms, _) = divu(c, bytes.min(BYTES_CAP).wrapping_mul(1000), total);
    out.write(c, 2, ms);
    Ok(0)
}

/// `int SNDSTRM_IsPrebuffering(SNDSTRM* s)` (0x3b70f8): whether a sound stream is still
/// prebuffering (held). No parsing request, a zero data rate or a zero hold: no (0); a negative
/// hold: yes (1). Else it compares the buffered time (`min(bytes, 4e6) * 1000 / rate` ms) with
/// the hold: reached, or the file read to its end, or (with no free requests queued) the file
/// idle, clears the hold and answers 0; otherwise 1.
pub fn is_prebuffering(c: &mut Cpu, stream: u32) -> Result<u32, Unwound> {
    let req = rw(c, stream.wrapping_add(ST_PARSING));
    if req == 0 {
        return Ok(0);
    }
    if rw(c, req.wrapping_add(RQ_RATE)) == 0 {
        return Ok(0);
    }
    let hold = rw(c, req.wrapping_add(RQ_HOLD));
    if (hold as i32) < 0 {
        return Ok(1);
    }
    if rw(c, req.wrapping_add(RQ_HOLD)) == 0 {
        return Ok(0);
    }
    let file = rw(c, stream.wrapping_add(ST_FILE));
    let bytes = gcall(c, STREAM_GET_CHANNEL_BYTES, [file])?;
    let rate = rw(c, req.wrapping_add(RQ_RATE));
    let (ms, _) = divu(c, bytes.min(BYTES_CAP).wrapping_mul(1000), rate);
    let hold = rw(c, req.wrapping_add(RQ_HOLD));
    let done = if ms >= hold {
        true
    } else {
        let file = rw(c, stream.wrapping_add(ST_FILE));
        if crate::ealib::call_adapt_get_read_state(c, file)? == 2 {
            true
        } else if (rw(c, stream.wrapping_add(ST_FREE_ITEMS)) as i32) > 0 {
            return Ok(1);
        } else {
            let file = rw(c, stream.wrapping_add(ST_FILE));
            crate::ealib::call_adapt_get_read_state(c, file)? == 0
        }
    };
    if done {
        ww(c, req.wrapping_add(RQ_HOLD), 0);
        return Ok(0);
    }
    Ok(1)
}

/// `int SNDSTRM_HandleChunk(int slot, Chunk* chunk)` (0x3b7080): dispatch a chunk read for
/// stream `slot` by its tag: `SCDl` data goes to `SNDSTRM_ParseData(stream, chunk)` (returns 1),
/// an `SCHl` header to `SNDSTRM_ParseHeader(slot, chunk)` (returns 0), anything else is
/// released back to the stream's file (returns 1).
pub fn handle_chunk(c: &mut Cpu, slot: u32, chunk: u32) -> Result<u32, Unwound> {
    let stream = rw(c, STREAMS.wrapping_add(slot << 2));
    let tag = rw(c, chunk);
    if tag == TAG_DATA {
        call_adapt_parse_data(c, stream, chunk)?;
        Ok(1)
    } else if tag == TAG_HEADER {
        call_adapt_parse_header(c, slot, chunk)?;
        Ok(0)
    } else {
        let file = rw(c, stream.wrapping_add(ST_FILE));
        gcall(c, STREAM_RELEASE_CHUNK, [file, chunk])?;
        Ok(1)
    }
}

/// `void SNDSTRM_ParseData(SndStream* self, Chunk* chunk)` (0x3b6ea8): turn an `SCDl` data chunk
/// into a block descriptor in lent guest memory (`+4` the sample count in its low 31 bits and the
/// "a block was pushed before" flag in bit 31, `+0xc` a pointer per channel): the sample count
/// and each channel's offset (byte-swapped when the request is big-endian) relative to the end
/// of the offset table. An empty chunk is released back to the file
/// (`StreamFile_ReleaseChunk`); otherwise the chunk is remembered just before the first
/// channel's data, its first word gets the request's handle, the request's sample total
/// advances by the count and the block goes to `SNDSTRM_PushBlock(packet instance, &block)`.
pub fn parse_data(c: &mut Cpu, this: u32, chunk: u32) -> Result<(), Unwound> {
    let req = rw(c, this.wrapping_add(ST_PARSING));
    let swap = rb(c, req.wrapping_add(RQ_SWAP)) != 0;
    let channels = rb(c, this.wrapping_add(ST_CHANNELS)) as u32;
    let fix = |v: u32| if swap { v.swap_bytes() } else { v };
    let frame = (0x10 + 4 * channels + 0xf) & !0xf;
    lend(c, frame, |c, block| {
        let count = fix(rw(c, chunk.wrapping_add(CH_SAMPLES))) & 0x7fff_ffff;
        ww(c, block.wrapping_add(4), count);
        let offsets = chunk.wrapping_add(CH_OFFSETS);
        let data = offsets.wrapping_add(channels << 2);
        let mut first = None;
        for i in 0..channels {
            let off = fix(rw(c, offsets.wrapping_add(4 * i)));
            let ptr = data.wrapping_add(off);
            ww(c, block.wrapping_add(0xc).wrapping_add(4 * i), ptr);
            if i == 0 {
                first = Some(ptr);
            }
        }
        if count == 0 {
            let file = rw(c, this);
            gcall(c, STREAM_RELEASE_CHUNK, [file, chunk])?;
            return Ok(());
        }
        // The chunk, just before the first channel's data.
        if let Some(first) = first {
            ww(c, first.wrapping_sub(4), chunk);
        }
        let tag = rw(c, req.wrapping_add(RQ_HANDLE));
        ww(c, chunk, tag);
        let total = rw(c, req.wrapping_add(RQ_OUTSTANDING)).wrapping_add(count);
        ww(c, req.wrapping_add(RQ_OUTSTANDING), total);
        let pushed = rb(c, req.wrapping_add(RQ_CONTINUATION)) as u32;
        ww(c, block.wrapping_add(4), count | ((pushed & 1) << 31));
        let packet = rw(c, this.wrapping_add(ST_PACKET));
        call_adapt_push_block(c, packet, block)?;
        wb(c, req.wrapping_add(RQ_CONTINUATION), 1);
        Ok(())
    })
}

/// `int SNDSTRM_QueueRequest(int stream, int hold, int a2, int a3, int mode)` (0x3b76e8): queue a
/// request on sound stream `stream`. `mode` 0 queues the file range (a2, a3), mode 1 the whole
/// file a2, any other mode takes a3 as the already-queued file request. Takes a free request
/// node, links it into the queued list with the next request id (steps of 0x100, back to 0 past
/// 2^31, or'ed with `stream`) and returns that id; -8 for no stream, -13 for no free node, -1
/// when the file queue failed.
pub fn queue_request(
    c: &mut Cpu,
    id: u32,
    hold: u32,
    a2: u32,
    a3: u32,
    mode: u32,
) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    if rw(c, stream.wrapping_add(ST_FREE_ITEMS)) == 0 {
        return Ok(ERR_FULL);
    }
    let file_request = match mode {
        0 => {
            let file = rw(c, stream.wrapping_add(ST_FILE));
            gcall(c, STREAM_QUEUE_RANGE, [file, a2, a3, TAG_QUEUE])?
        }
        1 => {
            let file = rw(c, stream.wrapping_add(ST_FILE));
            crate::ealib::call_adapt_queue_file(c, file, a2, 0, TAG_QUEUE)?
        }
        _ => a3,
    };
    if file_request == 0 {
        return Ok(u32::MAX);
    }
    // Take a free node, clear it, queue it.
    gcall(c, SND_LOCK, [])?;
    let node = crate::snd_memory::call_list_pop_front(c, stream.wrapping_add(ST_FREE))?;
    ssx3_game_libc::mem::call_memset(c, node, 0, RQ_SIZE)?;
    crate::snd_memory::call_list_push_back(c, stream.wrapping_add(ST_ALLOCATED), node)?;
    ww(c, node.wrapping_add(RQ_FILE_REQUEST), file_request);
    let next = rw(c, stream.wrapping_add(ST_LAST_HANDLE)).wrapping_add(0x100);
    ww(c, stream.wrapping_add(ST_LAST_HANDLE), next);
    if (rw(c, stream.wrapping_add(ST_LAST_HANDLE)) as i32) < 0 {
        ww(c, stream.wrapping_add(ST_LAST_HANDLE), 0);
    }
    let handle = rw(c, stream.wrapping_add(ST_LAST_HANDLE)) | id;
    ww(c, node.wrapping_add(RQ_HANDLE), handle);
    ww(c, node.wrapping_add(RQ_HOLD), hold);
    let handle = rw(c, node.wrapping_add(RQ_HANDLE));
    gcall(c, SND_UNLOCK, [])?;
    Ok(handle)
}

/// A stream with a pending format switch ran dry (`SNDSTRM_Service`): the next format and
/// attributes become the current ones (`cursf <- newsf`, `cursa <- newsa`), the next
/// attributes' `ptsdata[0]` is cleared, the packet player is stopped (`SNDPKTPLAY_stop`) and
/// the voice started again (`SNDSTRMI_startstream`).
fn restart_stream(c: &mut Cpu, stream: u32) -> Result<(), Unwound> {
    copy(
        c,
        stream.wrapping_add(ST_CURSF),
        stream.wrapping_add(ST_NEWSF),
        4,
    );
    copy(
        c,
        stream.wrapping_add(ST_CURSA),
        stream.wrapping_add(ST_NEWSA),
        ST_SA_SIZE,
    );
    ww(c, stream.wrapping_add(ST_NEWSA_PTS), 0);
    let packet = rw(c, stream.wrapping_add(ST_PACKET));
    call_adapt_stop_slot(c, packet)?;
    call_adapt_start_playback(c, stream)?;
    Ok(())
}

/// One stream of [`service`] (`index` its slot).
fn service_stream(c: &mut Cpu, stream: u32, index: u32) -> Result<(), Unwound> {
    if stream == 0 || rw(c, stream.wrapping_add(ST_ALLOCATED_ITEMS)) == 0 {
        return Ok(());
    }
    if rb(c, stream.wrapping_add(ST_STATE)) as i8 == 2 {
        // A format switch is pending: wait for the packet player to run dry.
        let packet = rw(c, stream.wrapping_add(ST_PACKET));
        let frames = call_adapt_get_buffered_bytes(c, packet)?;
        if (frames as i32) > 0 {
            return Ok(());
        }
        restart_stream(c, stream)?;
    }
    if call_adapt_is_prebuffering(c, stream)? != 0 {
        return Ok(());
    }
    let mut chunks = CHUNKS_PER_PASS;
    if rb(c, stream.wrapping_add(ST_STATE)) as i8 == 1 {
        let packet = rw(c, stream.wrapping_add(ST_PACKET));
        chunks = call_adapt_get_free_blocks(c, packet)? as i32;
        if chunks <= 0 {
            return Ok(());
        }
    }
    let mut read_more = false;
    loop {
        chunks = chunks.wrapping_sub(1);
        let file = rw(c, stream.wrapping_add(ST_FILE));
        let chunk = gcall(c, STREAM_GET_CHUNK, [file])?;
        if chunk != 0 {
            read_more = call_adapt_handle_chunk(c, index, chunk)? != 0;
        }
        if !read_more || chunks <= 0 {
            return Ok(());
        }
    }
}

/// `void SNDSTRM_Service(void)` (0x3b71d8): under the sound lock, for each stream with queued
/// requests: a stream with a pending format switch waits until the packet player has no frames
/// left, then takes the next format, stops and restarts the voice; then, unless it is still
/// held (`SNDSTRM_IsPrebuffering`), feed it chunks from its stream file: as many as the packet
/// player has free blocks when playing, else up to 8, stopping at the first missing or
/// header chunk.
pub fn service(c: &mut Cpu) -> Result<(), Unwound> {
    gcall(c, SND_LOCK, [])?;
    let mut i = 0u32;
    while (i as i32) < (crate::snd_state::max_streams(c) as u8) as i32 {
        let stream = rw(c, STREAMS.wrapping_add(i << 2));
        service_stream(c, stream, i)?;
        i += 1;
    }
    gcall(c, SND_UNLOCK, [])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// The functions of `list-n5-sndstrm-2.txt` (the same rules as above): the request and stream
// bookkeeping (`RetireRequest`, `Close`, `CloseAll`, `CountOpen`, `FindByChannel`), the stream
// parameter setters, the queue entry points, the memory size queries, `StartPlayback`,
// `ParseHeader` and the packet player start (`StartChannel`, the C++ `SNDPKTPLAY_start`).
//
// Names for the offsets follow the C++ (`devvydont-ssx3`, `seg_2B4578.c`) where it names them;
// the voice record (`CHANPUB`, 0x8c bytes each at `SND_STATE + 0x1f0`) offsets are the ones the
// old body wrote, named after the C++ initialiser of `SNDPKTPLAY_start`.
//
// Not reproduced on purpose: `v0` of the functions the C++ declares `void` (`RetireRequest`),
// the stale argument registers of callees, and the stack bytes the old frames left behind that
// no callee reads (the buffers handed to callees live in frames of the old sizes, so what they
// leave unwritten reads the same).

/// The stream record's play options (`po`: volume at `+0xec`), its effect and pan/pitch fields.
const ST_PO: u32 = 0xec;
const ST_FX: u32 = 0xf0;
const ST_PAN_LEFT: u32 = 0xf4;
const ST_PAN_RIGHT: u32 = 0xf6;
const ST_PITCH: u32 = 0xf8;
const ST_LOWPASS: u32 = 0x100;
/// The first filter definition (`filter[0]`, 0x18 bytes) and its function word.
const ST_FILTER: u32 = 0x104;
const ST_FILTER_FN: u32 = 0x114;
/// Nonzero when the stream file is the caller's (not destroyed on close).
const ST_BORROWED: u32 = 0x11;
/// The pending user data of the new attributes (`puserdata[]`, `userdatasize[]`).
const ST_MARKERS: u32 = 0xcc;
const ST_MARKER_SIZES: u32 = 0xdc;
/// The pitch scale a stream accepts at most.
const MAX_PITCH: u32 = 0x4000;

/// The driver state's user data callback count (signed byte) and callbacks, the voice record
/// array pointer and its record size; the byte cleared when the last stream closes.
const SND_CALLBACK_COUNT: u32 = 0x179;
const SND_CALLBACKS: u32 = 0x1c8;
const SND_VOICES: u32 = 0x1f0;
const SND_VOICE_SIZE: u32 = 0x8c;
const SERVICE_CLIENT_FLAG: u32 = 0x0050_aad4;

// A packet player instance beyond the fields above.
/// The voice handle (or the error of the last start).
const PQ_SHANDLE: u32 = 0x00;
/// The sample format copy (rate u16, channels u8 at `+0x62`, codec) and the per-channel
/// `ptsdata` words.
const PQ_FORMAT: u32 = 0x60;
const PQ_PTS: u32 = 0x64;

// A voice record (`CHANPUB`).
const VC_VOICES: u32 = 0x04;
const VC_BHANDLE: u32 = 0x12;
const VC_FRAMES: u32 = 0x14;
const VC_SUSTAINEND: u32 = 0x18;
const VC_AZIMUTH: u32 = 0x1c;
const VC_SAMPLERATE: u32 = 0x20;
const VC_SAMPLEREP: u32 = 0x22;
const VC_NUMCHAN: u32 = 0x23;
const VC_RENDERMODE: u32 = 0x24;
const VC_ISMASTER: u32 = 0x26;
const VC_BUILTINVOL: u32 = 0x2b;
const VC_PATCHKEY: u32 = 0x30;
const VC_PROGRAMMEDVOL: u32 = 0x38;
const VC_ENVPERTICK: u32 = 0x3c;
const VC_ENVVOL: u32 = 0x40;
const VC_ENVDURATION: u32 = 0x44;
const VC_FADE: u32 = 0x4c;
const VC_AZIMUTH_OFFSETS: u32 = 0x50;
const VC_NUMENVELOPES: u32 = 0x5c;
const VC_CURENVELOPE: u32 = 0x5d;
const VC_DRYLEVEL: u32 = 0x5f;
const VC_FXLEVEL: u32 = 0x60;
const VC_FXSENDLEVEL: u32 = 0x61;
const VC_PITCHBEND: u32 = 0x64;
/// Five table/LFO pointers (`paenvelope`, `pvoltable`, `pbendtable`, `pvollfo`, `ppitchlfo`).
const VC_TABLES: u32 = 0x6c;
const VC_BENDRANGE: u32 = 0x82;
const VC_INITIALDETUNE: u32 = 0x84;
const VC_DETUNEPITCH: u32 = 0x86;
const VC_PROGPITCH: u32 = 0x88;

// More callees (by address, all through the call table).
#[cfg(test)]
const LIST_REMOVE: u32 = 0x003c_6320;
#[cfg(test)]
const LIST_PUSH_FRONT: u32 = 0x003c_6288;
#[cfg(test)]
const SND_SET_PAN: u32 = 0x003b_8c00;
#[cfg(test)]
const SND_SET_PITCH: u32 = 0x003b_8790;
#[cfg(test)]
const SND_AUTO_VOL: u32 = 0x003b_8530;
#[cfg(test)]
const SND_SET_LOWPASS: u32 = 0x003b_8978;
#[cfg(test)]
const SND_SET_DRY_LEVEL: u32 = 0x003b_8700;
const QUEUE_REQUEST: u32 = 0x003b_76e8;
const STREAM_OPEN: u32 = 0x003b_7450;
#[cfg(test)]
const SND_STOP: u32 = 0x003b_89e0;
#[cfg(test)]
const RUN_CALLBACKS: u32 = 0x003c_7080;
#[cfg(test)]
const STOP_SLOT_UNSUPPORTED: u32 = 0x003c_6ce0;
#[cfg(test)]
const SND_MEM_FREE: u32 = 0x003b_5e98;
#[cfg(test)]
const START_CHANNEL: u32 = 0x003c_6760;
#[cfg(test)]
const APPLY_PARAMS: u32 = 0x003b_8cc8;
#[cfg(test)]
const HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;
#[cfg(test)]
const GET_GROUP_VOICE_RANGE: u32 = 0x003c_0c18;
const ALLOC_VOICES: u32 = 0x003b_a0b0;
#[cfg(test)]
const FIND_MAX_VOICE: u32 = 0x003c_6580;
#[cfg(test)]
const CALC_PITCH: u32 = 0x003b_a938;
#[cfg(test)]
const CALC_VOLUME: u32 = 0x003b_a7b0;
#[cfg(test)]
const CALC_SEND: u32 = 0x003b_a740;
#[cfg(test)]
const CHANNEL_RELEASE: u32 = 0x003b_a550;
#[cfg(test)]
const NEXT_VOICE_GROUP: u32 = 0x003c_6158;
const START_STREAM_VOICES: u32 = 0x003c_e1b0;
const PARSE_STREAM_HEADER: u32 = 0x003b_b820;
#[cfg(test)]
const CALC_DATA_RATE: u32 = 0x003b_6948;
const MEMCMP: u32 = 0x0041_5fc8;
#[cfg(test)]
const STREAM_STOP: u32 = 0x003b_78f8;
#[cfg(test)]
const COUNT_OPEN: u32 = 0x003b_7410;
const SERVICE: u32 = 0x003b_71d8;
#[cfg(test)]
const REMOVE_SERVICE: u32 = 0x003c_6040;
#[cfg(test)]
const FREE_SLOT: u32 = 0x003c_6da0;
#[cfg(test)]
const STREAM_DESTROY: u32 = 0x003e_0a28;
#[cfg(test)]
const CLOSE: u32 = 0x003b_7838;
#[cfg(test)]
const CALC_MEM_SIZE: u32 = 0x003b_7ac8;
#[cfg(test)]
const CALC_SLOT_MEM_SIZE: u32 = 0x003c_65f0;
#[cfg(test)]
const STREAM_CALC_MEM_SIZE: u32 = 0x003e_06b0;

/// A call with the registers `t0..t3` (the fifth to eighth argument) set too.
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 4]) -> Result<u32, Unwound> {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
    gcall(c, f, a)
}

/// `void SNDSTRMI_removerequest(int handle)` (0x3b6a70): take the request off its stream's
/// allocated list, put it on the front of the free list, and forget it as the parsing request.
pub fn retire_request(c: &mut Cpu, handle: u32) -> Result<(), Unwound> {
    let stream = rw(c, STREAMS.wrapping_add((handle & 0xff) << 2));
    let req = call_adapt_find_request(c, handle)?;
    crate::snd_memory::call_list_remove(c, stream.wrapping_add(ST_ALLOCATED), req)?;
    crate::snd_memory::call_list_push_front(c, stream.wrapping_add(ST_FREE), req)?;
    if rw(c, stream.wrapping_add(ST_PARSING)) == req {
        ww(c, stream.wrapping_add(ST_PARSING), 0);
    }
    Ok(())
}

/// `int SNDSTRM_set3dPos(int stream, int left, int right)` (0x3b7f60, `SNDSTRM_SetPan`): store
/// the pan halfwords in the stream record and set them on its voice (`SND_SetPan`); -8 for an
/// unknown stream, else 0.
pub fn set_pan(c: &mut Cpu, id: u32, left: u32, right: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wh(c, stream.wrapping_add(ST_PAN_LEFT), left as u16);
    wh(c, stream.wrapping_add(ST_PAN_RIGHT), right as u16);
    crate::snd_handles::call_set_pan(c, voice, left, right)?;
    Ok(0)
}

/// `int SNDSTRM_modifyhold(int handle, int hold)` (0x3b7d80, `SNDSTRM_SetPrebuffer`): under the
/// sound lock, set the hold time of the request (the low halfword of `hold`, sign-extended); 0,
/// or -8 when the request is unknown.
pub fn set_prebuffer(c: &mut Cpu, handle: u32, hold: u32) -> Result<u32, Unwound> {
    gcall(c, SND_LOCK, [])?;
    let req = call_adapt_find_request(c, handle)?;
    let mut result = ERR_HANDLE;
    if req != 0 {
        result = 0;
        ww(
            c,
            req.wrapping_add(RQ_HOLD),
            ((hold << 16) as i32 >> 16) as u32,
        );
    }
    gcall(c, SND_UNLOCK, [])?;
    Ok(result)
}

/// `int SNDSTRM_pitchmult(int stream, int pitch)` (0x3b7fb8, `SNDSTRM_SetPitch`): the pitch
/// scale, at most 0x4000 (signed compare), goes into the stream record and to its voice
/// (`SND_SetPitch`); -8 for an unknown stream, else 0.
pub fn set_pitch(c: &mut Cpu, id: u32, pitch: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let pitch = if (pitch as i32) < MAX_PITCH as i32 + 1 {
        pitch
    } else {
        MAX_PITCH
    };
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wh(c, stream.wrapping_add(ST_PITCH), pitch as u16);
    crate::snd_handles::call_set_pitch(c, voice, pitch)?;
    Ok(0)
}

/// `int SNDPKTPLAY_stop(int slot)` (0x3c6ce8, `SNDSTRM_StopSlot`): stop the instance's voice
/// (`SND_Stop`), deliver the queued events, release the instance's frames
/// (`SNDSTRM_StopSlotUnsupported(slot, 0, 0x7fffffff)`), mark the instance voiceless (-1) and
/// free each channel's `ptsdata` block that is set. Returns 0.
pub fn stop_slot(c: &mut Cpu, slot: u32) -> Result<u32, Unwound> {
    let q = instance(c, slot);
    let voice = rw(c, q.wrapping_add(PQ_SHANDLE));
    crate::snd_handles::call_stop(c, voice)?;
    call_adapt_run_callbacks(c)?;
    call_adapt_stop_slot_unsupported(c)?;
    let channels = rb(c, q.wrapping_add(PQ_CHANNELS));
    ww(c, q.wrapping_add(PQ_SHANDLE), u32::MAX);
    if channels != 0 {
        let mut i = 0u32;
        loop {
            let block = rw(c, q.wrapping_add(PQ_PTS).wrapping_add(4 * i));
            if block != 0 {
                crate::snd_memory::call_mem_free(c, block)?;
            }
            i += 1;
            if i >= rb(c, q.wrapping_add(PQ_CHANNELS)) as u32 {
                break;
            }
        }
    }
    Ok(0)
}

/// `void SNDSTRMI_startstream(SndStream* s)` (0x3b68b8, `SNDSTRM_StartPlayback`): start the
/// packet player on the stream's current format and attributes (the voice handle goes to
/// `+4`), apply the first filter definition when its function is set (the C++ loop runs
/// once), and mark the stream playing (`state` 1). Returns 1 (what the old body left in `v0`).
pub fn start_playback(c: &mut Cpu, stream: u32) -> Result<u32, Unwound> {
    let packet = rw(c, stream.wrapping_add(ST_PACKET));
    let handle = call_adapt_start_channel(
        c,
        packet,
        stream.wrapping_add(ST_CURSF),
        stream.wrapping_add(ST_CURSA),
        stream.wrapping_add(ST_PO),
    )?;
    ww(c, stream.wrapping_add(ST_VOICE), handle);
    if rw(c, stream.wrapping_add(ST_FILTER_FN)) != 0 {
        let voice = rw(c, stream.wrapping_add(ST_VOICE));
        crate::snd_chan::call_apply_channel_params(c, voice, stream.wrapping_add(ST_FILTER))?;
    }
    wb(c, stream.wrapping_add(ST_STATE), 1);
    Ok(1)
}

/// `int SNDPKTPLAYI_voicetopackethandle(int key)` (0x3ce378, `SNDSTRM_FindByChannel`): the index
/// of the packet player instance whose voice handle resolves (`SND_HandleToChannel`) to `key`,
/// or -1.
pub fn find_by_channel(c: &mut Cpu, key: u32) -> Result<u32, Unwound> {
    if (crate::snd_state::max_streams(c) as u8) != 0 {
        let mut i = 0u32;
        loop {
            let q = rw(c, PPS_INSTANCES.wrapping_add(4 * i));
            if q != 0 {
                let voice = rw(c, q.wrapping_add(PQ_SHANDLE));
                if crate::snd_handles::call_handle_to_channel(c, voice)? == key {
                    return Ok(i);
                }
            }
            i += 1;
            if i >= (crate::snd_state::max_streams(c) as u8) as u32 {
                break;
            }
        }
    }
    Ok(u32::MAX)
}

/// `int SNDSTRM_fadeVolume(int stream, int fadeTime, int volume)` (0x3b7eb0): store the target
/// volume byte and start the voice's automatic volume ramp (`SND_AutoVol(voice, fadeTime / 10,
/// volume)`); -8 for an unknown stream, else 0.
pub fn fade_volume(c: &mut Cpu, id: u32, fade_time: u32, volume: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    wb(c, stream.wrapping_add(ST_VOLUME), volume as u8);
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    crate::snd::call_fade_volume(c, voice, (fade_time as i32 / 10) as u32, volume)?;
    Ok(0)
}

/// `int SNDSTRM_setLowPass(int stream, int cutoff)` (0x3b80a0): the cutoff goes into the stream
/// record (halfword) and to its voice (`SND_SetLowpass`); -8 for an unknown stream, else 0.
pub fn set_lowpass(c: &mut Cpu, id: u32, cutoff: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wh(c, stream.wrapping_add(ST_LOWPASS), cutoff as u16);
    crate::snd_fx::call_set_lowpass(c, voice, cutoff)?;
    Ok(0)
}

/// `int SNDSTRM_queueFileRequest(int stream, int hold, int request)` (0x3b7de8,
/// `SNDSTRM_QueueFile`): `SNDSTRM_QueueRequest(stream, hold, 0, request, 2)`.
pub fn queue_file(c: &mut Cpu, id: u32, hold: u32, request: u32) -> Result<u32, Unwound> {
    gcall_t(c, QUEUE_REQUEST, [id, hold, 0, request], [2, 0, 0, 0])
}

/// `void SNDSTRM_queueMemory(int stream, int hold, int buffer, int offset)` (0x3b7e10,
/// `SNDSTRM_QueueFileOffset`): `SNDSTRM_QueueRequest(stream, hold, buffer + offset, 0, 1)`.
pub fn queue_file_offset(
    c: &mut Cpu,
    id: u32,
    hold: u32,
    buffer: u32,
    offset: u32,
) -> Result<u32, Unwound> {
    gcall_t(
        c,
        QUEUE_REQUEST,
        [id, hold, buffer.wrapping_add(offset), 0],
        [1, 0, 0, 0],
    )
}

/// `int SNDSTRM_createFromFileStream(file, a1, a2, a3, a4, a5)` (0x3b7e38, `SNDSTRM_OpenEx`):
/// `SNDSTRM_Open(a1, a2, a3, a4, a5, file, 1)`.
pub fn open_ex(c: &mut Cpu, args: [u32; 6]) -> Result<u32, Unwound> {
    let [file, a1, a2, a3, a4, a5] = args;
    gcall_t(c, STREAM_OPEN, [a1, a2, a3, a4], [a5, file, 1, 0])
}

/// `int SNDSTRM_setDryLevel(int stream, int level)` (0x3b8010, `SNDSTRM_SetFxEnable`): the level
/// byte goes into the stream record and to its voice (`SND_SetFxEnable`); -8 for an unknown
/// stream, else 0.
pub fn set_fx_enable(c: &mut Cpu, id: u32, level: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wb(c, stream.wrapping_add(ST_FX), level as u8);
    crate::snd_fx::call_set_fx_enable(c, voice, level)?;
    Ok(0)
}

/// `int SNDSTRMI_destroyall(void)` (0x3b69d8, `SNDSTRM_CloseAll`): close every stream slot below
/// the stream count, in order. Returns 0.
pub fn close_all(c: &mut Cpu) -> Result<u32, Unwound> {
    let mut i = 0u32;
    while i < (crate::snd_state::max_streams(c) as u8) as u32 {
        call_adapt_close(c, i)?;
        i += 1;
    }
    Ok(0)
}

/// `int SNDSTRMI_numcreated(void)` (0x3b7410, `SNDSTRM_CountOpen`): the number of open stream
/// slots below the stream count.
pub fn count_open(c: &mut Cpu) -> u32 {
    let count = (crate::snd_state::max_streams(c) as u8) as u32;
    let mut open = 0;
    for i in 0..count {
        if rw(c, STREAMS.wrapping_add(4 * i)) != 0 {
            open += 1;
        }
    }
    open
}

/// `int SNDSTRM_destroy(int stream)` (0x3b7838, `SNDSTRM_Close`): stop the stream
/// (`SNDSTRM_Stop`); when it is the last open one remove the service callback and clear the
/// client flag; free its packet player slot, drop it from the table and destroy its stream
/// file unless the file is the caller's. Returns 0, or -8 for an unknown stream.
pub fn close(c: &mut Cpu, id: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    call_adapt_stop(c, id)?;
    if call_adapt_count_open(c)? == 1 {
        crate::snd_util::call_remove_service_callback(c, SERVICE)?;
        ww(c, SERVICE_CLIENT_FLAG, 0);
    }
    let packet = rw(c, stream.wrapping_add(ST_PACKET));
    call_adapt_free_slot(c, packet)?;
    let borrowed = rb(c, stream.wrapping_add(ST_BORROWED));
    let file = rw(c, stream.wrapping_add(ST_FILE));
    ww(c, STREAMS.wrapping_add(id << 2), 0);
    if borrowed == 0 {
        crate::ealib::call_adapt_destroy(c, file)?;
    }
    Ok(0)
}

/// `int SNDSTRM_overheadtap(int maxRequests, int maxChunks)` (0x3b7ac8, `SNDSTRM_CalcMemSize`):
/// `maxRequests * 0x28 + 0x138` plus the packet player memory for `maxChunks`
/// (`SNDSTRM_CalcSlotMemSize`).
pub fn calc_mem_size(c: &mut Cpu, max_requests: u32, max_chunks: u32) -> Result<u32, Unwound> {
    let base = max_requests.wrapping_mul(0x28).wrapping_add(0x138);
    let slot = call_adapt_calc_slot_mem_size(c, max_chunks)?;
    Ok(base.wrapping_add(slot))
}

/// `int SNDSTRM_overhead(int maxRequests, int maxChunks)` (0x3b7b00, `SNDSTRM_CalcMemSizeEx`):
/// the stream memory (`SNDSTRM_CalcMemSize(maxRequests, maxChunks)`: the old body leaves the
/// chunk count in `a1` for it) plus the stream file queue's
/// (`StreamFile_CalcMemSize(maxRequests + 2, 1, 1)`).
pub fn calc_mem_size_ex(c: &mut Cpu, max_requests: u32, max_chunks: u32) -> Result<u32, Unwound> {
    let streams = call_adapt_calc_mem_size(c, max_requests, max_chunks)?;
    let files = crate::ealib::call_adapt_calc_mem_size(c, max_requests.wrapping_add(2), 1, 1)?;
    Ok(streams.wrapping_add(files))
}

/// `int SNDSTRMI_parseheader(int slot, int* chunk)` (0x3b6bd0, `SNDSTRM_ParseHeader`): move the
/// stream to its next request (the first when none was parsing), parse the chunk's header into
/// the new format and attributes (`SND_ParseStreamHeader`, the descriptor in a stack frame),
/// report each pending user data entry to the driver's callbacks (message type 3: data, size,
/// the request's handle; the entry is cleared), release the chunk and set the request's data
/// rate. When the format or attributes changed (or a change is flagged): a stream already
/// playing is put in state 2 (switch pending) and the function returns; otherwise the new
/// format becomes the current one. A stream not yet playing is started (`StartPlayback`).
/// Returns 0.
pub fn parse_header(c: &mut Cpu, slot: u32, chunk: u32) -> Result<u32, Unwound> {
    let stream = rw(c, STREAMS.wrapping_add(slot << 2));
    let current = rw(c, stream.wrapping_add(ST_PARSING));
    let req = if current != 0 {
        rw(c, current.wrapping_add(RQ_NEXT))
    } else {
        rw(c, stream.wrapping_add(ST_ALLOCATED))
    };
    ww(c, stream.wrapping_add(ST_PARSING), req);
    // The descriptor (`+0`: the total frames) and the user data message (`+0x20`) live in guest
    // memory lent at the old body's frame size.
    lend(c, 0xf0, |c, sp| {
        gcall_t(
            c,
            PARSE_STREAM_HEADER,
            [
                0,
                chunk.wrapping_add(8),
                stream.wrapping_add(ST_NEWSF),
                stream.wrapping_add(ST_NEWSA),
            ],
            [sp, req.wrapping_add(RQ_SWAP), 0, 0],
        )?;
        let frames = rw(c, sp);
        wb(c, req.wrapping_add(RQ_CONTINUATION), 0);
        ww(c, req.wrapping_add(RQ_TOTAL), frames);
        // Pending user data entries go to the driver's callbacks.
        let msg = sp.wrapping_add(0x20);
        let mut i = 0u32;
        while rw(c, stream.wrapping_add(ST_MARKERS).wrapping_add(4 * i)) != 0 {
            let at = stream.wrapping_add(ST_MARKERS).wrapping_add(4 * i);
            let size_at = stream.wrapping_add(ST_MARKER_SIZES).wrapping_add(4 * i);
            let data = rw(c, at);
            let size = rw(c, size_at);
            let handle = rw(c, req.wrapping_add(RQ_HANDLE));
            ww(c, msg, 3);
            ww(c, msg.wrapping_add(4), data);
            ww(c, msg.wrapping_add(8), size);
            ww(c, msg.wrapping_add(0x10), handle);
            ww(c, at, 0);
            ww(c, size_at, 0);
            if (rb(c, SND_STATE.wrapping_add(SND_CALLBACK_COUNT)) as i8) > 0 {
                let mut j = 0u32;
                loop {
                    let f = rw(c, SND_STATE.wrapping_add(SND_CALLBACKS).wrapping_add(4 * j));
                    j += 1;
                    gcall(c, f, [msg])?;
                    let count = rb(c, SND_STATE.wrapping_add(SND_CALLBACK_COUNT)) as i8 as i32;
                    if (j as i32) >= count {
                        break;
                    }
                }
            }
            i += 1;
        }
        let file = rw(c, stream.wrapping_add(ST_FILE));
        gcall(c, STREAM_RELEASE_CHUNK, [file, chunk])?;
        let rate = call_adapt_calc_data_rate(c, stream.wrapping_add(ST_NEWSF))?;
        ww(c, req.wrapping_add(RQ_RATE), rate);
        let changed = gcall(
            c,
            MEMCMP,
            [
                stream.wrapping_add(ST_CURSF),
                stream.wrapping_add(ST_NEWSF),
                4,
            ],
        )? != 0
            || gcall(
                c,
                MEMCMP,
                [
                    stream.wrapping_add(ST_CURSA),
                    stream.wrapping_add(ST_NEWSA),
                    ST_SA_SIZE,
                ],
            )? != 0
            || rw(c, stream.wrapping_add(ST_NEWSA_PTS)) != 0;
        if changed {
            if rh(c, stream.wrapping_add(ST_CURSF)) != 0 {
                wb(c, stream.wrapping_add(ST_STATE), 2);
                return Ok(0);
            }
            copy(
                c,
                stream.wrapping_add(ST_CURSF),
                stream.wrapping_add(ST_NEWSF),
                4,
            );
            copy(
                c,
                stream.wrapping_add(ST_CURSA),
                stream.wrapping_add(ST_NEWSA),
                ST_SA_SIZE,
            );
            ww(c, stream.wrapping_add(ST_NEWSA_PTS), 0);
        }
        if rb(c, stream.wrapping_add(ST_STATE)) as i8 != 1 {
            call_adapt_start_playback(c, stream)?;
            wb(c, stream.wrapping_add(ST_STATE), 1);
        }
        Ok(0)
    })
}

/// `int SNDPKTPLAY_start(int instance, SampleFormat* format, SampleAttr* attr, PlayOpts* opts)`
/// (0x3c6760, `SNDSTRM_StartChannel`): reset the instance's queue from the format (one reader
/// per channel, the attribute's memory blocks become the per-channel buffers), then for each
/// render mode `SND_NextVoiceGroup` offers: ask its voice range, allocate the format's
/// channels (priority 0x65); if that fails the instance's result is -9 and the next mode is
/// tried; otherwise record the voice handle and its highest channel, fill the voice record from
/// the format, attributes and options, calculate pitch, volume and send and start the platform
/// player (`SND_ChannelStartStreamVoices`); if that fails the voices are released, the error is
/// stored and the next mode is tried. Returns the instance's result word (the voice handle,
/// -9, or the platform's error).
pub fn start_channel(
    c: &mut Cpu,
    id: u32,
    format: u32,
    attr: u32,
    opts: u32,
) -> Result<u32, Unwound> {
    let q = instance(c, id);
    let voices = rb(c, format.wrapping_add(2)) as u32;
    // The mode request (`+3` the channel count, `+0x18` the attribute's render mode), the voice
    // range (`+0xd0`, `+0xd4`), the allocated handle (`+0xd8`) and the mode index (`+0xdc`).
    lend(c, 0x190, |c, sp| {
        wb(c, sp.wrapping_add(3), voices as u8);
        let render_mode = rh(c, attr.wrapping_add(8));
        wh(c, sp.wrapping_add(0x18), render_mode);
        ww(c, sp.wrapping_add(0xdc), 0);
        copy(c, q.wrapping_add(PQ_FORMAT), format, 4);
        ww(c, q.wrapping_add(PQ_SEQUENCE), 0);
        ww(c, q.wrapping_add(PQ_BYTES_A), 0);
        ww(c, q.wrapping_add(PQ_BYTES_B), 0);
        ww(c, q.wrapping_add(PQ_RD), 0);
        ww(c, q.wrapping_add(PQ_WR), 0);
        wh(c, q.wrapping_add(PQ_SUBMIT), 0);
        wh(c, q.wrapping_add(PQ_WIDX), 0);
        let channels = rb(c, q.wrapping_add(PQ_CHANNELS)) as u32;
        for i in 0..channels {
            ww(c, q.wrapping_add(PQ_POS).wrapping_add(4 * i), 0);
            wh(c, q.wrapping_add(PQ_CNT).wrapping_add(2 * i), 0);
            wh(c, q.wrapping_add(PQ_RIDX).wrapping_add(2 * i), 0);
            let pts = rw(c, attr.wrapping_add(0x18).wrapping_add(4 * i));
            ww(c, q.wrapping_add(PQ_PTS).wrapping_add(4 * i), pts);
        }
        loop {
            let mode = crate::snd::call_next_voice_group(c, sp.wrapping_add(0xdc), sp)?;
            if mode == 0 {
                break;
            }
            crate::snd::call_get_group_voice_range(
                c,
                mode,
                sp.wrapping_add(0xd0),
                sp.wrapping_add(0xd4),
            )?;
            let lowest = rw(c, sp.wrapping_add(0xd0));
            let highest = rw(c, sp.wrapping_add(0xd4));
            let voice = gcall_t(
                c,
                ALLOC_VOICES,
                [voices, 0x65, sp.wrapping_add(0xd8), lowest],
                [highest, 0, 0, 0],
            )?;
            let handle = rw(c, sp.wrapping_add(0xd8));
            if (voice as i32) < 0 {
                ww(c, q.wrapping_add(PQ_SHANDLE), -9i32 as u32);
                continue;
            }
            ww(c, q.wrapping_add(PQ_SHANDLE), handle);
            let channels_now = rb(c, format.wrapping_add(2)) as u32;
            let master = crate::snd::call_channel_find_max_voice(c, voice, channels_now)?;
            wb(c, q.wrapping_add(PQ_MASTER), master as u8);
            let v = rw(c, SND_STATE.wrapping_add(SND_VOICES))
                .wrapping_add(voice.wrapping_mul(SND_VOICE_SIZE));
            setup_voice(c, v, attr, opts);
            let n = rb(c, format.wrapping_add(2)) as u32;
            if n != 0 {
                let mut i = 0u32;
                loop {
                    let a = rh(c, attr.wrapping_add(0xc).wrapping_add(2 * i));
                    wh(c, v.wrapping_add(VC_AZIMUTH_OFFSETS).wrapping_add(2 * i), a);
                    i += 1;
                    if i >= rb(c, format.wrapping_add(2)) as u32 {
                        break;
                    }
                }
            }
            // The rest of the record, then pitch, volume and send, then the platform player.
            ww(c, v.wrapping_add(VC_FRAMES), 0);
            ww(c, v.wrapping_add(VC_SUSTAINEND), u32::MAX);
            let rate = rh(c, format);
            wh(c, v.wrapping_add(VC_SAMPLERATE), rate);
            let rep = rb(c, format.wrapping_add(3));
            wb(c, v.wrapping_add(VC_SAMPLEREP), rep);
            let numchan = rb(c, format.wrapping_add(2));
            wh(c, v.wrapping_add(VC_RENDERMODE), mode as u16);
            wb(c, v.wrapping_add(VC_NUMCHAN), numchan);
            wh(c, v.wrapping_add(VC_DETUNEPITCH), 0);
            crate::snd_handles::call_channel_calc_pitch(c, voice)?;
            crate::snd_handles::call_channel_calc_volume(c, voice)?;
            crate::snd::call_channel_calc_send(c, 0, voice)?;
            let halves = [0xe, 0x12, 0x14, 0x16].map(|o| rh(c, opts.wrapping_add(o)) as u32);
            let result = gcall_t(
                c,
                START_STREAM_VOICES,
                [id, voice, halves[0], halves[1]],
                [halves[2], halves[3], format, attr],
            )?;
            if (result as i32) >= 0 {
                break;
            }
            // Failed: release the voices and keep the error.
            if voices != 0 {
                let mut i = 0u32;
                loop {
                    let list = rw(c, SND_STATE.wrapping_add(SND_VOICES))
                        .wrapping_add(voice.wrapping_mul(SND_VOICE_SIZE))
                        .wrapping_add(2 * i);
                    let h = rh(c, list.wrapping_add(VC_VOICES)) as i16 as i32 as u32;
                    crate::snd_handles::call_channel_release(c, h)?;
                    i += 1;
                    if i >= voices {
                        break;
                    }
                }
            }
            ww(c, q.wrapping_add(PQ_SHANDLE), result);
        }
        Ok(rw(c, q.wrapping_add(PQ_SHANDLE)))
    })
}

/// The voice record `v` filled from the sample attributes (`attr`) and play options (`opts`) of
/// a starting stream.
fn setup_voice(c: &mut Cpu, v: u32, attr: u32, opts: u32) {
    let a = |o: u32| v.wrapping_add(o);
    wh(c, a(VC_FADE), 0);
    let azimuth = rh(c, opts.wrapping_add(8));
    wh(c, a(VC_BHANDLE), 0xffff);
    wh(c, a(VC_AZIMUTH), azimuth);
    let detune = rh(c, attr);
    wh(c, a(VC_INITIALDETUNE), detune);
    let pitch = rh(c, opts.wrapping_add(0xc));
    ww(c, a(VC_PATCHKEY), 0);
    wh(c, a(VC_PROGPITCH), pitch);
    let volume = rb(c, opts) as i8 as i32;
    ww(c, a(VC_ENVDURATION), 0x7fff_ffff);
    ww(c, a(VC_ENVVOL), 0x7f_0000);
    ww(c, a(VC_PROGRAMMEDVOL), (volume << 16) as u32);
    ww(c, a(VC_ENVPERTICK), 0);
    let builtin = rb(c, attr.wrapping_add(3));
    wb(c, a(VC_BUILTINVOL), builtin);
    wb(c, a(VC_NUMENVELOPES), 1);
    let bend = rb(c, opts.wrapping_add(1));
    wb(c, a(VC_PITCHBEND), bend);
    wb(c, a(VC_CURENVELOPE), 0);
    wb(c, a(VC_CURENVELOPE + 1), 0);
    let fx = rb(c, attr.wrapping_add(5));
    wb(c, a(VC_FXLEVEL), fx);
    let dry = rb(c, opts.wrapping_add(4));
    wb(c, a(VC_DRYLEVEL), dry);
    let send = rb(c, opts.wrapping_add(5));
    wb(c, a(VC_FXSENDLEVEL), send);
    let range = rb(c, attr.wrapping_add(6)) as i8 as i32;
    wb(c, a(VC_ISMASTER), 0);
    wb(c, a(VC_ISMASTER + 1), 0);
    wh(c, a(VC_BENDRANGE), range.wrapping_mul(100) as u16);
    for i in 0..5 {
        ww(c, a(VC_TABLES + 4 * i), 0);
    }
}

// ---------------------------------------------------------------------------
// The functions of `list-n5-sndstrm-3.txt`.

/// The stream record's channel parameter halfword and the aux send byte.
const ST_PARAM6A: u32 = 0xfa;
const ST_AUX_SEND: u32 = 0xf1;
/// The new format's channel count (a byte, `newsf.channels`).
const ST_NEWSF_CHANNELS: u32 = ST_NEWSF + 2;
/// The driver state's hook that closes every stream (the shutdown hook, `streamrestore`).
const STATE_STREAM_RESTORE: u32 = 0x1ec;
/// "No free stream or packet slot" and "the platform packet could not be created".
const ERR_NO_SLOT: u32 = -9i32 as u32;
const ERR_PLATFORM: u32 = -6i32 as u32;
/// Packet slot records: the ring size (halfword), the callbacks and the client word.
const SLOT_RING: u32 = 0x40;
const SLOT_START: u32 = 0x50;
const SLOT_RELEASE_FN: u32 = 0x54;
const SLOT_FRAMES_FN: u32 = 0x58;
const SLOT_USER: u32 = 0x5c;
/// A stream record and a request node.
const STREAM_SIZE: u32 = 0x138;
const PO_SIZE: u32 = 0x18;

const STREAM_CREATE: u32 = 0x003e_06d8;
#[cfg(test)]
const STREAM_BUFFER_SIZE: u32 = 0x003e_1580;
#[cfg(test)]
const STREAM_CANCEL_ALL: u32 = 0x003e_1110;
#[cfg(test)]
const CALC_RING_SIZE: u32 = 0x003c_65e0;
#[cfg(test)]
const SLOT_MEM_STUB: u32 = 0x003c_e198;
#[cfg(test)]
const ALLOC_SLOT_STUB: u32 = 0x003c_e1a0;
#[cfg(test)]
const FREE_SLOT_STUB: u32 = 0x003c_e1a8;
const ALLOC_SLOT: u32 = 0x003c_6620;
#[cfg(test)]
const LIST_INIT: u32 = 0x003c_6278;
#[cfg(test)]
const ADD_SERVICE: u32 = 0x003c_6018;
#[cfg(test)]
const SET_LOW_WATER: u32 = 0x003b_8120;
const RELEASE_CHUNK_CALLBACK: u32 = 0x003b_6ad8;
const CONSUME_CALLBACK: u32 = 0x003b_6b10;
const CLOSE_ALL: u32 = 0x003b_69d8;

/// `int SNDSTRM_SetChannelParam6a(int stream, int param)` (0x3b80e0): the parameter's low
/// halfword goes into the stream record and the parameter to its voice
/// (`SND_SetChannelParam6a`); -8 for an unknown stream, else 0.
pub fn set_channel_param6a(c: &mut Cpu, id: u32, param: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wh(c, stream.wrapping_add(ST_PARAM6A), param as u16);
    crate::snd_chan::call_set_channel_param6a(c, voice, param)?;
    Ok(0)
}

/// `int SNDSTRM_SetLowWater(int stream, int mark)` (0x3b8120): the stream file gets the low-water
/// mark; -8 for an unknown stream, else 0.
pub fn set_low_water(c: &mut Cpu, id: u32, mark: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let file = rw(c, stream.wrapping_add(ST_FILE));
    crate::ealib::call_adapt_set_low_water(c, file, mark)?;
    Ok(0)
}

/// `int SNDSTRM_SetAuxSend(int stream, int bus, int level)` (0x3b8050): the level byte goes into
/// the stream record and to its voice (`SND_SetAuxSend(voice, bus, level)`); -8 for an unknown
/// stream, else 0.
pub fn set_aux_send(c: &mut Cpu, id: u32, bus: u32, level: u32) -> Result<u32, Unwound> {
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        return Ok(ERR_HANDLE);
    }
    let voice = rw(c, stream.wrapping_add(ST_VOICE));
    wb(c, stream.wrapping_add(ST_AUX_SEND), level as u8);
    crate::snd_util::call_set_aux_send(c, voice, bus, level)?;
    Ok(0)
}

/// `int SNDSTRM_CalcRingSize(int frames)` (0x3c65e0): `frames * 32 + 0x9c`.
pub fn calc_ring_size(frames: u32) -> u32 {
    (frames << 5).wrapping_add(0x9c)
}

/// `int SNDSTRM_CalcSlotMemSize(int frames)` (0x3c65f0): the ring size plus the platform's packet
/// overhead (the stub `SNDSTRM_SlotMemStub_ReturnZero`).
pub fn calc_slot_mem_size(c: &mut Cpu, frames: u32) -> Result<u32, Unwound> {
    let ring = call_adapt_calc_ring_size(c, frames)?;
    let overhead = call_adapt_platform_stub_3ce198(c)?;
    Ok(ring.wrapping_add(overhead))
}

/// `int SNDSTRM_AllocSlot(release_fn, frames_fn, user, rec, size)` (0x3c6620): under the sound
/// lock, take the first free entry of the packet player's instance table among the first
/// `streamcount` (the stream count byte), create its platform packet in the record `rec`
/// (`SNDPLATFORM_packetplaycreate`) and fill the record: the ring size ((`size` minus the
/// platform's two memory offsets and 0x9c) / 32, a halfword), the first word of the record
/// area, the callbacks and the client word. Returns the slot, -6 when the platform create
/// failed, -9 when no entry is free.
pub fn alloc_slot(
    c: &mut Cpu,
    release_fn: u32,
    frames_fn: u32,
    user: u32,
    rec: u32,
    size: u32,
) -> Result<u32, Unwound> {
    gcall(c, SND_LOCK, [])?;
    let count = (crate::snd_state::max_streams(c) as u8) as u32;
    let mut slot = 0u32;
    let free = loop {
        if slot >= count {
            break false;
        }
        if rw(c, PPS_INSTANCES.wrapping_add(slot << 2)) == 0 {
            break true;
        }
        slot += 1;
    };
    if !free {
        gcall(c, SND_UNLOCK, [])?;
        return Ok(ERR_NO_SLOT);
    }
    let made = call_adapt_platform_stub_3ce1a0(c)?;
    if (made as i32) < 0 {
        gcall(c, SND_UNLOCK, [])?;
        return Ok(ERR_PLATFORM);
    }
    let start = rec;
    let rec = rec.wrapping_add(call_adapt_platform_stub_3ce198(c)?);
    let size = size.wrapping_sub(call_adapt_platform_stub_3ce198(c)?);
    wh(
        c,
        rec.wrapping_add(SLOT_RING),
        (size.wrapping_sub(0x9c) >> 5) as u16,
    );
    ww(c, rec.wrapping_add(SLOT_START), start);
    ww(c, rec.wrapping_add(SLOT_RELEASE_FN), release_fn);
    ww(c, rec.wrapping_add(SLOT_FRAMES_FN), frames_fn);
    ww(c, rec.wrapping_add(SLOT_USER), user);
    ww(c, rec, u32::MAX);
    ww(c, PPS_INSTANCES.wrapping_add(slot << 2), rec);
    gcall(c, SND_UNLOCK, [])?;
    Ok(slot)
}

/// `int SNDSTRM_FreeSlot(int slot)` (0x3c6da0): destroy the platform packet of the slot
/// (`SNDPLATFORM_packetplaydestroy`) and clear its entry in the instance table. Returns 0.
pub fn free_slot(c: &mut Cpu, slot: u32) -> Result<u32, Unwound> {
    call_adapt_platform_stub_3ce1a8(c)?;
    ww(c, PPS_INSTANCES.wrapping_add(slot << 2), 0);
    Ok(0)
}

/// `SNDSTRM_SlotMemStub_ReturnZero`, `SNDSTRM_AllocSlotStub_ReturnZero` and
/// `SNDSTRM_FreeSlotStub_ReturnZero` (0x3ce198, 0x3ce1a0, 0x3ce1a8): the platform packet
/// player's hooks, which do nothing on this platform. Return 0.
pub fn platform_stub() -> u32 {
    0
}

/// `int SNDSTRMI_create(src, n, maxChunks, buf, size, tapStream, ext)` (0x3b7450,
/// `SNDSTRM_Open`): open a stream in the caller's memory `buf`. The first free slot below the
/// stream count (none: -9) gets the stream record (0x138 bytes, cleared), its `n` request nodes
/// (0x28 bytes, all on the free list) and the packet player's memory (a slot of
/// `SNDSTRM_CalcSlotMemSize(maxChunks)` bytes, created with `SNDSTRM_AllocSlot`: a negative
/// result is returned as it is); then either the caller's stream file `tapStream` is adopted
/// (`ext`; flagged borrowed) or a stream file is created in the rest of the memory
/// (`StreamFile_Create(n + 2, 1, 1, ...)`; failure: the packet slot is freed, -9). The play
/// options (0x18 bytes at `src`) are copied in, the first open stream registers the service
/// callback and the shutdown hook, the record is published in the table, an own stream file
/// gets a third of its buffer size as low-water mark, and the slot is stopped (reset).
/// Returns the slot.
#[allow(clippy::too_many_arguments)]
pub fn open(
    c: &mut Cpu,
    src: u32,
    n: u32,
    max_chunks: u32,
    buf: u32,
    size: u32,
    tap: u32,
    ext: u32,
) -> Result<u32, Unwound> {
    let count = (crate::snd_state::max_streams(c) as u8) as u32;
    let mut slot = 0u32;
    loop {
        if slot >= count {
            return Ok(ERR_NO_SLOT);
        }
        if rw(c, STREAMS.wrapping_add(slot << 2)) == 0 {
            break;
        }
        slot += 1;
    }
    let stream = buf;
    ssx3_game_libc::mem::call_memset(c, stream, 0, STREAM_SIZE)?;
    let requests = stream.wrapping_add(STREAM_SIZE);
    let request_bytes = n.wrapping_mul(0x28);
    let mut mem = requests.wrapping_add(request_bytes);
    let mut left = size.wrapping_sub(STREAM_SIZE).wrapping_sub(request_bytes);
    let ring = call_adapt_calc_slot_mem_size(c, max_chunks)?;
    let packet_mem = mem;
    left = left.wrapping_sub(ring);
    mem = mem.wrapping_add(ring);
    crate::snd_memory::call_list_init(c, stream.wrapping_add(ST_ALLOCATED))?;
    crate::snd_memory::call_list_init(c, stream.wrapping_add(ST_FREE))?;
    if (n as i32) > 0 {
        let mut node = requests;
        for _ in 0..n {
            crate::snd_memory::call_list_push_front(c, stream.wrapping_add(ST_FREE), node)?;
            node = node.wrapping_add(RQ_SIZE);
        }
    }
    let packet_size = call_adapt_calc_slot_mem_size(c, max_chunks)?;
    let packet = gcall_t(
        c,
        ALLOC_SLOT,
        [RELEASE_CHUNK_CALLBACK, CONSUME_CALLBACK, stream, packet_mem],
        [packet_size, 0, 0, 0],
    )?;
    ww(c, stream.wrapping_add(ST_PACKET), packet);
    if (packet as i32) < 0 {
        return Ok(packet);
    }
    if ext != 0 {
        wb(c, stream.wrapping_add(ST_BORROWED), 1);
        ww(c, stream.wrapping_add(ST_FILE), tap);
    } else {
        let file = gcall_t(
            c,
            STREAM_CREATE,
            [n.wrapping_add(2), 1, 1, mem],
            [left, 0, 0, 0],
        )?;
        if file == 0 {
            call_adapt_free_slot(c, packet)?;
            return Ok(ERR_NO_SLOT);
        }
        ww(c, stream.wrapping_add(ST_FILE), file);
        wb(c, stream.wrapping_add(ST_BORROWED), 0);
    }
    ww(c, stream.wrapping_add(ST_LAST_HANDLE), 0);
    ww(c, stream.wrapping_add(ST_VOICE), u32::MAX);
    copy(c, stream.wrapping_add(ST_PO), src, PO_SIZE);
    if call_adapt_count_open(c)? == 0 {
        crate::snd::call_add_service_callback(c, SERVICE)?;
        ww(c, SND_STATE.wrapping_add(STATE_STREAM_RESTORE), CLOSE_ALL);
    }
    ww(c, STREAMS.wrapping_add(slot << 2), stream);
    if ext != 0 {
        ww(c, stream.wrapping_add(ST_NEWSA_PTS), 0);
    } else {
        let file = rw(c, stream.wrapping_add(ST_FILE));
        let buffer = crate::ealib::call_adapt_get_buffer_size(c, file)?;
        call_adapt_set_low_water(c, slot, ((buffer as i32) / 3) as u32)?;
        ww(c, stream.wrapping_add(ST_NEWSA_PTS), 0);
    }
    call_adapt_stop(c, slot)?;
    Ok(slot)
}

/// `void SNDSTRM_create(opts, maxRequests, maxChunks, mem, memSize)` (0x3b7818,
/// `SNDSTRM_Create`): `SNDSTRMI_create(..., tapStream = 0, ext = 0)`; the slot (or the error)
/// comes back in `v0`.
pub fn create(c: &mut Cpu, args: [u32; 5]) -> Result<u32, Unwound> {
    let [a0, a1, a2, a3, t0] = args;
    gcall_t(c, STREAM_OPEN, [a0, a1, a2, a3], [t0, 0, 0, 0])
}

/// `int SNDSTRM_purge(int stream)` (0x3b78f8, `SNDSTRM_Stop`): under the sound lock, stop the
/// stream's packet slot when it has a voice (`SNDSTRM_StopSlot`), clear the voice, cancel the
/// reads of an own stream file, free the new attributes' time-stretch blocks, move every queued
/// request to the free list, clear the parsing request and state and zero both formats and
/// attribute sets. Returns 0, or -8 for an unknown stream.
pub fn stop(c: &mut Cpu, id: u32) -> Result<u32, Unwound> {
    gcall(c, SND_LOCK, [])?;
    let stream = crate::snd_lookup::call_get_stream(c, id)?;
    if stream == 0 {
        gcall(c, SND_UNLOCK, [])?;
        return Ok(ERR_HANDLE);
    }
    if (rw(c, stream.wrapping_add(ST_VOICE)) as i32) >= 0 {
        let packet = rw(c, stream.wrapping_add(ST_PACKET));
        call_adapt_stop_slot(c, packet)?;
    }
    ww(c, stream.wrapping_add(ST_VOICE), u32::MAX);
    if rb(c, stream.wrapping_add(ST_BORROWED)) == 0 {
        let file = rw(c, stream.wrapping_add(ST_FILE));
        crate::ealib::call_adapt_cancel_all(c, file)?;
    }
    if rw(c, stream.wrapping_add(ST_NEWSA_PTS)) != 0
        && rb(c, stream.wrapping_add(ST_NEWSF_CHANNELS)) != 0
    {
        let mut at = stream.wrapping_add(ST_NEWSA_PTS);
        let mut block = rw(c, at);
        let mut done = 0i32;
        loop {
            done += 1;
            at = at.wrapping_add(4);
            crate::snd_memory::call_mem_free(c, block)?;
            if done < rb(c, stream.wrapping_add(ST_NEWSF_CHANNELS)) as i32 {
                block = rw(c, at);
            } else {
                break;
            }
        }
    }
    loop {
        let node = crate::snd_memory::call_list_pop_front(c, stream.wrapping_add(ST_ALLOCATED))?;
        if node == 0 {
            break;
        }
        crate::snd_memory::call_list_push_front(c, stream.wrapping_add(ST_FREE), node)?;
    }
    wb(c, stream.wrapping_add(ST_STATE), 0);
    ww(c, stream.wrapping_add(ST_PARSING), 0);
    ssx3_game_libc::mem::call_memset(c, stream.wrapping_add(ST_CURSF), 0, 4)?;
    ssx3_game_libc::mem::call_memset(c, stream.wrapping_add(ST_NEWSF), 0, 4)?;
    ssx3_game_libc::mem::call_memset(c, stream.wrapping_add(ST_CURSA), 0, ST_SA_SIZE)?;
    ssx3_game_libc::mem::call_memset(c, stream.wrapping_add(ST_NEWSA), 0, ST_SA_SIZE)?;
    gcall(c, SND_UNLOCK, [])?;
    Ok(0)
}

// ---------------------------------------------------------------------------
// The register adapters installed in the override table.

fn adapt_stop_slot_unsupported(c: &mut Cpu) {
    adapt(c, adapt_stop_slot_unsupported_entry)
}

fn adapt_stop_slot_unsupported_entry(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, stop_slot_unsupported());
    Ok(Out::VOID)
}

fn adapt_get_request_status(c: &mut Cpu) {
    let (handle, st) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| get_request_status(c, handle, st).map(Some));
}

fn adapt_get_status(c: &mut Cpu) {
    let (id, out) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| get_status(c, id, out).map(Some));
}

fn adapt_pop_block(c: &mut Cpu) {
    let (id, reader, len, flag) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let v = pop_block(c, id, reader, len, flag);
    set_ret(c, v);
    ret(c);
}

fn adapt_consume_callback(c: &mut Cpu) {
    let (n, stream) = (arg(c, 1), arg(c, 2));
    guest_ret(c, |c| consume_callback(c, n, stream).map(|_| None));
}

fn adapt_service(c: &mut Cpu) {
    guest_ret(c, |c| service(c).map(|_| None));
}

fn adapt_release_bytes(c: &mut Cpu) {
    let (slot, reader, bytes) = (arg(c, 0), arg(c, 1), arg(c, 2));
    release_bytes(c, slot, reader, bytes);
    ret(c);
}

fn adapt_is_prebuffering(c: &mut Cpu) {
    let stream = arg(c, 0);
    guest_ret(c, |c| is_prebuffering(c, stream).map(Some));
}

fn adapt_find_request(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| find_request(c, handle).map(Some));
}

fn adapt_run_callbacks(c: &mut Cpu) {
    guest_ret(c, |c| run_callbacks(c).map(|_| None));
}

fn adapt_parse_data(c: &mut Cpu) {
    let (this, chunk) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| parse_data(c, this, chunk).map(|_| None));
}

fn adapt_set_volume(c: &mut Cpu) {
    let (id, volume) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_volume(c, id, volume).map(Some));
}

fn adapt_get_volume(c: &mut Cpu) {
    let id = arg(c, 0);
    guest_ret(c, |c| get_volume(c, id).map(Some));
}

fn adapt_push_block(c: &mut Cpu) {
    let (slot, block) = (arg(c, 0), arg(c, 1));
    let v = push_block(c, slot, block);
    set_ret(c, v);
    ret(c);
}

fn adapt_get_free_blocks(c: &mut Cpu) {
    adapt(c, adapt_get_free_blocks_entry)
}

fn adapt_get_free_blocks_entry(c: &mut Cpu, a: &Args) -> Done {
    let slot = a.w(0);
    Ok(Out::word(get_free_blocks(c, slot)))
}

fn adapt_get_buffered_bytes(c: &mut Cpu) {
    adapt(c, adapt_get_buffered_bytes_entry)
}

fn adapt_get_buffered_bytes_entry(c: &mut Cpu, a: &Args) -> Done {
    let slot = a.w(0);
    Ok(Out::word(get_buffered_bytes(c, slot)))
}

fn adapt_handle_chunk(c: &mut Cpu) {
    let (slot, chunk) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| handle_chunk(c, slot, chunk).map(Some));
}

fn adapt_release_chunk_callback(c: &mut Cpu) {
    let data = arg(c, 0);
    guest_ret(c, |c| release_chunk_callback(c, data).map(|_| None));
}

fn adapt_queue_request(c: &mut Cpu) {
    let (id, hold, a2, a3, mode) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    guest_ret(c, |c| queue_request(c, id, hold, a2, a3, mode).map(Some));
}

fn adapt_calc_data_rate(c: &mut Cpu) {
    adapt(c, adapt_calc_data_rate_entry)
}

fn adapt_calc_data_rate_entry(c: &mut Cpu, a: &Args) -> Done {
    let h = a.w(0);
    Ok(Out::word(calc_data_rate(c, h)))
}

fn adapt_retire_request(c: &mut Cpu) {
    let handle = arg(c, 0);
    guest_ret(c, |c| retire_request(c, handle).map(|_| None));
}

fn adapt_set_pan(c: &mut Cpu) {
    let (id, left, right) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| set_pan(c, id, left, right).map(Some));
}

fn adapt_set_prebuffer(c: &mut Cpu) {
    let (handle, hold) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_prebuffer(c, handle, hold).map(Some));
}

fn adapt_set_pitch(c: &mut Cpu) {
    let (id, pitch) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_pitch(c, id, pitch).map(Some));
}

fn adapt_stop_slot(c: &mut Cpu) {
    let slot = arg(c, 0);
    guest_ret(c, |c| stop_slot(c, slot).map(Some));
}

fn adapt_start_playback(c: &mut Cpu) {
    let stream = arg(c, 0);
    guest_ret(c, |c| start_playback(c, stream).map(Some));
}

fn adapt_find_by_channel(c: &mut Cpu) {
    let key = arg(c, 0);
    guest_ret(c, |c| find_by_channel(c, key).map(Some));
}

fn adapt_fade_volume(c: &mut Cpu) {
    let (id, time, volume) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| fade_volume(c, id, time, volume).map(Some));
}

fn adapt_set_lowpass(c: &mut Cpu) {
    let (id, cutoff) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_lowpass(c, id, cutoff).map(Some));
}

fn adapt_queue_file(c: &mut Cpu) {
    let (id, hold, request) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| queue_file(c, id, hold, request).map(Some));
}

fn adapt_queue_file_offset(c: &mut Cpu) {
    let (id, hold, buffer, offset) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| {
        queue_file_offset(c, id, hold, buffer, offset).map(Some)
    });
}

fn adapt_open_ex(c: &mut Cpu) {
    let args = [
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    ];
    guest_ret(c, |c| open_ex(c, args).map(Some));
}

fn adapt_set_fx_enable(c: &mut Cpu) {
    let (id, level) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_fx_enable(c, id, level).map(Some));
}

fn adapt_close_all(c: &mut Cpu) {
    guest_ret(c, |c| close_all(c).map(Some));
}

fn adapt_count_open(c: &mut Cpu) {
    adapt(c, adapt_count_open_entry)
}

fn adapt_count_open_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(count_open(c)))
}

fn adapt_close(c: &mut Cpu) {
    let id = arg(c, 0);
    guest_ret(c, |c| close(c, id).map(Some));
}

fn adapt_calc_mem_size(c: &mut Cpu) {
    let (requests, chunks) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| calc_mem_size(c, requests, chunks).map(Some));
}

fn adapt_calc_mem_size_ex(c: &mut Cpu) {
    let (requests, chunks) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| calc_mem_size_ex(c, requests, chunks).map(Some));
}

fn adapt_parse_header(c: &mut Cpu) {
    let (slot, chunk) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| parse_header(c, slot, chunk).map(Some));
}

fn adapt_start_channel(c: &mut Cpu) {
    let (id, format, attr, opts) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    guest_ret(c, |c| start_channel(c, id, format, attr, opts).map(Some));
}

fn adapt_set_channel_param6a(c: &mut Cpu) {
    let (id, param) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_channel_param6a(c, id, param).map(Some));
}

fn adapt_set_low_water(c: &mut Cpu) {
    let (id, mark) = (arg(c, 0), arg(c, 1));
    guest_ret(c, |c| set_low_water(c, id, mark).map(Some));
}

fn adapt_set_aux_send(c: &mut Cpu) {
    let (id, bus, level) = (arg(c, 0), arg(c, 1), arg(c, 2));
    guest_ret(c, |c| set_aux_send(c, id, bus, level).map(Some));
}

fn adapt_calc_ring_size(c: &mut Cpu) {
    adapt(c, adapt_calc_ring_size_entry)
}

fn adapt_calc_ring_size_entry(c: &mut Cpu, a: &Args) -> Done {
    let v = calc_ring_size(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn adapt_calc_slot_mem_size(c: &mut Cpu) {
    let frames = arg(c, 0);
    guest_ret(c, |c| calc_slot_mem_size(c, frames).map(Some));
}

fn adapt_alloc_slot(c: &mut Cpu) {
    let (a, b, u, rec, size) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    guest_ret(c, |c| alloc_slot(c, a, b, u, rec, size).map(Some));
}

fn adapt_free_slot(c: &mut Cpu) {
    let slot = arg(c, 0);
    guest_ret(c, |c| free_slot(c, slot).map(Some));
}

fn adapt_platform_stub(c: &mut Cpu) {
    adapt(c, adapt_platform_stub_entry)
}

fn adapt_platform_stub_entry(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, platform_stub());
    Ok(Out::VOID)
}

fn adapt_open(c: &mut Cpu) {
    let a = [
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    ];
    guest_ret(c, |c| {
        open(c, a[0], a[1], a[2], a[3], a[4], a[5], a[6]).map(Some)
    });
}

fn adapt_create(c: &mut Cpu) {
    let a = [arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4)];
    guest_ret(c, |c| create(c, a).map(Some));
}

fn adapt_stop(c: &mut Cpu) {
    let id = arg(c, 0);
    guest_ret(c, |c| stop(c, id).map(Some));
}

#[cfg(test)]
mod status_value_tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, Map};

    const BASE: u32 = DATA + 0xf_0000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5356_3133;
    const SUITE: u32 = BASE + 4;
    const CASE: u32 = BASE + 8;
    const OUTPUT: u32 = BASE + 12;
    const CALLS: u32 = BASE + 16;
    const MUL_COUNT: u32 = BASE + 20;
    const DIV_COUNT: u32 = BASE + 24;
    const RESULT: u32 = BASE + 28;
    const STM: u32 = BASE + 0x1000;
    const REQ: u32 = BASE + 0x2000;
    const OUT: u32 = BASE + 0x3000;
    const ID: u32 = 7;
    const HANDLE: u32 = 0x1207;
    const CHANGED_HANDLE: u32 = 0x3407;
    const FILE: u32 = 0x2468;
    const PACKET: u32 = 9;
    const STREAM_VALUES: u32 = 0;
    const REQUEST_VALUES: u32 = 1;
    const STREAM_ALIASES: u32 = 2;
    const REQUEST_ALIASES: u32 = 3;

    fn expect_words(c: &mut Cpu, out: u32, words: &[u32]) {
        for (i, word) in words.iter().enumerate() {
            assert_eq!(c.bus.read32(out + 4 * i as u32), *word, "word {i}");
        }
    }

    fn count(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    fn external<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let ra = c.g[RA][0] as u32;
        let suite = c.bus.read32(SUITE);
        let case = c.bus.read32(CASE);
        let out = c.bus.read32(OUTPUT);
        count(c, CALLS);
        fakes::fake(c, A, ra);
        let value = match A {
            GET_STREAM => {
                assert_eq!(a0 as u32, ID);
                if suite == STREAM_ALIASES || suite == REQUEST_ALIASES {
                    let n = if suite == STREAM_ALIASES { 3 } else { 4 };
                    expect_words(c, out, &[0; 4][..n]);
                }
                if (suite == STREAM_VALUES && case == 0) || (suite == REQUEST_VALUES && case == 1) {
                    0
                } else {
                    STM as u64
                }
            }
            FIND_REQUEST => {
                let expected = if suite == STREAM_ALIASES && case == 0 {
                    CHANGED_HANDLE
                } else {
                    HANDLE
                };
                assert_eq!(a0 as u32, expected);
                if suite == REQUEST_VALUES && case == 2 {
                    0
                } else {
                    REQ as u64
                }
            }
            GET_BUFFERED_BYTES => {
                let packet = if suite == STREAM_ALIASES && case == 0 {
                    0
                } else {
                    PACKET
                };
                assert_eq!(a0 as u32, packet);
                if suite == STREAM_ALIASES {
                    expect_words(c, out, &[2, HANDLE, 0]);
                    c.bus.write32(out + 4, CHANGED_HANDLE);
                    c.bus.write16(STM + ST_CURSF, 4000);
                }
                if (suite == STREAM_VALUES && case == 3) || (suite == STREAM_ALIASES && case == 1) {
                    6000
                } else if suite == STREAM_VALUES && case == 7 {
                    7
                } else {
                    0
                }
            }
            STREAM_GET_CHANNEL_BYTES => {
                let file = if suite == STREAM_ALIASES && case == 0 {
                    2
                } else {
                    FILE
                };
                assert_eq!(a0 as u32, file);
                if suite == STREAM_ALIASES {
                    expect_words(c, out, &[2, CHANGED_HANDLE, 0]);
                    c.bus.write32(REQ + RQ_RATE, 20_000);
                }
                if case == 6 {
                    (BYTES_CAP + 7) as u64
                } else {
                    30_000
                }
            }
            UMUL32X32 => {
                let n = count(c, MUL_COUNT);
                assert_eq!(a1, 1000);
                if suite == REQUEST_ALIASES && case == 2 {
                    if n == 0 {
                        expect_words(c, out, &[2, 0, 0, 0]);
                        assert_eq!(a0 as u32, 2000);
                    } else {
                        expect_words(c, out, &[77, 250, 0, 0]);
                        assert_eq!(a0 as u32, 12_000);
                        c.bus.write32(REQ + RQ_OUTSTANDING, 3000);
                    }
                }
                (a0 as u32 as u64) * (a1 as u32 as u64)
            }
            UDIV64BY32 => {
                let n = count(c, DIV_COUNT);
                if suite == REQUEST_ALIASES && case == 2 {
                    if n == 0 {
                        c.bus.write32(REQ + RQ_TOTAL, 16_000);
                        c.bus.write32(REQ + RQ_CURRENT, 4000);
                        c.bus.write32(out, 77);
                        c.bus.write32(out + 4, 999);
                    } else {
                        c.bus.write32(out + 4, 777);
                        c.bus.write32(out + 12, 999);
                    }
                }
                assert_ne!(a1, 0);
                sx((a0 / a1) as u32)
            }
            _ => unreachable!(),
        };
        c.g[V0][0] = value;
    }

    fn hook_all() {
        macro_rules! hook {
            ($addr:literal, $shard:ident, $slot:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    external::<$addr>,
                );
            };
        }
        hook!(0x003b_6a38, s13, OVERRIDE_003B6A38);
        hook!(0x003b_7a70, s13, OVERRIDE_003B7A70);
        hook!(0x003c_6c98, s13, OVERRIDE_003C6C98);
        hook!(0x003e_14c8, s14, OVERRIDE_003E14C8);
        hook!(0x003c_6380, s13, OVERRIDE_003C6380);
        hook!(0x003c_64a8, s13, OVERRIDE_003C64A8);
    }

    fn setup(c: &mut Cpu, case: u32, suite: u32) {
        let request = suite == REQUEST_VALUES || suite == REQUEST_ALIASES;
        let entry = if request { 0x003b_7c40 } else { 0x003b_7b48 };
        fakes::machine(c, case, MAGIC as u64, 0);
        hook_all();
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SUITE, suite);
        c.bus.write32(CASE, case);
        c.bus.write32(CALLS, 0);
        c.bus.write32(MUL_COUNT, 0);
        c.bus.write32(DIV_COUNT, 0);
        c.bus.write32(STM + ST_FILE, FILE);
        c.bus.write32(STM + ST_PACKET, PACKET);
        c.bus.write32(
            STM + ST_ALLOCATED,
            if suite == REQUEST_VALUES && case == 5 {
                REQ + 0x40
            } else {
                REQ
            },
        );
        c.bus.write32(
            STM + ST_ALLOCATED_ITEMS,
            if suite == STREAM_VALUES && case == 1 {
                0
            } else {
                2
            },
        );
        c.bus.write16(
            STM + ST_CURSF,
            if suite == STREAM_VALUES && case == 2 {
                0
            } else {
                8000
            },
        );
        c.bus.write16(STM + ST_NEWSF, 16_000);
        c.bus.write32(REQ + RQ_HANDLE, HANDLE);
        c.bus.write32(
            REQ + RQ_RATE,
            if suite == STREAM_VALUES && case == 4 {
                0
            } else {
                40_000
            },
        );
        c.bus.write32(REQ + RQ_CURRENT, 2000);
        c.bus.write32(REQ + RQ_TOTAL, 8000);
        c.bus.write32(REQ + RQ_OUTSTANDING, 1000);
        c.bus.write8(
            REQ + RQ_CONTINUATION,
            u8::from(suite != REQUEST_VALUES || case != 3),
        );
        let out = match (suite, case) {
            (STREAM_ALIASES, 0) => STM,
            (STREAM_ALIASES, 2) => STM + ST_ALLOCATED,
            (REQUEST_ALIASES, 0) => STM + ST_CURSF,
            (REQUEST_ALIASES, 1) => REQ + RQ_CURRENT,
            _ => OUT,
        };
        c.bus.write32(OUTPUT, out);
        for i in 0..if request { 4 } else { 3 } {
            c.bus.write32(out + 4 * i, 0xa5a5_5a5a);
        }
        c.g[A0][0] = sx(if request {
            if suite == REQUEST_VALUES && case == 0 {
                0xffff_ffff
            } else {
                HANDLE
            }
        } else {
            ID
        });
        c.g[A1][0] = out as u64;
        c.pc = entry;
    }

    fn check_stream(c: &mut Cpu, code: u32) {
        let suite = c.bus.read32(SUITE);
        let case = c.bus.read32(CASE);
        let (expected, calls) = if suite == STREAM_ALIASES {
            match case {
                0 => ([2, CHANGED_HANDLE, 1500], 4),
                1 => ([2, CHANGED_HANDLE, 1500], 2),
                2 => ([0, 0, 0], 1),
                _ => unreachable!(),
            }
        } else {
            match case {
                0 | 1 => ([0, 0, 0], 1),
                2 => ([2, HANDLE, 0], 1),
                3 => ([2, HANDLE, 750], 2),
                4 => ([2, HANDLE, 0], 3),
                5 | 7 => ([2, HANDLE, 750], 4),
                6 => ([2, HANDLE, 100_000], 4),
                _ => unreachable!(),
            }
        };
        let out = c.bus.read32(OUTPUT);
        expect_words(c, out, &expected);
        assert_eq!(c.bus.read32(CALLS), calls);
        assert_eq!(
            code,
            if suite == STREAM_VALUES && case == 0 {
                ERR_HANDLE
            } else {
                0
            }
        );
        c.bus.write32(RESULT, code);
    }

    fn check_request(c: &mut Cpu, code: u32) {
        let suite = c.bus.read32(SUITE);
        let case = c.bus.read32(CASE);
        let (expected, calls) = if suite == REQUEST_ALIASES {
            match case {
                0 => ([2, 1_000_000, 3_000_000, 500_000], 6),
                1 => {
                    let remaining = (u64::from(u32::MAX - 1) * 1000 / 8000) as u32;
                    ([2, 0, remaining, remaining.wrapping_mul(1000) / 8000], 6)
                }
                2 => ([77, 777, 1500, 375], 6),
                _ => unreachable!(),
            }
        } else {
            match case {
                0 => ([0, 0, 0, 0], 0),
                1 => ([0, 0, 0, 0], 1),
                2 => ([3, 0, 0, 0], 2),
                3 => ([0, 0, 0, 0], 2),
                4 => ([2, 250, 750, 125], 6),
                5 => ([1, 125, 375, 62], 6),
                _ => unreachable!(),
            }
        };
        let out = c.bus.read32(OUTPUT);
        expect_words(c, out, &expected);
        assert_eq!(c.bus.read32(CALLS), calls);
        assert_eq!(
            code,
            if suite == REQUEST_VALUES && case <= 1 {
                ERR_HANDLE
            } else {
                0
            }
        );
        c.bus.write32(RESULT, code);
    }

    #[test]
    fn stream_status_value_matches_pointer() {
        fn owned(c: &mut Cpu) {
            let status = get_status_value(c, ID).unwrap();
            for (i, word) in [status.state, status.request_handle, status.buffered_ms]
                .into_iter()
                .enumerate()
            {
                c.bus.write32(OUT + 4 * i as u32, word);
            }
            check_stream(c, status.code);
        }
        // Missing/empty stream, zero rate, buffered frames, no data rate, file bytes below/above
        // the cap, and nonzero frames whose milliseconds truncate to zero.
        fakes::boundary(owned, 8, &|c, case| {
            fakes::may_not_return();
            setup(c, case, STREAM_VALUES)
        });
    }

    #[test]
    fn request_status_value_matches_pointer() {
        fn owned(c: &mut Cpu) {
            let handle = arg(c, 0);
            let status = get_request_status_value(c, handle).unwrap();
            for (i, word) in [
                status.state,
                status.position_ms,
                status.remaining_ms,
                status.outstanding_ms,
            ]
            .into_iter()
            .enumerate()
            {
                c.bus.write32(OUT + 4 * i as u32, word);
            }
            check_request(c, status.code);
        }
        // Negative handle, missing stream/request, inactive request, and current/queued rates.
        fakes::boundary(owned, 6, &|c, case| {
            fakes::may_not_return();
            setup(c, case, REQUEST_VALUES)
        });
    }

    fn keep(_: &mut Cpu, _: &[u64; 7]) -> Map {
        Map::Keep
    }

    #[test]
    fn stream_status_pointer_keeps_output_alias_timing() {
        fn pointer(c: &mut Cpu) {
            adapt_get_status(c);
            let code = c.g[V0][0] as u32;
            check_stream(c, code);
        }
        // Output aliases file/voice/packet or the allocated-list fields. The buffered callback
        // changes out[1] and the sample rate; the byte callback changes the divisor.
        fakes::boundary_mapped(
            pointer,
            3,
            &|c, case| setup(c, case, STREAM_ALIASES),
            keep,
            &[],
        );
    }

    #[test]
    fn request_status_pointer_keeps_output_alias_timing() {
        fn pointer(c: &mut Cpu) {
            adapt_get_request_status(c);
            let code = c.g[V0][0] as u32;
            check_request(c, code);
        }
        // Output aliases the sample rate or request counters. Arithmetic callbacks change
        // request counters and earlier output words before the producer's next read/store.
        fakes::boundary_mapped(
            pointer,
            3,
            &|c, case| setup(c, case, REQUEST_ALIASES),
            keep,
            &[],
        );
    }
}

// ---------------------------------------------------------------------------
// Tests: the typed bodies against the generated ones (the boundary oracle). Every callee is
// faked behind a gate word (the fake logs its call, answers from a per-callee script or the
// oracle's call-index hash); the fixtures build the stream records, requests and packet player
// instances in the test data area and at the fixed driver addresses. Not tested: a callee that
// unwinds (the machine's unwind index is 0 here).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, fill};

    const GATE: u32 = DATA + 0xd_e000;
    const MAGIC: u32 = 0x5354_524d;
    /// The result word `keep_result` stores.
    const RESULT: u32 = GATE + 4;
    const SCRIPTS: u32 = GATE + 0x100;

    const CALLEES: [u32; 27] = [
        GET_STREAM,
        FIND_REQUEST,
        RETIRE_REQUEST,
        START_PLAYBACK,
        PARSE_HEADER,
        PARSE_DATA,
        HANDLE_CHUNK,
        IS_PREBUFFERING,
        SND_LOCK,
        SND_UNLOCK,
        SND_SET_VOLUME,
        SND_GET_VOLUME,
        UMUL32X32,
        UDIV64BY32,
        LIST_PUSH_BACK,
        LIST_POP_FRONT,
        PUSH_BLOCK,
        GET_FREE_BLOCKS,
        GET_BUFFERED_BYTES,
        STOP_SLOT,
        STREAM_QUEUE_RANGE,
        STREAM_QUEUE_FILE,
        STREAM_GET_CHUNK,
        STREAM_RELEASE_CHUNK,
        STREAM_GET_CHANNEL_BYTES,
        STREAM_GET_READ_STATE,
        MEMSET,
    ];

    fn script_slot(addr: u32) -> u32 {
        CALLEES.iter().position(|a| *a == addr).unwrap() as u32
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        assert!(vals.len() <= 14);
        let base = SCRIPTS + script_slot(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    fn fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        let base = SCRIPTS + script_slot(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
        if addr == RETIRE_REQUEST {
            // The retired request leaves the stream's list (the fixture's stream is `STM`).
            let head = c.bus.read32(STM + ST_ALLOCATED);
            let next = c.bus.read32(head + RQ_NEXT);
            c.bus.write32(STM + ST_ALLOCATED, next);
        }
    }

    fn gated<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_call(c, A)
    }

    macro_rules! hook_all {
        ($(($addr:literal, $shard:ident, $slot:ident)),* $(,)?) => {
            fn hook_all() {
                $( fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    gated::<$addr>); )*
            }
        };
    }

    hook_all! {
        (0x003b_6a38, s13, OVERRIDE_003B6A38),
        (0x003b_7a70, s13, OVERRIDE_003B7A70),
        (0x003b_6a70, s13, OVERRIDE_003B6A70),
        (0x003b_68b8, s13, OVERRIDE_003B68B8),
        (0x003b_6bd0, s13, OVERRIDE_003B6BD0),
        (0x003b_6ea8, s13, OVERRIDE_003B6EA8),
        (0x003b_7080, s13, OVERRIDE_003B7080),
        (0x003b_70f8, s13, OVERRIDE_003B70F8),
        (0x003b_58a0, s13, OVERRIDE_003B58A0),
        (0x003b_58d8, s13, OVERRIDE_003B58D8),
        (0x003b_85f0, s13, OVERRIDE_003B85F0),
        (0x003b_86c0, s13, OVERRIDE_003B86C0),
        (0x003c_6380, s13, OVERRIDE_003C6380),
        (0x003c_64a8, s13, OVERRIDE_003C64A8),
        (0x003c_62b8, s13, OVERRIDE_003C62B8),
        (0x003c_62e8, s13, OVERRIDE_003C62E8),
        (0x003c_6ab8, s13, OVERRIDE_003C6AB8),
        (0x003c_6c28, s13, OVERRIDE_003C6C28),
        (0x003c_6c98, s13, OVERRIDE_003C6C98),
        (0x003c_6ce8, s13, OVERRIDE_003C6CE8),
        (0x003e_0c88, s14, OVERRIDE_003E0C88),
        (0x003e_0d80, s14, OVERRIDE_003E0D80),
        (0x003e_12e0, s14, OVERRIDE_003E12E0),
        (0x003e_13e8, s14, OVERRIDE_003E13E8),
        (0x003e_14c8, s14, OVERRIDE_003E14C8),
        (0x003e_14f8, s14, OVERRIDE_003E14F8),
        (0x0041_6210, s15, OVERRIDE_00416210),
    }

    /// Every call of the old body is compared as it is.
    fn map(_: &mut Cpu, _: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// The result in `v0` goes to RAM, so the oracle compares it.
    fn keep_result(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// One test: the typed adapter against the generated body; `$ret` says whether the function
    /// returns a value to compare.
    macro_rules! typed_test {
        ($test:ident, $old:path, $typed:ident, $seeds:expr, $ret:expr, $setup:expr) => {
            #[test]
            fn $test() {
                fn typed(c: &mut Cpu) {
                    $typed(c);
                    if $ret {
                        keep_result(c);
                    }
                }
                fakes::boundary_mapped(typed, $seeds, &$setup, map, &[]);
            }
        };
    }

    /// A test machine with the fakes hooked and open, no scripts.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, entry as u64, 0);
        hook_all();
        c.bus.write32(GATE, MAGIC);
        for slot in 0..CALLEES.len() as u32 {
            c.bus.write32(SCRIPTS + slot * 0x40, 0);
        }
        c.pc = entry;
        r
    }

    fn put(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    /// The stream record the fixtures use, request nodes, chunk, output words, buffers.
    const STM: u32 = DATA + 0x1000;
    const REQ: u32 = DATA + 0x2000;
    const CHK: u32 = DATA + 0x3000;
    const OUT: u32 = DATA + 0x4000;
    const BUF: u32 = DATA + 0x5000;

    fn pick(r: &mut Rng, vals: &[u32]) -> u32 {
        vals[(r.next_u32() as usize) % vals.len()]
    }

    /// A stream record with random contents; request nodes chained REQ, REQ+0x40, ...
    fn stream(c: &mut Cpu, r: &mut Rng, at: u32) {
        fill(c, r, at, 0x50);
        for k in 0..4u32 {
            let q = REQ + 0x40 * k;
            fill(c, r, q, 0x10);
            put(c, q + RQ_NEXT, if k == 3 { 0 } else { q + 0x40 });
        }
    }

    // SNDSTRM_StopSlotUnsupported: a constant.
    typed_test!(
        stop_slot_unsupported_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_stop_slot_unsupported,
        2,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003c_6ce0);
        }
    );

    // SNDSTRM_CalcDataRate: each codec (5, 10, 4, 22, 8, 16, 23, unknown ones), few and many
    // channels (the products wrap at 32 bits for the large ones), any rate.
    typed_test!(
        calc_data_rate_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_calc_data_rate,
        120,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_6948);
            let codec = [5u8, 10, 4, 22, 8, 16, 23, 0, 99, 3][(seed % 10) as usize];
            let channels = if seed % 3 == 0 {
                r.next_u32() as u8
            } else {
                (r.next_u32() % 9) as u8
            };
            put16(c, BUF, r.next_u32() as u16);
            put8(c, BUF + 2, channels);
            put8(c, BUF + 3, codec);
            c.g[A0][0] = BUF as u64;
        }
    );

    // SNDSTRM_GetBufferedBytes: two random counts (the sum wraps).
    typed_test!(
        get_buffered_bytes_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_buffered_bytes,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_6c98);
            let slot = seed % 5;
            put(c, PPS_INSTANCES + 4 * slot, BUF);
            put(c, BUF + PQ_BYTES_A, r.next_u32());
            put(c, BUF + PQ_BYTES_B, r.next_u32());
            c.g[A0][0] = slot as u64;
        }
    );

    // SNDSTRM_GetFreeBlocks: no channels, one to four channels with pending counts below, at
    // and above the largest (negative counts too); ring sizes small and large.
    typed_test!(
        get_free_blocks_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_free_blocks,
        120,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_6c28);
            let slot = seed % 4;
            put(c, PPS_INSTANCES + 4 * slot, BUF);
            let channels = if seed % 10 == 0 {
                0
            } else {
                1 + r.next_u32() % 4
            };
            put8(c, BUF + PQ_CHANNELS, channels as u8);
            put16(
                c,
                BUF + PQ_SIZE,
                [4u16, 8, 0x40, 0x8004][(r.next_u32() % 4) as usize],
            );
            for i in 0..4 {
                let v = (r.next_u32() % 12) as i32 - 3;
                put16(c, BUF + PQ_CNT + 2 * i, v as i16 as u16);
            }
            c.g[A0][0] = slot as u64;
        }
    );

    // SNDSTRM_PushBlock: a full ring (a channel's pending count at the last entry), room with
    // one to four channels, a block flag set or clear, the submit index wrapping at the ring
    // size, a random sequence.
    typed_test!(
        push_block_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_push_block,
        160,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_6ab8);
            let slot = seed % 4;
            put(c, PPS_INSTANCES + 4 * slot, BUF);
            fill(c, &mut r, BUF, 0x100);
            let channels = if seed % 11 == 0 {
                0
            } else {
                1 + r.next_u32() % 4
            };
            let ring = 4 + r.next_u32() % 3;
            put8(c, BUF + PQ_CHANNELS, channels as u8);
            put16(c, BUF + PQ_SIZE, ring as u16);
            let full = seed % 5 == 0;
            for i in 0..4 {
                let v = if full && i == seed / 5 % 4 {
                    ring - 1 + r.next_u32() % 2
                } else {
                    r.next_u32() % (ring - 1)
                };
                put16(c, BUF + PQ_CNT + 2 * i, v as u16);
            }
            put16(c, BUF + PQ_SUBMIT, (r.next_u32() % ring) as u16);
            let sequence = if seed % 9 == 0 {
                r.next_u32()
            } else {
                r.next_u32() % 100
            };
            put(c, BUF + PQ_SEQUENCE, sequence);
            let flag = if seed % 2 == 0 { 0x8000_0000 } else { 0 };
            put(c, CHK + 4, flag | (r.next_u32() & 0x7fff_ffff));
            fill(c, &mut r, CHK + 8, 8);
            c.g[A0][0] = slot as u64;
            c.g[A1][0] = CHK as u64;
        }
    );

    // SNDSTRM_PopBlock: one to three readers; every reader past the release mark or not;
    // a release event posted or not; a reader with nothing pending; the read mark advanced or
    // not (a reader behind it ends the scan early); the read index wrapping; a value of 0
    // (answered -1); a block flag set or clear.
    typed_test!(
        pop_block_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_pop_block,
        400,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_6de0);
            let id = seed % 5;
            put(c, PPS_INSTANCES + 4 * id, BUF);
            put(c, PPS, r.next_u32() % 4);
            let readers = 1 + r.next_u32() % 3;
            let ring = 2 + r.next_u32() % 3;
            fill(c, &mut r, BUF, 0x100);
            put8(c, BUF + PQ_CHANNELS, readers as u8);
            put16(c, BUF + PQ_SIZE, ring as u16);
            let wr = r.next_u32() % 4;
            let rd = r.next_u32() % 4;
            put(c, BUF + PQ_WR, wr);
            put(c, BUF + PQ_RD, rd);
            for i in 0..3 {
                put(c, BUF + PQ_POS + 4 * i, wr + r.next_u32() % 3);
                put16(c, BUF + PQ_RIDX + 2 * i, (r.next_u32() % ring) as u16);
                put16(c, BUF + PQ_CNT + 2 * i, (r.next_u32() % 3) as u16);
            }
            put16(c, BUF + PQ_WIDX, (r.next_u32() % ring) as u16);
            put(c, BUF + PQ_RELEASE_FN, (r.next_u32() % 2) * 0x1234);
            put(c, BUF + PQ_BYTES_A, r.next_u32() % 5000);
            put(c, BUF + PQ_BYTES_B, r.next_u32() % 5000);
            // Some ring entries with a zero value for reader 0..2, the flag bit set or clear.
            for k in 0..ring {
                for i in 0..3 {
                    if r.next_u32() % 4 == 0 {
                        put(c, BUF + PQ_ENTRIES + 0x20 * k + 8 + 4 * i, 0);
                    }
                }
                let flag = if r.next_u32() % 2 == 0 {
                    0x8000_0000
                } else {
                    0
                };
                put(
                    c,
                    BUF + PQ_ENTRIES + 0x20 * k + 4,
                    flag | r.next_u32() % 900,
                );
            }
            c.g[A0][0] = id as u64;
            c.g[A1][0] = (r.next_u32() % readers) as u64;
            c.g[A2][0] = OUT as u64;
            c.g[A3][0] = (OUT + 4) as u64;
        }
    );

    // SNDSTRM_ReleaseBytes: the reader is the master channel (0, 1, -1) or not, a frames
    // callback set or not, any event count.
    typed_test!(
        release_bytes_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_release_bytes,
        96,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_7010);
            let slot = seed % 4;
            let q = BUF + 0x100 * slot;
            put(c, PPS_INSTANCES + 4 * slot, q);
            let master = [0u8, 1, 0xff][(r.next_u32() % 3) as usize];
            put8(c, q + PQ_MASTER, master);
            put(c, q + PQ_BYTES_B, r.next_u32() % 10_000);
            put(c, q + PQ_FRAMES_FN, (r.next_u32() % 2) * 0x55);
            put(c, PPS, r.next_u32() % 4);
            let reader = [0i32, 1, -1, 2][(r.next_u32() % 4) as usize];
            c.g[A0][0] = slot as u64;
            c.g[A1][0] = reader as i64 as u64;
            c.g[A2][0] = (r.next_u32() % 500) as u64;
        }
    );

    // SNDSTRM_ReleaseChunkCallback: any stream number below three.
    typed_test!(
        release_chunk_callback_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_release_chunk_callback,
        12,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_6ad8);
            let index = seed % 3;
            put(c, BUF + 0x100 - 4, CHK);
            put8(c, CHK, index as u8);
            for k in 0..3 {
                put(c, STREAMS + 4 * k, STM + 0x40 * k);
                put(c, STM + 0x40 * k + ST_FILE, r.next_u32());
            }
            c.g[A0][0] = (BUF + 0x100) as u64;
        }
    );

    // SNDSTRM_HandleChunk: a data chunk, a header chunk, any other tag; slots 0 to 3.
    typed_test!(
        handle_chunk_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_handle_chunk,
        48,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_7080);
            let slot = seed % 4;
            for k in 0..4 {
                put(c, STREAMS + 4 * k, STM + 0x40 * k);
                put(c, STM + 0x40 * k + ST_FILE, r.next_u32());
            }
            let tag = [TAG_DATA, TAG_HEADER, 0x1234_5678][(seed / 4 % 3) as usize];
            put(c, CHK, tag);
            c.g[A0][0] = slot as u64;
            c.g[A1][0] = CHK as u64;
        }
    );

    // SNDSTRM_SetVolume: an unknown stream, a known one with any volume (the byte is stored,
    // the whole value passed on).
    typed_test!(
        set_volume_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_volume,
        32,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_7e70);
            fill(c, &mut r, STM, 0x80);
            script(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            c.g[A0][0] = (seed % 7) as u64;
            c.g[A1][0] = if seed % 3 == 0 {
                r.next_u32() as u64
            } else {
                (r.next_u32() % 128) as u64
            };
        }
    );

    // SNDSTRM_GetVolume: an unknown stream, a playing sound (volume >= 0), a stopped one
    // (negative: the stored signed byte).
    typed_test!(
        get_volume_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_volume,
        48,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_7f18);
            fill(c, &mut r, STM, 0x80);
            script(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            let playing = if seed % 2 == 0 { 0x40 } else { -3i32 as u32 };
            script(c, SND_GET_VOLUME, &[playing]);
            put8(
                c,
                STM + ST_VOLUME,
                [0x7fu8, 0x80, 0x10, 0xff][(r.next_u32() % 4) as usize],
            );
            c.g[A0][0] = (seed % 9) as u64;
        }
    );

    // SNDSTRM_FindRequest: a negative handle, no stream, a request found at each position of
    // the list or not found.
    typed_test!(
        find_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_find_request,
        80,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_7a70);
            stream(c, &mut r, STM);
            for k in 0..4u32 {
                put(c, REQ + 0x40 * k + RQ_HANDLE, 0x100 * (k + 1) | 3);
            }
            put(c, STM + ST_ALLOCATED, if seed % 13 == 0 { 0 } else { REQ });
            script(c, GET_STREAM, &[if seed % 7 == 0 { 0 } else { STM }]);
            let handle: u32 = match seed % 10 {
                0 => 0x8000_0003,
                9 => 0x1234_5603,
                k => 0x100 * (k % 5) | 3,
            };
            c.g[A0][0] = handle as i32 as i64 as u64;
        }
    );

    // SNDSTRM_RunCallbacks: no events, one to four events of the frames kind (0) and the
    // release kind (1 and others), different instances.
    typed_test!(
        run_callbacks_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_run_callbacks,
        60,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_7080);
            let count = if seed % 6 == 0 {
                0
            } else {
                1 + r.next_u32() % 4
            };
            put(c, PPS, count);
            for k in 0..3u32 {
                let q = BUF + 0x80 * k;
                put(c, PPS_INSTANCES + 4 * k, q);
                put(c, q + PQ_RELEASE_FN, fakes::FAKE + 0x20 * k);
                put(c, q + PQ_FRAMES_FN, fakes::FAKE + 0x20 * k + 0x10);
                put(c, q + PQ_USER, r.next_u32());
            }
            for i in 0..4u32 {
                let ev = PPS_EVENTS + 8 * i;
                put16(c, ev, [0u16, 1, 5][(r.next_u32() % 3) as usize]);
                put16(c, ev + 2, (r.next_u32() % 3) as u16);
                put(c, ev + 4, r.next_u32());
            }
        }
    );

    // SNDSTRM_ParseData: little- and big-endian chunks, one to three channels, an empty chunk
    // (released), a first block or a later one (the pushed flag), a set top bit in the count.
    typed_test!(
        parse_data_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_parse_data,
        120,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_6ea8);
            stream(c, &mut r, STM);
            let channels = 1 + seed % 3;
            let swap = seed / 3 % 2;
            put(c, STM + ST_PARSING, REQ);
            put8(c, STM + ST_CHANNELS, channels as u8);
            put8(c, REQ + RQ_SWAP, swap as u8);
            put8(c, REQ + RQ_CONTINUATION, (seed / 6 % 2) as u8);
            let samples = if seed % 7 == 0 {
                0
            } else {
                1 + r.next_u32() % 5000
            };
            let word = samples | if seed % 5 == 0 { 0x8000_0000 } else { 0 };
            fill(c, &mut r, CHK, 8);
            let word = if swap == 1 { word.swap_bytes() } else { word };
            put(c, CHK + CH_SAMPLES, word);
            for i in 0..channels {
                let off = 0x10 + 0x40 * i + 4 * (r.next_u32() % 8);
                let off = if swap == 1 { off.swap_bytes() } else { off };
                put(c, CHK + CH_OFFSETS + 4 * i, off);
            }
            c.g[A0][0] = STM as u64;
            c.g[A1][0] = CHK as u64;
        }
    );

    // SNDSTRM_ConsumeCallback: amounts below, at and above what the head request has
    // outstanding (the rest carrying over to the next request, which the fake `Retire` makes
    // the head), and the 200-round cut-off (heads with nothing outstanding and a long way to go).
    typed_test!(
        consume_callback_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_consume_callback,
        120,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_6b10);
            stream(c, &mut r, STM);
            put(c, STM + ST_ALLOCATED, REQ);
            for k in 0..4u32 {
                let q = REQ + 0x40 * k;
                let pos = r.next_u32() % 50;
                put(c, q + RQ_CURRENT, pos);
                put(c, q + RQ_TOTAL, pos + 1 + r.next_u32() % 60);
                put(c, q + RQ_OUTSTANDING, r.next_u32() % 40);
                put(c, q + RQ_HANDLE, 0x100 * (k + 1));
            }
            let mut n = r.next_u32() % 100;
            if seed % 6 == 5 {
                for k in 0..4u32 {
                    put(c, REQ + 0x40 * k + RQ_OUTSTANDING, 0);
                    put(c, REQ + 0x40 * k + RQ_TOTAL, 100_000);
                }
                n = 1 + n % 9;
            }
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = n as u64;
            c.g[A2][0] = STM as u64;
        }
    );

    // SNDSTRM_GetRequestStatus: a negative handle, no stream, an unknown request (3), an
    // inactive one (0), the current request (2) and a queued one (1) with different rates
    // (also 0), and any frame counts.
    typed_test!(
        get_request_status_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_request_status,
        96,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_7c40);
            stream(c, &mut r, STM);
            fill(c, &mut r, OUT, 4);
            let kind = seed % 8;
            let handle = if kind == 0 {
                0x8000_0000 | seed
            } else {
                0x100 * (1 + seed % 4) | (seed % 5)
            };
            script(c, GET_STREAM, &[if kind == 1 { 0 } else { STM }]);
            script(c, FIND_REQUEST, &[if kind == 2 { 0 } else { REQ }]);
            let head = if kind == 4 || kind == 6 {
                REQ
            } else {
                REQ + 0x40
            };
            put(c, STM + ST_ALLOCATED, head);
            put8(c, REQ + RQ_CONTINUATION, (kind != 3) as u8);
            let (cur, next) = if kind == 7 {
                (0, 0)
            } else {
                (r.next_u32() % 3000, r.next_u32() % 3000)
            };
            put16(c, STM + ST_CURSF, cur as u16);
            put16(c, STM + ST_NEWSF, next as u16);
            c.g[A0][0] = handle as i32 as i64 as u64;
            c.g[A1][0] = OUT as u64;
        }
    );

    // SNDSTRM_GetStatus: no stream, no queued request (state 0), a zero rate, frames buffered
    // (milliseconds from them), nothing buffered with a zero data rate, and nothing buffered
    // with the file's bytes below and above the cap.
    typed_test!(
        get_status_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_get_status,
        96,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_7b48);
            stream(c, &mut r, STM);
            fill(c, &mut r, OUT, 4);
            let kind = seed % 8;
            put(c, STM + ST_ALLOCATED, REQ);
            let items = if kind == 1 { 0 } else { 1 + r.next_u32() % 3 };
            put(c, STM + ST_ALLOCATED_ITEMS, items);
            let rate = if kind == 2 {
                0
            } else {
                100 + (r.next_u32() % 2000) as u16
            };
            put16(c, STM + ST_CURSF, rate);
            script(c, GET_STREAM, &[if kind == 0 { 0 } else { STM }]);
            script(c, GET_BUFFERED_BYTES, &[if kind == 3 { 5000 } else { 0 }]);
            script(c, FIND_REQUEST, &[REQ + 0x40]);
            let data_rate = if kind == 4 {
                0
            } else {
                1 + r.next_u32() % 90_000
            };
            put(c, REQ + 0x40 + RQ_RATE, data_rate);
            let bytes = if kind == 6 {
                0x50_0000
            } else {
                r.next_u32() % 200_000
            };
            script(c, STREAM_GET_CHANNEL_BYTES, &[bytes]);
            c.g[A0][0] = (seed % 3) as u64;
            c.g[A1][0] = OUT as u64;
        }
    );

    // SNDSTRM_IsPrebuffering: no parsing request, a zero data rate, a negative hold, a zero
    // hold, then random buffered sizes (below, at and above the cap), read states (0, 1, 2)
    // and free-request counts (negative, zero, positive): reached, file at its end, queued,
    // idle.
    typed_test!(
        is_prebuffering_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_is_prebuffering,
        200,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_70f8);
            stream(c, &mut r, STM);
            let kind = seed % 10;
            put(c, STM + ST_PARSING, if kind == 0 { 0 } else { REQ });
            let data_rate = if kind == 1 {
                0
            } else {
                1000 + r.next_u32() % 40_000
            };
            put(c, REQ + RQ_RATE, data_rate);
            let hold = match kind {
                2 => -1 - (r.next_u32() % 100) as i32,
                3 => 0,
                _ => 100 + (r.next_u32() % 5000) as i32,
            };
            put(c, REQ + RQ_HOLD, hold as u32);
            let free = pick(&mut r, &[0, 3, -2i32 as u32]);
            put(c, STM + ST_FREE_ITEMS, free);
            let bytes = pick(&mut r, &[0, 50_000, 3_000_000, 0x50_0000, 0xffff_0000]);
            script(c, STREAM_GET_CHANNEL_BYTES, &[bytes]);
            let (s1, s2) = (pick(&mut r, &[0, 1, 2]), pick(&mut r, &[0, 1, 2]));
            script(c, STREAM_GET_READ_STATE, &[s1, s2]);
            c.g[A0][0] = STM as u64;
        }
    );

    // SNDSTRM_QueueRequest: no stream, no free node, queueing a file range (mode 0), a whole
    // file (1) or an existing file request (2 and up), a file queue that fails (0), the request
    // sequence wrapping past 2^31, a stream number in the low byte.
    typed_test!(
        queue_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_queue_request,
        120,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_76e8);
            stream(c, &mut r, STM);
            fill(c, &mut r, REQ + 0x100, 0x20);
            let kind = seed % 8;
            let free = if kind == 1 { 0 } else { 1 + r.next_u32() % 3 };
            put(c, STM + ST_FREE_ITEMS, free);
            let last = if kind == 6 {
                0x7fff_ff00
            } else {
                (r.next_u32() % 50) << 8
            };
            put(c, STM + ST_LAST_HANDLE, last);
            script(c, GET_STREAM, &[if kind == 0 { 0 } else { STM }]);
            script(
                c,
                STREAM_QUEUE_RANGE,
                &[if kind == 5 { 0 } else { 0x77 + seed }],
            );
            script(
                c,
                STREAM_QUEUE_FILE,
                &[if kind == 5 { 0 } else { 0x99 + seed }],
            );
            script(c, LIST_POP_FRONT, &[REQ + 0x100]);
            let mode = [0u32, 1, 2, 2, 0, 1, 0, 3][(seed / 8 % 8) as usize];
            let a3 = if mode < 2 {
                r.next_u32()
            } else if kind == 5 {
                0
            } else {
                1 + r.next_u32() % 9
            };
            c.g[A0][0] = (seed % 32) as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = a3 as u64;
            c.g[T0][0] = mode as u64;
        }
    );

    // SNDSTRM_Service: zero to three streams; empty slots, streams without queued requests,
    // streams with a pending format switch that still have frames buffered or ran dry (the
    // restart: aligned and unaligned stream records), held streams, streams feeding with no free
    // blocks or a number of them, chunks missing or ending the pass (a header).
    typed_test!(
        service_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_service,
        200,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003b_71d8);
            let count = r.next_u32() % 4;
            put8(c, SND_STATE + STATE_STREAM_COUNT, count as u8);
            for i in 0..3u32 {
                let at = STM + 0x200 * i + 4 * (seed % 2);
                fill(c, &mut r, at, 0x50);
                let slot = if r.next_u32() % 6 == 0 { 0 } else { at };
                put(c, STREAMS + 4 * i, slot);
                let items = if r.next_u32() % 4 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 3
                };
                put(c, at + ST_ALLOCATED_ITEMS, items);
                let state = [0u8, 1, 2, 0xff][(r.next_u32() % 4) as usize];
                put8(c, at + ST_STATE, state);
            }
            let vals = |r: &mut Rng, set: &[u32]| -> Vec<u32> {
                let n = 1 + r.next_u32() % 3;
                (0..n).map(|_| pick(r, set)).collect()
            };
            let v = vals(&mut r, &[0, 7, 0xffff_fff0]);
            script(c, GET_BUFFERED_BYTES, &v);
            let v = vals(&mut r, &[0, 0, 1]);
            script(c, IS_PREBUFFERING, &v);
            let v = vals(&mut r, &[0, 0xffff_ffff, 1, 2, 9]);
            script(c, GET_FREE_BLOCKS, &v);
            let v = vals(&mut r, &[0, CHK, CHK]);
            script(c, STREAM_GET_CHUNK, &v);
            let v = vals(&mut r, &[0, 1, 1]);
            script(c, HANDLE_CHUNK, &v);
        }
    );
    // -----------------------------------------------------------------------
    // The tests of `list-n5-sndstrm-2.txt`. They have their own gate word, callee list and
    // scripts (the tests above are not touched): a second set of gated fakes is chained on the
    // same override slots, and each set answers only while its own gate is open.

    const GATE2: u32 = DATA + 0xd_f000;
    const SCRIPTS2: u32 = GATE2 + 0x100;
    const HDR: u32 = DATA + 0x6000;
    const INFO: u32 = DATA + 0x6100;
    const PARAMS: u32 = DATA + 0x6200;
    const VCH: u32 = DATA + 0x7000;

    const CALLEES2: &[u32] = &[
        GET_STREAM,
        FIND_REQUEST,
        SND_LOCK,
        SND_UNLOCK,
        LIST_REMOVE,
        LIST_PUSH_FRONT,
        SND_SET_PAN,
        SND_SET_PITCH,
        SND_AUTO_VOL,
        SND_SET_LOWPASS,
        SND_SET_DRY_LEVEL,
        QUEUE_REQUEST,
        STREAM_OPEN,
        SND_STOP,
        RUN_CALLBACKS,
        STOP_SLOT_UNSUPPORTED,
        SND_MEM_FREE,
        START_CHANNEL,
        APPLY_PARAMS,
        HANDLE_TO_CHANNEL,
        GET_GROUP_VOICE_RANGE,
        ALLOC_VOICES,
        FIND_MAX_VOICE,
        CALC_PITCH,
        CALC_VOLUME,
        CALC_SEND,
        CHANNEL_RELEASE,
        NEXT_VOICE_GROUP,
        START_STREAM_VOICES,
        PARSE_STREAM_HEADER,
        STREAM_RELEASE_CHUNK,
        CALC_DATA_RATE,
        MEMCMP,
        START_PLAYBACK,
        STREAM_STOP,
        COUNT_OPEN,
        REMOVE_SERVICE,
        FREE_SLOT,
        STREAM_DESTROY,
        CLOSE,
        CALC_MEM_SIZE,
        CALC_SLOT_MEM_SIZE,
        STREAM_CALC_MEM_SIZE,
    ];

    fn script_slot2(addr: u32) -> u32 {
        CALLEES2.iter().position(|a| *a == addr).unwrap() as u32
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn script2(c: &mut Cpu, addr: u32, vals: &[u32]) {
        assert!(vals.len() <= 14);
        let base = SCRIPTS2 + script_slot2(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    fn fake_call2(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        let base = SCRIPTS2 + script_slot2(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
    }

    fn gated2<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_call2(c, A)
    }

    macro_rules! hook_all2 {
        ($(($addr:literal, $shard:ident, $slot:ident)),* $(,)?) => {
            fn hook_all2() {
                $( fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    gated2::<$addr>); )*
            }
        };
    }

    hook_all2! {
        (0x003b_6a38, s13, OVERRIDE_003B6A38),
        (0x003b_7a70, s13, OVERRIDE_003B7A70),
        (0x003b_58a0, s13, OVERRIDE_003B58A0),
        (0x003b_58d8, s13, OVERRIDE_003B58D8),
        (0x003c_6320, s13, OVERRIDE_003C6320),
        (0x003c_6288, s13, OVERRIDE_003C6288),
        (0x003b_8c00, s13, OVERRIDE_003B8C00),
        (0x003b_8790, s13, OVERRIDE_003B8790),
        (0x003b_8530, s13, OVERRIDE_003B8530),
        (0x003b_8978, s13, OVERRIDE_003B8978),
        (0x003b_8700, s13, OVERRIDE_003B8700),
        (0x003b_76e8, s13, OVERRIDE_003B76E8),
        (0x003b_7450, s13, OVERRIDE_003B7450),
        (0x003b_89e0, s13, OVERRIDE_003B89E0),
        (0x003c_7080, s13, OVERRIDE_003C7080),
        (0x003c_6ce0, s13, OVERRIDE_003C6CE0),
        (0x003b_5e98, s13, OVERRIDE_003B5E98),
        (0x003c_6760, s13, OVERRIDE_003C6760),
        (0x003b_8cc8, s13, OVERRIDE_003B8CC8),
        (0x003b_a6e8, s13, OVERRIDE_003BA6E8),
        (0x003c_0c18, s13, OVERRIDE_003C0C18),
        (0x003b_a0b0, s13, OVERRIDE_003BA0B0),
        (0x003c_6580, s13, OVERRIDE_003C6580),
        (0x003b_a938, s13, OVERRIDE_003BA938),
        (0x003b_a7b0, s13, OVERRIDE_003BA7B0),
        (0x003b_a740, s13, OVERRIDE_003BA740),
        (0x003b_a550, s13, OVERRIDE_003BA550),
        (0x003c_6158, s13, OVERRIDE_003C6158),
        (0x003c_e1b0, s14, OVERRIDE_003CE1B0),
        (0x003b_b820, s13, OVERRIDE_003BB820),
        (0x003e_13e8, s14, OVERRIDE_003E13E8),
        (0x003b_6948, s13, OVERRIDE_003B6948),
        (0x0041_5fc8, s15, OVERRIDE_00415FC8),
        (0x003b_68b8, s13, OVERRIDE_003B68B8),
        (0x003b_78f8, s13, OVERRIDE_003B78F8),
        (0x003b_7410, s13, OVERRIDE_003B7410),
        (0x003c_6040, s13, OVERRIDE_003C6040),
        (0x003c_6da0, s13, OVERRIDE_003C6DA0),
        (0x003e_0a28, s14, OVERRIDE_003E0A28),
        (0x003b_7838, s13, OVERRIDE_003B7838),
        (0x003b_7ac8, s13, OVERRIDE_003B7AC8),
        (0x003c_65f0, s13, OVERRIDE_003C65F0),
        (0x003e_06b0, s14, OVERRIDE_003E06B0),
    }

    /// A test machine with the second set of fakes hooked and open, no scripts.
    fn base2(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, entry as u64, 0);
        hook_all2();
        c.bus.write32(GATE2, MAGIC);
        for slot in 0..CALLEES2.len() as u32 {
            c.bus.write32(SCRIPTS2 + slot * 0x40, 0);
        }
        c.pc = entry;
        r
    }

    /// Argument register `i` (a0..a3, t0..t3) set to the sign-extended `v`.
    fn set_arg(c: &mut Cpu, i: usize, v: u32) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        c.g[R[i]][0] = sx(v);
    }

    /// Stream slot `slot` of the table holds the record `STM` (or nothing).
    fn open_stream(c: &mut Cpu, r: &mut Rng, slot: u32) {
        put(c, STREAMS + 4 * slot, STM);
        fill(c, r, STM, 0x50);
    }

    // SNDSTRM_RetireRequest: the found request is the stream's parsing request (the pointer is
    // cleared) or another one, or nothing was found; handles of any sequence in the high bits.
    typed_test!(
        retire_request_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_retire_request,
        60,
        false,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_6a70);
            let slot = seed % 4;
            open_stream(c, &mut r, slot);
            let found = if seed % 5 == 0 { 0 } else { REQ };
            put(
                c,
                STM + ST_PARSING,
                if seed % 2 == 0 { REQ } else { REQ + 0x40 },
            );
            script2(c, FIND_REQUEST, &[found]);
            let handle = slot | (r.next_u32() & 0x7fff_ff00);
            set_arg(c, 0, handle);
        }
    );

    // SNDSTRM_SetPan: an unknown stream, a known one with any pan values (halfwords stored,
    // the whole values passed on).
    typed_test!(
        set_pan_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_pan,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7f60);
            open_stream(c, &mut r, 0);
            script2(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            set_arg(c, 0, seed);
            set_arg(c, 1, r.next_u32());
            set_arg(c, 2, r.next_u32());
        }
    );

    // SNDSTRM_SetPrebuffer: an unknown request, a known one with holds whose low halfword is
    // positive and negative.
    typed_test!(
        set_prebuffer_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_prebuffer,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7d80);
            fill(c, &mut r, REQ, 0x10);
            script2(c, FIND_REQUEST, &[if seed % 4 == 0 { 0 } else { REQ }]);
            set_arg(c, 0, r.next_u32());
            set_arg(c, 1, r.next_u32());
        }
    );

    // SNDSTRM_SetPitch: an unknown stream; pitches below, at and above 0x4000, negative ones,
    // and large ones.
    typed_test!(
        set_pitch_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_pitch,
        48,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7fb8);
            open_stream(c, &mut r, 0);
            script2(c, GET_STREAM, &[if seed % 6 == 0 { 0 } else { STM }]);
            let pitch = [
                0u32,
                0x1000,
                0x4000,
                0x4001,
                0x7fff_ffff,
                0xffff_ff00,
                r.next_u32(),
                0x3fff,
            ][(seed % 8) as usize];
            set_arg(c, 0, seed);
            set_arg(c, 1, pitch);
        }
    );

    // SNDSTRM_StopSlot: no channels, one to four channel buffers, set or not.
    typed_test!(
        stop_slot_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_stop_slot,
        60,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003c_6ce8);
            let slot = seed % 4;
            put(c, PPS_INSTANCES + 4 * slot, BUF);
            fill(c, &mut r, BUF, 0x40);
            let channels = (seed / 4) % 5;
            put8(c, BUF + PQ_CHANNELS, channels as u8);
            for i in 0..4 {
                let v = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put(c, BUF + PQ_PTS + 4 * i, v);
            }
            set_arg(c, 0, slot);
        }
    );

    // SNDSTRM_StartPlayback: a stream with and without a filter function set.
    typed_test!(
        start_playback_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_start_playback,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_68b8);
            fill(c, &mut r, STM, 0x50);
            if seed % 2 == 0 {
                put(c, STM + ST_FILTER_FN, 0);
            }
            set_arg(c, 0, STM);
        }
    );

    // SNDSTRM_FindByChannel: no streams, empty slots, a match at each index or none.
    typed_test!(
        find_by_channel_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_find_by_channel,
        80,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003c_e378);
            let count = seed % 5;
            put8(c, SND_STATE + STATE_STREAM_COUNT, count as u8);
            for i in 0..4u32 {
                let at = BUF + 0x100 * i;
                fill(c, &mut r, at, 0x10);
                let q = if r.next_u32() % 3 == 0 { 0 } else { at };
                put(c, PPS_INSTANCES + 4 * i, q);
            }
            let answers = [11u32, 22, 33, 44];
            script2(c, HANDLE_TO_CHANNEL, &answers);
            // The key is one of the answers (found at some index) or not.
            set_arg(c, 0, [11, 22, 33, 44, 99][((seed / 5) % 5) as usize]);
        }
    );

    // SNDSTRM_ParseHeader: the first request or the next one; zero to three user data entries
    // with zero to two callbacks (or a negative count: none); the formats equal, the sample
    // attributes different, the pending flag set; a stream with no format yet or one playing
    // (the switch is deferred); a stream already in state 1 or not (started).
    typed_test!(
        parse_header_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_parse_header,
        480,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_6bd0);
            let slot = seed % 4;
            open_stream(c, &mut r, slot);
            fill(c, &mut r, STM, 0x50);
            for k in 0..4u32 {
                let q = REQ + 0x40 * k;
                fill(c, &mut r, q, 0x10);
                put(c, q + RQ_NEXT, if k == 3 { 0 } else { q + 0x40 });
            }
            put(c, STM + ST_ALLOCATED, REQ);
            let parsing = seed % 3;
            put(
                c,
                STM + ST_PARSING,
                if parsing == 0 {
                    0
                } else {
                    REQ + 0x40 * (parsing - 1)
                },
            );
            // User data entries.
            let entries = (seed / 3) % 4;
            for i in 0..4u32 {
                let at = STM + ST_MARKERS + 4 * i;
                if i < entries {
                    put(c, at, r.next_u32() | 1);
                    put(c, STM + ST_MARKER_SIZES + 4 * i, r.next_u32());
                } else {
                    put(c, at, 0);
                }
            }
            let callbacks = [0xffu8, 0, 1, 2][((seed / 7) % 4) as usize];
            put8(c, SND_STATE + SND_CALLBACK_COUNT, callbacks);
            for j in 0..3u32 {
                put(c, SND_STATE + SND_CALLBACKS + 4 * j, fakes::FAKE + 0x10 * j);
            }
            // The formats and attributes: equal, or something differs.
            let verdict = (seed / 5) % 4;
            let (script, pending) = match verdict {
                0 => (vec![0u32, 0], 0),
                1 => (vec![1], 0),
                2 => (vec![0, 1], 0),
                _ => (vec![0, 0], r.next_u32() | 1),
            };
            script2(c, MEMCMP, &script);
            put(c, STM + ST_NEWSA_PTS, pending);
            put16(
                c,
                STM + ST_CURSF,
                if (seed / 2) % 2 == 0 {
                    0
                } else {
                    r.next_u32() as u16 | 1
                },
            );
            put8(c, STM + ST_STATE, [1u8, 2, 0][((seed / 11) % 3) as usize]);
            fill(c, &mut r, CHK, 0x10);
            set_arg(c, 0, slot);
            set_arg(c, 1, CHK);
        }
    );

    // SNDSTRM_FadeVolume: an unknown stream, any fade time (negative, zero, large) and volume.
    typed_test!(
        fade_volume_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_fade_volume,
        36,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7eb0);
            open_stream(c, &mut r, 0);
            script2(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            let time =
                [0u32, 9, 10, 1234, 0xffff_fff0, 0x8000_0000, r.next_u32()][(seed % 7) as usize];
            set_arg(c, 0, seed);
            set_arg(c, 1, time);
            set_arg(c, 2, r.next_u32());
        }
    );

    // SNDSTRM_SetLowpass: an unknown stream, any cutoff.
    typed_test!(
        set_lowpass_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_lowpass,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_80a0);
            open_stream(c, &mut r, 0);
            script2(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            set_arg(c, 0, seed);
            set_arg(c, 1, r.next_u32());
        }
    );

    // SNDSTRM_QueueFile: any stream, hold and request (the mode 2 is not compared: only the
    // first four argument registers are logged; the typed test of `QueueRequest` covers it).
    typed_test!(
        queue_file_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_queue_file,
        12,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7de8);
            for i in 0..4 {
                set_arg(c, i, r.next_u32());
            }
            for i in 4..8 {
                set_arg(c, i, 0);
            }
        }
    );

    // SNDSTRM_QueueFileOffset: any stream, hold, buffer and offset (the sum wraps).
    typed_test!(
        queue_file_offset_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_queue_file_offset,
        12,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7e10);
            for i in 0..4 {
                set_arg(c, i, r.next_u32());
            }
            for i in 4..8 {
                set_arg(c, i, 0);
            }
        }
    );

    // SNDSTRM_OpenEx: six arguments, rearranged into the call of `SNDSTRM_Open`.
    typed_test!(
        open_ex_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_open_ex,
        12,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7e38);
            for i in 0..6 {
                set_arg(c, i, r.next_u32());
            }
        }
    );

    // SNDSTRM_SetFxEnable: an unknown stream, any level.
    typed_test!(
        set_fx_enable_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_fx_enable,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_8010);
            open_stream(c, &mut r, 0);
            script2(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            set_arg(c, 0, seed);
            set_arg(c, 1, r.next_u32());
        }
    );

    // SNDSTRM_CloseAll: no streams, one to four (each slot closed in order).
    typed_test!(
        close_all_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_close_all,
        10,
        true,
        |c: &mut Cpu, seed: u32| {
            base2(c, seed, 0x003b_69d8);
            put8(c, SND_STATE + STATE_STREAM_COUNT, (seed % 5) as u8);
        }
    );

    // SNDSTRM_CountOpen: no streams, up to eight slots, each open or not.
    typed_test!(
        count_open_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_count_open,
        60,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7410);
            let count = seed % 9;
            put8(c, SND_STATE + STATE_STREAM_COUNT, count as u8);
            for i in 0..9 {
                let v = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put(c, STREAMS + 4 * i, v);
            }
        }
    );

    // SNDSTRM_Close: an unknown stream; a known one that is the last open (the service
    // callback goes) or not, with a file of its own (destroyed) or the caller's.
    typed_test!(
        close_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_close,
        60,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7838);
            let id = seed % 6;
            open_stream(c, &mut r, id);
            script2(c, GET_STREAM, &[if seed % 7 == 0 { 0 } else { STM }]);
            script2(c, COUNT_OPEN, &[if seed % 2 == 0 { 1 } else { 2 }]);
            put8(
                c,
                STM + ST_BORROWED,
                if (seed / 3) % 2 == 0 { 0 } else { 1 },
            );
            put(c, SERVICE_CLIENT_FLAG, r.next_u32() | 1);
            set_arg(c, 0, id);
        }
    );

    // SNDSTRM_CalcMemSize: any request and chunk counts (the product wraps).
    typed_test!(
        calc_mem_size_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_calc_mem_size,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7ac8);
            set_arg(c, 0, if seed % 3 == 0 { r.next_u32() } else { seed });
            set_arg(c, 1, r.next_u32());
        }
    );

    // SNDSTRM_CalcMemSizeEx: any request count (the sum wraps).
    typed_test!(
        calc_mem_size_ex_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_calc_mem_size_ex,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003b_7b00);
            set_arg(c, 0, if seed % 3 == 0 { r.next_u32() } else { seed });
            // The chunk count passes through to `SNDSTRM_CalcMemSize`.
            set_arg(c, 1, 1 + r.next_u32() % 400);
        }
    );

    // SNDSTRM_StartChannel: zero to three channels; no render mode at all; an allocation that
    // fails (-9, next mode); a start that works; a start that fails (the voices are released and
    // the next mode is tried, which works or ends the list).
    typed_test!(
        start_channel_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_start_channel,
        240,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base2(c, seed, 0x003c_6760);
            let id = seed % 4;
            put(c, PPS_INSTANCES + 4 * id, BUF);
            fill(c, &mut r, BUF, 0x40);
            put(c, SND_STATE + SND_VOICES, VCH);
            fill(c, &mut r, VCH, 0x90);
            fill(c, &mut r, HDR, 0x8);
            put8(c, HDR + 2, ((seed / 4) % 4) as u8);
            fill(c, &mut r, INFO, 0x20);
            fill(c, &mut r, PARAMS, 0x20);
            let minus = |v: i32| v as u32;
            match (seed / 16) % 5 {
                0 => script2(c, NEXT_VOICE_GROUP, &[0]),
                1 => {
                    script2(c, NEXT_VOICE_GROUP, &[3, 0]);
                    script2(c, ALLOC_VOICES, &[minus(-1)]);
                }
                2 => {
                    script2(c, NEXT_VOICE_GROUP, &[3, 0]);
                    script2(c, ALLOC_VOICES, &[1]);
                    script2(c, START_STREAM_VOICES, &[0]);
                }
                3 => {
                    script2(c, NEXT_VOICE_GROUP, &[3, 5, 0]);
                    script2(c, ALLOC_VOICES, &[2]);
                    script2(c, START_STREAM_VOICES, &[minus(-5), 0]);
                }
                _ => {
                    script2(c, NEXT_VOICE_GROUP, &[3, 0]);
                    script2(c, ALLOC_VOICES, &[0]);
                    script2(c, START_STREAM_VOICES, &[minus(-7)]);
                }
            }
            set_arg(c, 0, id);
            set_arg(c, 1, HDR);
            set_arg(c, 2, INFO);
            set_arg(c, 3, PARAMS);
        }
    );

    // -----------------------------------------------------------------------
    // The tests of `list-n5-sndstrm-3.txt`: a third gate word, callee list and scripts (the two
    // sets above are not touched), chained on the same override slots.

    const GATE3: u32 = DATA + 0xd_d000;
    const SCRIPTS3: u32 = GATE3 + 0x100;
    const SRC: u32 = DATA + 0x6000;

    const CALLEES3: &[u32] = &[
        GET_STREAM,
        SND_LOCK,
        SND_UNLOCK,
        SND_SET_CHANNEL_PARAM6A,
        STREAM_SET_LOW_WATER,
        SND_SET_AUX_SEND,
        CALC_RING_SIZE,
        SLOT_MEM_STUB,
        ALLOC_SLOT_STUB,
        FREE_SLOT_STUB,
        MEMSET,
        CALC_SLOT_MEM_SIZE,
        LIST_INIT,
        LIST_PUSH_FRONT,
        ALLOC_SLOT,
        STREAM_CREATE,
        FREE_SLOT,
        COUNT_OPEN,
        ADD_SERVICE,
        STREAM_BUFFER_SIZE,
        SET_LOW_WATER,
        STREAM_STOP,
        STOP_SLOT,
        STREAM_CANCEL_ALL,
        SND_MEM_FREE,
        LIST_POP_FRONT,
        STREAM_OPEN,
    ];

    fn script_slot3(addr: u32) -> u32 {
        CALLEES3.iter().position(|a| *a == addr).unwrap() as u32
    }

    /// Give callee `addr` the results `vals` (cycled).
    fn script3(c: &mut Cpu, addr: u32, vals: &[u32]) {
        assert!(vals.len() <= 14);
        let base = SCRIPTS3 + script_slot3(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    fn fake_call3(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        let base = SCRIPTS3 + script_slot3(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
    }

    fn gated3<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(GATE3) != MAGIC {
            return fakes::fall_back(c);
        }
        fake_call3(c, A)
    }

    macro_rules! hook_all3 {
        ($(($addr:literal, $shard:ident, $slot:ident)),* $(,)?) => {
            fn hook_all3() {
                $( fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    gated3::<$addr>); )*
            }
        };
    }

    hook_all3! {
        (0x003b_6a38, s13, OVERRIDE_003B6A38),
        (0x003b_58a0, s13, OVERRIDE_003B58A0),
        (0x003b_58d8, s13, OVERRIDE_003B58D8),
        (0x003b_8838, s13, OVERRIDE_003B8838),
        (0x003e_0b28, s14, OVERRIDE_003E0B28),
        (0x003b_88c8, s13, OVERRIDE_003B88C8),
        (0x003c_65e0, s13, OVERRIDE_003C65E0),
        (0x003c_e198, s14, OVERRIDE_003CE198),
        (0x003c_e1a0, s14, OVERRIDE_003CE1A0),
        (0x003c_e1a8, s14, OVERRIDE_003CE1A8),
        (0x0041_6210, s15, OVERRIDE_00416210),
        (0x003c_65f0, s13, OVERRIDE_003C65F0),
        (0x003c_6278, s13, OVERRIDE_003C6278),
        (0x003c_6288, s13, OVERRIDE_003C6288),
        (0x003c_6620, s13, OVERRIDE_003C6620),
        (0x003e_06d8, s14, OVERRIDE_003E06D8),
        (0x003c_6da0, s13, OVERRIDE_003C6DA0),
        (0x003b_7410, s13, OVERRIDE_003B7410),
        (0x003c_6018, s13, OVERRIDE_003C6018),
        (0x003e_1580, s14, OVERRIDE_003E1580),
        (0x003b_8120, s13, OVERRIDE_003B8120),
        (0x003b_78f8, s13, OVERRIDE_003B78F8),
        (0x003c_6ce8, s13, OVERRIDE_003C6CE8),
        (0x003e_1110, s14, OVERRIDE_003E1110),
        (0x003b_5e98, s13, OVERRIDE_003B5E98),
        (0x003c_62e8, s13, OVERRIDE_003C62E8),
        (0x003b_7450, s13, OVERRIDE_003B7450),
    }

    /// A test machine with the third set of fakes hooked and open, no scripts.
    fn base3(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, entry as u64, 0);
        hook_all3();
        c.bus.write32(GATE3, MAGIC);
        for slot in 0..CALLEES3.len() as u32 {
            c.bus.write32(SCRIPTS3 + slot * 0x40, 0);
        }
        c.pc = entry;
        r
    }

    /// The stream table's slot `slot` holds the record `STM` with random contents.
    fn stream3(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, STM, 0x140);
    }

    // SNDSTRM_SetChannelParam6a: an unknown stream, a known one with any parameter (the halfword
    // is stored, the whole value passed on).
    typed_test!(
        set_channel_param6a_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_channel_param6a,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003b_80e0);
            stream3(c, &mut r);
            script3(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            set_arg(c, 0, seed);
            set_arg(c, 1, r.next_u32());
        }
    );

    // SNDSTRM_SetLowWater: an unknown stream, a known one with any mark.
    typed_test!(
        set_low_water_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_low_water,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003b_8120);
            stream3(c, &mut r);
            script3(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            set_arg(c, 0, seed);
            set_arg(c, 1, r.next_u32());
        }
    );

    // SNDSTRM_SetAuxSend: an unknown stream, a known one with any bus and level (the byte is
    // stored, the whole level passed on).
    typed_test!(
        set_aux_send_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_set_aux_send,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003b_8050);
            stream3(c, &mut r);
            script3(c, GET_STREAM, &[if seed % 4 == 0 { 0 } else { STM }]);
            set_arg(c, 0, seed);
            set_arg(c, 1, r.next_u32());
            set_arg(c, 2, r.next_u32());
        }
    );

    // SNDSTRM_CalcRingSize: small and huge frame counts (the shift drops the high bits, the sum
    // wraps).
    typed_test!(
        calc_ring_size_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_calc_ring_size,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base(c, seed, 0x003c_65e0);
            set_arg(c, 0, if seed % 2 == 0 { seed } else { r.next_u32() });
        }
    );

    // The three platform stubs: constants.
    typed_test!(
        slot_mem_stub_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_platform_stub,
        2,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003c_e198);
        }
    );
    typed_test!(
        alloc_slot_stub_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_platform_stub,
        2,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003c_e1a0);
        }
    );
    typed_test!(
        free_slot_stub_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_platform_stub,
        2,
        true,
        |c: &mut Cpu, seed: u32| {
            base(c, seed, 0x003c_e1a8);
        }
    );

    // SNDSTRM_CalcSlotMemSize: any frame count; the callees answer from the call-index hash.
    typed_test!(
        calc_slot_mem_size_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_calc_slot_mem_size,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003c_65f0);
            set_arg(c, 0, if seed % 3 == 0 { r.next_u32() } else { seed });
        }
    );

    // SNDSTRM_AllocSlot: no stream count at all (-9); every entry within the count taken (-9);
    // a free entry at each index within the count (the first one wins; entries behind it are
    // not looked at); a free entry only beyond the count (-9); the platform create failing (-6);
    // it working with platform memory offsets of 0, 0x40 and 0x100 (the ring size halfword).
    typed_test!(
        alloc_slot_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_alloc_slot,
        240,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003c_6620);
            let count = [0u32, 1, 3, 5][(seed % 4) as usize];
            put8(c, SND_STATE + STATE_STREAM_COUNT, count as u8);
            let free_at = (seed / 4) % 7;
            for i in 0..7u32 {
                let v = if i == free_at || (i > free_at && seed % 3 == 0) {
                    0
                } else {
                    r.next_u32() | 1
                };
                put(c, PPS_INSTANCES + 4 * i, v);
            }
            let offs = [0u32, 0x40, 0x100];
            let stubs = [
                if (seed / 28) % 5 == 4 {
                    -3i32 as u32
                } else {
                    0
                },
                0,
            ];
            script3(c, ALLOC_SLOT_STUB, &[stubs[0]]);
            script3(
                c,
                SLOT_MEM_STUB,
                &[
                    offs[((seed / 28) % 3) as usize],
                    offs[((seed / 84) % 3) as usize],
                ],
            );
            fill(c, &mut r, BUF, 0x40);
            set_arg(c, 0, r.next_u32());
            set_arg(c, 1, r.next_u32());
            set_arg(c, 2, r.next_u32());
            set_arg(c, 3, BUF);
            set_arg(
                c,
                4,
                if seed % 5 == 0 {
                    r.next_u32()
                } else {
                    0x1000 + seed * 0x20
                },
            );
        }
    );

    // SNDSTRM_FreeSlot: any slot below 64; the entry is cleared, the neighbours stay.
    typed_test!(
        free_slot_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_free_slot,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003c_6da0);
            let slot = (seed * 5) % 64;
            for i in 0..64u32 {
                put(c, PPS_INSTANCES + 4 * i, r.next_u32() | 1);
            }
            set_arg(c, 0, slot);
        }
    );

    // SNDSTRM_Open: the stream count 0 (-9); every slot below the count taken (-9); a free slot
    // at several indices; a packet slot that fails (negative, returned as it is); the caller's
    // stream file (`ext`) with the first open stream (service registered) or a later one; an
    // own stream file that fails (the packet slot freed, -9) or works (buffer sizes positive
    // and negative: the low-water mark is a third); zero, small and negative request counts.
    typed_test!(
        open_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_open,
        480,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003b_7450);
            let count = if seed % 16 == 0 { 0 } else { 4 };
            put8(c, SND_STATE + STATE_STREAM_COUNT, count);
            let free_at = (seed / 16) % 5;
            for i in 0..4u32 {
                let v = if i == free_at || (i > free_at && seed % 3 == 0) {
                    0
                } else {
                    r.next_u32() | 1
                };
                put(c, STREAMS + 4 * i, v);
            }
            fill(c, &mut r, SRC, 0x20);
            fill(c, &mut r, BUF, 0x200);
            let n = [0u32, 1, 3, 5, -2i32 as u32][((seed / 80) % 5) as usize];
            let ext = u32::from((seed / 5) % 3 == 0);
            let minus = |v: i32| v as u32;
            script3(c, CALC_SLOT_MEM_SIZE, &[0x40 + (seed % 7) * 0x20]);
            let packet = match (seed / 7) % 5 {
                0 => minus(-6),
                _ => (seed / 11) % 4,
            };
            script3(c, ALLOC_SLOT, &[packet]);
            script3(
                c,
                STREAM_CREATE,
                &[if (seed / 3) % 4 == 0 { 0 } else { 0x1234_5670 }],
            );
            script3(c, COUNT_OPEN, &[(seed / 9) % 3]);
            script3(
                c,
                STREAM_BUFFER_SIZE,
                &[[0x3000u32, 0x2fff, minus(-100), 7][((seed / 13) % 4) as usize]],
            );
            set_arg(c, 0, SRC);
            set_arg(c, 1, n);
            set_arg(c, 2, (seed % 9) + 1);
            set_arg(c, 3, BUF);
            set_arg(c, 4, 0x4000 + seed);
            set_arg(c, 5, r.next_u32());
            set_arg(c, 6, ext);
        }
    );

    // SNDSTRM_Create: Open's arguments with no tap stream; the answer of Open comes back.
    typed_test!(
        create_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_create,
        24,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003b_7818);
            script3(c, STREAM_OPEN, &[r.next_u32()]);
            for i in 0..5 {
                set_arg(c, i, r.next_u32());
            }
        }
    );

    // SNDSTRM_Stop: an unknown stream; a stream with a voice (its slot stopped) or none; an
    // own stream file (reads cancelled) or the caller's; no new time-stretch blocks, or blocks
    // with 0, 1 and 3 channels; zero, one and several queued requests.
    typed_test!(
        stop_matches,
        ssx3_game_base::difftest::fakes::deleted_body,
        adapt_stop,
        240,
        true,
        |c: &mut Cpu, seed: u32| {
            let mut r = base3(c, seed, 0x003b_78f8);
            stream3(c, &mut r);
            script3(c, GET_STREAM, &[if seed % 12 == 0 { 0 } else { STM }]);
            put(c, STM + ST_VOICE, if seed % 2 == 0 { 3 } else { u32::MAX });
            put8(c, STM + ST_BORROWED, u8::from((seed / 2) % 2 == 0));
            put(
                c,
                STM + ST_NEWSA_PTS,
                if (seed / 4) % 3 == 0 { 0 } else { BUF },
            );
            put(c, STM + ST_NEWSA_PTS + 4, BUF + 0x10);
            put(c, STM + ST_NEWSA_PTS + 8, BUF + 0x20);
            put8(
                c,
                STM + ST_NEWSF_CHANNELS,
                [0u8, 1, 3][((seed / 12) % 3) as usize],
            );
            let queued: &[u32] = match (seed / 36) % 3 {
                0 => &[0],
                1 => &[REQ, 0],
                _ => &[REQ, REQ + 0x40, REQ + 0x80, 0],
            };
            script3(c, LIST_POP_FRONT, queued);
            set_arg(c, 0, seed);
        }
    );
}
