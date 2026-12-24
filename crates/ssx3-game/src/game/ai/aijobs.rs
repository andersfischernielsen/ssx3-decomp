//! `Rider_Load`, `AI_Init` and `AI_CreatePlayers` as typed async functions of the worker's
//! `GameModule_Load` job (`docs/plans/single-loop.md`, milestone A). The control flow and the
//! locals are Rust; the guest objects (the AI, the riders, the players) are read and written
//! through their field offsets and the guest functions are called with `gcall`. The only await is
//! the frame sleep between rider load steps. They replace the register-level bodies as the job's
//! code; those stay as the differential references (`boundary` tests).

use crate::call::{Flow, Unwound, gcall, gvcall};
use ssx3_ee_rt::exec::Ctx;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, with_player_fields};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};

#[cfg(test)]
thread_local! {
    /// Test seam: `ai_create_players` calls the guest `Rider_Load` instead of awaiting the typed one.
    pub(crate) static RIDER_LOAD_AS_CALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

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
    while read_rider(cx.cpu(), rider, |r| r.load_step) != 7 {
        gcall(cx.cpu(), 0x0011_c298, [rider])?;
        cx.sleep(1).await;
    }
    Ok(())
}

/// `AI_Init(self)` (0x128818, `cAI::init`): reset the managers and the counters, load the
/// animation data, create the players (virtual slot 6) and reset the riders.
pub(crate) async fn ai_init(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    let (focus_man, danger_man) = c.read_object::<Ai, _>(this, |a| (a.focus_man, a.danger_man));
    gcall(c, 0x0010_3358, [focus_man])?;
    gcall(c, 0x0010_1688, [danger_man])?;
    {
        let a = c.object::<Ai>(this);
        a.ready_to_race = 0;
        a.computers_active = 0;
        a.mission_riders_active = 0;
        a.riders_allocated = 0;
        a.players_allocated = 0;
        a.computers_allocated = 0;
        a.actors_allocated = 0;
        a.mission_riders_loaded = 0;
        a.countdown_ticks_left = 0;
        a.handler = 0;
        a.state = 0;
    }
    gcall(c, 0x0011_3b10, [this, 1])?; // cAI_setAIState
    {
        let a = c.object::<Ai>(this);
        a.riders = [0; 6];
        a.mission_rider = 0;
        a.computers = [0; 5];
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
    c.object::<Ai>(this).podium_actors = [0; 2];
    Ok(())
}

/// `AI_CreatePlayers(self)` (0x1298e0, `cAI::initPlayers`): create a `Player` for each human
/// rider, wire its input (the local or the remote pad in a network game, else the pad of the
/// channel), give it a focus box, metrix and the race settings, load it, and assign its slot.
pub(crate) async fn ai_create_players(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    c.object::<Ai>(this).players = [0; 2];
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
        let slot = ai_slot(c, i as usize, 6)?;
        c.object::<Ai>(this).riders[slot] = rider;
        with_rider(c, rider, |r| {
            r.ai_index = id as i32;
            r.view_index = id as i32;
        });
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
            if host { i == 1 } else { i == 0 }
        };
        if !net {
            c.sw(input + 4, map as u64);
            with_player_fields(c, obj + OWN_FIELDS, |p| {
                p.input = input;
                p.pad = device;
            });
            let r = c.read_object::<Ai, _>(this, |a| a.riders[slot]);
            with_rider(c, r, |r| r.view_index = id as i32);
        } else if !remote_pad {
            c.sw(input + 4, map as u64);
            let game = c.lw(app + 0x84) as u32;
            let sync = c.read_object::<GameModule, _>(game, |g| g.input_sync);
            let v = gcall(c, 0x0023_7140, [sync, input])?; // InputSync_AddLocalPad
            with_player_fields(c, obj + OWN_FIELDS, |p| {
                p.input = v as u32;
                p.pad = device;
            });
        } else {
            with_rider(c, rider, |r| r.is_local = 0);
            let game = c.lw(app + 0x84) as u32;
            let sync = c.read_object::<GameModule, _>(game, |g| g.input_sync);
            let v = gcall(c, 0x0023_7280, [sync, map])?; // InputSync_AddRemotePad
            with_player_fields(c, obj + OWN_FIELDS, |p| {
                p.input = v as u32;
                p.pad = 0;
            });
        }
        let rider = c.lw(obj + 0x18) as u32;
        gcall(c, 0x0011_bb40, [rider])?; // Rider_CreateFocusBox
        let rider = c.lw(obj + 0x18) as u32;
        gcall(c, 0x0011_bb98, [rider])?; // Rider_CreateRiderMetrix
        gcall(c, 0x0012_b498, [this, obj, i])?; // AI_ApplyPlayerRiderSettings
        let rider = c.lw(obj + 0x18) as u32;
        with_rider(c, rider, |r| r.boost_power_bar = 0.0);
        let slot_rider = c.read_object::<Ai, _>(this, |a| a.riders[slot]);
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
        let pslot = ai_slot(c, num as usize, 2)?;
        c.object::<Ai>(this).players[pslot] = obj;
        num += 1;
    }
    let c = cx.cpu();
    if c.lw(NET_OPT) != 0 {
        let host = c.lw(NET_OPT + 8) != 0;
        let (first, second): (i32, i32) = if host { (0, -2) } else { (-2, 0) };
        let [o0, o1] = c.read_object::<Ai, _>(this, |a| a.players);
        let r0 = c.lw(o0 + 0x18) as u32;
        with_rider(c, r0, |r| r.view_index = first);
        let r1 = c.lw(o1 + 0x18) as u32;
        with_rider(c, r1, |r| r.view_index = second);
    }
    gvcall(c, rm, 0xc, 1, &[])?;
    let a = c.object::<Ai>(this);
    a.players_allocated = id as i32;
    a.riders_allocated = num as i32;
    Ok(())
}

/// An index into an `Ai` table of `len` entries (the old code did not bound it): out of range
/// halts instead of reading past the struct.
fn ai_slot(c: &mut ssx3_ee_rt::Cpu, i: usize, len: usize) -> Result<usize, Unwound> {
    if i < len {
        return Ok(i);
    }
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, "AI_CreatePlayers: slot past the AI table");
    Err(Unwound)
}
