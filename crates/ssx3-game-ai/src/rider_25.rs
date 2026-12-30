//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-25`): `Rider_DetachFromScript`
//! (`cRider::onEndObjectUse`), `Rider_OnScriptSoundEvent` (`onInSeqKeyEvent`),
//! `Rider_CreateRiderMetrix`, `Player_ctor`, `Rider_dtor`, `Rider_Load`, `Rider_GetSubStateName`,
//! `Rider_GetControlInput`, `Rider_UpdateFX`, `Rider_ApplyDefaultIrradiance`, `Rider_RenderFX` and
//! `Rider_DrawScreenOverlay`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`/`with_rider`), the
//! player's `_vb$` words (`P_BASE_PTRS`) through `vbase`/`set_vbase`; the rest of the player,
//! the graphics manager and the rider's vtable/script-object words (`+0x6c0..0x6e8`) stay in guest
//! RAM at their layout, through the named offsets below. Locals are Rust values. Buffers a register-level callee fills or reads
//! (`ScriptAnim_GetEvents`' info record, `Irradiance_BuildSH`'s coefficients) are lent guest
//! memory ([`ssx3_game_base::scratch::lend`]) of the size the old frame gave them (below its
//! lowest register save).
//! `Player_ctor` keeps its quirk: a player built as a base (`in_charge == 0`) stores pointers to
//! two vtable copies on its own stack frame into the rider (the compiler's virtual-base fix-up);
//! the copies are laid out in a frame of the old size (`0x140`) so the pointers are the same.
//!
//! Floats: nothing is computed. `Rider_DrawScreenOverlay` leaves the six viewport floats in
//! `f12`..`f17` (exactly what the old body leaves for `SetViewportOrthographic`) and `f12 = 0`
//! for `Rider_DetachFromScript`'s `Audio_StopSound` calls.
//!
//! Not reproduced on purpose: cycle charges, the old frames' register saves, FPR/GPR leftovers
//! (`t0`..`t3`, `a3` = the graphics manager, `f20`), the argument registers the old bodies left
//! stale for callees that do not read them, and the stack scratch words that were written and
//! overwritten (`Rider_DrawScreenOverlay`'s `2.0f, 2.0f` pair on the stack). The `ldl`/`ldr`
//! copies are unaligned doubleword copies in the same order. Kernel services: none (`Rider_Load`
//! yields through `THREAD_yieldticks`, which is typed and lets the load proceed; its loop halts
//! with a message after a very large number of rounds instead of spinning forever).

use crate::abi::set_ret;
use crate::call::{Unwound, gcall, gvcall};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase};
use ssx3_game_base::font::with_font;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{EventEntry, read_event_entry, read_script_player_entity};
use ssx3_game_base::profile_bolts::bolt_slot;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, PlayerFields, with_player_fields};
use ssx3_game_base::race::{Ai, GameModule, RiderMetrix, read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `void ScriptObj_Stop(void* scriptObj)` (the rider's script-object base, `rider + 0x6d0`).
const SCRIPT_OBJ_STOP: u32 = 0x0028_03f0;
/// `Audio* Audio_GetInstance()` (the value of `gp + 0x410`).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `int Audio_BeginRiderScript(Audio*)` (answers 1).
const AUDIO_BEGIN_RIDER_SCRIPT: u32 = 0x002a_1bd0;
/// `void AnimModel_SetChannelWeight(model, channel, value)` and `..._SetChannelOn(model, channel,
/// on)`.
const ANIM_SET_CHANNEL_A: u32 = 0x0030_ea80;
const ANIM_SET_CHANNEL_B: u32 = 0x0030_e9e0;
/// `Record* Item_GetRecord(void* x)`; the byte at `+6` says the rider has script items.
const GET_RECORD: u32 = 0x0027_c958;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `void Bank_StopSound(Bank* bank, int id, int flag, float fade)` (`f12` = the fade time).
const BANK_STOP_SOUND: u32 = 0x002a_d5f0;
/// `void ScriptRider_ReadFields(cScriptPlayerEntity* entity, tSSXFrameActor* out)`
/// (`GetSSXActorFrame`): the speech-event count at `out+0x10`, the event array (typed
/// [`EventEntry`] records in the InSeq heap) at `out+0x14`.
const GET_EVENTS: u32 = 0x0027_c9b0;
/// `void Audio_PlayRiderSound(Audio*, int id, Rider*)` and `..._WithArg(Audio*, id, Rider*, v)`.
const AUDIO_PLAY_SOUND: u32 = 0x002a_1b58;
const AUDIO_PLAY_SOUND_ARG: u32 = 0x002a_1b88;
/// `int Sound_Lookup(table, byte, handle->word8)`.
const SOUND_LOOKUP: u32 = 0x0027_9f18;
/// `SSXAudioSystem_KillRiderTimers` through its wrapper `(audio, rider)`.
const AUDIO_KILL_RIDER_TIMERS: u32 = 0x0028_9af8;
const SCRIPT_BASE_RESET: u32 = 0x0028_3228;
/// `void Handler_Delete(h, flags)`, `void Overlay_Delete(o, flags)`, `Rider_dtorFree(o, flags)`,
/// `FocusMan_RemoveFocusBox(man, box)` and `void Fx_Delete(fx, flags)`.
const HANDLER_DELETE: u32 = 0x0030_d540;

// --- Guest struct offsets. ----------------------------------------------------------------------

/// The rider's words the typed `Rider` does not name: vtables, the script-object base and the
/// item record handle (`+0x6d8`).
const R_SCRIPT_OBJ: u32 = 0x6d0;
const R_ITEM_HANDLE: u32 = 0x6d8;
const R_VTBL_6C0: u32 = 0x6c0;
const R_VTBL_6E8: u32 = 0x6e8;
const R_SCRIPT_BASE: u32 = 0x6dc;
/// The loaded state of `Rider_LoadStep`.
const RIDER_LOADED: u32 = 7;

/// The player: the rider it embeds (a virtual base at `+0xe10`), its vtable word, the replay
/// cache fields.
const P_RIDER: u32 = 0x18;
const P_RIDER_BASE: u32 = 0xe10;
const P_VTBL: u32 = 0xde8;
/// Every field of the player that points at its virtual base, a `VbPtr` (set in program order).
const P_BASE_PTRS: [u32; 31] = [
    0xd20, 0xc70, 0xb40, 0xb00, 0xaf0, 0xad0, 0x9c0, 0x610, 0x520, 0x470, 0x3b0, 0x3a0, 0x398,
    0x384, 0x364, 0x358, 0x340, 0x2b8, 0x2a4, 0x288, 0x224, 0x200, 0x1f0, 0x1e4, 0x1c0, 0x1b0,
    0x100, 0xa0, 0x70, 0x24, 0x18,
];
/// The vtables the constructors store, and the two the in-place copies are taken from.
const VT_PLAYER: u32 = 0x0045_8338;
const VT_RIDER_458360: u32 = 0x0045_8360;
const VT_RIDER_4583A8: u32 = 0x0045_83a8;
const VT_RIDER_459B90: u32 = 0x0045_9b90;
const VT_RIDER_459BD0: u32 = 0x0045_9bd0;
const VT_RIDER_459C18: u32 = 0x0045_9c18;
const VT_RIDER_459CC8: u32 = 0x0045_9cc8;
const VT_BASE_481FD8: u32 = 0x0048_1fd8;
const VT_BASE_482018: u32 = 0x0048_2018;
/// The in-place copies: `0x48` bytes of the first table and `0xb0` of the second (starting `0x48`
/// after it), and the halfword fix-ups of the second (offset in the table, offset in the copy).
const COPY_A: u32 = 0x48;
const COPY_B: u32 = 0xb0;
const COPY_B_AT: u32 = 0x50;
const FRAME_PLAYER_CTOR: u32 = 0x140;
const FIXUPS_B: [(u32, u32); 6] = [
    (0x08, 0x58),
    (0x80, 0xd0),
    (0x88, 0xd8),
    (0x90, 0xe0),
    (0x98, 0xe8),
    (0xa0, 0xf0),
];

/// `gp`-relative words: the graphics manager (`gp - 0x854`), the game object (`gp - 0x848`), the
/// sound table (`gp - 0x84c`), the HUD-disabled toggle (`gp + 0x1450`).
const GP_GFX: u32 = 0x854;
const GP_GAME: u32 = 0x848;
const GP_SOUND_TABLE: u32 = 0x84c;
const GP_HUD_OFF: u32 = 0x1450;

/// The graphics manager: its vtable pointer, the draw-state stack top, the stack element size and
/// the default draw state / identity matrix the overlay pass pushes.
const GM_VTABLE: u32 = 0x10d8;
const GM_STATE_TOP: u32 = 0xe84;
const STATE_SIZE: u32 = 0x14;
const DEFAULT_DRAW_STATE: u32 = 0x0050_1420;
const MATRIX_IDENTITY: u32 = 0x004f_f1a0;
/// Graphics manager vtable slots (entry index = byte offset / 8).
const VT_PUSH_VIEWPORT: u32 = 0xa8 / 8;
const VT_POP_VIEWPORT: u32 = 0xb0 / 8;
const VT_SET_VIEWPORT_ORTHO: u32 = 0xd0 / 8;
const VT_PUSH_VIEW: u32 = 0xf8 / 8;
const VT_POP_VIEW: u32 = 0x100 / 8;
const VT_SET_VIEW1: u32 = 0x110 / 8;
const VT_SET_IRRADIANCE: u32 = 0x228 / 8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Call a graphics manager vtable slot (`this = gm + delta`).
fn gm_call(c: &mut Cpu, slot: u32, args: &[u32]) -> R<u32> {
    let a = gp(c).wrapping_sub(GP_GFX);
    let gm = rd32(c, a);
    gvcall(c, gm, GM_VTABLE, slot, args)
}

// --- Rider_DetachFromScript. -------------------------------------------------------------------

/// `void Rider_DetachFromScript(Rider* r)` (0x123b48): stop the script object, reset the rider,
/// tell the audio system (if a script sound is active), clear the script fields and animation
/// channels, switch off the channels of the character's script items and stop the four script
/// sounds.
pub fn rider_detach_from_script(c: &mut Cpu, rider: u32) -> R<()> {
    gcall(c, SCRIPT_OBJ_STOP, [rider.wrapping_add(R_SCRIPT_OBJ)])?;
    crate::rider_23::call_rider_reset(c, rider)?;
    if read_rider(c, rider, |x| x.has_triggered_speech_events) != 0 {
        let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
        gcall(c, AUDIO_BEGIN_RIDER_SCRIPT, [audio])?;
    }
    with_rider(c, rider, |x| {
        x.nis_show_board_visual_fx = 0;
        x.last_speed = 0.0;
        x.is_in_nis = 0;
        x.hidden_nis = 0;
        x.on_ground_nis = 1;
    });
    let channels = [
        (ANIM_SET_CHANNEL_A, 5),
        (ANIM_SET_CHANNEL_A, 6),
        (ANIM_SET_CHANNEL_A, 8),
        (ANIM_SET_CHANNEL_A, 9),
        (ANIM_SET_CHANNEL_A, 0xb),
        (ANIM_SET_CHANNEL_B, 4),
        (ANIM_SET_CHANNEL_B, 7),
    ];
    for (f, id) in channels {
        let model = read_rider(c, rider, |x| x.anim_model);
        gcall(c, f, [model, id, 0])?;
    }
    let handle = rd32(c, rider.wrapping_add(R_ITEM_HANDLE));
    let record = gcall(c, GET_RECORD, [handle])?;
    if c.lb(record.wrapping_add(6)) != 0 {
        let be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        let iface = gcall(c, BE_GET_INTERFACE, [be, 9])?;
        let table = ssx3_game_visualfx::lensfx::call_bolts_get_db(c)?;
        let ai = read_rider(c, rider, |x| x.ai_index) as u32;
        let db = ssx3_game_be::belibrary::call_beb_bolt_int_get_rider_profile_data(c, iface, ai)?;
        let character = crate::rider_16::call_rider_get_character(c, rider)?;
        let mut left =
            ssx3_game_be::belibrary_2::call_bolts_get_char_bolt_count(c, table, character)? as i32;
        let mut entry = ssx3_game_visualfx::lensfx::call_bolts_get_char_bolts(c, table, character)?;
        if left > 0 {
            loop {
                let id = c.lb(entry.wrapping_add(0x10)) as i8;
                if id >= 0 && rd32(c, entry.wrapping_add(0x34)) & 0x40 != 0 {
                    // The item's record in the database (`null` when its index is negative:
                    // the flags are then read at address 2, as the old body did). The index map
                    // is the profile's "Profile Bolts Map" (typed state).
                    let index = c.lh(entry.wrapping_add(4)) as u32;
                    let table_ptr = rd32(c, db.wrapping_add(0x288));
                    let slot = bolt_slot(c, table_ptr, index);
                    let item = if slot < 0 {
                        0
                    } else {
                        db.wrapping_add((slot as u32) << 2).wrapping_add(0x290)
                    };
                    if c.lhu(item.wrapping_add(2)) & 0x10 != 0 {
                        for on in 0..4 {
                            let model = read_rider(c, rider, |x| x.anim_model);
                            ssx3_game_animation::animmodel::call_show_part(
                                c, model, id as u32, on,
                            )?;
                        }
                    }
                }
                left = left.wrapping_sub(1);
                entry = entry.wrapping_add(0x38);
                if left == 0 {
                    break;
                }
            }
        }
    }
    // Stop the four script sounds (the f12 the audio call reads is 0.0, as `mtc1 zero, f12`).
    for slot in 0..4 {
        let sound = read_rider(c, rider, |x| x.sound_handles[slot]);
        if sound >= 0 {
            let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
            // `cMusicSys`'s `_vb$` word, then the virtual base's own (typed once adopted).
            let v1 = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
            let bank = vbase(c, v1).wrapping_add(0x1d8);
            let id = read_rider(c, rider, |x| x.sound_handles[slot]) as u32;
            c.f[12] = 0;
            gcall(c, BANK_STOP_SOUND, [bank, id, 1])?;
        }
        with_rider(c, rider, |x| x.sound_handles[slot] = -1);
    }
    Ok(())
}

fn a_rider_detach_from_script(c: &mut Cpu) {
    adapt(c, e_rider_detach_from_script)
}

fn e_rider_detach_from_script(c: &mut Cpu, a: &Args) -> Done {
    rider_detach_from_script(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_OnScriptSoundEvent. ----------------------------------------------------------------

/// `void Rider_OnScriptSoundEvent(Rider* r, cScriptPlayerEntity* handle, ..., int flags)`
/// (0x123e30, `cRider::OnInSeqKeyEvent`): with bit 4 of `flags` set, play every speech event of
/// the entity's frame: ids below 100 (other than 0x66) as rider sounds, ids from 100 as rider
/// sounds with the subject rider (`GetSubjectRider(engine, *custom, entity->mpOwner)`). The
/// rider's sound-active flag is set after each. The events and the entity are typed InSeq heap
/// objects (one read each).
pub fn rider_on_script_sound_event(c: &mut Cpu, rider: u32, handle: u32, flags: u32) -> R<()> {
    if flags & 0x10 == 0 {
        return Ok(());
    }
    // The event record the callee fills: `count` at `+0x10`, the events at `+0x14` (the old
    // frame's locals end at its first register save, `sp + 0x30`).
    lend(c, 0x30, |c, info| {
        gcall(c, GET_EVENTS, [handle, info])?;
        let count = rd32(c, info.wrapping_add(0x10)) as i32;
        if count <= 0 {
            return Ok(());
        }
        let mut i: u32 = 0;
        loop {
            let events = rd32(c, info.wrapping_add(0x14));
            let at = events.wrapping_add(i.wrapping_mul(EventEntry::SIZE));
            let (ev, arg_ptr) = read_event_entry(c, at, |e| (e.event_id as u32, e.custom));
            if ev != 0x66 {
                if (ev as i32) < 100 {
                    let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
                    gcall(c, AUDIO_PLAY_SOUND, [audio, ev, rider])?;
                } else {
                    let ev = ev.wrapping_sub(100);
                    let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
                    let g = gp(c);
                    let table = rd32(c, g.wrapping_sub(GP_SOUND_TABLE));
                    let byte = c.lb(arg_ptr) as u32;
                    let word8 = read_script_player_entity(c, handle, |e| e.owner);
                    let v = gcall(c, SOUND_LOOKUP, [table, byte, word8])?;
                    gcall(c, AUDIO_PLAY_SOUND_ARG, [audio, ev, rider, v])?;
                }
                with_rider(c, rider, |x| x.has_triggered_speech_events = 1);
            }
            i = i.wrapping_add(1);
            let count = rd32(c, info.wrapping_add(0x10)) as i32;
            if !((i as i32) < count) {
                return Ok(());
            }
        }
    })
}

fn a_rider_on_script_sound_event(c: &mut Cpu) {
    adapt(c, e_rider_on_script_sound_event)
}

fn e_rider_on_script_sound_event(c: &mut Cpu, a: &Args) -> Done {
    rider_on_script_sound_event(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

// --- Rider_CreateRiderMetrix. -----------------------------------------------------------------

/// `void Rider_CreateRiderMetrix(Rider* r)` (0x11bb98): allocate (0x1cc bytes, named) and build
/// the rider's metrix object, store it at `+0x790` and let it set up its HUD effects.
pub fn rider_create_rider_metrix(c: &mut Cpu, rider: u32) -> R<()> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x1cc, 0x0045_7970, 0, 0)?;
    let metrix = crate::ridermetrix_7::call_ctor(c, mem, 0, 0, 0)?;
    with_rider(c, rider, |x| x.metrix = metrix);
    // The metrix is a typed object from here on.
    c.object::<RiderMetrix>(metrix);
    crate::ridermetrix_6::call_init_hudfx(c, metrix, rider)?;
    Ok(())
}

fn a_rider_create_rider_metrix(c: &mut Cpu) {
    adapt(c, e_rider_create_rider_metrix)
}

fn e_rider_create_rider_metrix(c: &mut Cpu, a: &Args) -> Done {
    rider_create_rider_metrix(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Player_ctor. ------------------------------------------------------------------------------

/// Copy `bytes` bytes (a multiple of 8) from `from` to `to`, doubleword by doubleword.
fn copy_dwords(c: &mut Cpu, from: u32, to: u32, bytes: u32) {
    for k in (0..bytes).step_by(8) {
        let v = c.ld(from.wrapping_add(k));
        c.sd(to.wrapping_add(k), v);
    }
}

/// `Player* Player_ctor(Player* this, int in_charge)` (0x125c70): with `in_charge`, point every
/// virtual-base field at the embedded rider (`this + 0xe10`) and construct it; always construct
/// the base, store the rider's vtables and the player's own, clear three words, and create the
/// replay cache. Without `in_charge` the rider's two vtable pointers go to copies of the vtables
/// on this call's stack frame, with the first halfword of selected entries (the `this`
/// adjustments) corrected for the distance between the player and the rider's base. Returns
/// `this`.
pub fn player_ctor(c: &mut Cpu, this: u32, in_charge: u32) -> R<u32> {
    if in_charge != 0 {
        let rider = this.wrapping_add(P_RIDER_BASE);
        for off in P_BASE_PTRS {
            set_vbase(c, this.wrapping_add(off), rider);
        }
        crate::rider_24::call_rider_ctor(c, rider)?;
    }
    crate::computer_12::call_rider_base_ctor(c, this, 0)?;
    // The player's own fields after the handler are a typed object from here on.
    c.object::<PlayerFields>(this.wrapping_add(OWN_FIELDS));
    let rider = vbase(c, this.wrapping_add(P_RIDER));
    wr32(c, rider.wrapping_add(R_VTBL_6E8), VT_RIDER_458360);
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ), VT_RIDER_459B90);
    wr32(c, rider.wrapping_add(R_VTBL_6C0), VT_RIDER_4583A8);
    if in_charge == 0 {
        // The copies go into lent memory of the old frame's size, so the links the rider keeps
        // into it have their old values.
        lend(c, FRAME_PLAYER_CTOR, |c, frame| {
            copy_dwords(c, VT_RIDER_458360, frame, COPY_A);
            let rider = vbase(c, this.wrapping_add(P_RIDER));
            wr32(c, rider.wrapping_add(R_VTBL_6E8), frame);
            let base = vbase(c, this.wrapping_add(P_RIDER)).wrapping_sub(P_RIDER_BASE);
            let delta = this.wrapping_sub(base);
            let fix = c.lhu(VT_RIDER_458360.wrapping_add(8)) as u32;
            c.sh(frame.wrapping_add(8), fix.wrapping_add(delta) as u64);
            let second = frame.wrapping_add(COPY_B_AT);
            copy_dwords(c, VT_RIDER_4583A8, second, COPY_B);
            let rider = vbase(c, this.wrapping_add(P_RIDER));
            wr32(c, rider.wrapping_add(R_VTBL_6C0), second);
            for (from, to) in FIXUPS_B {
                let half = c.lhu(VT_RIDER_4583A8.wrapping_add(from)) as u32;
                c.sh(frame.wrapping_add(to), half.wrapping_add(delta) as u64);
            }
            Ok(())
        })?;
    }
    wr32(c, this.wrapping_add(P_VTBL), VT_PLAYER);
    // The pad and the two vibration levels are cleared.
    with_player_fields(c, this.wrapping_add(OWN_FIELDS), |p| {
        p.pad = 0;
        p.vibration_bump = 0.0;
        p.vibration_rumble = 0.0;
    });
    let rider = vbase(c, this.wrapping_add(P_RIDER));
    with_rider(c, rider, |x| x.is_human = 1);
    let g = gp(c);
    let game = rd32(c, g.wrapping_sub(GP_GAME));
    let a = rd32(c, game.wrapping_add(0x84));
    let settings = c.read_object::<GameModule, _>(a, |g| g.replay);
    let replay = ssx3_game_replay::replaycache::call_player_alloc_replay_cache(c, settings)?;
    with_player_fields(c, this.wrapping_add(OWN_FIELDS), |p| {
        p.replay_cache = replay
    });
    Ok(this)
}

fn a_player_ctor(c: &mut Cpu) {
    adapt(c, e_player_ctor)
}

fn e_player_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(player_ctor(c, a.w(0), a.w(1))?))
}

// --- Rider_dtor. -------------------------------------------------------------------------------

/// `void Rider_dtor(Rider* r, int flags)` (0x11b978): set the destructor-time vtables, kill the
/// rider's audio timers and script base, delete the owned objects (virtual deletes with flag 3,
/// buffers freed), remove the focus box, restore the base vtables, and free the rider itself
/// when bit 0 of `flags` is set.
pub fn rider_dtor(c: &mut Cpu, rider: u32, flags: u32) -> R<()> {
    wr32(c, rider.wrapping_add(R_VTBL_6C0), VT_RIDER_459C18);
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ), VT_RIDER_459B90);
    wr32(c, rider.wrapping_add(R_VTBL_6E8), VT_RIDER_459BD0);
    let script = rider.wrapping_add(R_SCRIPT_BASE);
    let audio = gcall(c, AUDIO_GET_INSTANCE, [])?;
    gcall(c, AUDIO_KILL_RIDER_TIMERS, [audio, rider])?;
    ssx3_game_visualfx::boardwakefx::call_script_obj_unregister(c, script)?;
    let obj = read_rider(c, rider, |x| x.rider_anim);
    if obj != 0 {
        gvcall(c, obj, 0x58, 1, &[3])?;
    }
    let obj = read_rider(c, rider, |x| x.anim_model);
    if obj != 0 {
        gcall(c, HANDLER_DELETE, [obj, 3])?;
    }
    let obj = read_rider(c, rider, |x| x.sphere_tree);
    if obj != 0 {
        ssx3_game_intersect::riderspheretree::call_rider_sphere_tree_dtor(c, obj, 3, 0, 0)?;
    }
    let (first, second) = read_rider(c, rider, |x| (x.track_path_hint, x.ai_path_hint));
    for p in [first, second] {
        ssx3_game_mem::delete::call_builtin_delete_a(c, p)?;
    }
    let obj = read_rider(c, rider, |x| x.air_predictor);
    if obj != 0 {
        crate::computer_4::call_rider_dtor_free(c, obj, 3)?;
    }
    let focus = read_rider(c, rider, |x| x.focus_box);
    if focus != 0 {
        let g = gp(c);
        let game = rd32(c, g.wrapping_sub(GP_GAME));
        let a = rd32(c, game.wrapping_add(0x84));
        let b = c.read_object::<GameModule, _>(a, |g| g.ai);
        let man = c.read_object::<Ai, _>(b, |ai| ai.focus_man);
        ssx3_game_ui::focusman::call_focus_man_remove_focus_box(c, man, focus)?;
    }
    let p = read_rider(c, rider, |x| x.focus_box);
    ssx3_game_mem::delete::call_builtin_delete_a(c, p)?;
    let obj = read_rider(c, rider, |x| x.metrix);
    if obj != 0 {
        crate::ridermetrix_7::call_dtor(c, obj, 3, 0, 0)?;
    }
    for field in 0..3 {
        let p = read_rider(c, rider, |x| {
            [x.overlap_list, x.wall_hint, x.line_hint][field]
        });
        ssx3_game_mem::delete::call_builtin_delete_a(c, p)?;
    }
    let obj = read_rider(c, rider, |x| x.bolt_on_fx);
    if obj != 0 {
        gvcall(c, obj, 0xc4, 1, &[3])?;
    }
    let obj = read_rider(c, rider, |x| x.attached_emitter_fx);
    if obj != 0 {
        gvcall(c, obj, 0xa4, 1, &[3])?;
    }
    let obj = read_rider(c, rider, |x| x.shadow);
    if obj != 0 {
        ssx3_game_render::particle_3::call_boader_shadow_dtor(c, obj, 3)?;
    }
    wr32(c, rider.wrapping_add(R_VTBL_6E8), VT_BASE_482018);
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ), VT_BASE_481FD8);
    gcall(c, SCRIPT_BASE_RESET, [script, 0])?;
    wr32(c, rider.wrapping_add(R_VTBL_6C0), VT_RIDER_459CC8);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, rider)?;
    }
    Ok(())
}

fn a_rider_dtor(c: &mut Cpu) {
    adapt(c, e_rider_dtor)
}

fn e_rider_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- Rider_Load. -------------------------------------------------------------------------------

/// The most rounds `Rider_Load` waits for the load to finish (a load takes a few hundred).
const LOAD_ROUNDS: u32 = 1 << 24;

/// `void Rider_Load(Rider* r, int immediate)` (0x11c230): with `immediate` one `Rider_LoadStep`;
/// otherwise step until the load state reaches 7, yielding one tick between steps.
pub fn rider_load(c: &mut Cpu, rider: u32, immediate: u32) -> R<()> {
    if immediate != 0 {
        crate::rider_22::call_rider_load_step(c, rider)?;
        return Ok(());
    }
    if read_rider(c, rider, |x| x.load_step) as u32 != RIDER_LOADED {
        let mut rounds = 0u32;
        loop {
            crate::rider_22::call_rider_load_step(c, rider)?;
            ssx3_game_sys::eafile::call_adapt_yieldticks(c, 1)?;
            if read_rider(c, rider, |x| x.load_step) as u32 == RIDER_LOADED {
                break;
            }
            rounds += 1;
            if rounds > LOAD_ROUNDS {
                (c.hooks.fatal)(c, 0x0011_c268, "Rider_Load: the load never finishes");
                return Err(Unwound);
            }
        }
    }
    Ok(())
}

fn a_rider_load(c: &mut Cpu) {
    adapt(c, e_rider_load)
}

fn e_rider_load(c: &mut Cpu, a: &Args) -> Done {
    rider_load(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- The one-call wrappers. --------------------------------------------------------------------

/// `const char* Rider_GetSubStateName(Rider* r)` (0x11fef8): the handler's sub-state name.
pub fn rider_get_sub_state_name(c: &mut Cpu, rider: u32) -> R<u32> {
    let handler = read_rider(c, rider, |x| x.rider_handler);
    ssx3_game_visualfx::worldlightman::call_rider_base_get_sub_state_name(c, handler)
}

fn a_rider_get_sub_state_name(c: &mut Cpu) {
    adapt(c, e_rider_get_sub_state_name)
}

fn e_rider_get_sub_state_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_get_sub_state_name(c, a.w(0))?))
}

/// `void Rider_GetControlInput(Rider* r, Input* input)` (0x11ff18): the handler's virtual method
/// at vtable `+0xde8`, entry 1, with the input record.
pub fn rider_get_control_input(c: &mut Cpu, rider: u32, input: u32) -> R<()> {
    let handler = read_rider(c, rider, |x| x.rider_handler);
    gvcall(c, handler, 0xde8, 1, &[input])?;
    Ok(())
}

fn a_rider_get_control_input(c: &mut Cpu) {
    adapt(c, e_rider_get_control_input)
}

fn e_rider_get_control_input(c: &mut Cpu, a: &Args) -> Done {
    rider_get_control_input(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// `void Rider_UpdateFX(Rider* r)` (0x120eb8): the handler's `RiderBase_UpdateFX`.
pub fn rider_update_fx(c: &mut Cpu, rider: u32) -> R<()> {
    let handler = read_rider(c, rider, |x| x.rider_handler);
    crate::computer_13::call_rider_base_update_fx(c, handler)?;
    Ok(())
}

fn a_rider_update_fx(c: &mut Cpu) {
    adapt(c, e_rider_update_fx)
}

fn e_rider_update_fx(c: &mut Cpu, a: &Args) -> Done {
    rider_update_fx(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `void Rider_RenderFX(Rider* r)` (0x122618): the handler's `RiderBase_RenderFX`.
pub fn rider_render_fx(c: &mut Cpu, rider: u32) -> R<()> {
    let handler = read_rider(c, rider, |x| x.rider_handler);
    crate::computer_13::call_rider_base_render_fx(c, handler)?;
    Ok(())
}

fn a_rider_render_fx(c: &mut Cpu) {
    adapt(c, e_rider_render_fx)
}

fn e_rider_render_fx(c: &mut Cpu, a: &Args) -> Done {
    rider_render_fx(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_ApplyDefaultIrradiance. -------------------------------------------------------------

/// `void Rider_ApplyDefaultIrradiance(void)` (0x122048): build the default spherical-harmonics
/// record (a `0xa0`-byte scratch buffer) and hand it to the graphics manager.
pub fn rider_apply_default_irradiance(c: &mut Cpu) -> R<()> {
    lend(c, 0xa0, |c, sh| {
        ssx3_game_render::irradiance_sh::call_irradiance_build_sh(c, sh, 0)?;
        gm_call(c, VT_SET_IRRADIANCE, &[sh, 0])?;
        Ok(())
    })
}

fn a_rider_apply_default_irradiance(c: &mut Cpu) {
    adapt(c, e_rider_apply_default_irradiance)
}

fn e_rider_apply_default_irradiance(c: &mut Cpu, _: &Args) -> Done {
    rider_apply_default_irradiance(c)?;
    Ok(Out::VOID)
}

// --- Rider_DrawScreenOverlay. ------------------------------------------------------------------

/// `void Rider_DrawScreenOverlay(void)` (0x122680): unless the HUD is disabled, open an empty
/// 640x480 2D pass: copy the debug font's `+0x30` pair to `+0x38`, push the viewport and view,
/// push the default draw state (with texture id -1), set the orthographic viewport (0, 0, 640,
/// 480, 0, 1) and the identity view, set two draw-state bit fields and clear the font's `+0x28`
/// pair, then pop the view, the viewport and the draw state. The viewport floats stay in
/// `f12`..`f17`.
pub fn rider_draw_screen_overlay(c: &mut Cpu) -> R<()> {
    let g = gp(c);
    if rd32(c, g.wrapping_add(GP_HUD_OFF)) != 0 {
        return Ok(());
    }
    let game = rd32(c, g.wrapping_sub(GP_GAME));
    let a = rd32(c, game.wrapping_add(0x84));
    let font = c.read_object::<GameModule, _>(a, |g| g.debug_font);
    with_font(c, font, |f| f.scale = f.base_scale);
    gm_call(c, VT_PUSH_VIEWPORT, &[])?;
    gm_call(c, VT_PUSH_VIEW, &[])?;
    // The viewport floats (0, 0, 640, 480, 0, 1) as `SetViewportOrthographic` takes them.
    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = 0x4420_0000;
    c.f[15] = 0x43f0_0000;
    c.f[16] = 0;
    c.f[17] = 0x3f80_0000;
    // Push the draw state: the top element (0x14 bytes) is copied one up, the stack grows.
    let gm = rd32(c, g.wrapping_sub(GP_GFX));
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let lo = Addr(top).read_u64_unaligned(c);
    let mid = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
    let last = rd32(c, top.wrapping_add(0x10));
    Addr(top.wrapping_add(STATE_SIZE)).write_u64_unaligned(c, lo);
    Addr(top.wrapping_add(STATE_SIZE + 8)).write_u64_unaligned(c, mid);
    wr32(c, top.wrapping_add(STATE_SIZE + 0x10), last);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    wr32(
        c,
        gm.wrapping_add(GM_STATE_TOP),
        top.wrapping_add(STATE_SIZE),
    );
    // The new top becomes the default draw state, with texture id -1.
    let gm = rd32(c, g.wrapping_sub(GP_GFX));
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let lo = Addr(DEFAULT_DRAW_STATE).read_u64_unaligned(c);
    let mid = Addr(DEFAULT_DRAW_STATE + 8).read_u64_unaligned(c);
    let last = rd32(c, DEFAULT_DRAW_STATE + 0x10);
    Addr(top).write_u64_unaligned(c, lo);
    Addr(top.wrapping_add(8)).write_u64_unaligned(c, mid);
    wr32(c, top.wrapping_add(0x10), last);
    let gm = rd32(c, g.wrapping_sub(GP_GFX));
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    c.sh(top.wrapping_add(0x10), 0xffff);
    gm_call(c, VT_SET_VIEWPORT_ORTHO, &[0, 0])?;
    gm_call(c, VT_SET_VIEW1, &[MATRIX_IDENTITY])?;
    let gm = rd32(c, g.wrapping_sub(GP_GFX));
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w8 = rd32(c, top.wrapping_add(8));
    wr32(c, top.wrapping_add(8), (w8 & 0xffff_fc1f) | 0x300);
    let gm = rd32(c, g.wrapping_sub(GP_GFX));
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w4 = rd32(c, top.wrapping_add(4));
    wr32(c, top.wrapping_add(4), (w4 & 0xffff_ff83) | 0x14);
    // The font's `+0x28` pair is set to (2.0, 2.0) and then to (0.0, 0.0).
    with_font(c, font, |f| f.shadow_offset = [2.0, 2.0]);
    with_font(c, font, |f| f.shadow_offset = [0.0, 0.0]);
    gm_call(c, VT_POP_VIEW, &[])?;
    gm_call(c, VT_POP_VIEWPORT, &[])?;
    let gm = rd32(c, g.wrapping_sub(GP_GFX));
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    wr32(
        c,
        gm.wrapping_add(GM_STATE_TOP),
        top.wrapping_sub(STATE_SIZE),
    );
    Ok(())
}

fn a_rider_draw_screen_overlay(c: &mut Cpu) {
    adapt(c, e_rider_draw_screen_overlay)
}

fn e_rider_draw_screen_overlay(c: &mut Cpu, _: &Args) -> Done {
    rider_draw_screen_overlay(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011b978;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_dtor)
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
        let ra = c.g[RA][0];
        let r = rider_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_CreateRiderMetrix called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_create_rider_metrix(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011bb98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_create_rider_metrix)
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
        let ra = c.g[RA][0];
        let r = rider_create_rider_metrix(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011c230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_load)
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
        let ra = c.g[RA][0];
        let r = rider_load(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Player_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_player_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125c70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_player_ctor)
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
        let ra = c.g[RA][0];
        let r = player_ctor(c, x0, x1);
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_3b48,
        a_rider_detach_from_script,
        "Rider_DetachFromScript",
    ),
    (
        0x0012_3e30,
        a_rider_on_script_sound_event,
        "Rider_OnScriptSoundEvent",
    ),
    (
        0x0011_bb98,
        a_rider_create_rider_metrix,
        "Rider_CreateRiderMetrix",
    ),
    (0x0012_5c70, a_player_ctor, "Player_ctor"),
    (0x0011_b978, a_rider_dtor, "Rider_dtor"),
    (0x0011_c230, a_rider_load, "Rider_Load"),
    (
        0x0011_fef8,
        a_rider_get_sub_state_name,
        "Rider_GetSubStateName",
    ),
    (
        0x0011_ff18,
        a_rider_get_control_input,
        "Rider_GetControlInput",
    ),
    (0x0012_0eb8, a_rider_update_fx, "Rider_UpdateFX"),
    (
        0x0012_2048,
        a_rider_apply_default_irradiance,
        "Rider_ApplyDefaultIrradiance",
    ),
    (0x0012_2618, a_rider_render_fx, "Rider_RenderFX"),
    (
        0x0012_2680,
        a_rider_draw_screen_overlay,
        "Rider_DrawScreenOverlay",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    const R_SOUND_IDS: u32 = 0xb08;

    const R_SOUND_ACTIVE: u32 = 0xac8;

    const R_FX_AA8: u32 = 0xaa8;

    const R_OBJ_AA0: u32 = 0xaa0;

    const R_OBJ_890: u32 = 0x890;

    const R_OBJ_88C: u32 = 0x88c;

    const R_LOAD_STATE: u32 = 0x880;

    const R_METRIX: u32 = 0x790;

    const R_FOCUS_BOX: u32 = 0x78c;

    const R_OBJ_788: u32 = 0x788;

    const R_OBJ_784: u32 = 0x784;

    const R_ANIM_MODEL: u32 = 0x780;

    const R_HANDLER: u32 = 0x77c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TSP, elf_image};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x64f0;
    const MAGIC: u32 = 0x5e07_004f;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// Answers of the fakes: word `k` (0..7, the call index, the last one repeats) of fake `id`.
    const ANS: u32 = DATA + 0x30000;
    /// Call counters of the fakes, by id.
    const CNT: u32 = DATA + 0x30800;
    /// The old body's and the typed body's `v0`.
    const RETW: u32 = DATA + 0x30900;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x3c000;
    const REC_NEXT: u32 = DATA + 0x3bff0;
    /// The FAKE-range base the vtables' methods point to (calls to it are logged by the harness).
    const FAKE: u32 = 0x4000;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// Pointers into the scratch frames below the fixture's `sp` differ between the old frame and
    /// the typed one: they are recorded as one value.
    fn norm(v: u32) -> u32 {
        if (TSP - 0x1000..TSP).contains(&v) {
            0x5ac5_ac00
        } else {
            v
        }
    }

    /// Record call `id` with its first `nargs` argument registers (only those the callee reads or
    /// the old body deliberately set), `f12` and `extra`; answer word `k` of the fake.
    fn hit(c: &mut Cpu, id: u32, nargs: usize, extra: &[u32]) -> u32 {
        let mut w = vec![id];
        for r in [A0, A1, A2, A3].into_iter().take(nargs) {
            w.push(norm(reg32(c, r)));
        }
        w.push(c.f[12]);
        w.extend_from_slice(extra);
        rec_words(c, &w);
        let k = c.bus.read32(CNT + 4 * id);
        c.bus.write32(CNT + 4 * id, k + 1);
        c.bus.read32(ANS + 4 * (id * 8 + k.min(7)))
    }

    /// The answer of fake `id` for call `k` (the last answer repeats).
    fn answer(c: &mut Cpu, id: u32, k: u32, v: u32) {
        c.bus.write32(ANS + 4 * (id * 8 + k), v);
    }

    /// The same answer for every call of fake `id`.
    fn answer_all(c: &mut Cpu, id: u32, v: u32) {
        for k in 0..8 {
            answer(c, id, k, v);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads (or the old body deliberately set),
    // and `f12`, the value the old body leaves in it.
    gated_fakes! {
        fake_002803f0 s07 OVERRIDE_002803F0 f_002803f0__generated |c| {
            hit(c, 0, 1, &[])
        }
        fake_0011d390 s00 OVERRIDE_0011D390 f_0011d390__generated |c| {
            hit(c, 1, 1, &[])
        }
        fake_0028b180 s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            hit(c, 2, 0, &[])
        }
        fake_002a1bd0 s08 OVERRIDE_002A1BD0 f_002a1bd0__generated |c| {
            hit(c, 3, 1, &[])
        }
        fake_0030ea80 s10 OVERRIDE_0030EA80 f_0030ea80__generated |c| {
            hit(c, 4, 3, &[])
        }
        fake_0030e9e0 s10 OVERRIDE_0030E9E0 f_0030e9e0__generated |c| {
            hit(c, 5, 3, &[])
        }
        fake_0027c958 s07 OVERRIDE_0027C958 f_0027c958__generated |c| {
            hit(c, 6, 1, &[])
        }
        fake_0014dc80 s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            hit(c, 7, 0, &[])
        }
        fake_0014dd58 s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            hit(c, 8, 2, &[])
        }
        fake_0014bdb8 s01 OVERRIDE_0014BDB8 f_0014bdb8__generated |c| {
            hit(c, 9, 0, &[])
        }
        fake_0014ad50 s01 OVERRIDE_0014AD50 f_0014ad50__generated |c| {
            hit(c, 10, 2, &[])
        }
        fake_00123128 s00 OVERRIDE_00123128 f_00123128__generated |c| {
            hit(c, 11, 1, &[])
        }
        fake_0014d988 s01 OVERRIDE_0014D988 f_0014d988__generated |c| {
            hit(c, 12, 2, &[])
        }
        fake_0014d998 s01 OVERRIDE_0014D998 f_0014d998__generated |c| {
            hit(c, 13, 2, &[])
        }
        fake_002ad5f0 s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| {
            hit(c, 14, 3, &[])
        }
        fake_0027c9b0 s07 OVERRIDE_0027C9B0 f_0027c9b0__generated |c| {
            let info = reg32(c, A1);
            let v = hit(c, 15, 2, &[]);
            let (count, events) = (c.bus.read32(ANS + 4 * (15 * 8 + 6)), c.bus.read32(ANS + 4 * (15 * 8 + 7)));
            c.bus.write32(info + 0x10, count);
            c.bus.write32(info + 0x14, events);
            v
        }
        fake_002a1b58 s08 OVERRIDE_002A1B58 f_002a1b58__generated |c| {
            hit(c, 16, 3, &[])
        }
        fake_00279f18 s07 OVERRIDE_00279F18 f_00279f18__generated |c| {
            hit(c, 17, 3, &[])
        }
        fake_002a1b88 s08 OVERRIDE_002A1B88 f_002a1b88__generated |c| {
            hit(c, 18, 4, &[])
        }
        fake_00317d70 s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            hit(c, 19, 4, &[])
        }
        fake_00117248 s00 OVERRIDE_00117248 f_00117248__generated |c| {
            hit(c, 20, 1, &[])
        }
        fake_001172e0 s00 OVERRIDE_001172E0 f_001172e0__generated |c| {
            hit(c, 21, 2, &[])
        }
        fake_0011b698 s00 OVERRIDE_0011B698 f_0011b698__generated |c| {
            hit(c, 22, 1, &[])
        }
        fake_0010fcd8 s00 OVERRIDE_0010FCD8 f_0010fcd8__generated |c| {
            hit(c, 23, 2, &[])
        }
        fake_00270070 s07 OVERRIDE_00270070 f_00270070__generated |c| {
            hit(c, 24, 1, &[])
        }
        fake_00289af8 s07 OVERRIDE_00289AF8 f_00289af8__generated |c| {
            hit(c, 25, 2, &[])
        }
        fake_002832d8 s07 OVERRIDE_002832D8 f_002832d8__generated |c| {
            hit(c, 26, 1, &[])
        }
        fake_00283228 s07 OVERRIDE_00283228 f_00283228__generated |c| {
            hit(c, 27, 2, &[])
        }
        fake_0030d540 s10 OVERRIDE_0030D540 f_0030d540__generated |c| {
            hit(c, 28, 2, &[])
        }
        fake_00329970 s10 OVERRIDE_00329970 f_00329970__generated |c| {
            hit(c, 29, 2, &[])
        }
        fake_00317e50 s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            hit(c, 30, 1, &[])
        }
        fake_00113170 s00 OVERRIDE_00113170 f_00113170__generated |c| {
            hit(c, 31, 2, &[])
        }
        fake_001033f8 s00 OVERRIDE_001033F8 f_001033f8__generated |c| {
            hit(c, 32, 2, &[])
        }
        fake_00117290 s00 OVERRIDE_00117290 f_00117290__generated |c| {
            hit(c, 33, 2, &[])
        }
        fake_00375918 s12 OVERRIDE_00375918 f_00375918__generated |c| {
            hit(c, 34, 2, &[])
        }
        fake_0011c298 s00 OVERRIDE_0011C298 f_0011c298__generated |c| {
            let rider = reg32(c, A0);
            let v = hit(c, 35, 1, &[]);
            let n = c.bus.read32(CNT + 4 * 35);
            let limit = c.bus.read32(ANS + 4 * (35 * 8 + 7));
            c.bus.write32(rider + R_LOAD_STATE, if n >= limit { 7 } else { 1 });
            v
        }
        fake_003e52b0 s14 OVERRIDE_003E52B0 f_003e52b0__generated |c| {
            hit(c, 36, 1, &[])
        }
        fake_00111860 s00 OVERRIDE_00111860 f_00111860__generated |c| {
            hit(c, 37, 1, &[])
        }
        fake_00111948 s00 OVERRIDE_00111948 f_00111948__generated |c| {
            hit(c, 38, 1, &[])
        }
        fake_001119f8 s00 OVERRIDE_001119F8 f_001119f8__generated |c| {
            hit(c, 39, 1, &[])
        }
        fake_00389c38 s12 OVERRIDE_00389C38 f_00389c38__generated |c| {
            hit(c, 40, 2, &[])
        }
        fake_00317d48 s10 OVERRIDE_00317D48 f_00317d48__generated |c| {
            let extra = [c.f[13], c.f[14], c.f[15], c.f[16], c.f[17]];
            hit(c, 41, 3, &extra)
        }
    }

    /// A machine with the fakes armed, the game image loaded, a clean stack window and the call
    /// at `entry`.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, 0x5e07_004f_0000 ^ entry as u64, 0);
        elf_image(c);
        arm(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = entry;
        for a in (TSP - 0x400..TSP).step_by(4) {
            c.bus.write32(a, 0);
        }
        r
    }

    /// A vtable entry at `vt + at`: a `this` adjustment and the method.
    fn entry(c: &mut Cpu, r: &mut Rng, vt: u32, at: u32, target: u32) {
        c.bus
            .write16(vt + at, (r.next_u32() as i16 as i32 & !3) as u16);
        c.bus.write32(vt + at + 4, target);
    }

    fn rnd_ptr(r: &mut Rng) -> u32 {
        // A nonzero word-aligned pointer-like value that nothing dereferences.
        DATA + 0x8_0000 + (r.next_u32() & 0xffff0) + 0x10
    }

    // --- Rider_DetachFromScript. -----------------------------------------------------------

    const RIDER: u32 = DATA + 0x31000;

    fn new_detach(c: &mut Cpu) {
        a_rider_detach_from_script(c);
    }

    /// `Rider_DetachFromScript`. By seed: the sound-active flag zero or not (the audio calls), the
    /// item record's flag byte zero, 1, 0x80 or random (the item loop is skipped or run), the
    /// item count -3, 0, 1 and 2..5 (the `<= 0` skip, one and several entries), each entry's id
    /// negative or not, its flag bit 0x40 set or clear, its database index negative (the null
    /// record: the flags are read at address 2) or into the table, with the record's bit 0x10
    /// set or clear (the four channel switches), the index map typed (half of the seeds) or guest
    /// halfwords; the four sound ids -1, 0, positive, 0x80000000 (the `< 0` skip) or random; the
    /// audio's two virtual-base words typed and stale (about half of the seeds) or guest words.
    /// Not reachable: none.
    #[test]
    fn rider_detach_from_script_boundary() {
        fakes::boundary_mapped(
            new_detach,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_3b48);
                c.g[A0][0] = sx(RIDER);
                for off in (0..0xb20).step_by(4) {
                    c.bus.write32(RIDER + off, r.next_u32());
                }
                c.bus.write32(
                    RIDER + R_SOUND_ACTIVE,
                    [0, 1, r.next_u32()][r.next_u32() as usize % 3],
                );
                for i in 0..4 {
                    let v = [u32::MAX, 0, 5, 0x7fff_ffff, 0x8000_0000, r.next_u32()]
                        [r.next_u32() as usize % 6];
                    c.bus.write32(RIDER + R_SOUND_IDS + 4 * i, v);
                }
                // Item record.
                let rec = DATA + 0x32000;
                answer_all(c, 6, rec);
                for off in (0..0x10).step_by(4) {
                    c.bus.write32(rec + off, r.next_u32());
                }
                c.bus.write8(
                    rec + 6,
                    [0u8, 1, 0x80, r.next_u32() as u8][r.next_u32() as usize % 4],
                );
                // Audio object with the bank chain.
                let aud = DATA + 0x33000;
                answer_all(c, 2, aud);
                c.bus.write32(aud + 0x118, DATA + 0x33100);
                c.bus.write32(DATA + 0x33100, r.next_u32());
                // Character items.
                answer_all(c, 7, r.next_u32());
                answer_all(c, 8, r.next_u32());
                answer_all(c, 9, r.next_u32());
                let db = DATA + 0x34000;
                answer_all(c, 10, db);
                answer_all(c, 11, r.next_u32() % 20);
                let n = [-3i32, 0, 1, 2, 3, 4, 5][r.next_u32() as usize % 7];
                answer_all(c, 12, n as u32);
                let ent = DATA + 0x35000;
                answer_all(c, 13, ent);
                let shorts = DATA + 0x36000;
                c.bus.write32(db + 0x288, shorts);
                for i in 0..8 {
                    let v = [0xffffu16, 0xfffe, 0, 1, 2, 3, 5, 7][r.next_u32() as usize % 8];
                    c.bus.write16(shorts + 2 * i, v);
                    c.bus.write32(db + 0x290 + 4 * i, r.next_u32());
                }
                for i in 0..5 {
                    let e = ent + 0x38 * i;
                    for off in (0..0x38).step_by(4) {
                        c.bus.write32(e + off, r.next_u32());
                    }
                    let id = [0xffu8, 0x80, 0, 3, 0x7f, 9][r.next_u32() as usize % 6];
                    c.bus.write8(e + 0x10, id);
                    let flags = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        0x40 | r.next_u32()
                    };
                    c.bus.write32(e + 0x34, flags);
                    let index = [0xffffu16, 0, 1, 2, 3, 4, 5, 6, 7][r.next_u32() as usize % 9];
                    c.bus.write16(e + 4, index);
                }
                // After every raw write: half of the seeds read the index map from a live typed
                // "Profile Bolts Map", about half adopt the audio's `_vb$` word and the word it
                // names as stale typed words.
                if (seed / 2) % 2 == 1 {
                    c.note_block(shorts, 0x10);
                    ssx3_game_base::profile_bolts::adopt_profile_bolts_map(c, shorts);
                }
                if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                    for at in [aud + 0x118, DATA + 0x33100] {
                        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_OnScriptSoundEvent. ---------------------------------------------------------

    const HANDLE: u32 = DATA + 0x32000;

    fn new_sound(c: &mut Cpu) {
        a_rider_on_script_sound_event(c);
    }

    /// `Rider_OnScriptSoundEvent`. By seed: bit 0x10 of `a3` clear (a fifth of the seeds: return
    /// at once) or set; the event count -1, 0 and 1..5 (the `<= 0` return, one and several
    /// events); event ids 0x66 (skipped), below 100 (0, 5, 99, a negative id), from 100 (100,
    /// 101, large) and random; arguments are bytes of either sign; the sound-active flag starts
    /// random. Not reachable: none.
    #[test]
    fn rider_on_script_sound_event_boundary() {
        fakes::boundary_mapped(
            new_sound,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_3e30);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(HANDLE);
                let flags = if seed % 5 == 0 {
                    r.next_u32() & !0x10
                } else {
                    r.next_u32() | 0x10
                };
                c.g[A3][0] = sx(flags);
                for off in (0..0xb20).step_by(4) {
                    c.bus.write32(RIDER + off, r.next_u32());
                }
                for off in (0..0x40).step_by(4) {
                    c.bus.write32(HANDLE + off, r.next_u32());
                }
                c.bus.write32(GAME_GP - GP_SOUND_TABLE, r.next_u32());
                let count = [-1i32, 0, 1, 2, 3, 4, 5][r.next_u32() as usize % 7];
                c.bus.write32(ANS + 4 * (15 * 8 + 6), count as u32);
                let events = DATA + 0x33000;
                c.bus.write32(ANS + 4 * (15 * 8 + 7), events);
                for i in 0..6 {
                    let id = [
                        0x66u32,
                        0,
                        5,
                        99,
                        100,
                        101,
                        0x1000,
                        0xffff_fff0,
                        r.next_u32(),
                        0x66,
                    ][r.next_u32() as usize % 10];
                    c.bus.write32(events + 8 * i, id);
                    let arg_ptr = DATA + 0x34000 + 16 * i;
                    c.bus.write32(events + 8 * i + 4, arg_ptr);
                    c.bus.write32(arg_ptr, r.next_u32());
                }
                answer_all(c, 2, rnd_ptr(&mut r));
                for k in 0..8 {
                    answer(c, 17, k, r.next_u32());
                }
                // The entity and the event records are typed InSeq heap objects on about half
                // the seeds.
                if r.next_u32() % 2 == 0 {
                    crate::difftest::adopt_stale::<ssx3_game_base::inseq_state::ScriptPlayerEntity>(
                        c, HANDLE,
                    );
                    for i in 0..6 {
                        crate::difftest::adopt_stale::<EventEntry>(c, events + 8 * i);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_CreateRiderMetrix. ----------------------------------------------------------

    fn new_metrix(c: &mut Cpu) {
        a_rider_create_rider_metrix(c);
    }

    /// `Rider_CreateRiderMetrix`: no branches; random answers (allocation, metrix object) so the
    /// stored pointer and the arguments of `InitHUDFX` are compared.
    #[test]
    fn rider_create_rider_metrix_boundary() {
        fakes::boundary_mapped(
            new_metrix,
            40,
            &|c, seed| {
                let mut r = base(c, seed, 0x0011_bb98);
                c.g[A0][0] = sx(RIDER);
                c.bus.write32(RIDER + R_METRIX, r.next_u32());
                answer_all(c, 19, rnd_ptr(&mut r));
                answer_all(c, 20, rnd_ptr(&mut r));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Player_ctor. ----------------------------------------------------------------------

    const THIS: u32 = DATA + 0x32000;
    const BASE_RIDER: u32 = DATA + 0x35000;

    fn new_player_ctor(c: &mut Cpu) {
        a_player_ctor(c);
        let v = reg32(c, V0);
        c.bus.write32(RETW, v);
    }

    /// `Player_ctor`. By seed: `in_charge` zero (the rider is a virtual base: the two vtable
    /// copies on the stack frame, the halfword fix-ups with the distance between the player and
    /// the rider's base, which varies with the rider address) or nonzero (every virtual-base
    /// field is set and `Rider_ctor` runs); random old contents in the cleared words; the rider
    /// word typed in half the seeds. The returned `this` and the stored stack pointers are
    /// compared. Not reachable: none.
    #[test]
    fn player_ctor_boundary() {
        fakes::boundary_mapped(
            new_player_ctor,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_5c70);
                c.g[A0][0] = sx(THIS);
                let in_charge = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
                c.g[A1][0] = sx(in_charge);
                for off in (0..0x1700).step_by(4) {
                    c.bus.write32(THIS + off, r.next_u32());
                }
                for off in (0..0x1000).step_by(4) {
                    c.bus.write32(BASE_RIDER + off, r.next_u32());
                }
                c.bus
                    .write32(THIS + P_RIDER, BASE_RIDER + 4 * (r.next_u32() % 0x100));
                let game = DATA + 0x36000;
                c.bus.write32(GAME_GP - GP_GAME, game);
                c.bus.write32(game + 0x84, DATA + 0x36100);
                c.bus.write32(DATA + 0x36100 + 0x28, r.next_u32());
                answer_all(c, 24, rnd_ptr(&mut r));
                // Half the seeds: the rider word typed (as `RiderBase_ctor` leaves it), the
                // other vbptr words in the block.
                if (seed / 2) % 2 == 1 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, THIS + P_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_dtor. -----------------------------------------------------------------------

    fn new_dtor(c: &mut Cpu) {
        a_rider_dtor(c);
    }

    /// `Rider_dtor`. By seed: each owned object (`+0x780`, `+0x784` and the two virtual deletes
    /// `+0x88c`, `+0x890`, `+0x788`, `+0xaa0`, `+0xaa8`, the metrix `+0x790` and the focus box
    /// `+0x78c`) null or present (a third null each); the flags with bit 0 set (the final free)
    /// or clear; random buffer words. Not reachable: none.
    #[test]
    fn rider_dtor_boundary() {
        fakes::boundary_mapped(
            new_dtor,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0011_b978);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(r.next_u32());
                for off in (0..0xb20).step_by(4) {
                    c.bus.write32(RIDER + off, r.next_u32());
                }
                for off in [
                    R_ANIM_MODEL,
                    R_OBJ_788,
                    R_FOCUS_BOX,
                    R_METRIX,
                    R_OBJ_AA0,
                    R_FX_AA8,
                ] {
                    if r.next_u32() % 3 == 0 {
                        c.bus.write32(RIDER + off, 0);
                    }
                }
                // The three objects with virtual deletes: vtable pointers at +0x58, +0xc4, +0xa4.
                for (i, (field, vtoff)) in
                    [(R_OBJ_784, 0x58u32), (R_OBJ_890, 0xc4), (R_OBJ_88C, 0xa4)]
                        .into_iter()
                        .enumerate()
                {
                    let obj = DATA + 0x32000 + 0x100 * i as u32;
                    let vt = DATA + 0x32400 + 0x100 * i as u32;
                    c.bus.write32(obj + vtoff, vt);
                    entry(c, &mut r, vt, 8, FAKE + 0x10 * i as u32);
                    let v = if r.next_u32() % 3 == 0 { 0 } else { obj };
                    c.bus.write32(RIDER + field, v);
                }
                // The focus manager chain.
                let game = DATA + 0x34000;
                c.bus.write32(GAME_GP - GP_GAME, game);
                c.bus.write32(game + 0x84, game + 0x100);
                c.bus.write32(game + 0x100 + 0xc, game + 0x200);
                c.bus.write32(game + 0x200 + 0xa4, r.next_u32());
                answer_all(c, 2, rnd_ptr(&mut r));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_Load. -----------------------------------------------------------------------

    fn new_load(c: &mut Cpu) {
        a_rider_load(c);
    }

    /// `Rider_Load`. By seed: `immediate` nonzero (one step) or zero; the initial load state 7
    /// (no step), 0 or 3; the step fake finishes the load (state 7) after 1..5 calls. Not
    /// reachable: the endless wait (the halt).
    #[test]
    fn rider_load_boundary() {
        fakes::boundary_mapped(
            new_load,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x0011_c230);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(if seed % 3 == 0 { r.next_u32() | 1 } else { 0 });
                c.bus
                    .write32(RIDER + R_LOAD_STATE, [7, 0, 3][r.next_u32() as usize % 3]);
                answer(c, 35, 7, 1 + r.next_u32() % 5);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The one-call wrappers. ------------------------------------------------------------

    fn new_sub_state_name(c: &mut Cpu) {
        a_rider_get_sub_state_name(c);
        let v = reg32(c, V0);
        c.bus.write32(RETW, v);
    }

    /// `Rider_GetSubStateName`: no branches; the callee's answer is the result.
    #[test]
    fn rider_get_sub_state_name_boundary() {
        fakes::boundary_mapped(
            new_sub_state_name,
            20,
            &|c, seed| {
                let mut r = base(c, seed, 0x0011_fef8);
                c.g[A0][0] = sx(RIDER);
                c.bus.write32(RIDER + R_HANDLER, r.next_u32());
                answer_all(c, 37, r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_control_input(c: &mut Cpu) {
        a_rider_get_control_input(c);
    }

    /// `Rider_GetControlInput`: no branches; the handler's virtual method gets `this + delta` and
    /// the input pointer (the harness logs the call).
    #[test]
    fn rider_get_control_input_boundary() {
        fakes::boundary_mapped(
            new_control_input,
            40,
            &|c, seed| {
                let mut r = base(c, seed, 0x0011_ff18);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(r.next_u32());
                let handler = DATA + 0x32000;
                let vt = DATA + 0x32400;
                c.bus.write32(RIDER + R_HANDLER, handler);
                c.bus.write32(handler + 0xde8, vt);
                entry(c, &mut r, vt, 8, FAKE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_update_fx(c: &mut Cpu) {
        a_rider_update_fx(c);
    }

    /// `Rider_UpdateFX`: no branches.
    #[test]
    fn rider_update_fx_boundary() {
        fakes::boundary_mapped(
            new_update_fx,
            20,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_0eb8);
                c.g[A0][0] = sx(RIDER);
                c.bus.write32(RIDER + R_HANDLER, r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_render_fx(c: &mut Cpu) {
        a_rider_render_fx(c);
    }

    /// `Rider_RenderFX`: no branches.
    #[test]
    fn rider_render_fx_boundary() {
        fakes::boundary_mapped(
            new_render_fx,
            20,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_2618);
                c.g[A0][0] = sx(RIDER);
                c.bus.write32(RIDER + R_HANDLER, r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_ApplyDefaultIrradiance. -----------------------------------------------------

    fn new_irradiance(c: &mut Cpu) {
        a_rider_apply_default_irradiance(c);
    }

    /// `Rider_ApplyDefaultIrradiance`: no branches; the scratch buffer pointer reaches both calls
    /// (recorded as a stack pointer), the second through the manager's vtable entry.
    #[test]
    fn rider_apply_default_irradiance_boundary() {
        fakes::boundary_mapped(
            new_irradiance,
            40,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_2048);
                let gm = DATA + 0x31000;
                let vt = DATA + 0x32000;
                c.bus.write32(GAME_GP - GP_GFX, gm);
                c.bus.write32(gm + GM_VTABLE, vt);
                entry(c, &mut r, vt, 0x228, FAKE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_DrawScreenOverlay. ----------------------------------------------------------

    fn new_overlay(c: &mut Cpu) {
        a_rider_draw_screen_overlay(c);
    }

    /// `Rider_DrawScreenOverlay`. By seed: the HUD toggle nonzero (a third: nothing happens) or
    /// zero; the draw-state stack top at any word-aligned address (the doubleword copies are
    /// unaligned ones); random contents everywhere (the copied pairs and draw-state words); the
    /// vtable entries carry random `this` adjustments. `SetViewportOrthographic` is a fake that
    /// records `a0`-`a2` and `f12`-`f17`. Not reachable: none.
    #[test]
    fn rider_draw_screen_overlay_boundary() {
        fakes::boundary_mapped(
            new_overlay,
            200,
            &|c, seed| {
                let mut r = base(c, seed, 0x0012_2680);
                let hud_off = if seed % 3 == 0 { r.next_u32() | 1 } else { 0 };
                c.bus.write32(GAME_GP + GP_HUD_OFF, hud_off);
                let game = DATA + 0x31000;
                let font = DATA + 0x32000 + 4 * (r.next_u32() % 8);
                c.bus.write32(GAME_GP - GP_GAME, game);
                c.bus.write32(game + 0x84, game + 0x100);
                c.bus.write32(game + 0x100 + 0x24, font);
                for off in (0..0x80).step_by(4) {
                    c.bus.write32(font + off, r.next_u32());
                }
                let gm = DATA + 0x33000;
                let vt = DATA + 0x34000;
                c.bus.write32(GAME_GP - GP_GFX, gm);
                c.bus.write32(gm + GM_VTABLE, vt);
                for slot in [
                    VT_PUSH_VIEWPORT,
                    VT_POP_VIEWPORT,
                    VT_SET_VIEWPORT_ORTHO,
                    VT_PUSH_VIEW,
                    VT_POP_VIEW,
                    VT_SET_VIEW1,
                ] {
                    let target = if slot == VT_SET_VIEWPORT_ORTHO {
                        0x0031_7d48
                    } else {
                        FAKE + 0x10 * slot
                    };
                    entry(c, &mut r, vt, 8 * slot, target);
                }
                let top = DATA + 0x35000 + 4 * (r.next_u32() % 16);
                c.bus.write32(gm + GM_STATE_TOP, top);
                for off in (0..0x100).step_by(4) {
                    c.bus.write32(DATA + 0x35000 + off, r.next_u32());
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
