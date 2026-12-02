//! `Rider_Load`, `AI_Init` and `AI_CreatePlayers` as typed async functions of the worker's
//! `GameModule_Load` job (`docs/plans/single-loop.md`, milestone A). The control flow and the
//! locals are Rust; the guest objects (the AI, the riders, the players) are read and written
//! through their field offsets and the guest functions are called with `gcall`. The only await is
//! the frame sleep between rider load steps. They replace the register-level bodies as the job's
//! code; those stay as the differential references (`boundary` tests).

use crate::call::{gcall, gvcall, Flow};
use ssx3_ee_rt::exec::Ctx;

#[cfg(test)]
thread_local! {
    /// Test seam: `ai_create_players` calls the guest `Rider_Load` instead of awaiting the typed one.
    pub(crate) static RIDER_LOAD_AS_CALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

// `cAI` fields.
const AI_RIDERS: u32 = 0x28;
const AI_OBJS: u32 = 0x40;
const AI_NUM: u32 = 0x78;
const AI_COUNT: u32 = 0x7c;

// Globals.
const NET_OPT: u32 = 0x0053_4b30; // [0] network game, [2] host
const RACE_SETTINGS: u32 = 0x0053_5bc8; // +0x34 number of human riders

/// `Rider_Load(rider, immediate)` (0x11c230): one load step, or with `!immediate` steps until the
/// rider's load state (+0x880) is 7, sleeping a frame after each step.
pub(crate) async fn rider_load(cx: &mut Ctx, rider: u32, immediate: bool) -> Flow {
    if immediate {
        gcall(cx.cpu(), 0x0011_c298, [rider])?;
        return Ok(());
    }
    while cx.cpu().lw(rider + 0x880) as u32 != 7 {
        gcall(cx.cpu(), 0x0011_c298, [rider])?;
        cx.sleep(1).await;
    }
    Ok(())
}

/// `AI_Init(self)` (0x128818, `cAI::init`): reset the managers and the counters, load the
/// animation data, create the players (virtual slot 6) and reset the riders.
pub(crate) async fn ai_init(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    let a4 = c.lw(this + 0xa4) as u32;
    gcall(c, 0x0010_3358, [a4])?;
    let a8 = c.lw(this + 0xa8) as u32;
    gcall(c, 0x0010_1688, [a8])?;
    for off in [
        0x10, 0x14, 0x90, 0x78, 0x7c, 0x80, 0x84, 0x88, 0x1c, 0x98, 0x00,
    ] {
        c.sw(this + off, 0);
    }
    gcall(c, 0x0011_3b10, [this, 1])?; // cAI_setAIState
    for i in 0..6 {
        c.sw(this + 0x28 + 4 * i, 0);
    }
    c.sw(this + 0x70, 0);
    for i in 0..5 {
        c.sw(this + 0x48 + 4 * i, 0);
    }
    gcall(c, 0x0012_b280, [this])?; // cAI_loadAnims
                                    // `vt[6]`: cAI::initPlayers.
    let vt = c.lw(this + 0xcc) as u32;
    let delta = c.lh(vt + 0x30) as u32;
    let f = c.lw(vt + 0x34) as u32;
    if f == 0x0012_98e0 {
        ai_create_players(cx, this.wrapping_add(delta)).await?;
    } else {
        gcall(cx.cpu(), f, [this.wrapping_add(delta)])?;
    }
    let c = cx.cpu();
    gcall(c, 0x0012_97c8, [this, 1])?; // AI_ResetRiders
    c.sw(this + 0x20, 0);
    c.sw(this + 0x24, 0);
    Ok(())
}

/// `AI_CreatePlayers(self)` (0x1298e0, `cAI::initPlayers`): create a `Player` for each human
/// rider, wire its input (the local or the remote pad in a network game, else the pad of the
/// channel), give it a focus box, metrix and the race settings, load it, and assign its slot.
pub(crate) async fn ai_create_players(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    c.sw(this + AI_OBJS, 0);
    c.sw(this + AI_OBJS + 4, 0);
    let be = gcall(c, 0x0014_dc80, [])?;
    let rm = gcall(c, 0x0014_dd58, [be, 0])?; // the race manager (BE interface 0)
    let be = gcall(c, 0x0014_dc80, [])?;
    let iface = gcall(c, 0x0014_dd58, [be, 1])?; // BE interface 1: the player slots
    let gp = c.g[28][0] as u32;
    let app = c.lw(gp.wrapping_sub(0x848)) as u32;
    let app_be = c.lw(app + 0x78) as u32;
    gcall(c, 0x0014_dd58, [app_be, 7])?;
    let humans = c.lw(RACE_SETTINGS + 0x34) as i32;
    let (mut id, mut num) = (0u32, 0u32);
    for i in 0..humans.max(0) as u32 {
        let c = cx.cpu();
        let ch = gcall(c, 0x0014_7290, [iface, i])?;
        let mem = gcall(
            c,
            0x0031_7d70,
            [0x1950, 0x004a_0000 + 0x1108, 0x8000_0000, 0],
        )?;
        let obj = gcall(c, 0x0012_5c70, [mem, 1])?; // Player_ctor
        let rider = if obj == 0 { 0 } else { c.lw(obj + 0x18) as u32 };
        c.sw(this + AI_RIDERS + 4 * i, rider as u64);
        c.sw(rider + 0x86c, id as u64);
        let slot_rider = c.lw(this + AI_RIDERS + 4 * i) as u32;
        c.sw(slot_rider + 0x870, id as u64);
        let t = gcall(c, 0x0014_7618, [iface, id])?;
        let gp = c.g[28][0] as u32;
        let app = c.lw(gp.wrapping_sub(0x848)) as u32;
        let pads = c.lw(gp.wrapping_sub(0x850)) as u32;
        let input = c.lw(app + 0xb0 + 4 * ch) as u32;
        let map = c.lw(app + 0xb8 + 4 * t) as u32;
        let device = c.lw(pads + 0x2eec + 4 * ch) as u32;
        let net = c.lw(NET_OPT) != 0;
        let remote_pad = net && {
            let host = c.lw(NET_OPT + 8) != 0;
            if host {
                i == 1
            } else {
                i == 0
            }
        };
        if !net {
            c.sw(input + 4, map as u64);
            c.sw(obj + 0xdf0, input as u64);
            c.sw(obj + 0xdf4, device as u64);
            let r = c.lw(this + AI_RIDERS + 4 * i) as u32;
            c.sw(r + 0x870, id as u64);
        } else if !remote_pad {
            c.sw(input + 4, map as u64);
            let game = c.lw(app + 0x84) as u32;
            let sync = c.lw(game + 0x7c) as u32;
            let v = gcall(c, 0x0023_7140, [sync, input])?; // InputSync_AddLocalPad
            c.sw(obj + 0xdf0, v as u64);
            c.sw(obj + 0xdf4, device as u64);
        } else {
            c.sw(rider + 0x87c, 0);
            let game = c.lw(app + 0x84) as u32;
            let sync = c.lw(game + 0x7c) as u32;
            let v = gcall(c, 0x0023_7280, [sync, map])?; // InputSync_AddRemotePad
            c.sw(obj + 0xdf0, v as u64);
            c.sw(obj + 0xdf4, 0);
        }
        let rider = c.lw(obj + 0x18) as u32;
        gcall(c, 0x0011_bb40, [rider])?; // Rider_CreateFocusBox
        let rider = c.lw(obj + 0x18) as u32;
        gcall(c, 0x0011_bb98, [rider])?; // Rider_CreateRiderMetrix
        gcall(c, 0x0012_b498, [this, obj, i])?; // AI_ApplyPlayerRiderSettings
        let rider = c.lw(obj + 0x18) as u32;
        c.sw(rider + 0x2f8, 0);
        let slot_rider = c.lw(this + AI_RIDERS + 4 * i) as u32;
        #[cfg(test)]
        if RIDER_LOAD_AS_CALL.with(|f| f.get()) {
            // The boundary test compares the typed function with the old body, which calls the
            // guest `Rider_Load`: make the same call so the two see the same callee.
            gcall(cx.cpu(), 0x0011_c230, [slot_rider, 0])?;
        } else {
            rider_load(cx, slot_rider, false).await?;
        }
        #[cfg(not(test))]
        rider_load(cx, slot_rider, false).await?;
        let c = cx.cpu();
        gcall(c, 0x0014_4d70, [rm, id, id])?;
        id += 1;
        c.sw(this + AI_OBJS + 4 * num, obj as u64);
        num += 1;
    }
    let c = cx.cpu();
    if c.lw(NET_OPT) != 0 {
        let host = c.lw(NET_OPT + 8) != 0;
        let (first, second): (i32, i32) = if host { (0, -2) } else { (-2, 0) };
        let o0 = c.lw(this + AI_OBJS) as u32;
        let o1 = c.lw(this + AI_OBJS + 4) as u32;
        let r0 = c.lw(o0 + 0x18) as u32;
        c.sw(r0 + 0x870, first as u32 as u64);
        let r1 = c.lw(o1 + 0x18) as u32;
        c.sw(r1 + 0x870, second as u32 as u64);
    }
    gvcall(c, rm, 0xc, 1, &[])?;
    c.sw(this + AI_COUNT, id as u64);
    c.sw(this + AI_NUM, num as u64);
    Ok(())
}
