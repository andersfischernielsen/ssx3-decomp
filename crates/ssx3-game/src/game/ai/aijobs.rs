//! `Rider_Load`, `AI_Init` and `AI_CreatePlayers` as typed async functions of the worker's
//! `GameModule_Load` job (`docs/plans/single-loop.md`, milestone A). The control flow and the
//! locals are Rust; the guest objects (the AI, the riders, the players) are read and written
//! through their field offsets and the guest functions are called with `gcall`. The only await is
//! the frame sleep between rider load steps. They replace the register-level bodies as the job's
//! code; the differential reference is the generated body itself
//! (`ai_create_players_typed_matches` below).

use crate::call::{Flow, Unwound, gcall, gvcall};
use ssx3_ee_rt::exec::Ctx;
use ssx3_game_base::input::with_input;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, with_player_fields};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

#[cfg(test)]
thread_local! {
    /// Test seam (only setter: `ai_create_players_typed_matches`): `ai_create_players` calls
    /// the guest `Rider_Load` instead of awaiting the typed one, so the job and the generated
    /// body see the same callee.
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
    ssx3_game_ui::focusman::call_focus_man_reset(c, focus_man)?;
    ssx3_game_ai::dangerman::call_danger_man_reset(c, danger_man)?;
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
    ssx3_game_ai::race_state::call_ai_set_race_state(c, this, 1)?; // cAI_setAIState
    {
        let a = c.object::<Ai>(this);
        a.riders = [0; 6];
        a.mission_rider = 0;
        a.computers = [0; 5];
    }
    ssx3_game_ai::ai_15::call_ai_load_anim_data_sources(c)?; // cAI_loadAnims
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
    ssx3_game_ai::ai::call_ai_reset_riders(c, this, 1)?; // AI_ResetRiders
    c.object::<Ai>(this).podium_actors = [0; 2];
    Ok(())
}

/// `AI_CreatePlayers(self)` (0x1298e0, `cAI::initPlayers`): create a `Player` for each human
/// rider, wire its input (the local or the remote pad in a network game, else the pad of the
/// channel), give it a focus box, metrix and the race settings, load it, and assign its slot.
pub(crate) async fn ai_create_players(cx: &mut Ctx, this: u32) -> Flow {
    let c = cx.cpu();
    c.object::<Ai>(this).players = [0; 2];
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let rm = ssx3_game_be::library::call_be_library_get_interface(c, 0)?; // the race manager (BE interface 0)
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?; // BE interface 1: the player slots
    let gp = c.g[28][0] as u32;
    let app = c.lw(gp.wrapping_sub(0x848)) as u32;
    let _app_be = c.lw(app + 0x78) as u32;
    ssx3_game_be::library::call_be_library_get_interface(c, 7)?;
    let humans = c.lw(RACE_SETTINGS + 0x34) as i32;
    let (mut id, mut num) = (0u32, 0u32);
    for i in 0..humans.max(0) as u32 {
        let c = cx.cpu();
        let ch = ssx3_game_be::player_queries::call_pad_index(c, i)?;
        let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            0x1950,
            0x004a_0000 + 0x1108,
            0x8000_0000,
            0,
        )?;
        let obj = ssx3_game_ai::rider_25::call_player_ctor(c, mem, 1)?; // Player_ctor
        let rider = if obj == 0 { 0 } else { vbase(c, obj + 0x18) };
        let slot = ai_slot(c, i as usize, 6)?;
        c.object::<Ai>(this).riders[slot] = rider;
        with_rider(c, rider, |r| {
            r.ai_index = id as i32;
            r.view_index = id as i32;
        });
        let t = ssx3_game_be::beintplayer::call_be_new_player_int_get_control_map(c, id)?;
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
            with_input(c, input, |i| i.map = map);
            with_player_fields(c, obj + OWN_FIELDS, |p| {
                p.input = input;
                p.pad = device;
            });
            let r = c.read_object::<Ai, _>(this, |a| a.riders[slot]);
            with_rider(c, r, |r| r.view_index = id as i32);
        } else if !remote_pad {
            with_input(c, input, |i| i.map = map);
            let game = c.lw(app + 0x84) as u32;
            let sync = c.read_object::<GameModule, _>(game, |g| g.input_sync);
            let v = ssx3_game_main::gamestate_4::call_input_sync_add_local_pad(c, sync, input)?; // InputSync_AddLocalPad
            with_player_fields(c, obj + OWN_FIELDS, |p| {
                p.input = v as u32;
                p.pad = device;
            });
        } else {
            with_rider(c, rider, |r| r.is_local = 0);
            let game = c.lw(app + 0x84) as u32;
            let sync = c.read_object::<GameModule, _>(game, |g| g.input_sync);
            let v = ssx3_game_main::gamestate_3::call_input_sync_add_remote_pad(c, sync, map)?; // InputSync_AddRemotePad
            with_player_fields(c, obj + OWN_FIELDS, |p| {
                p.input = v as u32;
                p.pad = 0;
            });
        }
        let rider = vbase(c, obj + 0x18);
        ssx3_game_ai::rider_5::call_rider_create_focus_box(c, rider)?; // Rider_CreateFocusBox
        let rider = vbase(c, obj + 0x18);
        ssx3_game_ai::rider_25::call_rider_create_rider_metrix(c, rider)?; // Rider_CreateRiderMetrix
        ssx3_game_ai::ai_15::call_ai_apply_player_rider_settings(c, this, obj, i)?; // AI_ApplyPlayerRiderSettings
        let rider = vbase(c, obj + 0x18);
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
        ssx3_game_be::beintnewrace::call_be_new_race_int_set_rider_slot(c, id, id)?;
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

#[cfg(test)]
mod tests {

    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::{reg::*, sx};

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::{self, machine};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    // OC428 fixture, retained for this test from the deleted
    // `ssxscriptengine` test module (its only remaining user).

    /// Fixture controls (above the fakes' log, `DATA + 0x200000`).
    pub(crate) const OC428_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC428_MAGIC: u32 = 0x0c42_8c42;

    /// Forced results of fake callees, keyed by callee address.
    pub(crate) const OC428_FORCE: u32 = OC428_CTRL + 0x100;

    /// Scratch words the fakes' side effects read (`ReadFields` results...).
    pub(crate) const OC428_AUX: u32 = OC428_CTRL + 0x8000;

    /// Switch the gated fakes on for this machine.
    pub(crate) fn oc428_gate(c: &mut Cpu) {
        c.bus.write32(OC428_CTRL, OC428_MAGIC);
    }

    /// A fake callee: log (`fakes::fake`), then the forced result, then
    /// the callee-specific side effects.
    pub(crate) fn oc428_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let slot = OC428_FORCE + ((addr >> 2) % 0x7ff) * 8;
        if c.bus.read32(slot) != 0 {
            c.g[V0][0] = c.bus.read32(slot + 4) as u64;
        }
        match addr {
            // ScriptView_ReadFields(view, info): info = { count, first node }.
            0x0027_c8e0 => {
                let count = c.bus.read32(OC428_AUX);
                let first = c.bus.read32(OC428_AUX + 4);
                c.bus.write32(a1, count);
                c.bus.write32(a1 + 4, first);
            }
            // BELibrary_GetInterface(lib, n): the fixture's interface objects.
            0x0014_dd58 => {
                let w = if a1 == 0 {
                    OC428_AUX + 0x10
                } else {
                    OC428_AUX + 0x14
                };
                c.g[V0][0] = c.bus.read32(w) as u64;
            }
            // ComputerActorRider_ctor: a new object whose +0x18 is its rider.
            0x0010_8c80 => {
                let obj = c.g[V0][0] as u32;
                if obj != 0 {
                    c.bus.write32(obj + 0x18, OC428_AUX + 0x8000);
                }
            }
            // Rider_LoadStep(rider): the rider is loaded (state 7).
            // The load step: the rider loaded (the typed rider when it is held live).
            0x0011_c298 => ssx3_game_base::race::with_rider(c, a0, |r| r.load_step = 7),
            _ => {}
        }
    }

    macro_rules! oc428_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC428_CTRL) != OC428_MAGIC {
                        return fakes::fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc428_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once
            /// per process; with the gate off they run what the slots held).
            pub(crate) fn oc428_install_fakes() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name); )*
            }
        };
    }

    oc428_fakes! {
        (oc428_fake_00224da0, 0x0022_4da0, s05, OVERRIDE_00224DA0, f_00224da0__generated),
        (oc428_fake_00224df0, 0x0022_4df0, s05, OVERRIDE_00224DF0, f_00224df0__generated),
        (oc428_fake_00317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc428_fake_003660a8, 0x0036_60a8, s12, OVERRIDE_003660A8, f_003660a8__generated),
        (oc428_fake_00362cc8, 0x0036_2cc8, s12, OVERRIDE_00362CC8, f_00362cc8__generated),
        (oc428_fake_00230698, 0x0023_0698, s06, OVERRIDE_00230698, f_00230698__generated),
        (oc428_fake_002e4578, 0x002e_4578, s09, OVERRIDE_002E4578, f_002e4578__generated),
        (oc428_fake_002ea820, 0x002e_a820, s09, OVERRIDE_002EA820, f_002ea820__generated),
        (oc428_fake_00317670, 0x0031_7670, s10, OVERRIDE_00317670, f_00317670__generated),
        (oc428_fake_0039f9d8, 0x0039_f9d8, s13, OVERRIDE_0039F9D8, f_0039f9d8__generated),
        (oc428_fake_00277598, 0x0027_7598, s07, OVERRIDE_00277598, f_00277598__generated),
        (oc428_fake_002e4ce8, 0x002e_4ce8, s09, OVERRIDE_002E4CE8, f_002e4ce8__generated),
        (oc428_fake_002e4d70, 0x002e_4d70, s09, OVERRIDE_002E4D70, f_002e4d70__generated),
        (oc428_fake_002ebba8, 0x002e_bba8, s09, OVERRIDE_002EBBA8, f_002ebba8__generated),
        (oc428_fake_002ebe20, 0x002e_be20, s09, OVERRIDE_002EBE20, f_002ebe20__generated),
        (oc428_fake_0027c8e0, 0x0027_c8e0, s07, OVERRIDE_0027C8E0, f_0027c8e0__generated),
        (oc428_fake_00281ac8, 0x0028_1ac8, s07, OVERRIDE_00281AC8, f_00281ac8__generated),
        (oc428_fake_00281c68, 0x0028_1c68, s07, OVERRIDE_00281C68, f_00281c68__generated),
        (oc428_fake_003177f0, 0x0031_77f0, s10, OVERRIDE_003177F0, f_003177f0__generated),
        (oc428_fake_00317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc428_fake_00317e98, 0x0031_7e98, s10, OVERRIDE_00317E98, f_00317e98__generated),
        (oc428_fake_0030bac8, 0x0030_bac8, s10, OVERRIDE_0030BAC8, f_0030bac8__generated),
        (oc428_fake_002224a8, 0x0022_24a8, s05, OVERRIDE_002224A8, f_002224a8__generated),
        (oc428_fake_002224b8, 0x0022_24b8, s05, OVERRIDE_002224B8, f_002224b8__generated),
        (oc428_fake_00225b90, 0x0022_5b90, s05, OVERRIDE_00225B90, f_00225b90__generated),
        (oc428_fake_00226600, 0x0022_6600, s05, OVERRIDE_00226600, f_00226600__generated),
        (oc428_fake_003a6c68, 0x003a_6c68, s13, OVERRIDE_003A6C68, f_003a6c68__generated),
        (oc428_fake_003a6c98, 0x003a_6c98, s13, OVERRIDE_003A6C98, f_003a6c98__generated),
        (oc428_fake_003a9800, 0x003a_9800, s13, OVERRIDE_003A9800, f_003a9800__generated),
        (oc428_fake_00309b70, 0x0030_9b70, s10, OVERRIDE_00309B70, f_00309b70__generated),
        (oc428_fake_00144d70, 0x0014_4d70, s01, OVERRIDE_00144D70, f_00144d70__generated),
        (oc428_fake_00147220, 0x0014_7220, s01, OVERRIDE_00147220, f_00147220__generated),
        (oc428_fake_00147338, 0x0014_7338, s01, OVERRIDE_00147338, f_00147338__generated),
        (oc428_fake_00147398, 0x0014_7398, s01, OVERRIDE_00147398, f_00147398__generated),
        (oc428_fake_0014dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc428_fake_0014dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc428_fake_00108c80, 0x0010_8c80, s00, OVERRIDE_00108C80, f_00108c80__generated),
        (oc428_fake_0010c758, 0x0010_c758, s00, OVERRIDE_0010C758, f_0010c758__generated),
        (oc428_fake_0010c9a8, 0x0010_c9a8, s00, OVERRIDE_0010C9A8, f_0010c9a8__generated),
        (oc428_fake_0012b698, 0x0012_b698, s00, OVERRIDE_0012B698, f_0012b698__generated),
        (oc428_fake_00147290, 0x0014_7290, s01, OVERRIDE_00147290, f_00147290__generated),
        (oc428_fake_00147618, 0x0014_7618, s01, OVERRIDE_00147618, f_00147618__generated),
        (oc428_fake_0011bb40, 0x0011_bb40, s00, OVERRIDE_0011BB40, f_0011bb40__generated),
        (oc428_fake_00144bc0, 0x0014_4bc0, s01, OVERRIDE_00144BC0, f_00144bc0__generated),
        (oc428_fake_0022cce8, 0x0022_cce8, s05, OVERRIDE_0022CCE8, f_0022cce8__generated),
        (oc428_fake_0022d278, 0x0022_d278, s05, OVERRIDE_0022D278, f_0022d278__generated),
        (oc428_fake_0022d8d8, 0x0022_d8d8, s05, OVERRIDE_0022D8D8, f_0022d8d8__generated),
        (oc428_fake_002b6aa0, 0x002b_6aa0, s08, OVERRIDE_002B6AA0, f_002b6aa0__generated),
        (oc428_fake_002dbf80, 0x002d_bf80, s09, OVERRIDE_002DBF80, f_002dbf80__generated),
        (oc428_fake_00318260, 0x0031_8260, s10, OVERRIDE_00318260, f_00318260__generated),
        (oc428_fake_003182d8, 0x0031_82d8, s10, OVERRIDE_003182D8, f_003182d8__generated),
        (oc428_fake_00318448, 0x0031_8448, s10, OVERRIDE_00318448, f_00318448__generated),
        (oc428_fake_00318630, 0x0031_8630, s10, OVERRIDE_00318630, f_00318630__generated),
        (oc428_fake_003186d0, 0x0031_86d0, s10, OVERRIDE_003186D0, f_003186d0__generated),
        (oc428_fake_00334800, 0x0033_4800, s11, OVERRIDE_00334800, f_00334800__generated),
        (oc428_fake_00353ac0, 0x0035_3ac0, s11, OVERRIDE_00353AC0, f_00353ac0__generated),
        (oc428_fake_003a6928, 0x003a_6928, s13, OVERRIDE_003A6928, f_003a6928__generated),
        (oc428_fake_003e5398, 0x003e_5398, s14, OVERRIDE_003E5398, f_003e5398__generated),
        (oc428_fake_00117540, 0x0011_7540, s00, OVERRIDE_00117540, f_00117540__generated),
        (oc428_fake_001172e0, 0x0011_72e0, s00, OVERRIDE_001172E0, f_001172e0__generated),
        (oc428_fake_0011b698, 0x0011_b698, s00, OVERRIDE_0011B698, f_0011b698__generated),
        (oc428_fake_0010fcd8, 0x0010_fcd8, s00, OVERRIDE_0010FCD8, f_0010fcd8__generated),
        (oc428_fake_00270070, 0x0027_0070, s07, OVERRIDE_00270070, f_00270070__generated),
        (oc428_fake_0014f7a8, 0x0014_f7a8, s01, OVERRIDE_0014F7A8, f_0014f7a8__generated),
        (oc428_fake_00117520, 0x0011_7520, s00, OVERRIDE_00117520, f_00117520__generated),
        (oc428_fake_00120d58, 0x0012_0d58, s00, OVERRIDE_00120D58, f_00120d58__generated),
        (oc428_fake_00125958, 0x0012_5958, s00, OVERRIDE_00125958, f_00125958__generated),
        (oc428_fake_0011c298, 0x0011_c298, s00, OVERRIDE_0011C298, f_0011c298__generated),
    }

    /// `Player_ctor` (0x125c70) as the slot table has it (the port, run for real), then, with the
    /// gate on, the new player's own fields (`+0xdf0`) released to guest memory. The port adopts
    /// them as a typed object held live; the old `AI_CreatePlayers` stores the player's input and
    /// pad there with raw `sw`, which the live object's flush would overwrite (the old side then
    /// ended with zeros where its stores were). The typed side writes them through
    /// `with_player_fields`, which lands in guest memory either way.
    fn player_ctor_released(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        fakes::fall_back(c);
        if c.bus.read32(OC428_CTRL) != OC428_MAGIC || c.pc != ra {
            return;
        }
        let this = c.g[V0][0] as u32;
        if this != 0 {
            c.release_object(this.wrapping_add(ssx3_game_base::race::rider_owner::OWN_FIELDS));
        }
    }

    pub(crate) fn oc428_force(c: &mut Cpu, addr: u32, v: u32) {
        let slot = OC428_FORCE + ((addr >> 2) % 0x7ff) * 8;
        c.bus.write32(slot, 1);
        c.bus.write32(slot + 4, v);
    }

    /// The race-setup interfaces the AI creators use: `BELibrary_GetInterface`
    /// (fake) returns these two objects, each with an `update` method (a
    /// vtable slot at `+8`, delta and a fake target).
    pub(crate) fn oc428_interfaces(c: &mut Cpu, r: &mut Rng) -> (u32, u32) {
        let (rm, iface, vt) = (DATA + 0x5_1000, DATA + 0x5_1100, DATA + 0x5_1200);
        c.bus.write32(OC428_AUX + 0x10, rm);
        c.bus.write32(OC428_AUX + 0x14, iface);
        for o in [rm, iface] {
            c.bus.write32(o + 0xc, vt);
        }
        c.bus.write16(vt + 8, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(vt + 0xc, FAKE + 0x10);
        (rm, iface)
    }

    fn oc428_create_players_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1298e0, 24);
        c.pc = 0x0012_98e0;
        oc428_gate(c);
        let this = DATA + 0x5_0000;
        let (app, game, sync, pad) = (
            DATA + 0x5_2000,
            DATA + 0x5_2200,
            DATA + 0x5_8000,
            DATA + 0x5_2800,
        );
        fill(c, &mut r, this, 0x40);
        fill(c, &mut r, app, 0x80);
        fill(c, &mut r, pad + 0x2ee0, 0x20);
        oc428_interfaces(c, &mut r);
        let network = (seed / 4) % 2 == 1;
        let host = (seed / 8) % 2 == 1;
        let players = if network { 2 } else { (seed / 16) % 3 };
        let (ch, ctrl) = (seed % 2, (seed / 2) % 2);
        c.bus.write32(0x0053_4b30, network as u32);
        c.bus.write32(0x0053_4b38, host as u32);
        c.bus.write32(0x0053_5bfc, players);
        c.bus.write32(GAME_GP - 0x848, app);
        c.bus.write32(GAME_GP - 0x850, pad);
        // The timer's rates, which its set-up writes in the game: the 60 Hz hsyncs per second
        // and 60 ticks a second (`Rider_Load`'s tick is a frame).
        c.bus.write32(0x0045_0da0, 0x3d86);
        c.bus.write32(0x0045_0dc8, 60);
        c.bus.write32(app + 0x84, game);
        c.bus.write32(game + 0x7c, sync);
        c.bus.write32(sync + 4, 1 + r.next_u32() % 3);
        c.bus.write32(sync, r.next_u32() & 0xffff);
        c.bus.write32(sync + 0x10, r.next_u32() & 3);
        for k in 0..2u32 {
            c.bus
                .write32(app + 0xb0 + 4 * k, DATA + 0x5_2400 + 0x100 * k);
            fill(c, &mut r, DATA + 0x5_2400 + 0x100 * k, 4);
        }
        oc428_force(c, 0x0014_7290, ch);
        oc428_force(c, 0x0014_7618, ctrl);
        c.g[A0][0] = sx(this);
    }

    /// The typed job as a guest function: it returns to the caller (`ra`) when the job finished,
    /// or stops where a fake unwound it (the job's `pc` at its error: the executor puts the
    /// caller's registers back after each poll), as the old body does.
    fn ai_create_players_typed(c: &mut Cpu) {
        let this = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        let prev = super::RIDER_LOAD_AS_CALL.with(|f| f.replace(true));
        let result = std::rc::Rc::new(std::cell::RefCell::new(None));
        let capture = result.clone();
        crate::difftest::run_job(c, move |mut cx| async move {
            let end = super::ai_create_players(&mut cx, this).await;
            let end = end.map_err(|_| cx.cpu().pc);
            *capture.borrow_mut() = Some(end);
        });
        super::RIDER_LOAD_AS_CALL.with(|f| f.set(prev));
        let end = result.borrow_mut().take().expect("job did not run");
        c.pc = match end {
            Ok(()) => ra,
            Err(pc) => pc,
        };
    }

    /// The generated `AI_CreatePlayers` against the typed async job
    /// (`aijobs::ai_create_players`): 0-2 players, local and network games
    /// (host or client; two players), controller and pad-cache ids 0-1.
    /// The interfaces, the rider/player base constructors and the allocator
    /// are fakes; `Player_ctor`, `Rider_CreateRiderMetrix`,
    /// `AI_ApplyPlayerRiderSettings`, `Rider_Load` and the
    /// `InputSync_Add*Pad` calls run for real (the load step fake marks the
    /// rider loaded; the player's own fields are released after the constructor,
    /// [`player_ctor_released`]). The guest-load seam (`RIDER_LOAD_AS_CALL`) makes the
    /// job call the guest `Rider_Load` the generated body calls, so the two
    /// see the same callee; the typed sleep loop is covered by the job's own
    /// runs, not here.
    #[test]
    fn ai_create_players_typed_matches() {
        // The fixture hooks the override slots for the whole process, so
        // it runs alone in a child of this test binary (as the old test
        // did): a hook installed mid-suite would reach the other tests.
        const CHILD_ENV: &str = "SSX3_OC428_AIJOBS_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let path = format!(
                "{}::ai_create_players_typed_matches",
                module_path!().split_once("::").map_or("", |p| p.1)
            );
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([path.as_str(), "--exact", "--test-threads=1", "--nocapture"])
                .env(CHILD_ENV, "1")
                .output()
                .unwrap();
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success() && text.contains("1 passed"),
                "child run of {path}:\n{text}"
            );
            return;
        }
        oc428_install_fakes();
        fakes::hook(0x0012_5c70, player_ctor_released);
        fakes::boundary(ai_create_players_typed, 96, &oc428_create_players_setup);
    }
}
