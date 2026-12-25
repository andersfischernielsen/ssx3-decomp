//! `src/fe/fepopupmisc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::call::Frame;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {

    use super::Callee;
    use super::ee;

    // Same-shard direct calls (`jal`, emitted by the generator as the shard's
    // readable alias).

    pub const CFE_STATE_CREATE_STEP1_ON_SAVE_ACCOUNT_ANSWER: Callee = Callee {
        addr: 0x001b_91c8,
        f: ee::s03::f_001b91c8,
    };

    pub const CFE_STATE_CREATE_STEP1_ON_EDIT_DONE_POPUP_EVENT: Callee = Callee {
        addr: 0x001b_92c8,
        f: ee::s03::f_001b92c8,
    };

    pub const CFE_STATE_LOBBY_MENU_ON_CREATE_ROOM_POPUP_EVENT: Callee = Callee {
        addr: 0x001b_dcf8,
        f: ee::s03::f_001bdcf8,
    };

    pub const CFE_STATE_LOBBY_MENU_PROMPT_ROOM_PASSWORD: Callee = Callee {
        addr: 0x001b_dd60,
        f: ee::s03::f_001bdd60,
    };

    pub const CFE_STATE_ONLINE_MAIN_MENU_ON_LEAVE_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_0138,
        f: ee::s03::f_001c0138,
    };

    pub const CFE_STATE_ONLINE_MAIN_MENU_ON_DISCONNECT_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_0240,
        f: ee::s03::f_001c0240,
    };

    pub const CFE_STATE_NET_QUICK_MESSAGES_ON_SAVE_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_2c50,
        f: ee::s03::f_001c2c50,
    };

    pub const CFE_STATE_NET_QUICK_MESSAGES_ON_RESET_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_2ba8,
        f: ee::s03::f_001c2ba8,
    };

    pub const CFE_STATE_REWARD_GALLERY_V29: Callee = Callee {
        addr: 0x001d_fac8,
        f: ee::s04::cFEStateRewardGallery_v29,
    };

    pub const CFE_STATE_REWARD_GALLERY_RELEASE_TEXTURES: Callee = Callee {
        addr: 0x001d_00c0,
        f: ee::s04::cFEStateRewardGallery_ReleaseTextures,
    };
}

pub(crate) mod addr {}

pub(crate) mod table_callee {}

pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// FE state transition hooks: `if (on) refresh(this); return 0;`.

// ---------------------------------------------------------------------------
// FELocale_SetFlag27.

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// Screen activation / shutdown hooks.

/// `operator delete`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;

/// The shared body of the tiny deleting destructors: republish the class's
/// vtable pointer at `off` in `this`, then `operator delete(this)` when bit 0
/// of the destructor flags (`a1`) is set. `ret` is the address the delete
/// returns to (the instruction after its call).
pub(crate) fn vtable_dtor(c: &mut Cpu, vtable: u32, off: u32, ret: u32) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[V0][0] = vtable as u64;
        let frame = Frame::open(c, 0x10);
        let this = r32(c, A0);
        frame.save_ra(c, 0);
        c.g[A1][0] &= 1;
        let deleting = c.g[A1][0] != 0;
        let v = c.g[V0][0];
        c.sw(this.wrapping_add(off), v);
        if deleting {
            c.cycles += 2;
            call_ptr(c, BUILTIN_DELETE, ret)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `UISoundBase` destructor (vtable at `+0`).
pub fn ui_sound_base_dtor(c: &mut Cpu) {
    vtable_dtor(c, 0x0046_dd60, 0, 0x001e_106c);
}

// ---------------------------------------------------------------------------
// Message center and menu screens.

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// Overlay screens.

// ---------------------------------------------------------------------------
// Small helpers.

/// The address `a + off` (32-bit guest address arithmetic).
#[inline(always)]
pub(crate) fn p_2(a: u64, off: u32) -> u32 {
    (a as u32).wrapping_add(off)
}

#[inline(always)]
pub(crate) fn lw_2(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).sw(c, v);
}

/// The shared body of the seven reward-gallery destructors: gallery vtable,
/// release the gallery's textures, base vtable, then the UI-list destructor.
macro_rules! reward_gallery_dtor {
    ($fname:ident, $doc:expr, $a:expr, $b:expr, $c:expr) => {
        #[doc = $doc]
        pub fn $fname(c: &mut Cpu) {
            guest(c, |c| {
                c.cycles += 23;
                let frame = Frame::open(c, 0x30);
                c.g[V0][0] = 0x0047_0000;
                frame.save(c, S0, 0x20);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5c38));
                c.g[S0][0] = c.g[A0][0];
                frame.save(c, S1, 0x10);
                frame.save_ra(c, 0);
                c.g[S1][0] = c.g[A1][0];
                sw(c, p_2(c.g[S0][0], 8), c.g[V0][0]);
                callee::CFE_STATE_REWARD_GALLERY_V29.call(c, $a)?;
                c.g[A0][0] = c.g[S0][0];
                callee::CFE_STATE_REWARD_GALLERY_RELEASE_TEXTURES.call(c, $b)?;
                c.g[V0][0] = 0x0047_0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2f30));
                c.g[A1][0] = c.g[S1][0];
                sw(c, p_2(c.g[S0][0], 8), c.g[V0][0]);
                call_ptr(c, 0x0039_e390, $c)?;
                frame.restore(c, S0, 0x20);
                frame.restore(c, S1, 0x10);
                frame.restore_ra(c, 0);
                frame.close(c);
                Ok(())
            })
        }
    };
}

reward_gallery_dtor!(
    cfe_state_reward_gallery_dtor,
    "`cFEStateRewardGallery_dtor` (0x1dfa10): destroy the reward-gallery screen.",
    0x001d_fa38,
    0x001d_fa40,
    0x001d_fa58
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_posters_dtor,
    "`cFEStateRewardGalleryPosters_dtor` (0x1dfb28): destroy the posters screen.",
    0x001d_fb50,
    0x001d_fb58,
    0x001d_fb70
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_trading_cards_dtor,
    "`cFEStateRewardGalleryTradingCards_dtor` (0x1dfbf8): destroy the trading-cards screen.",
    0x001d_fc20,
    0x001d_fc28,
    0x001d_fc40
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_concept_arts_dtor,
    "`cFEStateRewardGalleryConceptArts_dtor` (0x1dfcc8): destroy the concept-arts screen.",
    0x001d_fcf0,
    0x001d_fcf8,
    0x001d_fd10
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_videos_dtor,
    "`cFEStateRewardGalleryVideos_dtor` (0x1dfd98): destroy the videos screen.",
    0x001d_fdc0,
    0x001d_fdc8,
    0x001d_fde0
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_toys_dtor,
    "`cFEStateRewardGalleryToys_dtor` (0x1dfe68): destroy the toys screen.",
    0x001d_fe90,
    0x001d_fe98,
    0x001d_feb0
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_cheat_chars_dtor,
    "`cFEStateRewardGalleryCheatChars_dtor` (0x1dff38): destroy the cheat-characters screen.",
    0x001d_ff60,
    0x001d_ff68,
    0x001d_ff80
);

// ---------------------------------------------------------------------------
// Overworld screens.

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// Front-end destructors, modifiers and screen initialisation.

// ---------------------------------------------------------------------------
// Popup / screen destructors.

// ---------------------------------------------------------------------------
// `MessageCenter_RemoveMessage` (0x1e31b8): shift the inbox entries after
// `idx` down by one, carry the selection bit down with them and decrement the
// count.

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// FE message centre.

// ---------------------------------------------------------------------------
// `MessageCenter_GetIndexInType` (0x001e2dc0).
//
// `int MessageCenter::GetIndexInType(int type, int id)`: walk the message
// type's entries to the one holding `id` and return its running index.

// ---------------------------------------------------------------------------
// `OVScreenMultiplayerStandings_Init` (0x001e8f00).
//
// `void OVScreenMultiplayerStandings::Init(self)`: build the standings and
// header widgets and hook up the audio cue.

// ---------------------------------------------------------------------------
// Final-standings screen.

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// cOVState_ViewPopup_OnWidgetAction (0x00001e5800).

// ---------------------------------------------------------------------------
// cOVState_ViewPopup_GetGroupVariant (0x00001e5aa0).

// ---------------------------------------------------------------------------
// OVScreenMessageCenter_UpdateCountText (0x00001e4758).

// ---------------------------------------------------------------------------
// Message center.

// ---------------------------------------------------------------------------
// Functions.

// ---------------------------------------------------------------------------
// MessageCenter_Update (0x1e1458)

// gp - 0x1030: non-zero = updates off

// gp - 0x1028: group table initialised

// gp - 0x1034: clock at the last trigger

// gp + 0x2a74: object whose +0x1c is the clock

// ---------------------------------------------------------------------------
// MessageCenter_EmptyTrigger (0x1e1548)

// GetHashValue32(char*)

// cUIEngine_addScreenByHashName

// cUIScreen_playFrame

// cUIScreen_getObjectByHashName

// cUIText_setUnicodeStringByID

// UIState_ctor

// UIState_dtor
pub(crate) const NET_FE_STATE_CTOR: u32 = 0x001a_8500;

// NetFEState_ctor

// cFEStateBraggingRights_InitPlayerRows

/// `cFEStateChatRoom_ctor_2(self)` (0x1df580): `NetFEState_ctor`, clear the
/// word at `self+0x6f8`, then the chat-room vtable at `self+8`.
pub fn cfe_state_chat_room_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 0;
        frame.save(c, S0, 0x10);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, NET_FE_STATE_CTOR, 0x001d_f59c)?;
        c.g[V1][0] = 0x0046_ae58;
        c.g[V0][0] = c.g[S0][0];
        Addr(r32(c, S0).wrapping_add(0x6f8)).sw(c, 0);
        let value = c.g[V1][0];
        Addr(r32(c, S0).wrapping_add(8)).sw(c, value);
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

// The four message posts below are structural ports: the generated labelled
// blocks are kept as they are (every `lq` restore and cycle charge sits on the
// path it does in the generated body), with the calls through `Callee` and the
// unwind checks through `?`. Each one's game-level meaning is in its doc
// comment; the block nesting is the generated one.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;

    use ssx3_ee as ee;

    // -------------------------------------------------------- message center

    // ------------------------------------------------------------- screens

    /// The allocator mutex (`EA_Mutex` at 0x538b00); "held by this thread"
    /// (id 0x42, which the first fake syscall also returns) so the real
    /// `__builtin_delete` takes its fast path.
    pub(crate) const MEM_MUTEX: u32 = 0x0053_8b00;

    pub(crate) fn alloc_setup(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(MEM_MUTEX + 4, 0x42);
        c.bus.write32(fakes::LOG_RESULTS, 0x42);
        c.bus.write32(MEM_MUTEX + 8, r.next_u32() % 4);
    }

    /// A deleting-destructor test: `this` is a scratch object, `a1` picks the
    /// deleting / non-deleting branch, and the real `operator delete` runs
    /// (fast path of the allocator mutex).
    pub(crate) fn dtor_case(generated: GuestFn, hand: GuestFn, salt: u64) {
        check(generated, hand, 40, &|c, seed| {
            let mut r = machine(c, seed, salt, 1);
            alloc_setup(c, &mut r);
            c.g[A0][0] = fakes::ptr(&mut r) as u64;
            c.g[A1][0] = (seed % 2) as u64;
        });
    }

    #[test]
    fn ui_sound_base_dtor_matches() {
        dtor_case(ee::s04::f_001e1048__generated, ui_sound_base_dtor, 0x1e1048);
    }

    // ------------------------------------------------------- message center

    // ------------------------------------------------------ overlay screens

    /// Scrambled registers, the fake hooks, a game-like `gp_2`, and the BELibrary
    /// singleton replaced by a zeroed dummy (so `cBE_getBE` takes its cheap
    /// path).
    pub(crate) fn setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x1000);
        c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
        r
    }

    /// One test per reward-gallery destructor.
    macro_rules! dtor_test {
        ($tname:ident, $addr:expr, $gen:expr, $hand:expr) => {
            #[test]
            fn $tname() {
                check($gen, $hand, 100, &|c, seed| {
                    let _r = setup(c, seed, $addr);
                    c.g[A0][0] = DATA as u64;
                    c.g[A1][0] = 0;
                    c.bus.write32(DATA + 0x78, 0);
                    c.bus.write32(DATA + 0x8ec, 0xffff_ffff);
                });
            }
        };
    }

    dtor_test!(
        cfe_state_reward_gallery_dtor_matches,
        0x1dfa10,
        ssx3_ee::s04::f_001dfa10__generated,
        cfe_state_reward_gallery_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_posters_dtor_matches,
        0x1dfb28,
        ssx3_ee::s04::f_001dfb28__generated,
        cfe_state_reward_gallery_posters_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_trading_cards_dtor_matches,
        0x1dfbf8,
        ssx3_ee::s04::f_001dfbf8__generated,
        cfe_state_reward_gallery_trading_cards_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_concept_arts_dtor_matches,
        0x1dfcc8,
        ssx3_ee::s04::f_001dfcc8__generated,
        cfe_state_reward_gallery_concept_arts_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_videos_dtor_matches,
        0x1dfd98,
        ssx3_ee::s04::f_001dfd98__generated,
        cfe_state_reward_gallery_videos_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_toys_dtor_matches,
        0x1dfe68,
        ssx3_ee::s04::f_001dfe68__generated,
        cfe_state_reward_gallery_toys_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_cheat_chars_dtor_matches,
        0x1dff38,
        ssx3_ee::s04::f_001dff38__generated,
        cfe_state_reward_gallery_cheat_chars_dtor
    );

    // ------------------------------------------------------------------
    // Message center.

    // -----------------------------------------------------------------------
    // Message center, interrupt table, tags.

    // ------------------------------------------------------------------
    // UI / lobby.

    // -------------------------------------------------- final standings init

    // --------------------------------------------------------- message center

    // -------------------------------------------------- FE state constructor.

    // ----------------------------------------------------------- Message centre.

    // ------------------------------------------------------ message center

    // ------------------------------------------------ MessageCenter_EmptyTrigger

    use std::sync::atomic::AtomicUsize;

    /// Gated fakes for the callees that have an override slot. `mode` 1: a
    /// call whose bit (`log index & 15`) is set in the mask word returns 0;
    /// mode 2: returns -1 (the fakes alone return non-zero pointers).
    macro_rules! oc782_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $mode:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC782_CTRL) != OC782_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let n = c.bus.read32(fakes::LOG_COUNT);
                    fakes::fake_call(c, $addr);
                    if $mode != 0
                        && c.pc >> 16 != 0xdead
                        && c.bus.read32(OC782_CTRL + 4) >> (n & 15) & 1 != 0
                    {
                        c.g[V0][0] = if $mode == 1 { 0 } else { !0u64 };
                    }
                }
            )*
        };
    }

    oc782_fakes!();

    use crate::difftest::elf_image;

    use crate::difftest::SP as TEST_SP;
    use crate::difftest::fakes::machine_rt as machine_m2;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    use std::ptr::addr_of_mut;

    pub(crate) const SEEDS_11: u32 = 240;

    /// Gate word of this module's gated fakes (its own word in the machine).
    pub(crate) const CTRL: u32 = DATA + 0x7e_0000;

    pub(crate) const MAGIC: u32 = 0x4f43_3948;

    /// Forced-result mailboxes: one word per fake address at `MAIL + (addr & 0xffc)`.
    pub(crate) const MAIL: u32 = DATA + 0x7f_0000;

    /// Fixture objects, clear of the fakes' pointers (`DATA..DATA+0x40000`)
    /// and of the call log (`DATA+0x100000`).
    pub(crate) const SELF: u32 = DATA + 0x50_0000;

    pub(crate) const DEF_VT: u32 = DATA + 0x50_3200;

    /// A zeroed buffer: the empty hash name the gp globals point at.
    pub(crate) const NAME: u32 = DATA + 0x51_0000;

    pub(crate) fn oc948_mail(addr: u32) -> u32 {
        MAIL + (addr & 0xffc)
    }

    /// The fake callee: logs the call, then returns the forced result of
    /// its mailbox unless it unwound.
    pub(crate) fn oc948_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc948_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 3) as u64;
        }
    }

    /// The miss hook of this module's machines (targets outside the table).
    pub(crate) fn oc948_miss(c: &mut Cpu, target: u32) {
        oc948_fake_call(c, target)
    }

    /// Gated fakes for the callees with override slots: with the gate off they
    /// run the body they replaced.
    macro_rules! oc948_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CTRL) != MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc948_fake_call(c, $addr);
                }
            )*
            fn oc948_install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc948_fakes!(
        (
            oc948_fake_397cc0,
            OC948_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc948_fake_39c870,
            OC948_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc948_fake_39d860,
            OC948_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc948_fake_3a1000,
            OC948_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc948_fake_39e2a0,
            OC948_PREV_39E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            oc948_fake_39e390,
            OC948_PREV_39E390,
            ee::s13::OVERRIDE_0039E390,
            ee::s13::f_0039e390__generated,
            0x0039_e390
        ),
        (
            oc948_fake_1a8500,
            OC948_PREV_1A8500,
            ee::s03::OVERRIDE_001A8500,
            ee::s03::f_001a8500__generated,
            0x001a_8500
        ),
        (
            oc948_fake_1926f0,
            OC948_PREV_1926F0,
            ee::s02::OVERRIDE_001926F0,
            ee::s02::f_001926f0__generated,
            0x0019_26f0
        ),
    );

    /// Scrambled machine with this module's fakes hooked and its gate open.
    pub(crate) fn oc948_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
    ) -> crate::difftest::Rng {
        oc948_install();
        let r = machine(c, seed, salt, calls);
        c.hooks.miss = oc948_miss;
        c.bus.write32(CTRL, MAGIC);
        // The data the callees read through gp: the hash names and the
        // default sound object (`gp+0x2968`, a vtable pointer).
        c.bus.write32(GAME_GP.wrapping_sub(0x1bb0), NAME);
        c.bus.write32(GAME_GP.wrapping_sub(0x1bac), NAME);
        c.bus.write32(GAME_GP + 0x2968, DEF_VT);
        r
    }

    #[test]
    fn cfe_state_chat_room_ctor_2_matches() {
        check(
            ee::s04::f_001df580__generated,
            cfe_state_chat_room_ctor_2,
            SEEDS_11,
            &|c, seed| {
                let _ = oc948_machine(c, seed, 0x001d_f580, 1);
                c.g[A0][0] = SELF as u64;
            },
        );
    }

    /// Control word of this module's gated fakes (own gate, own magic).
    pub(crate) const OC955_CTRL: u32 = DATA + 0xe_8000;

    pub(crate) const OC955_MAGIC: u32 = 0x0955_f00d;

    /// What the `BENewPlayerInt_GetHumanRider` fake returns for argument 0 and 1.
    pub(crate) const OC955_HUMAN: u32 = OC955_CTRL + 0x20;

    /// What the two `UIEngine_CreateScreen` fake calls return.
    pub(crate) const OC955_SCREEN: u32 = OC955_CTRL + 0x28;

    /// The n-th `UIScreen_FindObject` call that finds nothing.
    pub(crate) const OC955_MISSING: u32 = OC955_CTRL + 0x30;

    /// Per-target call counters of the fakes.
    pub(crate) const OC955_COUNTS: u32 = OC955_CTRL + 0x400;

    pub(crate) const OC955_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC955_WORLD: u32 = DATA + 0x2000;

    pub(crate) const OC955_SETUP: u32 = DATA + 0x3000;

    /// Found UI objects: two of them, `0x200` apart, sharing one vtable.
    pub(crate) const OC955_OBJ: u32 = DATA + 0x4000;

    pub(crate) const OC955_VT: u32 = DATA + 0x4800;

    pub(crate) const OC955_SCREEN_OBJ: u32 = DATA + 0x5000;

    pub(crate) const OC955_TARGETS: [u32; 19] = [
        0x0014_4bf0,
        0x0014_6e98,
        0x0014_dc80,
        0x0014_dd58,
        0x0014_eec8,
        0x0020_a380,
        0x0023_8590,
        0x002c_2540,
        0x002c_27c0,
        0x0031_7670,
        0x0039_7cc0,
        0x0039_c870,
        0x0039_d860,
        0x0039_e8b8,
        0x0039_e948,
        0x003a_0c50,
        0x003a_0e90,
        0x003a_1000,
        0x0041_7828,
    ];

    /// Logged fake with scripted results: the human rider ids, the created
    /// screens (or none) and the objects `UIScreen_FindObject` finds.
    pub(crate) fn oc955_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let idx = OC955_TARGETS.iter().position(|&t| t == target).unwrap() as u32;
        let n = c.bus.read32(OC955_COUNTS + 4 * idx);
        c.bus.write32(OC955_COUNTS + 4 * idx, n + 1);
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        match target {
            0x0014_6e98 => {
                let v = c.bus.read32(OC955_HUMAN + 4 * (a1 & 1));
                c.g[V0][0] = v as u64;
            }
            0x0039_7cc0 => {
                let v = c.bus.read32(OC955_SCREEN + 4 * n.min(1));
                c.g[V0][0] = v as u64;
            }
            0x0039_d860 => {
                let miss = c.bus.read32(OC955_MISSING);
                c.g[V0][0] = if n == miss {
                    0
                } else {
                    (OC955_OBJ + 0x200 * (n & 1)) as u64
                };
            }
            _ => {}
        }
    }

    macro_rules! oc955_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC955_CTRL) != OC955_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                oc955_fake(c, $addr);
            }
        };
    }

    oc955_gated!(
        oc955_f_144bf0,
        OC955_P_144BF0,
        0x0014_4bf0,
        ee::s01::f_00144bf0__generated
    );

    oc955_gated!(
        oc955_f_146e98,
        OC955_P_146E98,
        0x0014_6e98,
        ee::s01::f_00146e98__generated
    );

    oc955_gated!(
        oc955_f_14dc80,
        OC955_P_14DC80,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated
    );

    oc955_gated!(
        oc955_f_14dd58,
        OC955_P_14DD58,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated
    );

    oc955_gated!(
        oc955_f_14eec8,
        OC955_P_14EEC8,
        0x0014_eec8,
        ee::s01::f_0014eec8__generated
    );

    oc955_gated!(
        oc955_f_20a380,
        OC955_P_20A380,
        0x0020_a380,
        ee::s05::f_0020a380__generated
    );

    oc955_gated!(
        oc955_f_238590,
        OC955_P_238590,
        0x0023_8590,
        ee::s06::f_00238590__generated
    );

    oc955_gated!(
        oc955_f_2c2540,
        OC955_P_2C2540,
        0x002c_2540,
        ee::s08::f_002c2540__generated
    );

    oc955_gated!(
        oc955_f_2c27c0,
        OC955_P_2C27C0,
        0x002c_27c0,
        ee::s08::f_002c27c0__generated
    );

    oc955_gated!(
        oc955_f_317670,
        OC955_P_317670,
        0x0031_7670,
        ee::s10::f_00317670__generated
    );

    oc955_gated!(
        oc955_f_397cc0,
        OC955_P_397CC0,
        0x0039_7cc0,
        ee::s13::f_00397cc0__generated
    );

    oc955_gated!(
        oc955_f_39c870,
        OC955_P_39C870,
        0x0039_c870,
        ee::s13::f_0039c870__generated
    );

    oc955_gated!(
        oc955_f_39d860,
        OC955_P_39D860,
        0x0039_d860,
        ee::s13::f_0039d860__generated
    );

    oc955_gated!(
        oc955_f_39e8b8,
        OC955_P_39E8B8,
        0x0039_e8b8,
        ee::s13::f_0039e8b8__generated
    );

    oc955_gated!(
        oc955_f_39e948,
        OC955_P_39E948,
        0x0039_e948,
        ee::s13::f_0039e948__generated
    );

    oc955_gated!(
        oc955_f_3a0c50,
        OC955_P_3A0C50,
        0x003a_0c50,
        ee::s13::f_003a0c50__generated
    );

    oc955_gated!(
        oc955_f_3a0e90,
        OC955_P_3A0E90,
        0x003a_0e90,
        ee::s13::f_003a0e90__generated
    );

    oc955_gated!(
        oc955_f_3a1000,
        OC955_P_3A1000,
        0x003a_1000,
        ee::s13::f_003a1000__generated
    );

    oc955_gated!(
        oc955_f_417828,
        OC955_P_417828,
        0x0041_7828,
        ee::s15::f_00417828__generated
    );

    pub(crate) fn oc955_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00144BF0),
            oc955_f_144bf0,
            &OC955_P_144BF0,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00146E98),
            oc955_f_146e98,
            &OC955_P_146E98,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc955_f_14dc80,
            &OC955_P_14DC80,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc955_f_14dd58,
            &OC955_P_14DD58,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014EEC8),
            oc955_f_14eec8,
            &OC955_P_14EEC8,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0020A380),
            oc955_f_20a380,
            &OC955_P_20A380,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00238590),
            oc955_f_238590,
            &OC955_P_238590,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2540),
            oc955_f_2c2540,
            &OC955_P_2C2540,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C27C0),
            oc955_f_2c27c0,
            &OC955_P_2C27C0,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc955_f_317670,
            &OC955_P_317670,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00397CC0),
            oc955_f_397cc0,
            &OC955_P_397CC0,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc955_f_39c870,
            &OC955_P_39C870,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc955_f_39d860,
            &OC955_P_39D860,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E8B8),
            oc955_f_39e8b8,
            &OC955_P_39E8B8,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E948),
            oc955_f_39e948,
            &OC955_P_39E948,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0C50),
            oc955_f_3a0c50,
            &OC955_P_3A0C50,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0E90),
            oc955_f_3a0e90,
            &OC955_P_3A0E90,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A1000),
            oc955_f_3a1000,
            &OC955_P_3A1000,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc955_f_417828,
            &OC955_P_417828,
        );
    }

    pub(crate) fn oc955_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// The seed picks the standings screen's inputs: the race state (1 = race
    /// result, 2 = final), the event mode byte, the 2-player flag, the
    /// winner flag, the AI count, the standing tables, the two human riders,
    /// whether a screen is created, which object lookup fails.
    pub(crate) fn oc955_setup(c: &mut Cpu, seed: u32, calls: u32) {
        oc955_install_fakes();
        fakes::machine(c, seed, 0x1e5b80, calls);
        elf_image(c);
        let h = fakes::mix(seed as u64 * 0x9e37 + 5);
        let pick = |shift: u32, n: u32| ((h >> shift) as u32) % n;
        oc955_w(c, OC955_CTRL, OC955_MAGIC);
        c.pc = 0x001e_5b80;
        c.g[A0][0] = OC955_SELF as u64;
        oc955_w(c, OC955_SELF + 0x10, DATA + 0x6000);
        // world: setup pointer at +0xc0, localisation object at +0x8c.
        oc955_w(c, crate::difftest::GAME_GP.wrapping_sub(0x848), OC955_WORLD);
        oc955_w(c, OC955_WORLD + 0xc0, OC955_SETUP);
        oc955_w(c, OC955_WORLD + 0x8c, OC955_SCREEN_OBJ);
        oc955_w(c, OC955_SCREEN_OBJ + 4, OC955_OBJ);
        for i in 0..0x80u32 {
            let w = fakes::mix(h + i as u64) as u32;
            oc955_w(c, OC955_SETUP + 4 * i, w & 7);
        }
        oc955_w(c, OC955_SETUP, pick(0, 4));
        oc955_w(c, OC955_SETUP + 0x10, pick(4, 6));
        oc955_w(
            c,
            OC955_SETUP + 0x70,
            if pick(8, 2) == 0 { 3 } else { pick(9, 3) },
        );
        // the race globals (mode byte +0x48, flag +0x49; standing tables)
        c.bus.write8(0x0053_5bc8 + 0x48, pick(11, 4) as u8);
        c.bus.write8(0x0053_5bc8 + 0x49, pick(13, 3) as u8);
        for i in 0..8u32 {
            oc955_w(c, 0x0053_6708 + 4 * i, (i + pick(15, 8)) % 8);
            oc955_w(c, 0x0053_6730 + 4 * i, pick(18 + i, 7));
            oc955_w(c, 0x0053_66d0 + 4 * i, pick(30 + i, 2));
        }
        oc955_w(c, OC955_HUMAN, pick(20, 3));
        oc955_w(c, OC955_HUMAN + 4, pick(22, 3));
        let none = pick(24, 5) == 0;
        oc955_w(c, OC955_SCREEN, if none { 0 } else { OC955_SCREEN_OBJ });
        oc955_w(
            c,
            OC955_SCREEN + 4,
            if pick(26, 5) == 0 {
                0
            } else {
                OC955_SCREEN_OBJ
            },
        );
        oc955_w(
            c,
            OC955_MISSING,
            if pick(28, 4) == 0 {
                pick(33, 40)
            } else {
                0x7fff_ffff
            },
        );
        // objects: [+4] self, [+8] vtable; vtable methods are machine fakes.
        for i in 0..2u32 {
            let o = OC955_OBJ + 0x200 * i;
            oc955_w(c, o + 4, OC955_OBJ);
            oc955_w(c, o + 8, OC955_VT);
        }
        for (k, off) in [0x24u32, 0x44, 0x4c].into_iter().enumerate() {
            oc955_w(c, OC955_VT + off, FAKE + 0x10 * (k as u32 + 1));
        }
        c.bus.write16(OC955_OBJ + 0x20, 0);
    }

    /// The fixture reaches many distinct paths of the generated body.
    #[test]
    fn ov_screen_freestyle_standings_init_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..600 {
            let mut c = fresh();
            oc955_setup(&mut c, seed, 0);
            let before = c.cycles;
            ee::s04::f_001e5b80__generated(&mut c);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 40, "paths {} {seen:?}", seen.len());
    }

    /// Gate word of this module's callee fakes (machine RAM, never
    /// `DATA+0x100000`), and the mailbox of the results they force.
    pub(crate) const OC956_CTRL: u32 = DATA + 0x0020_0000;

    pub(crate) const OC956_MAGIC: u32 = 0x0956_c0de;

    pub(crate) const OC956_BOX: u32 = DATA + 0x0020_0100;

    pub(crate) const OC956_BOX_SCREEN: u32 = 0;

    pub(crate) const OC956_BOX_FIRST_OBJ: u32 = 1;

    pub(crate) const OC956_BOX_OBJ: u32 = 2;

    pub(crate) const OC956_BOX_IF8: u32 = 3;

    pub(crate) const OC956_BOX_IFD: u32 = 4;

    pub(crate) const OC956_BOX_PLAYER: u32 = 5;

    pub(crate) const OC956_BOX_OBJ_CALLS: u32 = 6;

    // Fixture layout (inside DATA..DATA+0xfffff, above the fakes' pointers).
    pub(crate) const OC956_SELF: u32 = DATA + 0x8_0000;

    pub(crate) const OC956_SCREEN: u32 = DATA + 0x8_0200;

    pub(crate) const OC956_OBJ: u32 = DATA + 0x8_0300;

    pub(crate) const OC956_OBJ_VT: u32 = DATA + 0x8_0400;

    pub(crate) const OC956_IF8: u32 = DATA + 0x8_0500;

    pub(crate) const OC956_IFD: u32 = DATA + 0x8_0600;

    pub(crate) const OC956_WORLD: u32 = DATA + 0x8_0700;

    pub(crate) const OC956_GAME: u32 = DATA + 0x8_0800;

    pub(crate) const OC956_RIDERS: u32 = DATA + 0x8_0900;

    pub(crate) const OC956_MODE: u32 = DATA + 0x8_0b00;

    pub(crate) const OC956_LOC: u32 = DATA + 0x8_0c00;

    pub(crate) const OC956_LOC_VT: u32 = DATA + 0x8_0d00;

    pub(crate) const OC956_RIDER: u32 = DATA + 0x8_1000;

    pub(crate) const OC956_G_EVENT: u32 = 0x0053_5bc8;

    pub(crate) const OC956_G_SLOTS: u32 = 0x0053_6730;

    pub(crate) const OC956_G_SCORES: u32 = 0x0053_6640;

    /// A fake call that forces the results the body dereferences: the screen
    /// (397cc0), the object lookups (39d860: the first may be null, the rest
    /// are the shared object), interfaces 8 and 0xd (14dd58) and the player
    /// (146e98). Everything else returns the fake's hash pointer.
    pub(crate) fn oc956_fake_call(c: &mut Cpu, target: u32) {
        let ret = c.g[RA][0] as u32;
        let a1 = c.g[A1][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ret {
            return;
        }
        let slot = |k: u32| OC956_BOX + 4 * k;
        let v = match target {
            0x0039_7cc0 => Some(c.bus.read32(slot(OC956_BOX_SCREEN))),
            0x0039_d860 => {
                let n = c.bus.read32(slot(OC956_BOX_OBJ_CALLS));
                c.bus.write32(slot(OC956_BOX_OBJ_CALLS), n + 1);
                let k = if n == 0 {
                    OC956_BOX_FIRST_OBJ
                } else {
                    OC956_BOX_OBJ
                };
                Some(c.bus.read32(slot(k)))
            }
            0x0014_dd58 if a1 == 8 => Some(c.bus.read32(slot(OC956_BOX_IF8))),
            0x0014_dd58 if a1 == 0xd => Some(c.bus.read32(slot(OC956_BOX_IFD))),
            0x0014_6e98 => Some(c.bus.read32(slot(OC956_BOX_PLAYER))),
            _ => None,
        };
        if let Some(v) = v {
            c.g[V0][0] = v as u64;
        }
    }

    pub(crate) fn oc956_fake_317670(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_317670),
                ee::s10::f_00317670__generated,
            );
        }
        oc956_fake_call(c, 0x0031_7670);
    }

    pub(crate) fn oc956_fake_397cc0(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_397cc0),
                ee::s13::f_00397cc0__generated,
            );
        }
        oc956_fake_call(c, 0x0039_7cc0);
    }

    pub(crate) fn oc956_fake_39c870(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39c870),
                ee::s13::f_0039c870__generated,
            );
        }
        oc956_fake_call(c, 0x0039_c870);
    }

    pub(crate) fn oc956_fake_20a380(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_20a380),
                ee::s05::f_0020a380__generated,
            );
        }
        oc956_fake_call(c, 0x0020_a380);
    }

    pub(crate) fn oc956_fake_39d860(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39d860),
                ee::s13::f_0039d860__generated,
            );
        }
        oc956_fake_call(c, 0x0039_d860);
    }

    pub(crate) fn oc956_fake_14dc80(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_14dc80),
                ee::s01::f_0014dc80__generated,
            );
        }
        oc956_fake_call(c, 0x0014_dc80);
    }

    pub(crate) fn oc956_fake_14dd58(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_14dd58),
                ee::s01::f_0014dd58__generated,
            );
        }
        oc956_fake_call(c, 0x0014_dd58);
    }

    pub(crate) fn oc956_fake_39e8b8(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39e8b8),
                ee::s13::f_0039e8b8__generated,
            );
        }
        oc956_fake_call(c, 0x0039_e8b8);
    }

    pub(crate) fn oc956_fake_39e948(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39e948),
                ee::s13::f_0039e948__generated,
            );
        }
        oc956_fake_call(c, 0x0039_e948);
    }

    pub(crate) fn oc956_fake_146e98(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_146e98),
                ee::s01::f_00146e98__generated,
            );
        }
        oc956_fake_call(c, 0x0014_6e98);
    }

    pub(crate) fn oc956_fake_417828(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_417828),
                ee::s15::f_00417828__generated,
            );
        }
        oc956_fake_call(c, 0x0041_7828);
    }

    pub(crate) fn oc956_fake_2c2508(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_2c2508),
                ee::s08::f_002c2508__generated,
            );
        }
        oc956_fake_call(c, 0x002c_2508);
    }

    pub(crate) fn oc956_fake_2c26d0(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_2c26d0),
                ee::s08::f_002c26d0__generated,
            );
        }
        oc956_fake_call(c, 0x002c_26d0);
    }

    pub(crate) fn oc956_fake_3a0e90(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_3a0e90),
                ee::s13::f_003a0e90__generated,
            );
        }
        oc956_fake_call(c, 0x003a_0e90);
    }

    pub(crate) fn oc956_fake_294f78(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_294f78),
                ee::s08::f_00294f78__generated,
            );
        }
        oc956_fake_call(c, 0x0029_4f78);
    }

    pub(crate) fn oc956_fake_28b180(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_28b180),
                ee::s07::f_0028b180__generated,
            );
        }
        oc956_fake_call(c, 0x0028_b180);
    }

    pub(crate) fn oc956_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc956_fake_317670,
            fakes::prev_cell(oc956_fake_317670),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_00397CC0),
            oc956_fake_397cc0,
            fakes::prev_cell(oc956_fake_397cc0),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc956_fake_39c870,
            fakes::prev_cell(oc956_fake_39c870),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s05::OVERRIDE_0020A380),
            oc956_fake_20a380,
            fakes::prev_cell(oc956_fake_20a380),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc956_fake_39d860,
            fakes::prev_cell(oc956_fake_39d860),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc956_fake_14dc80,
            fakes::prev_cell(oc956_fake_14dc80),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc956_fake_14dd58,
            fakes::prev_cell(oc956_fake_14dd58),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039E8B8),
            oc956_fake_39e8b8,
            fakes::prev_cell(oc956_fake_39e8b8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039E948),
            oc956_fake_39e948,
            fakes::prev_cell(oc956_fake_39e948),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00146E98),
            oc956_fake_146e98,
            fakes::prev_cell(oc956_fake_146e98),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc956_fake_417828,
            fakes::prev_cell(oc956_fake_417828),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s08::OVERRIDE_002C2508),
            oc956_fake_2c2508,
            fakes::prev_cell(oc956_fake_2c2508),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s08::OVERRIDE_002C26D0),
            oc956_fake_2c26d0,
            fakes::prev_cell(oc956_fake_2c26d0),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_003A0E90),
            oc956_fake_3a0e90,
            fakes::prev_cell(oc956_fake_3a0e90),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s08::OVERRIDE_00294F78),
            oc956_fake_294f78,
            fakes::prev_cell(oc956_fake_294f78),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            oc956_fake_28b180,
            fakes::prev_cell(oc956_fake_28b180),
        );
    }

    pub(crate) fn oc956_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The overlay state with random mode, event bytes, interface values,
    /// player slot and score tables; `seed` also picks null first object /
    /// null screen cases. `calls` bounds the call index at which a fake unwinds.
    pub(crate) fn oc956_fix(c: &mut Cpu, seed: u32, calls: u32) {
        oc956_install();
        let mut r: Rng = fakes::machine(c, seed, 0x956, calls);
        oc956_w(c, OC956_CTRL, OC956_MAGIC);
        c.g[A0][0] = OC956_SELF as u64;

        // The world (gp-0x848): game mode, localisation, riders.
        oc956_w(c, GAME_GP.wrapping_sub(0x848), OC956_WORLD);
        oc956_w(c, OC956_WORLD + 0xc0, OC956_MODE);
        oc956_w(c, OC956_WORLD + 0x8c, OC956_LOC);
        oc956_w(c, OC956_WORLD + 0x84, OC956_GAME);
        oc956_w(c, OC956_GAME + 0xc, OC956_RIDERS);
        let mode = r.next_u32() % 5;
        oc956_w(c, OC956_MODE, mode);
        let m70 = if r.next_u32() & 1 != 0 {
            3
        } else {
            r.next_u32() % 5
        };
        oc956_w(c, OC956_MODE + 0x70, m70);
        oc956_w(c, OC956_LOC + 4, OC956_LOC_VT);
        c.bus.write16(OC956_LOC_VT + 0x20, 0);
        oc956_w(c, OC956_LOC_VT + 0x24, FAKE + 0x50);
        for i in 0..8u32 {
            let rider = OC956_RIDER + 0x600 * i;
            oc956_w(c, OC956_RIDERS + 4 * i + 0x28, rider);
            let flag = if r.next_u32() % 3 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            oc956_w(c, rider + 0x480, flag);
        }

        // Event bytes and the per-player tables.
        let ev48 = if r.next_u32() % 3 == 0 {
            6
        } else {
            r.next_u32() % 6
        };
        let b49 = if r.next_u32() % 3 == 0 {
            2
        } else {
            r.next_u32() % 4
        };
        let b4a = [4u8, 5, 9, 10, 11, 0, 3, 5][(r.next_u32() % 8) as usize];
        c.bus.write8(OC956_G_EVENT + 0x48, ev48 as u8);
        c.bus.write8(OC956_G_EVENT + 0x49, b49 as u8);
        c.bus.write8(OC956_G_EVENT + 0x4a, b4a);
        for i in 0..8u32 {
            let slot = r.next_u32() % 9;
            oc956_w(c, OC956_G_SLOTS + 4 * i, slot);
            let score = r.next_u32();
            oc956_w(c, OC956_G_SCORES + 4 * i, score);
        }

        // Interfaces 8 (two ints, either may be negative) and 0xd (+0x14: 0..4).
        let neg = |r: &mut Rng| {
            if r.next_u32() & 1 != 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32() & 0x7fff_ffff
            }
        };
        let (n18, n1c) = (neg(&mut r), neg(&mut r));
        oc956_w(c, OC956_IF8 + 0x18, n18);
        oc956_w(c, OC956_IF8 + 0x1c, n1c);
        oc956_w(c, OC956_IFD + 0x14, r.next_u32() % 5);

        // The screen and its objects (one vtable slot +0x4c, delta +0x48).
        oc956_w(c, OC956_OBJ + 8, OC956_OBJ_VT);
        c.bus.write16(OC956_OBJ_VT + 0x48, 0);
        oc956_w(c, OC956_OBJ_VT + 0x4c, FAKE + 0x40);
        oc956_w(c, OC956_OBJ + 0x90, r.next_u32() & 0xf0);

        // Forced results.
        let box_ = |k: u32| OC956_BOX + 4 * k;
        oc956_w(
            c,
            box_(OC956_BOX_SCREEN),
            if seed % 7 == 0 { 0 } else { OC956_SCREEN },
        );
        oc956_w(
            c,
            box_(OC956_BOX_FIRST_OBJ),
            if seed % 6 == 0 { 0 } else { OC956_OBJ },
        );
        oc956_w(c, box_(OC956_BOX_OBJ), OC956_OBJ);
        oc956_w(c, box_(OC956_BOX_IF8), OC956_IF8);
        oc956_w(c, box_(OC956_BOX_IFD), OC956_IFD);
        let player = r.next_u32() % 8;
        oc956_w(c, box_(OC956_BOX_PLAYER), player);
    }

    /// The fixture reaches many distinct paths (total cycle costs of the
    /// generated body over the seeds, no unwinds).
    #[test]
    fn ov_screen_finish_ov2_init_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400u32 {
            let mut c = fresh();
            oc956_fix(&mut c, seed, 0);
            let before = c.cycles;
            run_generated(&mut c, ee::s04::f_001e8200__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 20, "only {} paths: {seen:?}", seen.len());
    }

    /// The fixture's control words: the gate of the fakes, the answer of the
    /// flag query, and the BE progress counter chain the peak flag reads.
    pub(crate) const OC958_CTRL: u32 = DATA + 0x28_0000;

    pub(crate) const OC958_GATE: u32 = OC958_CTRL;

    pub(crate) const OC958_FLAG: u32 = OC958_CTRL + 0x10;

    pub(crate) const OC958_MAGIC: u32 = 0x4f43_3938;

    pub(crate) const OC958_WORLD: u32 = DATA + 0x1000;

    pub(crate) const OC958_BE: u32 = DATA + 0x1100;

    pub(crate) const OC958_COUNTER_PTR: u32 = DATA + 0x1200;

    /// The fake callee: logs like the plain fake; `MessageCenter_IsFlagSet`
    /// answers with the fixture's flag word, `StrHash` with its argument.
    pub(crate) fn oc958_hook(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let flag = c.bus.read32(OC958_FLAG);
        fakes::fake_call(c, target);
        if c.pc != ra {
            return;
        }
        match target {
            0x001e_3a30 => c.g[V0][0] = flag as u64,
            0x0031_7670 => c.g[V0][0] = a0,
            _ => {}
        }
    }

    macro_rules! oc958_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC958_GATE) != OC958_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc958_hook(c, $addr);
                }
            )*
            pub(crate) fn oc958_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc958_fakes!(
        (
            oc958_fk_1e3a30,
            OC958_PREV_1E3A30,
            ee::s04::OVERRIDE_001E3A30,
            ee::s04::f_001e3a30__generated,
            0x001e_3a30
        ),
        (
            oc958_fk_1e3a78,
            OC958_PREV_1E3A78,
            ee::s04::OVERRIDE_001E3A78,
            ee::s04::f_001e3a78__generated,
            0x001e_3a78
        ),
        (
            oc958_fk_317670,
            OC958_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
    );

    /// Distinct cycle totals of the generated body over `seeds` fixtures (no
    /// unwinds): at least `min` paths must be taken.
    pub(crate) fn oc958_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    // ---------------------------------------------------------------------
    // MessageCenter_MatchCharacter
    // ---------------------------------------------------------------------

    pub(crate) fn oc958_match_fixture(c: &mut Cpu, seed: u32) {
        let _ = machine(c, seed, 0x1e1a30, 0);
        elf_image(c);
        c.pc = 0x001e_1a30;
        c.g[A0][0] = (seed % 14) as u64;
        c.g[A1][0] = ((seed / 14) % 12) as u64;
    }

    #[test]
    fn message_center_match_character_paths() {
        oc958_paths(
            ee::s04::f_001e1a30__generated,
            14 * 12,
            3,
            &oc958_match_fixture,
        );
    }

    // ---------------------------------------------------------------------
    // MessageCenter_GetCharacterFlagId
    // ---------------------------------------------------------------------

    pub(crate) fn oc958_flag_id_fixture(c: &mut Cpu, seed: u32) {
        let _ = machine(c, seed, 0x1e2b38, 0);
        elf_image(c);
        c.pc = 0x001e_2b38;
        c.g[A0][0] = (seed % 14) as u64;
    }

    #[test]
    fn message_center_get_character_flag_id_paths() {
        oc958_paths(
            ee::s04::f_001e2b38__generated,
            28,
            2,
            &oc958_flag_id_fixture,
        );
    }

    // ---------------------------------------------------------------------
    // MessageCenter_GetSenderNameHash
    // ---------------------------------------------------------------------

    pub(crate) fn oc958_sender_fixture(c: &mut Cpu, seed: u32, gate: bool, calls: u32) {
        let _ = machine(c, seed, 0x1e2ea0, calls);
        elf_image(c);
        oc958_install_fakes();
        if gate {
            c.bus.write32(OC958_GATE, OC958_MAGIC);
        }
        c.pc = 0x001e_2ea0;
        c.g[A0][0] = (seed % 16) as u64;
    }

    #[test]
    fn message_center_get_sender_name_hash_paths() {
        oc958_paths(ee::s04::f_001e2ea0__generated, 16, 3, &|c, seed| {
            oc958_sender_fixture(c, seed, true, 0)
        });
    }

    // ---------------------------------------------------------------------
    // MessageCenter_SetPeakEventFlag
    // ---------------------------------------------------------------------

    /// Progress counter 0 / 5 / 12 (proceed, skip, proceed), event 0..13
    /// (6..11 through the table), set-flag argument, flag query answer.
    pub(crate) fn oc958_peak_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let _ = machine(c, seed, 0x1e1dd0, calls);
        elf_image(c);
        oc958_install_fakes();
        c.bus.write32(OC958_GATE, OC958_MAGIC);
        c.bus.write32(OC958_FLAG, (seed / 84) % 2);
        c.bus.write32(GAME_GP_WORLD, OC958_WORLD);
        c.bus.write32(OC958_WORLD + 0x84, OC958_BE);
        c.bus.write32(OC958_BE + 0x28, OC958_COUNTER_PTR);
        c.bus
            .write32(OC958_COUNTER_PTR, [0, 5, 12][(seed % 3) as usize]);
        c.pc = 0x001e_1dd0;
        c.g[A1][0] = ((seed / 3) % 14) as u64;
        c.g[A2][0] = ((seed / 42) % 2) as u64;
    }

    pub(crate) const GAME_GP_WORLD: u32 = crate::difftest::GAME_GP.wrapping_sub(0x848);

    #[test]
    fn message_center_set_peak_event_flag_paths() {
        oc958_paths(ee::s04::f_001e1dd0__generated, 336, 6, &|c, seed| {
            oc958_peak_fixture(c, seed, 0)
        });
    }

    /// Gate word of this module's fakes (in each machine's own RAM), the
    /// per-fake call counters (+0x20) and result mailboxes (+0x100).
    pub(crate) const OC959_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC959_MAGIC: u32 = 0x0959_0959;

    /// A fake callee: logs the call like `fakes::fake`, then returns `mail - 1`
    /// when the fixture put `mail` (non-zero) in this fake's mailbox for this
    /// call number (16 calls, then wraps).
    pub(crate) fn oc959_fake_call(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(OC959_CTRL + 0x20 + 4 * idx);
        c.bus.write32(OC959_CTRL + 0x20 + 4 * idx, n + 1);
        let mail = c.bus.read32(OC959_CTRL + 0x100 + 0x40 * idx + 4 * (n & 15));
        fakes::fake(c, addr, ra);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 1) as u64;
        }
    }

    macro_rules! oc959_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC959_CTRL) != OC959_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc959_fake_call(c, $addr, $idx);
                }
            )*
            fn oc959_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc959_fakes!(
        (
            oc959_fake_is_type,
            OC959_PREV_IS_TYPE,
            ee::s04::OVERRIDE_001E2D58,
            ee::s04::f_001e2d58__generated,
            0x001e2d58,
            0
        ),
        (
            oc959_fake_msg_id,
            OC959_PREV_MSG_ID,
            ee::s04::OVERRIDE_001E3620,
            ee::s04::f_001e3620__generated,
            0x001e3620,
            1
        ),
        (
            oc959_fake_msg_variant,
            OC959_PREV_MSG_VARIANT,
            ee::s04::OVERRIDE_001E3650,
            ee::s04::f_001e3650__generated,
            0x001e3650,
            2
        ),
        (
            oc959_fake_inbox,
            OC959_PREV_INBOX,
            ee::s04::OVERRIDE_001E39F8,
            ee::s04::f_001e39f8__generated,
            0x001e39f8,
            3
        ),
        (
            oc959_fake_is_flag,
            OC959_PREV_IS_FLAG,
            ee::s04::OVERRIDE_001E3A30,
            ee::s04::f_001e3a30__generated,
            0x001e3a30,
            4
        ),
        (
            oc959_fake_set_flag,
            OC959_PREV_SET_FLAG,
            ee::s04::OVERRIDE_001E3A78,
            ee::s04::f_001e3a78__generated,
            0x001e3a78,
            5
        ),
        (
            oc959_fake_find_msg,
            OC959_PREV_FIND_MSG,
            ee::s04::OVERRIDE_001E3388,
            ee::s04::f_001e3388__generated,
            0x001e3388,
            6
        ),
        (
            oc959_fake_open_popup,
            OC959_PREV_OPEN_POPUP,
            ee::s04::OVERRIDE_001E50C8,
            ee::s04::f_001e50c8__generated,
            0x001e50c8,
            7
        ),
        (
            oc959_fake_delete_msg,
            OC959_PREV_DELETE_MSG,
            ee::s04::OVERRIDE_001E5148,
            ee::s04::f_001e5148__generated,
            0x001e5148,
            8
        ),
        (
            oc959_fake_count_group,
            OC959_PREV_COUNT_GROUP,
            ee::s04::OVERRIDE_001E2BB8,
            ee::s04::f_001e2bb8__generated,
            0x001e2bb8,
            9
        ),
        (
            oc959_fake_group_variant,
            OC959_PREV_GROUP_VARIANT,
            ee::s04::OVERRIDE_001E5AA0,
            ee::s04::f_001e5aa0__generated,
            0x001e5aa0,
            10
        ),
        (
            oc959_fake_msg_count,
            OC959_PREV_MSG_COUNT,
            ee::s04::OVERRIDE_001E33E8,
            ee::s04::f_001e33e8__generated,
            0x001e33e8,
            11
        ),
        (
            oc959_fake_update_text,
            OC959_PREV_UPDATE_TEXT,
            ee::s04::OVERRIDE_001E4458,
            ee::s04::f_001e4458__generated,
            0x001e4458,
            12
        ),
        (
            oc959_fake_scroll_arrows,
            OC959_PREV_SCROLL_ARROWS,
            ee::s04::OVERRIDE_001E4658,
            ee::s04::f_001e4658__generated,
            0x001e4658,
            13
        ),
        (
            oc959_fake_refresh_list,
            OC959_PREV_REFRESH_LIST,
            ee::s04::OVERRIDE_001E48B0,
            ee::s04::f_001e48b0__generated,
            0x001e48b0,
            14
        ),
    );

    /// Mailbox of fake `idx` for call number `n`: the fake returns `value`.
    pub(crate) fn oc959_mail(c: &mut Cpu, idx: u32, n: u32, value: u32) {
        c.bus
            .write32(OC959_CTRL + 0x100 + 0x40 * idx + 4 * n, value + 1);
    }

    /// Fakes on, and a seed-dependent result for each faked callee call.
    pub(crate) fn oc959_gate(c: &mut Cpu, seed: u32) {
        oc959_install_fakes();
        c.bus.write32(OC959_CTRL, OC959_MAGIC);
        for idx in 0..15u32 {
            for n in 0..8u32 {
                let bit = (crate::difftest::fakes::mix((seed * 31 + idx * 7 + n) as u64) >> 5) & 1;
                oc959_mail(c, idx, n, bit as u32);
            }
        }
    }

    pub(crate) const OC959_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC959_EVENT: u32 = DATA + 0x2000;

    pub(crate) const OC959_SUB: u32 = DATA + 0x3000;

    pub(crate) const OC959_VT: u32 = DATA + 0x4000;

    pub(crate) const OC959_WIDGET: u32 = DATA + 0x5000;

    pub(crate) const FAKE_2: u32 = 0x0060_0000;

    /// The message-center screen object: sub-object at +0x144 (inbox view with
    /// the first-row offset byte at +0x95), eight widgets at +0xfc (each with a
    /// vtable whose slots 0x28/0x48 hold a call target), flags and sound ids.
    pub(crate) fn oc959_screen(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let s = OC959_SELF;
        c.bus.write32(s + 0x144, OC959_SUB);
        c.bus.write8(OC959_SUB + 0x95, (r.next_u32() % 4) as u8);
        c.bus.write32(s + 0x10, OC959_SUB + 0x100);
        c.bus.write32(s + 0x17c, OC959_SUB + 0x200);
        c.bus.write32(s + 0x170, seed % 2);
        c.bus.write32(s + 0x174, seed % 3);
        c.bus.write32(OC959_EVENT + 0x18, r.next_u32() % 40);
        c.bus.write32(OC959_VT + 0x28, FAKE_2);
        c.bus.write32(OC959_VT + 0x2c, FAKE_2 + 0x10);
        c.bus.write32(OC959_VT + 0x48, FAKE_2 + 0x20);
        c.bus.write32(OC959_VT + 0x4c, FAKE_2 + 0x30);
        for i in 0..8u32 {
            let w = OC959_WIDGET + 0x100 * i;
            c.bus.write32(s + 0xfc + 4 * i, w);
            c.bus.write32(w + 8, OC959_VT);
        }
    }

    /// Distinct cycle totals of the generated body (no unwinds).
    pub(crate) fn oc959_paths(
        g: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, g);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    #[test]
    fn ov_screen_message_center_on_widget_notify_paths() {
        oc959_paths(ee::s04::f_001e4578__generated, 96, 4, &|c, seed| {
            let mut r = machine_m2(c, seed, 0x1e4578, 0);
            elf_image(c);
            oc959_screen(c, &mut r, seed);
            oc959_gate(c, seed);
            c.pc = 0x001e_4578;
            c.g[A0][0] = sx(OC959_SELF);
            c.g[A2][0] = (seed % 12) as u64;
        });
    }

    /// Control block of this module's callee fakes (machine RAM, so parallel
    /// tests do not see each other): the gate word, per-fake call counters,
    /// the per-call result mailboxes and the output words of the fakes that
    /// fill an out parameter.
    pub(crate) const OC962_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC962_MAGIC: u32 = 0x0962_c0de;

    // Fixture objects (above the region the fakes' default result pointers
    // fall in, DATA..DATA+0x3fff0).
    pub(crate) const OC962_SELF: u32 = DATA + 0x4_0000;

    pub(crate) const OC962_WORLD: u32 = DATA + 0x4_0400;

    pub(crate) const OC962_WIDGET: u32 = DATA + 0x4_0800;

    pub(crate) const OC962_WIDGET_VT: u32 = DATA + 0x4_0900;

    pub(crate) const OC962_IFACE8: u32 = DATA + 0x4_0a00;

    pub(crate) const OC962_IFACED: u32 = DATA + 0x4_0a40;

    pub(crate) const OC962_MODE: u32 = DATA + 0x4_0a80;

    pub(crate) const OC962_WCHAIN1: u32 = DATA + 0x4_0b00;

    pub(crate) const OC962_WCHAIN2: u32 = DATA + 0x4_0b80;

    pub(crate) const OC962_RIDER: u32 = DATA + 0x4_0c00;

    pub(crate) const OC962_NETP: u32 = DATA + 0x4_0d00;

    pub(crate) const OC962_NETQ: u32 = DATA + 0x4_0d40;

    pub(crate) const OC962_TEXT: u32 = DATA + 0x4_6000;

    pub(crate) const OC962_SCALE: u32 = DATA + 0x4_6100;

    pub(crate) const OC962_PTR: u32 = DATA + 0x4_6140;

    pub(crate) const OC962_COL: u32 = DATA + 0x4_6180;

    pub(crate) const OC962_OUTP: u32 = DATA + 0x4_61c0;

    pub(crate) const OC962_TABLE: u32 = DATA + 0x4_6200;

    pub(crate) const OC962_G: u32 = DATA + 0x4_6800;

    pub(crate) const OC962_RS: u32 = DATA + 0x4_6900;

    pub(crate) const OC962_FONT: u32 = DATA + 0x4_7000;

    pub(crate) const OC962_FONTOBJ: u32 = DATA + 0x4_7200;

    pub(crate) const OC962_TABLE2: u32 = DATA + 0x4_7400;

    pub(crate) const OC962_STR: u32 = DATA + 0x4_7800;

    pub(crate) const OC962_RECT: u32 = DATA + 0x4_7900;

    // Fake indices.
    pub(crate) const FK_ON_ACTIVATE: u32 = 0;

    pub(crate) const FK_GET_BE: u32 = 1;

    pub(crate) const FK_GET_INTERFACE: u32 = 2;

    pub(crate) const FK_HUMAN_RIDER: u32 = 3;

    pub(crate) const FK_SPRINTF: u32 = 4;

    pub(crate) const FK_PLAY_ANIM: u32 = 5;

    pub(crate) const FK_STR_HASH: u32 = 6;

    pub(crate) const FK_FIND_OBJECT: u32 = 7;

    pub(crate) const FK_SET_TEXT_ID: u32 = 8;

    pub(crate) const FK_NAV_BUTTONS: u32 = 9;

    pub(crate) const FK_AUDIO: u32 = 10;

    pub(crate) const FK_FE_SOUND: u32 = 11;

    pub(crate) const FK_MIN_SEC: u32 = 12;

    pub(crate) const FK_OV_INIT: u32 = 13;

    pub(crate) const FK_CREATE_SCREEN: u32 = 14;

    pub(crate) const FK_START_THREAD: u32 = 15;

    pub(crate) const FK_HIDE: u32 = 16;

    pub(crate) const FK_SHOW: u32 = 17;

    pub(crate) const FK_SET_STRING: u32 = 18;

    pub(crate) const FK_FIXUNS: u32 = 19;

    pub(crate) const FK_DRAW_TEXT: u32 = 20;

    pub(crate) const FK_MEASURE: u32 = 21;

    pub(crate) const FK_COLOR_ROT: u32 = 22;

    pub(crate) const FK_ELEM_POS: u32 = 23;

    pub(crate) const FK_ELEM_SCALE: u32 = 24;

    pub(crate) const FK_ALIGN: u32 = 25;

    pub(crate) const FK_ELEM_COLOR: u32 = 26;

    pub(crate) const FK_ELEM_SIZE: u32 = 27;

    pub(crate) const FK_FIELD27C: u32 = 28;

    /// A fake callee: logs the call like `fakes::fake`, then (unless it
    /// unwound) returns `mail - 1` when the fixture put `mail` (non-zero) in
    /// this fake's mailbox for this call number (16 calls, then wraps), and
    /// copies `out` fixture words to the pointer in `a1` (callees that fill
    /// an out parameter).
    pub(crate) fn oc962_fake_call(c: &mut Cpu, addr: u32, idx: u32, out: u32) {
        let ra = c.g[RA][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let n = c.bus.read32(OC962_CTRL + 0x20 + 4 * idx);
        c.bus.write32(OC962_CTRL + 0x20 + 4 * idx, n + 1);
        let mail = c.bus.read32(OC962_CTRL + 0x100 + 0x40 * idx + 4 * (n & 15));
        fakes::fake(c, addr, ra);
        if c.pc == ra {
            if mail != 0 {
                c.g[V0][0] = (mail - 1) as u64;
            }
            for i in 0..out {
                let w = c.bus.read32(OC962_CTRL + 0x1000 + 0x20 * idx + 4 * i);
                c.bus.write32(a1.wrapping_add(4 * i), w);
            }
        }
    }

    macro_rules! oc962_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr, $out:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC962_CTRL) != OC962_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc962_fake_call(c, $addr, $idx, $out);
                }
            )*
            fn oc962_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc962_fakes!(
        (
            oc962_fake_on_activate,
            OC962_PREV_ON_ACTIVATE,
            ee::s13::OVERRIDE_0039E4C0,
            ee::s13::f_0039e4c0__generated,
            0x0039_e4c0,
            FK_ON_ACTIVATE,
            0
        ),
        (
            oc962_fake_get_be,
            OC962_PREV_GET_BE,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80,
            FK_GET_BE,
            0
        ),
        (
            oc962_fake_get_interface,
            OC962_PREV_GET_INTERFACE,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58,
            FK_GET_INTERFACE,
            0
        ),
        (
            oc962_fake_human_rider,
            OC962_PREV_HUMAN_RIDER,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            0x0014_6e98,
            FK_HUMAN_RIDER,
            0
        ),
        (
            oc962_fake_sprintf,
            OC962_PREV_SPRINTF,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828,
            FK_SPRINTF,
            0
        ),
        (
            oc962_fake_play_anim,
            OC962_PREV_PLAY_ANIM,
            ee::s05::OVERRIDE_0020A6F0,
            ee::s05::f_0020a6f0__generated,
            0x0020_a6f0,
            FK_PLAY_ANIM,
            0
        ),
        (
            oc962_fake_str_hash,
            OC962_PREV_STR_HASH,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            FK_STR_HASH,
            0
        ),
        (
            oc962_fake_find_object,
            OC962_PREV_FIND_OBJECT,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            FK_FIND_OBJECT,
            0
        ),
        (
            oc962_fake_set_text_id,
            OC962_PREV_SET_TEXT_ID,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000,
            FK_SET_TEXT_ID,
            0
        ),
        (
            oc962_fake_nav_buttons,
            OC962_PREV_NAV_BUTTONS,
            ee::s13::OVERRIDE_003A1310,
            ee::s13::f_003a1310__generated,
            0x003a_1310,
            FK_NAV_BUTTONS,
            0
        ),
        (
            oc962_fake_audio,
            OC962_PREV_AUDIO,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180,
            FK_AUDIO,
            0
        ),
        (
            oc962_fake_fe_sound,
            OC962_PREV_FE_SOUND,
            ee::s08::OVERRIDE_00294F78,
            ee::s08::f_00294f78__generated,
            0x0029_4f78,
            FK_FE_SOUND,
            0
        ),
        (
            oc962_fake_min_sec,
            OC962_PREV_MIN_SEC,
            ee::s05::OVERRIDE_0020A1A8,
            ee::s05::f_0020a1a8__generated,
            0x0020_a1a8,
            FK_MIN_SEC,
            0
        ),
        (
            oc962_fake_ov_init,
            OC962_PREV_OV_INIT,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020_a380,
            FK_OV_INIT,
            0
        ),
        (
            oc962_fake_create_screen,
            OC962_PREV_CREATE_SCREEN,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0,
            FK_CREATE_SCREEN,
            0
        ),
        (
            oc962_fake_start_thread,
            OC962_PREV_START_THREAD,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870,
            FK_START_THREAD,
            0
        ),
        (
            oc962_fake_hide,
            OC962_PREV_HIDE,
            ee::s13::OVERRIDE_0039E8B8,
            ee::s13::f_0039e8b8__generated,
            0x0039_e8b8,
            FK_HIDE,
            0
        ),
        (
            oc962_fake_show,
            OC962_PREV_SHOW,
            ee::s13::OVERRIDE_0039E948,
            ee::s13::f_0039e948__generated,
            0x0039_e948,
            FK_SHOW,
            0
        ),
        (
            oc962_fake_set_string,
            OC962_PREV_SET_STRING,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50,
            FK_SET_STRING,
            0
        ),
        (
            oc962_fake_fixuns,
            OC962_PREV_FIXUNS,
            ee::s15::OVERRIDE_004139F8,
            ee::s15::f_004139f8__generated,
            0x0041_39f8,
            FK_FIXUNS,
            0
        ),
        (
            oc962_fake_draw_text,
            OC962_PREV_DRAW_TEXT,
            ee::s12::OVERRIDE_00391E30,
            ee::s12::f_00391e30__generated,
            0x0039_1e30,
            FK_DRAW_TEXT,
            0
        ),
        (
            oc962_fake_measure,
            OC962_PREV_MEASURE,
            ee::s12::OVERRIDE_003921F0,
            ee::s12::f_003921f0__generated,
            0x0039_21f0,
            FK_MEASURE,
            0
        ),
        (
            oc962_fake_color_rot,
            OC962_PREV_COLOR_ROT,
            ee::s04::OVERRIDE_001E91D0,
            ee::s04::f_001e91d0__generated,
            0x001e_91d0,
            FK_COLOR_ROT,
            4
        ),
        (
            oc962_fake_elem_pos,
            OC962_PREV_ELEM_POS,
            ee::s04::OVERRIDE_001E91F8,
            ee::s04::f_001e91f8__generated,
            0x001e_91f8,
            FK_ELEM_POS,
            2
        ),
        (
            oc962_fake_elem_scale,
            OC962_PREV_ELEM_SCALE,
            ee::s04::OVERRIDE_001E9290,
            ee::s04::f_001e9290__generated,
            0x001e_9290,
            FK_ELEM_SCALE,
            2
        ),
        (
            oc962_fake_align,
            OC962_PREV_ALIGN,
            ee::s04::OVERRIDE_001F10F8,
            ee::s04::f_001f10f8__generated,
            0x001f_10f8,
            FK_ALIGN,
            2
        ),
        (
            oc962_fake_elem_color,
            OC962_PREV_ELEM_COLOR,
            ee::s04::OVERRIDE_001E91A8,
            ee::s04::f_001e91a8__generated,
            0x001e_91a8,
            FK_ELEM_COLOR,
            4
        ),
        (
            oc962_fake_elem_size,
            OC962_PREV_ELEM_SIZE,
            ee::s04::OVERRIDE_001E9220,
            ee::s04::f_001e9220__generated,
            0x001e_9220,
            FK_ELEM_SIZE,
            2
        ),
        (
            oc962_fake_field27c,
            OC962_PREV_FIELD27C,
            ee::s01::OVERRIDE_00146D98,
            ee::s01::f_00146d98__generated,
            0x0014_6d98,
            FK_FIELD27C,
            0
        ),
    );

    /// Mailbox word of fake `idx` for call number `n`: the fake returns `value`.
    pub(crate) fn oc962_mail(c: &mut Cpu, idx: u32, n: u32, value: u32) {
        c.bus.write32(
            OC962_CTRL + 0x100 + 0x40 * idx + 4 * n,
            value.wrapping_add(1),
        );
    }

    /// The words an out-parameter fake copies to its `a1` buffer.
    pub(crate) fn oc962_out(c: &mut Cpu, idx: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus
                .write32(OC962_CTRL + 0x1000 + 0x20 * idx + 4 * i as u32, *w);
        }
    }

    /// A machine with the game image (constants, tables), this module's
    /// fakes switched on and the out-parameter words of the HUD element
    /// getters filled with plausible floats.
    pub(crate) fn oc962_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc962_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        c.bus.write32(OC962_CTRL, OC962_MAGIC);
        let pos = [r.f32(600.0), r.f32(400.0)];
        oc962_out(c, FK_ELEM_POS, &pos);
        let scale = [
            1.0f32.to_bits() ^ (seed & 1) * 0x40_0000,
            (0.5f32 + (seed % 4) as f32 * 0.25).to_bits(),
        ];
        oc962_out(c, FK_ELEM_SCALE, &scale);
        // A positive wrap width: with zero font tables every glyph is 0 wide, so
        // the string always fits and `Font_FindLineBreakW` returns 0 at its end
        // (a width <= 0 makes it return its own start and the wrap loop spin).
        let size = [(200.0f32 + (seed % 5) as f32 * 50.0).to_bits(), r.f32(40.0)];
        oc962_out(c, FK_ELEM_SIZE, &size);
        let align = [r.f32(600.0), r.f32(400.0)];
        oc962_out(c, FK_ALIGN, &align);
        let col = [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)];
        oc962_out(c, FK_ELEM_COLOR, &col);
        let rot = [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)];
        oc962_out(c, FK_COLOR_ROT, &rot);
        r
    }

    /// The widget the fakes' find-object results point at: a vtable whose
    /// slots 0x40/0x44 (set visible flag pair) and 0x48/0x4c are fake methods.
    pub(crate) fn oc962_widget(c: &mut Cpu, widget: u32, vt: u32) {
        c.bus.write32(widget + 8, vt);
        c.bus.write16(vt + 0x40, 0x10);
        c.bus.write32(vt + 0x44, FAKE + 0x10);
        c.bus.write16(vt + 0x48, 0x20);
        c.bus.write32(vt + 0x4c, FAKE + 0x20);
    }

    /// Distinct cycle totals of the generated body over `seeds` fixtures (no
    /// unwinds): at least `min` paths must be taken.
    pub(crate) fn oc962_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    // ---------------------------------------------------------------------
    // OVScreenFinalStandings_OnActivate
    // ---------------------------------------------------------------------

    /// Mode bytes (player count / game mode: every comparison of the
    /// first/second ranking flags), the ranking table, network on/off with the
    /// comm object present or missing, and find-object results that are null
    /// or a widget.
    pub(crate) fn oc962_standings_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1e75d0, calls);
        c.g[A0][0] = sx(OC962_SELF);
        c.bus.write32(OC962_SELF + 0x40, DATA + 0x4_0200);
        c.bus
            .write8(0x0053_5bc8 + 0x49, if seed % 4 == 3 { 0 } else { 2 });
        c.bus.write8(0x0053_5bc8 + 0x48, ((seed / 4) % 8) as u8);
        for i in 0..4 {
            c.bus.write32(0x0053_6730 + 4 * i, r.next_u32() % 6);
            oc962_mail(c, FK_HUMAN_RIDER, i, (seed / 8 + i) % 4);
        }
        c.bus
            .write32(0x0053_4b30, if (seed / 32) % 2 == 0 { 0 } else { 1 });
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC962_WORLD);
        c.bus.write32(OC962_WORLD + 0x78, DATA + 0x4_0100);
        c.bus.write32(
            GAME_GP.wrapping_sub(0x204),
            if seed % 5 == 0 { 0 } else { OC962_NETP },
        );
        c.bus
            .write32(OC962_NETP, if (seed / 5) % 4 == 0 { 0 } else { OC962_NETQ });
        oc962_widget(c, OC962_WIDGET, OC962_WIDGET_VT);
        let null_at = seed % 7;
        for n in 0..4 {
            oc962_mail(
                c,
                FK_FIND_OBJECT,
                n,
                if n == null_at { 0 } else { OC962_WIDGET },
            );
        }
    }

    /// The fixtures reach many different paths of the generated body.
    #[test]
    fn ov_screen_final_standings_on_activate_paths() {
        oc962_paths(ee::s04::f_001e75d0__generated, 160, 8, &|c, seed| {
            oc962_standings_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // OVScreenFinishOv_Init
    // ---------------------------------------------------------------------

    /// Interfaces 8 and 0xd as fixture objects (rank flags, mode selector),
    /// the world chain to the rider record, the mode bytes and ranking table.
    pub(crate) fn oc962_finish_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1e7bb0, calls);
        c.g[A0][0] = sx(OC962_SELF);
        c.bus.write32(OC962_SELF + 0x10, DATA + 0x4_0100);
        let pl = seed % 4;
        oc962_mail(c, FK_HUMAN_RIDER, 0, pl);
        oc962_mail(c, FK_GET_INTERFACE, 2, OC962_IFACE8);
        oc962_mail(c, FK_GET_INTERFACE, 3, OC962_IFACED);
        c.bus.write32(
            OC962_IFACE8 + 0x18,
            if seed % 3 == 0 { 0xffff_ffff } else { 2 },
        );
        c.bus.write32(
            OC962_IFACE8 + 0x1c,
            if seed % 5 < 2 { 0xffff_ffff } else { 1 },
        );
        c.bus.write32(OC962_IFACED + 0x14, (seed / 3) % 5);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC962_WORLD);
        c.bus.write32(OC962_WORLD + 0xc0, OC962_MODE);
        c.bus.write32(
            OC962_MODE,
            if (seed / 15) % 3 == 0 {
                3
            } else {
                (seed / 15) % 5
            },
        );
        c.bus.write32(OC962_WORLD + 0x84, OC962_WCHAIN1);
        c.bus.write32(OC962_WCHAIN1 + 0xc, OC962_WCHAIN2);
        for off in 0..4 {
            c.bus.write32(OC962_WCHAIN2 + 0x28 + 4 * off, OC962_RIDER);
        }
        c.bus
            .write32(OC962_RIDER + 0x480, if (seed / 7) % 2 == 0 { 0 } else { 1 });
        c.bus
            .write8(0x0053_5bc8 + 0x49, if (seed / 4) % 3 == 0 { 2 } else { 0 });
        c.bus.write8(
            0x0053_5bc8 + 0x4a,
            [4u8, 6, 7, 8, 1, 3][((seed / 9) % 6) as usize],
        );
        for i in 0..4 {
            c.bus.write32(0x0053_6730 + 4 * i, r.next_u32() % 8);
            c.bus.write32(
                0x0053_6640 + 4 * i,
                if (seed + i) % 3 == 0 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32() % 100_000
                },
            );
        }
        c.bus.write32(GAME_GP.wrapping_sub(0xfb4), r.next_u32());
        oc962_widget(c, OC962_WIDGET, OC962_WIDGET_VT);
        let null_at = seed % 6;
        if seed % 4 == 1 {
            oc962_mail(c, FK_CREATE_SCREEN, 0, 0);
        }
        for n in 0..16 {
            oc962_mail(
                c,
                FK_FIND_OBJECT,
                n,
                if n == null_at { 0 } else { OC962_WIDGET },
            );
        }
    }

    #[test]
    fn ov_screen_finish_ov_init_paths() {
        oc962_paths(ee::s04::f_001e7bb0__generated, 200, 8, &|c, seed| {
            oc962_finish_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // HUD_DrawTextLerpW
    // ---------------------------------------------------------------------

    /// Arguments: the text struct, the element table (random flag bytes), two
    /// element indices, optional scale / offset / colour pointers, the
    /// stack arguments (0x7f = "use the element's value" selectors) and the
    /// blend factor in f12.
    pub(crate) fn oc962_lerp_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1f25e0, calls);
        c.bus.write32(OC962_TEXT + 0x30, r.f32(2.0));
        c.bus.write32(OC962_TEXT + 0x34, r.f32(2.0));
        for i in 0..0x100 {
            c.bus.write32(OC962_TABLE + 4 * i, r.next_u32());
        }
        c.bus.write32(OC962_SCALE, r.f32(2.0));
        c.bus.write32(OC962_SCALE + 4, r.f32(2.0));
        c.bus.write32(OC962_PTR, r.f32(50.0));
        c.bus.write32(OC962_PTR + 4, r.f32(50.0));
        for i in 0..4 {
            c.bus.write32(OC962_COL + 4 * i, r.f32(1.0));
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), OC962_G);
        c.bus.write32(OC962_G + 0xe84, OC962_RS);
        c.bus.write32(OC962_RS + 8, r.next_u32());
        c.g[A0][0] = sx(OC962_SELF);
        c.g[A1][0] = sx(OC962_TEXT);
        c.g[A2][0] = sx(OC962_TABLE);
        c.g[A3][0] = (seed % 4) as u64;
        c.g[T0][0] = ((seed / 4) % 4) as u64;
        c.g[T1][0] = sx(r.next_u32());
        c.g[T2][0] = sx(r.next_u32());
        c.g[T3][0] = if seed % 3 == 0 { 0 } else { sx(OC962_SCALE) };
        let sel = |x: u32| if x % 2 == 0 { 0x7f } else { x % 4 };
        c.bus.write32(TEST_SP + 0x18, sel(seed / 3));
        c.bus.write32(TEST_SP + 0x20, sel(seed / 5 + 1));
        c.bus
            .write32(TEST_SP, if (seed / 7) % 2 == 0 { 0 } else { OC962_PTR });
        c.bus.write32(
            TEST_SP + 8,
            if (seed / 11) % 2 == 0 { 0 } else { OC962_COL },
        );
        c.bus.write32(
            TEST_SP + 0x10,
            if (seed / 13) % 2 == 0 { 0 } else { OC962_OUTP },
        );
        c.f[12] = if seed % 7 == 0 {
            0
        } else {
            r.f32(1.0) & 0x7fff_ffff
        };
    }

    #[test]
    fn hud_draw_text_lerp_w_paths() {
        oc962_paths(ee::s04::f_001f25e0__generated, 200, 6, &|c, seed| {
            oc962_lerp_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // HUD_DrawWrappedTextW
    // ---------------------------------------------------------------------

    /// A short wide string (spaces to break at, empty or null variants), the
    /// font object, the element table and the flag / rect arguments.
    pub(crate) fn oc962_wrapped_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1f2db0, calls);
        c.bus.write32(OC962_SELF + 0x428, OC962_FONT);
        c.bus.write32(OC962_FONT + 0x30, r.f32(2.0));
        c.bus.write32(OC962_FONT + 0x34, r.f32(2.0));
        c.bus.write32(OC962_FONTOBJ + 0x14, r.next_u32() % 40);
        c.bus.write32(OC962_FONTOBJ + 0x34, r.f32(30.0));
        c.bus.write32(OC962_FONTOBJ + 0x38, r.f32(30.0));
        c.bus.write32(OC962_FONTOBJ + 0x3c, r.f32(30.0));
        for i in 0..0x100 {
            c.bus.write32(OC962_TABLE2 + 4 * i, r.next_u32());
        }
        let text: &[u16] = match seed % 4 {
            0 => &[0x61, 0x62, 0x20, 0x63, 0x64, 0],
            1 => &[0x41, 0x20, 0x42, 0x20, 0x43, 0x20, 0x44, 0x20, 0x45, 0],
            2 => &[0x78, 0],
            _ => &[0x61, 0x62, 0x63, 0],
        };
        for (i, ch) in text.iter().enumerate() {
            c.bus.write16(OC962_STR + 2 * i as u32, *ch);
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), OC962_G);
        c.bus.write32(OC962_G + 0xe84, OC962_RS);
        c.bus.write32(OC962_RS + 8, r.next_u32());
        c.g[A0][0] = sx(OC962_SELF);
        c.g[A1][0] = sx(OC962_FONTOBJ);
        c.g[A2][0] = sx(OC962_TABLE2);
        c.g[A3][0] = ((seed / 4) % 4) as u64;
        c.g[T0][0] = if seed % 11 == 4 { 0 } else { sx(OC962_STR) };
        c.g[T1][0] = ((seed / 3) % 4) as u64;
        c.g[T2][0] = if (seed / 7) % 2 == 0 {
            0
        } else {
            sx(OC962_RECT)
        };
    }

    #[test]
    fn hud_draw_wrapped_text_w_paths() {
        oc962_paths(ee::s04::f_001f2db0__generated, 160, 5, &|c, seed| {
            oc962_wrapped_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // cFEStateLodge_OnWidgetCreated
    // ---------------------------------------------------------------------

    /// Hash of the created widget's name; the hash fake returns it for call
    /// number `k` (the k-th name comparison matches), or never (`k == 10`).
    pub(crate) fn oc962_lodge_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let _r = oc962_machine(c, seed, 0x1f3840, calls);
        const NAME_HASH: u32 = 0x1234_5678;
        let k = seed % 11;
        c.bus.write32(OC962_WIDGET + 0x38, NAME_HASH);
        oc962_widget(c, OC962_WIDGET, OC962_WIDGET_VT);
        c.g[A1][0] = sx(OC962_WIDGET);
        for n in 0..11 {
            if n == k {
                oc962_mail(c, FK_STR_HASH, n, NAME_HASH);
            }
        }
        let lvl = [0u32, 16, 17, 18, 19, 20, 21, 25][((seed / 11) % 8) as usize];
        oc962_mail(c, FK_FIELD27C, 0, lvl);
    }

    #[test]
    fn c_fe_state_lodge_on_widget_created_paths() {
        oc962_paths(ee::s04::f_001f3840__generated, 176, 11, &|c, seed| {
            oc962_lodge_fixture(c, seed, 0)
        });
    }

    use crate::difftest::events::driven;

    driven!(
        message_center_get_group_message_id_generated,
        ee::s04::f_001e2c80__generated
    );

    driven!(
        message_center_get_first_unread_generated,
        ee::s04::f_001e3460__generated
    );

    // Fake indexes (counter and mailbox of each faked callee).

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }
}
