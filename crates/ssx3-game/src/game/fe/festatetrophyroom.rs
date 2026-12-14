//! `src/fe/festatetrophyroom.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::at_5 as at_3;
pub(crate) use crate::game::fe::feasyncfile::gp_16 as gp;
pub(crate) use crate::game::fe::feasyncfile::lh;

pub(crate) use crate::game::fe::ovtemplatepausemenu::lw;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x001d_4698,
        cfe_state_trophy_room_on_widget_action,
        "cFEStateTrophyRoom_OnWidgetAction",
    ),
    (
        0x001d_4b20,
        cfe_state_trophy_room_release_trophy_images,
        "cFEStateTrophyRoom_ReleaseTrophyImages",
    ),
    (
        0x001d_5488,
        mem_card_state_base_install_callbacks,
        "MemCardStateBase_InstallCallbacks",
    ),
    (
        0x001d_43f0,
        c_fe_state_trophy_room_on_widget_created,
        "cFEStateTrophyRoom_OnWidgetCreated",
    ),
    (
        0x001d_4918,
        cfe_state_trophy_room_request_trophy_images,
        "cFEStateTrophyRoom_RequestTrophyImages",
    ),
    (
        0x001d_59a0,
        mem_card_ui_write_save_data,
        "MemCardUI_WriteSaveData",
    ),
    (
        0x001d_5d78,
        mem_card_ui_write_replay_save_block,
        "MemCardUI_WriteReplaySaveBlock",
    ),
    (
        0x001c_e758,
        cfe_state_trophy_room_set_event_name,
        "cFEStateTrophyRoom_SetEventName",
    ),
    (
        0x001c_e9e0,
        cfe_state_trophy_room_set_event_stat_text,
        "cFEStateTrophyRoom_SetEventStatText",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::fe::feasyncfile::callee::C_FE_STATE_TROPHY_ROOM_SHOW_TROPHY_IMAGE;
    pub(crate) use crate::game::fe::feasyncfile::callee::C_FE_STATE_TROPHY_ROOM_SHOW_TROPHY_INFO;

    pub(crate) use crate::game::fe::feasyncfile::callee::UI_STATE_MGR_SWITCH_STATE;

    pub const APP_MODULE_TRY_EXIT: Callee = Callee {
        addr: 0x0023_1cf0,
        f: ee::s06::AppModule_TryExit,
    };

    pub const S_LOGIN_UPDATE: Callee = Callee {
        addr: 0x003f_8048,
        f: ee::s14::SLogin_Update,
    };

    pub const USB_KB_DEFAULT_CONNECT_CB: Callee = Callee {
        addr: 0x003f_6358,
        f: ee::s14::UsbKb_DefaultConnectCb,
    };

    pub const SCRIPT_ENGINE_UNLOAD_WORLD_SCRIPTS: Callee = Callee {
        addr: 0x0027_8cd8,
        f: ee::s07::ScriptEngine_UnloadWorldScripts,
    };

    pub const SCRIPT_ENGINE_LIST_STOP: Callee = Callee {
        addr: 0x0027_90a0,
        f: ee::s07::ScriptEngine_ListStop,
    };

    pub const CROWD_AUDIO_INSTANCE_STOP_SOUND: Callee = Callee {
        addr: 0x002a_6848,
        f: ee::s08::CrowdAudio_InstanceStopSound,
    };

    pub const SONG_INSTANCE_GET_DUCK_TO_LOOPS: Callee = Callee {
        addr: 0x002b_4868,
        f: ee::s08::SongInstance_GetDuckToLoops,
    };

    pub const WORLD_TRIGGER_MANAGER_GET_TRIGGER_INFO: Callee = Callee {
        addr: 0x002b_63d0,
        f: ee::s08::WorldTriggerManager_GetTriggerInfo,
    };

    pub const MEM_MAN_FREE: Callee = Callee {
        addr: 0x0031_7e98,
        f: ee::s10::f_00317e98,
    };

    pub const MEM_GET_POOL_BLOCK_SIZE: Callee = Callee {
        addr: 0x0031_a130,
        f: ee::s10::MEM_GetPoolBlockSize,
    };

    pub const DL_HEAP_USABLE_SIZE: Callee = Callee {
        addr: 0x0031_fbb8,
        f: ee::s10::DLHeap_UsableSize,
    };

    pub const MEM_REPORT_POOL_STATS: Callee = Callee {
        addr: 0x0031_a200,
        f: ee::s10::MEM_ReportPoolStats,
    };

    pub const ANIM_OBJECT_V36: Callee = Callee {
        addr: 0x0034_1fe8,
        f: ee::s11::AnimObject_v36,
    };

    pub const DYNAMIC_EMITTER_CTOR: Callee = Callee {
        addr: 0x0037_0b60,
        f: ee::s12::DynamicEmitter_ctor,
    };

    pub const UI_TEXT_SCROLL_CLEAR_LINES: Callee = Callee {
        addr: 0x003a_18c0,
        f: ee::s13::cUITextScroll_ClearLines,
    };

    pub const UI_TEXT_SCROLL_SET_WIDE_STRING: Callee = Callee {
        addr: 0x003a_1d30,
        f: ee::s13::cUITextScroll_SetWideString,
    };

    pub const TWSCRIPT_CACHE_RELOCATE: Callee = Callee {
        addr: 0x003a_ccd8,
        f: ee::s13::tWScriptCache_Relocate,
    };

    pub const EA_MUTEX_LOCK: Callee = Callee {
        addr: 0x003e_5700,
        f: ee::s14::EAMutex_Lock,
    };

    pub const EA_MUTEX_UNLOCK: Callee = Callee {
        addr: 0x003e_5760,
        f: ee::s14::EAMutex_Unlock,
    };

    pub const SCE_USBKB_SET_ARRANGEMENT: Callee = Callee {
        addr: 0x0040_c7c0,
        f: ee::s15::sceUsbKbSetArrangement,
    };

    pub const SCE_USBKB_SET_READ_MODE: Callee = Callee {
        addr: 0x0040_d430,
        f: ee::s15::sceUsbKbSetReadMode,
    };

    pub const MEMSET: Callee = Callee {
        addr: 0x0041_6210,
        f: ee::s15::memset,
    };

    pub const SPRINTF: Callee = Callee {
        addr: 0x0041_7828,
        f: ee::s15::sprintf,
    };
}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Helpers.

/// The low word of a register.
#[inline(always)]
pub(crate) fn r(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

/// `lw`/`lh`/`sw` into a named register, and `lwc1`/`swc1`. Methods on the CPU
/// so that the address may read the registers (two-phase borrows).
pub(crate) trait Ops {
    /// `lw reg, [a]`, leaving the sign-extended value in the register.
    fn lw_r_2(&mut self, reg: usize, a: u32) -> u64;
    /// `lh reg, [a]`.
    fn lh_r(&mut self, reg: usize, a: u32) -> u64;
    /// `reg += n` (`addiu`, sign-extended result).
    fn inc_r_2(&mut self, reg: usize, n: u32);
    /// `lwc1 f{n}, [a]`.
    fn ld_f(&mut self, n: usize, a: u32);
    /// `swc1 f{n}, [a]`.
    fn st_f(&mut self, n: usize, a: u32);
}

impl Ops for Cpu {
    #[inline(always)]
    fn lw_r_2(&mut self, reg: usize, a: u32) -> u64 {
        let v = self.lw(a);
        self.g[reg][0] = v;
        v
    }
    #[inline(always)]
    fn lh_r(&mut self, reg: usize, a: u32) -> u64 {
        let v = self.lh(a);
        self.g[reg][0] = v;
        v
    }
    #[inline(always)]
    fn inc_r_2(&mut self, reg: usize, n: u32) {
        let v = r(self, reg).wrapping_add(n);
        self.g[reg][0] = sx(v);
    }
    #[inline(always)]
    fn ld_f(&mut self, n: usize, a: u32) {
        self.lwc1(n, a);
    }
    #[inline(always)]
    fn st_f(&mut self, n: usize, a: u32) {
        self.swc1(n, a);
    }
}

// ---------------------------------------------------------------------------
// Front-end states and screens.

/// `void cFEStateTrophyRoom_ReleaseTrophyImages(self)` (0x1d4b20): for the
/// five trophy images, unlink the image object and free it.
pub fn cfe_state_trophy_room_release_trophy_images(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x60);
        c.cycles += 14;
        c.g[V1][0] = lw(c, gp(c, -0x848));
        frame.save(c, S0, 0x50);
        frame.save(c, S2, 0x30);
        frame.save(c, S3, 0x20);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S4, 0x10);
        c.g[S3][0] = 0;
        frame.save(c, S1, 0x40);
        c.g[S0][0] = sx(at_3(c.g[S2][0], 0x74));
        frame.save_ra(c, 0);
        c.g[V0][0] = lw(c, at_3(c.g[V1][0], 0x7c));
        c.g[S4][0] = sx(at_3(c.g[V0][0], 0x1a70));
        loop {
            {
                c.cycles += 3;
                c.g[A1][0] = lw(c, at_3(c.g[S0][0], 0xffff_ffec));
                let t = (c.g[A1][0] as i64) < 0;
                c.g[A2][0] = lw(c, gp(c, -0x854));
                if !t {
                    c.cycles += 5;
                    c.g[V0][0] = lw(c, at_3(c.g[A2][0], 0x10d8));
                    c.g[A0][0] = lh(c, at_3(c.g[V0][0], 0x190));
                    c.g[V1][0] = lw(c, at_3(c.g[V0][0], 0x194));
                    let target = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001d_4b78);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x001d_4b78)?;
                }
            }
            {
                c.cycles += 4;
                c.g[S1][0] = sx(0xffff_ffff);
                c.g[A2][0] = lw(c, c.g[S0][0] as u32);
                let t = (c.g[A2][0] as i64) < 0;
                Addr(at_3(c.g[S0][0], 0xffff_ffec)).sw(c, c.g[S1][0]);
                if !t {
                    c.cycles += 3;
                    c.g[A1][0] = lw(c, at_3(c.g[S2][0], 0x50));
                    c.g[RA][0] = sx(0x001d_4b94);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x0019_dc20, 0x001d_4b94)?;
                }
            }
            c.cycles += 5;
            Addr(c.g[S0][0] as u32).sw(c, c.g[S1][0]);
            c.g[S3][0] = sx(at_3(c.g[S3][0], 1));
            c.g[V0][0] = ((c.g[S3][0] as i64) < 5i64) as u64;
            let t = c.g[V0][0] != 0;
            c.g[S0][0] = sx(at_3(c.g[S0][0], 4));
            if !t {
                c.cycles += 8;
                frame.restore(c, S0, 0x50);
                frame.restore(c, S1, 0x40);
                frame.restore(c, S2, 0x30);
                frame.restore(c, S3, 0x20);
                frame.restore(c, S4, 0x10);
                frame.restore_ra(c, 0);
                frame.close(c);
                return Ok(());
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x001d_4b58);
            }
        }
    })
}

// ---------------------------------------------------------------------------
// `cFEStateRewardsRoom_OnWidgetAction` (0x001d4ea8).
//
// `int cFEStateRewardsRoom::OnWidgetAction(self, widget, action)`: route the
// rewards-room buttons.

/// `cFEStateTrophyRoom_OnWidgetAction(this, item, msg)` (0x1d4698): show a
/// trophy's image and info, or switch the trophy room into the item's view.
pub fn cfe_state_trophy_room_on_widget_action(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let this = abi::arg(c, 0);
        let item = abi::arg(c, 1);
        let frame = Frame::open(c, 0x30);
        frame.save(c, 16, 0x20);
        frame.save(c, 17, 0x10);
        c.g[S0][0] = abi::arg64(c, 1);
        frame.save_ra(c, 0);
        let no_item = c.g[S0][0] == 0;
        c.g[S1][0] = abi::arg64(c, 0);

        // The original's exits differ: 'b_1d4748 adds one cycle before the
        // epilogue, 'b_1d474c does not.
        let mut extra = true;
        if no_item {
            // straight to 'b_1d4748
        } else {
            c.cycles += 3;
            c.g[V0][0] = 1;
            let is_one = c.g[A2][0] == c.g[V0][0];
            c.g[V0][0] = 6;
            if is_one {
                // case 1: set the trophy and refresh the panel ('b_1d4748).
                c.cycles += 8;
                c.g[V0][0] = Addr(item).off(0x18).lw(c);
                c.g[A0][0] = c.g[S1][0];
                Addr(this).off(0x9c).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr(item).off(0x18).lw(c);
                callee::C_FE_STATE_TROPHY_ROOM_SHOW_TROPHY_IMAGE.call(c, 0x001d_473c)?;
                c.g[A1][0] = Addr(item).off(0x18).lw(c);
                c.g[A0][0] = c.g[S1][0];
                callee::C_FE_STATE_TROPHY_ROOM_SHOW_TROPHY_INFO.call(c, 0x001d_4748)?;
            } else {
                c.cycles += 2;
                if c.g[A2][0] != c.g[V0][0] {
                    extra = false;
                } else {
                    // case 6: ask the room's menu to show the item.
                    c.cycles += 3;
                    c.g[A2][0] = Addr(this).off(0x48).lw(c);
                    let none = c.g[A2][0] == 0;
                    c.g[A1][0] = 0;
                    if !none {
                        c.cycles += 5;
                        c.g[V0][0] = Addr(c.g[A2][0] as u32).off(8).lw(c);
                        c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x48).lh(c);
                        c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x4c).lw(c);
                        let target = c.g[V1][0] as u32;
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, target, 0x001d_46e8)?;
                    }
                    c.cycles += 11;
                    c.g[V0][0] = Addr(this).off(0x10).lw(c);
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A2][0] = Addr(this).off(0x54).lw(c);
                    c.g[A3][0] = Addr(c.g[V0][0] as u32).lw(c);
                    c.g[V1][0] = Addr(c.g[A3][0] as u32).off(4).lw(c);
                    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x28).lh(c);
                    c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x2c).lw(c);
                    let target = c.g[V0][0] as u32;
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x001d_470c)?;
                    let no_target = c.g[V0][0] == 0;
                    c.g[A1][0] = c.g[V0][0];
                    if no_target {
                        // 'b_1d4748
                    } else {
                        c.cycles += 5;
                        c.g[A0][0] = Addr(this).off(0x10).lw(c);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                        callee::UI_STATE_MGR_SWITCH_STATE.call(c, 0x001d_4720)?;
                        extra = false;
                    }
                }
            }
        }

        if extra {
            c.cycles += 1;
        }
        frame.restore(c, 16, 0x20);
        c.cycles += 4;
        frame.restore(c, 17, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// MemCardStateBase_Shutdown (0x00001d58b8).

/// `cFEMemCard::InstallCallbacks(self, mode)` (0x1d5488): the memory-card
/// front-end state registers itself as the memory-card overlay manager's user.
///
/// Clears the state's flags, fetches the MC manager (`cSSXApp_getMCManager`),
/// stores the 40 `cFEMemCard_callback*` function pointers into the manager's
/// callback table (`fp + 0x00 .. 0xa8`), starts the manager (`ManagerGainState`),
/// sizes the read/write sets by `mode` (2: save game, 1: 0x80000 bytes,
/// else: save profile) and builds the save file name with `sprintf`.
/// The straight-line table setup is kept in the generated order (every
/// scratch register the code leaves behind is part of the call logs).
#[allow(unreachable_code)]
pub fn mem_card_state_base_install_callbacks(c: &mut Cpu) {
    guest(c, |c| {
        'b_1d583c: {
            'b_1d57d4: {
                c.cycles += 197;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x6b0));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x630));
                c.g[S7][0] = c.g[A0][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x600), c.g[A1][0]);
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x6a0));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x690));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x680));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x670));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x660));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x650));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x640));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x620));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x610), c.g[RA][0]);
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x10c8), c.g[S7][0]);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1c0), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x214), 0u64);
                call_ptr(c, 0x00227f80, 0x001d54d0)?;
                c.g[T3][0] = 0x1e0000;
                c.g[FP][0] = c.g[V0][0];
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x22b8));
                c.g[T9][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x68), c.g[T3][0]);
                c.g[T8][0] = 0x1d0000;
                c.g[T3][0] = 0x1e0000;
                c.g[S6][0] = 0x1d0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x2288));
                c.g[S5][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x74), c.g[T3][0]);
                c.g[S4][0] = 0x1d0000;
                c.g[T3][0] = 0x1e0000;
                c.g[S3][0] = 0x1d0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x2248));
                c.g[S2][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x84), c.g[T3][0]);
                c.g[A0][0] = 0x1d0000;
                c.g[T3][0] = 0x1d0000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5f38));
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x68e8));
                c.g[T7][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x44), c.g[T3][0]);
                c.g[T6][0] = 0x1e0000;
                c.g[T3][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7010));
                c.g[A0][0] = 0x1e0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x40), c.g[T3][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2298));
                c.g[T3][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x70), c.g[A0][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x5c28));
                c.g[A0][0] = 0x1e0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x1c), c.g[T3][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x22c8));
                c.g[T3][0] = 0x1e0000;
                c.g[T5][0] = 0x1d0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x2258));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x78), c.g[A0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x88), c.g[T3][0]);
                c.g[V0][0] = 0x1d0000;
                c.g[T3][0] = 0x1d0000;
                c.g[V1][0] = 0x1d0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7318));
                c.g[A1][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x48), c.g[T3][0]);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x59a0));
                c.g[T3][0] = 0x1d0000;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5df0));
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7420));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5f40));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x50), c.g[T3][0]);
                c.g[T2][0] = 0x1e0000;
                c.g[T3][0] = 0x1d0000;
                c.g[T4][0] = 0x1e0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7548));
                c.g[S0][0] = 0x1e0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4c), c.g[T3][0]);
                c.g[S1][0] = 0x1e0000;
                c.g[T3][0] = 0x1d0000;
                c.g[A0][0] = 0x1d0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7688));
                c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_sub(0x22d8));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x54), c.g[T3][0]);
                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_sub(0x22a8));
                c.g[T3][0] = 0x1d0000;
                c.sw(c.g[FP][0] as u32, c.g[V0][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x72a8));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x38), c.g[T3][0]);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x2278));
                c.g[T3][0] = c.g[T9][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x20), c.g[A1][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x67c8));
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2268));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x28), c.g[T3][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5d78));
                c.g[T3][0] = c.g[T8][0];
                c.g[T1][0] = 0x1e0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x6ad0));
                c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_sub(0x7ea0));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x24), c.g[T3][0]);
                c.g[T0][0] = 0x1e0000;
                c.g[T3][0] = c.g[S6][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x64), c.g[T4][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x6d88));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x6c), c.g[T2][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x3c), c.g[T3][0]);
                c.g[A3][0] = 0x1e0000;
                c.g[T3][0] = c.g[S5][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[A0][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x77e8));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x7c), c.g[S0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x58), c.g[T3][0]);
                c.g[A2][0] = 0x1e0000;
                c.g[T3][0] = c.g[S4][0];
                c.sw((c.g[FP][0] as u32).wrapping_add(0x80), c.g[S1][0]);
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x6c28));
                c.g[A1][0] = 0x1d0000;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x10), c.g[T3][0]);
                c.g[V1][0] = 0x1d0000;
                c.g[T3][0] = c.g[S3][0];
                c.g[V0][0] = 0x1d0000;
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x66b0));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x7c68));
                c.sw((c.g[FP][0] as u32).wrapping_add(0xc), c.g[T3][0]);
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x7c58));
                c.g[T3][0] = c.g[S2][0];
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x7ca8));
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7998));
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x7dc0));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x60), c.g[T3][0]);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7b18));
                c.g[T3][0] = c.g[T7][0];
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7d70));
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7ed0));
                c.g[T2][0] = 0x19;
                c.sw((c.g[FP][0] as u32).wrapping_add(0x30), c.g[T3][0]);
                c.g[A0][0] = c.g[FP][0];
                c.g[T3][0] = c.g[T6][0];
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x7fe0));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x34), c.g[T3][0]);
                c.g[T3][0] = c.g[T5][0];
                c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x7190));
                c.sw((c.g[FP][0] as u32).wrapping_add(0x8c), c.g[T3][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x90), c.g[T1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0xa0), c.g[V1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x94), c.g[T0][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x98), c.g[A3][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x9c), c.g[A2][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0x5c), c.g[A1][0]);
                c.sw((c.g[FP][0] as u32).wrapping_add(0xa8), c.g[V0][0]);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x19c), c.g[T2][0]);
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x600));
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1a8), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1bc), c.g[V0][0]);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1ac), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1b0), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1b4), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1b8), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1c4), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1cc), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1d8), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1dc), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1e0), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1e4), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1e8), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1ec), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1f0), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1f4), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1f8), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1fc), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x200), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x204), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x208), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x20c), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x210), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x218), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x21c), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1a0), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1a4), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x220), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x224), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x228), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1d4), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1d0), 0u64);
                c.sw((c.g[S7][0] as u32).wrapping_add(0x1c8), 0u64);
                c.sh((c.g[S7][0] as u32).wrapping_add(0x9c), 0u64);
                call_ptr(c, 0x0023d5a8, 0x001d5778)?;
                call_ptr(c, 0x0014dc80, 0x001d5780)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0x5;
                call_ptr(c, 0x0014dd58, 0x001d578c)?;
                c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x1bc));
                c.g[V0][0] = 0x2;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = 0x1;
                if t {
                    break 'b_1d57d4;
                } else {
                    c.cycles += 14;
                    call_ptr(c, 0x00152948, 0x001d57a4)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[FP][0];
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0023cc58, 0x001d57b4)?;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[FP][0];
                    call_ptr(c, 0x0023caa0, 0x001d57c0)?;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x0023c8f0, 0x001d57cc)?;
                    let t = true;
                    c.g[A0][0] = c.g[FP][0];
                    if t {
                        break 'b_1d583c;
                    } else {
                        break 'b_1d57d4;
                    }
                }
            }
            'b_1d5808: {
                c.cycles += 2;
                let t = c.g[V1][0] != c.g[V0][0];

                if t {
                    break 'b_1d5808;
                } else {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[A1][0] = 0x80000;
                    call_ptr(c, 0x0023cc58, 0x001d57e8)?;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[A1][0] = 0x80000;
                    call_ptr(c, 0x0023caa0, 0x001d57f4)?;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0023c8f0, 0x001d5800)?;
                    let t = true;
                    c.g[A0][0] = c.g[FP][0];
                    if t {
                        break 'b_1d583c;
                    } else {
                        break 'b_1d5808;
                    }
                }
            }
            c.cycles += 13;
            call_ptr(c, 0x00152ba8, 0x001d5810)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A0][0] = c.g[FP][0];
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, 0x0023cc58, 0x001d5820)?;
            c.g[A1][0] = c.g[S0][0];
            c.g[A0][0] = c.g[FP][0];
            call_ptr(c, 0x0023caa0, 0x001d582c)?;
            c.g[A0][0] = c.g[FP][0];
            c.g[A1][0] = 0x1;
            call_ptr(c, 0x0023c8f0, 0x001d5838)?;
            c.g[A0][0] = c.g[FP][0];
            break 'b_1d583c;
        }
        c.cycles += 30;
        c.g[A2][0] = c.g[SP][0];
        c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xb4));
        c.g[A3][0] = 0x100;
        call_ptr(c, 0x00241d40, 0x001d584c)?;
        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x400));
        c.g[A1][0] = 0x4a0000;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x14c8));
        call_ptr(c, 0x002c2540, 0x001d5860)?;
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
        c.g[A1][0] = 0x100;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x00241aa0, 0x001d5870)?;
        c.g[A0][0] = sx((c.g[S7][0] as u32).wrapping_add(0x11c));
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A3][0] = c.g[SP][0];
        call_ptr(c, 0x002c26d0, 0x001d5884)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x6a0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x690));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x680));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x670));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x660));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x650));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x640));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x630));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x620));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x610));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x6b0));
        c.pc = t;
        return Ok(());
        Ok(())
    })
}

/// A widget's virtual call `widget->vtbl[off]` with this-adjust (`lh off`, `lw off + 4`),
/// as the compiler emits it: v0 = vtable, a0 = widget + delta, v1 = function.
/// The caller sets a1.. beforehand; `x` is the register holding the widget.
pub(crate) fn oc943_vcall(c: &mut Cpu, x: usize, off: u32, ret: u32) -> crate::call::Flow {
    let widget = c.g[x][0] as u32;
    c.g[V0][0] = Addr(widget).off(8).lw(c);
    let vt = c.g[V0][0] as u32;
    c.g[A0][0] = Addr(vt).off(off).lh(c);
    c.g[V1][0] = Addr(vt).off(off + 4).lw(c);
    let target = c.g[V1][0] as u32;
    c.g[RA][0] = sx(ret);
    c.g[A0][0] = sx(widget.wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, ret)
}

/// `void cFEStateTrophyRoom_OnWidgetCreated(self, cWidget* w)` (0x001d43f0): binds the trophy room's widgets by name hash (trophy image, a hidden button, the title text from the peak's string id, the six challenge names and their boxes) and shows or hides each by the number of event entries of the peak.
/// Reproduces every register, cycle and call of the generated body; `pc != entry`
/// (a resume after an unwound callee) runs the generated body.
pub fn c_fe_state_trophy_room_on_widget_created(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_1d463c: {
            'b_1d4448: {
                c.cycles += 16;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S1][0] = c.g[A0][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S0][0] = c.g[A1][0];
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A0][0] = 0x4a0000;
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1fe8));
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[RA][0] = sx(0x001d4428);
                c.g[S3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                call_ptr(c, 0x00317670, 0x001d4428)?;
                let t = c.g[S3][0] != c.g[V0][0];
                c.g[A0][0] = 0x4a0000;
                if t {
                    break 'b_1d4448;
                } else {
                    c.cycles += 6;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x48), c.g[S0][0]);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001d4440);
                    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x9c));
                    Callee {
                        addr: 0x001d47a0,
                        f: ee::s04::cFEStateTrophyRoom_ShowTrophyImage,
                    }
                    .call(c, 0x001d4440)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    if t {
                        break 'b_1d463c;
                    } else {
                        break 'b_1d4448;
                    }
                }
            }
            'b_1d447c: {
                c.cycles += 4;
                c.g[RA][0] = sx(0x001d4450);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1ff0));
                call_ptr(c, 0x00317670, 0x001d4450)?;
                if c.g[S3][0] != c.g[V0][0] {
                    c.g[A0][0] = 0x460000;
                    break 'b_1d447c;
                } else {
                    c.cycles += 9;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4c), c.g[S0][0]);
                    c.g[A1][0] = 0u64;
                    oc943_vcall(c, S0, 0x48, 0x001d4474)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    if t {
                        break 'b_1d463c;
                    } else {
                        break 'b_1d447c;
                    }
                }
            }
            'b_1d4508: {
                c.cycles += 4;
                c.g[RA][0] = sx(0x001d4484);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6e60));
                call_ptr(c, 0x00317670, 0x001d4484)?;
                let t = c.g[S3][0] != c.g[V0][0];
                c.g[V1][0] = 0x440000;
                if t {
                    break 'b_1d4508;
                } else {
                    'b_1d44f8: {
                        'b_1d44ec: {
                            'b_1d44e4: {
                                c.cycles += 4;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
                                c.g[V0][0] = 0x1;
                                let t = c.g[A0][0] == c.g[V0][0];
                                c.g[A1][0] = 0u64;
                                if t {
                                    break 'b_1d44e4;
                                } else {
                                    'b_1d44dc: {
                                        'b_1d44b8: {
                                            c.cycles += 3;
                                            c.g[V0][0] = ((c.g[A0][0] as i64) < 2i64) as u64;
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[V0][0] = 0x2;
                                            if t {
                                                break 'b_1d44b8;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[A0][0] == 0u64;
                                                c.g[A0][0] = 0x460000;
                                                if t {
                                                    break 'b_1d44dc;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;

                                                    if t {
                                                        break 'b_1d44f8;
                                                    } else {
                                                        break 'b_1d44b8;
                                                    }
                                                }
                                            }
                                        }
                                        'b_1d44d0: {
                                            c.cycles += 2;
                                            let t = c.g[A0][0] == c.g[V0][0];
                                            c.g[V0][0] = 0x3;
                                            if t {
                                                break 'b_1d44d0;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[A0][0] != c.g[V0][0];
                                                c.g[A0][0] = 0x460000;
                                                if t {
                                                    break 'b_1d44f8;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[A0][0] =
                                                        sx((c.g[A0][0] as u32)
                                                            .wrapping_add(0x76d8));
                                                    if t {
                                                        break 'b_1d44ec;
                                                    } else {
                                                        break 'b_1d44d0;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[A0][0] = 0x460000;
                                        let t = true;
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x76f0));
                                        if t {
                                            break 'b_1d44ec;
                                        } else {
                                            break 'b_1d44dc;
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x7708));
                                    if t {
                                        break 'b_1d44ec;
                                    } else {
                                        break 'b_1d44e4;
                                    }
                                }
                            }
                            c.cycles += 2;
                            c.g[A0][0] = 0x460000;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x7720));
                            break 'b_1d44ec;
                        }
                        c.cycles += 3;
                        c.g[RA][0] = sx(0x001d44f4);
                        call_ptr(c, 0x00317670, 0x001d44f4)?;
                        c.g[A1][0] = c.g[V0][0];
                        break 'b_1d44f8;
                    }
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001d4500);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003a1000, 0x001d4500)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    if t {
                        break 'b_1d463c;
                    } else {
                        break 'b_1d4508;
                    }
                }
            }
            c.cycles += 4;
            c.g[V0][0] = 0x440000;
            c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1618));
            c.g[S4][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1600));
            c.g[S2][0] = 0u64;
            'l_1d4518: loop {
                'b_1d462c: {
                    'b_1d4628: {
                        'b_1d45d0: {
                            c.cycles += 4;
                            c.g[RA][0] = sx(0x001d4520);
                            c.g[A0][0] = c.lw(c.g[S4][0] as u32);
                            call_ptr(c, 0x00317670, 0x001d4520)?;
                            let t = c.g[S3][0] != c.g[V0][0];

                            if t {
                                break 'b_1d45d0;
                            } else {
                                'b_1d4578: {
                                    c.cycles += 6;
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                                    c.g[RA][0] = sx(0x001d4534);
                                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
                                    Callee {
                                        addr: 0x001ce6f0,
                                        f: ee::s04::cFEStateTrophyRoom_CountEventEntries,
                                    }
                                    .call(c, 0x001d4534)?;
                                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S2][0] as i64)) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[S2][0]);
                                    if t {
                                        break 'b_1d4578;
                                    } else {
                                        c.cycles += 14;
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                        c.g[A1][0] = 0u64;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x001d4558);
                                        c.g[A0][0] =
                                            sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x001d4558)?;
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                        c.g[A1][0] = 0x1;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x001d4570);
                                        c.g[A0][0] =
                                            sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x001d4570)?;
                                        let t = true;
                                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                        if t {
                                            break 'b_1d4628;
                                        } else {
                                            break 'b_1d4578;
                                        }
                                    }
                                }
                                'b_1d45b8: {
                                    c.cycles += 2;
                                    if c.g[S2][0] != 0u64 {
                                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                                        break 'b_1d45b8;
                                    } else {
                                        c.cycles += 14;
                                        c.g[RA][0] = sx(0x001d4588);
                                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                        call_ptr(c, 0x0014dc80, 0x001d4588)?;
                                        c.g[A0][0] = c.g[V0][0];
                                        c.g[RA][0] = sx(0x001d4594);
                                        c.g[A1][0] = 0xd;
                                        call_ptr(c, 0x0014dd58, 0x001d4594)?;
                                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                                        c.g[A0][0] = c.g[V0][0];
                                        c.g[RA][0] = sx(0x001d45a4);
                                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
                                        call_ptr(c, 0x00156a90, 0x001d45a4)?;
                                        c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                        c.g[RA][0] = sx(0x001d45b0);
                                        c.g[A0][0] = c.g[S0][0];
                                        call_ptr(c, 0x003a0c50, 0x001d45b0)?;
                                        let t = true;
                                        c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x4));
                                        if t {
                                            break 'b_1d462c;
                                        } else {
                                            break 'b_1d45b8;
                                        }
                                    }
                                }
                                c.cycles += 6;
                                c.g[A0][0] = c.g[S0][0];
                                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
                                c.g[RA][0] = sx(0x001d45c8);
                                c.g[A3][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                                Callee {
                                    addr: 0x001ce758,
                                    f: ee::s04::cFEStateTrophyRoom_SetEventName,
                                }
                                .call(c, 0x001d45c8)?;
                                let t = true;
                                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_1d4628;
                                } else {
                                    break 'b_1d45d0;
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x001d45d8);
                        c.g[A0][0] = c.lw(c.g[S5][0] as u32);
                        call_ptr(c, 0x00317670, 0x001d45d8)?;
                        if c.g[S3][0] != c.g[V0][0] {
                            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                            break 'b_1d4628;
                        } else {
                            'b_1d4624: {
                                c.cycles += 6;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                                c.g[RA][0] = sx(0x001d45ec);
                                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
                                Callee {
                                    addr: 0x001ce6f0,
                                    f: ee::s04::cFEStateTrophyRoom_CountEventEntries,
                                }
                                .call(c, 0x001d45ec)?;
                                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S2][0] as i64)) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[A1][0] = 0u64;
                                if t {
                                    break 'b_1d4624;
                                } else {
                                    c.cycles += 11;
                                    oc943_vcall(c, S0, 0x48, 0x001d460c)?;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                    c.g[A1][0] = 0x1;
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001d4624);
                                    c.g[A0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001d4624)?;
                                    break 'b_1d4624;
                                }
                            }
                            c.cycles += 1;
                            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                            break 'b_1d4628;
                        }
                    }
                    c.cycles += 1;
                    c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x4));
                    break 'b_1d462c;
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S2][0] as i64) < 6i64) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(0x4));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x001d4518);
                    }
                    continue 'l_1d4518;
                } else {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    break 'b_1d463c;
                }
            }
        }
        c.cycles += 8;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = t;
        return Ok(());
    });
}

/// `void MemCardUI_WriteSaveData(void)` (0x001d59a0): starts the save of the current memory-card operation: settings write, replay write (replay data size, file name and product code formatted into a title) or profile write, then, if no status popup is up and autosave is off, raises the "saving" popup with the overlay manager's message.
/// Reproduces every register, cycle and call of the generated body; `pc != entry`
/// (a resume after an unwound callee) runs the generated body.
pub fn mem_card_ui_write_save_data(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_1d5b68: {
            'b_1d59f8: {
                c.cycles += 18;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x7a0));
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x730));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x790));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x780));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x770));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x760));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x750));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x740));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x720), c.g[RA][0]);
                c.g[RA][0] = sx(0x001d59d0);
                call_ptr(c, 0x00227f80, 0x001d59d0)?;
                c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                c.g[S6][0] = c.g[V0][0];
                c.g[V0][0] = 0x2;
                c.g[A1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1bc));
                let t = c.g[A1][0] != c.g[V0][0];
                c.g[V0][0] = 0x1;
                if t {
                    break 'b_1d59f8;
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001d59f0);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002412a0, 0x001d59f0)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                    if t {
                        break 'b_1d5b68;
                    } else {
                        break 'b_1d59f8;
                    }
                }
            }
            'b_1d5ac0: {
                c.cycles += 2;
                let t = c.g[A1][0] != c.g[V0][0];
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                if t {
                    break 'b_1d5ac0;
                } else {
                    c.cycles += 48;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[RA][0] = sx(0x001d5a10);
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x1c8), c.g[A1][0]);
                    call_ptr(c, 0x00270e68, 0x001d5a10)?;
                    c.g[RA][0] = sx(0x001d5a18);
                    call_ptr(c, 0x0014dc80, 0x001d5a18)?;
                    c.g[RA][0] = sx(0x001d5a20);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014e048, 0x001d5a20)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                    c.g[RA][0] = sx(0x001d5a30);
                    c.g[A1][0] = c.g[S3][0];
                    Callee {
                        addr: 0x001d9948,
                        f: ee::s04::MemCardStateBase_AllocReadBuffer,
                    }
                    .call(c, 0x001d5a30)?;
                    c.g[RA][0] = sx(0x001d5a38);
                    call_ptr(c, 0x0014dc80, 0x001d5a38)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001d5a48);
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1d4));
                    call_ptr(c, 0x0014e050, 0x001d5a48)?;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x41;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001d5a5c);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x00241d40, 0x001d5a5c)?;
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x320));
                    c.g[A1][0] = 0x460000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x77a8));
                    c.g[RA][0] = sx(0x001d5a70);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x002c2540, 0x001d5a70)?;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
                    c.g[A1][0] = 0x100;
                    c.g[RA][0] = sx(0x001d5a80);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00241aa0, 0x001d5a80)?;
                    c.g[T0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xf8));
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x001d5aa0);
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002c26d0, 0x001d5aa0)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[S3][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001d5ab8);
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1d4));
                    call_ptr(c, 0x00241000, 0x001d5ab8)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                    if t {
                        break 'b_1d5b68;
                    } else {
                        break 'b_1d5ac0;
                    }
                }
            }
            c.cycles += 42;
            c.g[RA][0] = sx(0x001d5ac8);
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            call_ptr(c, 0x00227f80, 0x001d5ac8)?;
            c.g[RA][0] = sx(0x001d5ad0);
            c.g[S3][0] = c.g[V0][0];
            call_ptr(c, 0x0014dc80, 0x001d5ad0)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x001d5adc);
            c.g[A1][0] = 0x5;
            call_ptr(c, 0x0014dd58, 0x001d5adc)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x001d5aec);
            c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1cc));
            call_ptr(c, 0x00152950, 0x001d5aec)?;
            c.g[RA][0] = sx(0x001d5af4);
            c.g[S5][0] = c.g[V0][0];
            call_ptr(c, 0x00152ba8, 0x001d5af4)?;
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = 0x41;
            c.g[S4][0] = c.g[V0][0];
            c.g[A1][0] = 0x1;
            c.g[RA][0] = sx(0x001d5b0c);
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, 0x00241d40, 0x001d5b0c)?;
            c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x520));
            c.g[A1][0] = 0x460000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x77a8));
            c.g[RA][0] = sx(0x001d5b20);
            c.g[A0][0] = c.g[S2][0];
            call_ptr(c, 0x002c2540, 0x001d5b20)?;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
            c.g[A1][0] = 0x100;
            c.g[RA][0] = sx(0x001d5b30);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x00241aa0, 0x001d5b30)?;
            c.g[T0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xf8));
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[A1][0] = c.g[S2][0];
            c.g[A2][0] = c.g[S0][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[A3][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x001d5b50);
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
            call_ptr(c, 0x002c26d0, 0x001d5b50)?;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[A2][0] = c.g[S5][0];
            c.g[RA][0] = sx(0x001d5b64);
            c.g[A3][0] = c.g[S4][0];
            call_ptr(c, 0x00241000, 0x001d5b64)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
            break 'b_1d5b68;
        }
        'b_1d5c04: {
            'b_1d5c00: {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x210));
                let t = c.g[V0][0] != 0u64;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x790));
                if t {
                    break 'b_1d5c00;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x208));
                    let t = c.g[V0][0] != 0u64;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x780));
                    if t {
                        break 'b_1d5c04;
                    } else {
                        'b_1d5bfc: {
                            c.cycles += 29;
                            c.g[V0][0] = 0x16;
                            c.g[A1][0] = 0x460000;
                            c.sw((c.g[V1][0] as u32).wrapping_add(0x19c), c.g[V0][0]);
                            c.g[A3][0] = 0u64;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1d60));
                            c.g[A0][0] = 0x640;
                            c.g[RA][0] = sx(0x001d5ba0);
                            c.g[A2][0] = 0x100;
                            call_ptr(c, 0x00317e30, 0x001d5ba0)?;
                            c.g[S0][0] = c.g[V0][0];
                            c.g[A0][0] = c.g[S6][0];
                            c.g[A1][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001d5bb4);
                            c.g[A2][0] = 0x320;
                            call_ptr(c, 0x00241e18, 0x001d5bb4)?;
                            c.g[T3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                            c.g[A1][0] = c.g[S0][0];
                            c.g[A2][0] = 0x1;
                            c.g[A3][0] = 0x1;
                            c.g[V1][0] = c.lw((c.g[T3][0] as u32).wrapping_add(0x8));
                            c.g[T0][0] = 0u64;
                            c.g[T1][0] = 0u64;
                            c.g[T2][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x120));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x124));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001d5be4);
                            c.g[A0][0] = sx((c.g[T3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001d5be4)?;
                            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x10c8));
                            c.g[V0][0] = 0x1;
                            let t = c.g[S0][0] == 0u64;
                            c.sw((c.g[V1][0] as u32).wrapping_add(0x210), c.g[V0][0]);
                            if t {
                                break 'b_1d5bfc;
                            } else {
                                c.cycles += 2;
                                c.g[RA][0] = sx(0x001d5bfc);
                                c.g[A0][0] = c.g[S0][0];
                                call_ptr(c, 0x00317e98, 0x001d5bfc)?;
                                break 'b_1d5bfc;
                            }
                        }
                        c.cycles += 1;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x790));
                        break 'b_1d5c00;
                    }
                }
            }
            c.cycles += 1;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x780));
            break 'b_1d5c04;
        }
        c.cycles += 8;
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x770));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x760));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x750));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x740));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x730));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x720));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x7a0));
        c.pc = t;
        return Ok(());
    });
}

/// `r32` plus an offset: the address `off(reg)`.
#[inline(always)]
pub(crate) fn oc945_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// `lw off(reg)`.
#[inline(always)]
pub(crate) fn oc945_lw(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = oc945_at(c, reg, off);
    c.lw(a)
}

/// `lh off(reg)`.
#[inline(always)]
pub(crate) fn oc945_lh(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = oc945_at(c, reg, off);
    c.lh(a)
}

/// `lb off(reg)`.
#[inline(always)]
pub(crate) fn oc945_lb(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = oc945_at(c, reg, off);
    c.lb(a)
}

/// `lw -off(gp)` (the world and BE pointers the game keeps at gp).
#[inline(always)]
pub(crate) fn oc945_lw_gp(c: &mut Cpu, off: u32) -> u64 {
    let a = r32(c, GP).wrapping_sub(off);
    c.lw(a)
}

/// `cFEStateTrophyRoom::RequestTrophyImages(self)` (0x1d4918): hash the five
/// trophy kinds into the list at `self+0x74`, one entry per tile, through the
/// world's texture table. Each entry asks for its image.
pub fn cfe_state_trophy_room_request_trophy_images(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 34;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x60);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x40);
        frame.save(c, S3, 0x30);
        c.g[S2][0] = 0;
        frame.save(c, S4, 0x20);
        frame.save(c, S5, 0x10);
        frame.save(c, S1, 0x50);
        frame.save_ra(c, 0);
        c.g[S5][0] = sx(oc945_at(c, S0, 0x74));
        call_ptr(c, 0x0014_dc80, 0x001d_4948)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0xd;
        call_ptr(c, 0x0014_dd58, 0x001d_4954)?;
        c.g[S4][0] = c.g[V0][0];
        c.g[A1][0] = oc945_lw(c, S0, 0x54);
        c.g[V0][0] = oc945_lw_gp(c, 0x848);
        c.g[A0][0] = c.g[S4][0];
        c.g[A2][0] = oc945_lw(c, S0, 0x58);
        c.g[V1][0] = oc945_lw(c, V0, 0x7c);
        c.g[S3][0] = sx(r32(c, V1).wrapping_add(0x1a70));
        call_ptr(c, 0x0015_6a90, 0x001d_4974)?;
        c.g[A2][0] = oc945_lw(c, V0, 4);
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = oc945_lw(c, S0, 0x50);
        c.g[A3][0] = 0xa;
        c.g[T0][0] = 1;
        c.g[T1][0] = 0;
        call_ptr(c, 0x0019_da10, 0x001d_4990)?;
        c.g[V1][0] = 1;
        let a = oc945_at(c, S0, 0x74);
        c.sw(a, c.g[V0][0]);
        let a = oc945_at(c, S0, 0x5c);
        c.sw(a, c.g[V1][0]);
        c.g[A1][0] = oc945_lw(c, S0, 0x58);
        loop {
            // One tile per pass: the tile's record, then the next tile.
            c.cycles += 12;
            c.g[A2][0] = c.g[S2][0];
            c.g[A0][0] = c.g[S4][0];
            c.g[S1][0] = sx(r32(c, S2).wrapping_add(1));
            call_ptr(c, 0x0015_6ae0, 0x001d_49b0)?;
            c.g[S2][0] = c.g[S1][0];
            c.g[V1][0] = oc945_lw(c, V0, 4);
            c.g[A0][0] = c.g[S3][0];
            c.g[A3][0] = 0xa;
            c.g[T0][0] = 1;
            c.g[T1][0] = 0;
            let empty = c.g[V1][0] == 0;
            c.g[A2][0] = c.g[V1][0];
            if !empty {
                c.cycles += 8;
                c.g[A1][0] = oc945_lw(c, S0, 0x50);
                call_ptr(c, 0x0019_da10, 0x001d_49d8)?;
                c.g[V1][0] = sx(r32(c, S1) << 2);
                c.g[V1][0] = sx(r32(c, S5).wrapping_add(r32(c, V1)));
                let a = r32(c, V1);
                c.sw(a, c.g[V0][0]);
                c.g[V0][0] = oc945_lw(c, S0, 0x5c);
                c.g[V0][0] = sx(r32(c, V0).wrapping_add(1));
                let a = oc945_at(c, S0, 0x5c);
                c.sw(a, c.g[V0][0]);
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S2][0] as i64) < 4) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            c.g[A1][0] = oc945_lw(c, S0, 0x58);
            if event_due(c) {
                deliver_event_here(c, 0x001d_49a0);
            }
        }
        c.cycles += 9;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore(c, S5, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cFEStateRewardsRoom::OnWidgetCreated (0x1d4cd8, 460 bytes)
// ---------------------------------------------------------------------------

/// `gp - back`: the address of a global the generated code reaches through gp.
pub(crate) fn oc946_gp(c: &Cpu, back: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(back)
}

/// `bool cFEMemCard_callbackWriteUpdate(key)` (`MemCardUI_WriteReplaySaveBlock`,
/// 0x1d5d78): for the replay card type, asks the replay for its save data and
/// writes it to the overlay manager. Returns true when the data was written.
pub fn mem_card_ui_write_replay_save_block(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = Addr(oc946_gp(c, 0x10c8)).lw(c);
        frame.save(c, S0, 0x20);
        c.g[A1][0] = 0x1;
        frame.save_ra(c, 0x10);
        c.sw(frame.at(c, 0x4), c.g[A0][0]);
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x1bc)).lw(c);
        let replay = c.g[V1][0] == c.g[A1][0];
        c.g[V0][0] = 0;
        if replay {
            c.cycles += 11;
            c.g[A0][0] = Addr(oc946_gp(c, 0x848)).lw(c);
            call_ptr(c, 0x0022_7f80, 0x001d_5da4)?;
            c.g[V1][0] = Addr(oc946_gp(c, 0x848)).lw(c);
            c.g[S0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = c.g[SP][0] | 0x4;
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x84)).lw(c);
            c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x28)).lw(c);
            call_ptr(c, 0x0027_10a8, 0x001d_5dc0)?;
            c.g[A2][0] = Addr(frame.at(c, 0x4)).lw(c);
            if c.g[V0][0] != 0 {
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = Addr(sp(c)).lw(c);
                call_ptr(c, 0x0024_1138, 0x001d_5dd4)?;
                c.g[V0][0] = 1;
            } else {
                c.cycles += 1;
                c.g[V0][0] = 0;
            }
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `cFEStateTrophyRoom_SetEventName(cUIText* text, int peak, int kind, int idx)` (0x1ce758): sets the label of a
/// trophy-room line. Kinds 3 and 2 use fixed localised strings (kind 2 by `idx`); otherwise the medals table
/// at `0x45aad8` (`peak * 40 + kind * 10 + idx * 2`: type, track) selects a formatted "<Peak> %s" caption
/// (type 4, through the BE interface and `sprintf`), an ASCII jam name (type 5) or a localised event name
/// (types 6..11), and any other type shows the track's location name.
#[allow(unreachable_code, unused_labels)]
pub fn cfe_state_trophy_room_set_event_name(c: &mut Cpu) {
    guest(c, |c| {
        'b_1ce9c4: {
            'b_1ce9ac: {
                'b_1ce990: {
                    'b_1ce798: {
                        c.cycles += 13;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x230));
                        c.g[V0][0] = 0x3;
                        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x210));
                        c.g[S0][0] = c.g[A1][0];
                        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x200));
                        c.g[S1][0] = c.g[A2][0];
                        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                        c.g[S2][0] = c.g[A0][0];
                        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                        c.g[S3][0] = c.g[A3][0];
                        let t = c.g[S1][0] != c.g[V0][0];
                        c.sd((c.g[SP][0] as u32).wrapping_add(0x1d0), c.g[RA][0]);
                        if t {
                            break 'b_1ce798;
                        } else {
                            c.cycles += 3;
                            c.g[A0][0] = 0x460000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6bb8));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce798;
                            }
                        }
                    }
                    'b_1ce7c0: {
                        c.cycles += 3;
                        c.g[S4][0] = 0x2;
                        let t = c.g[S1][0] != c.g[S4][0];

                        if t {
                            break 'b_1ce7c0;
                        } else {
                            'b_1ce7b8: {
                                c.cycles += 2;
                                if c.g[S3][0] != 0u64 {
                                    c.g[A0][0] = 0x460000;
                                    break 'b_1ce7b8;
                                } else {
                                    c.cycles += 3;
                                    c.g[A0][0] = 0x460000;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6bd0));
                                    if t {
                                        break 'b_1ce990;
                                    } else {
                                        break 'b_1ce7b8;
                                    }
                                }
                            }
                            c.cycles += 2;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6be8));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce7c0;
                            }
                        }
                    }
                    'b_1ce8b8: {
                        c.cycles += 21;
                        c.g[RA][0] = sx(0x001ce7c8);
                        call_ptr(c, 0x0014dc80, 0x001ce7c8)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001ce7d4);
                        c.g[A1][0] = 0u64;
                        call_ptr(c, 0x0014dd58, 0x001ce7d4)?;
                        c.g[T0][0] = 0xa;
                        c.g[A0][0] = 0x28;
                        c.mult(0, 5, 17, 8);
                        c.mult(0, 4, 16, 4);
                        c.g[A3][0] = c.g[V0][0];
                        c.g[V1][0] = 0x460000;
                        c.g[V0][0] = sx((c.g[S3][0] as u32) << 1);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x5528));
                        c.g[A2][0] = 0x4;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[A0][0] = c.lb(c.g[A1][0] as u32);
                        let t = c.g[A0][0] != c.g[A2][0];
                        c.g[A1][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_1ce8b8;
                        } else {
                            'b_1ce864: {
                                'b_1ce84c: {
                                    'b_1ce83c: {
                                        'b_1ce82c: {
                                            c.cycles += 2;
                                            let t = c.g[S0][0] != 0u64;
                                            c.g[V0][0] = 0x1;
                                            if t {
                                                break 'b_1ce82c;
                                            } else {
                                                c.cycles += 4;
                                                c.g[S0][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x190));
                                                c.g[A1][0] = 0x460000;
                                                let t = true;
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x6c00));
                                                if t {
                                                    break 'b_1ce83c;
                                                } else {
                                                    break 'b_1ce82c;
                                                }
                                            }
                                        }
                                        c.cycles += 2;
                                        let t = c.g[S0][0] != c.g[V0][0];
                                        c.g[A1][0] = 0x460000;
                                        if t {
                                            break 'b_1ce84c;
                                        } else {
                                            c.cycles += 2;
                                            c.g[S0][0] =
                                                sx((c.g[SP][0] as u32).wrapping_add(0x190));
                                            c.g[A1][0] =
                                                sx((c.g[A1][0] as u32).wrapping_add(0x6c10));
                                            break 'b_1ce83c;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[RA][0] = sx(0x001ce844);
                                    c.g[A0][0] = c.g[S0][0];
                                    call_ptr(c, 0x002c2540, 0x001ce844)?;
                                    let t = true;
                                    c.g[S3][0] = c.g[S0][0];
                                    if t {
                                        break 'b_1ce864;
                                    } else {
                                        break 'b_1ce84c;
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[S0][0] != c.g[S4][0];
                                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                                if t {
                                    break 'b_1ce864;
                                } else {
                                    c.cycles += 4;
                                    c.g[A1][0] = 0x460000;
                                    c.g[A0][0] = c.g[S3][0];
                                    c.g[RA][0] = sx(0x001ce864);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c20));
                                    call_ptr(c, 0x002c2540, 0x001ce864)?;
                                    break 'b_1ce864;
                                }
                            }
                            c.cycles += 21;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[A0][0] = 0x460000;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c30));
                            c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                            c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                            c.g[RA][0] = sx(0x001ce884);
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            call_ptr(c, 0x00317670, 0x001ce884)?;
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                            c.g[A0][0] = c.g[S0][0];
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001ce894);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, t, 0x001ce894)?;
                            c.g[A1][0] = c.g[S3][0];
                            c.g[A0][0] = c.g[SP][0];
                            c.g[RA][0] = sx(0x001ce8a4);
                            c.g[A2][0] = c.g[V0][0];
                            call_ptr(c, 0x002c26d0, 0x001ce8a4)?;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001ce8b0);
                            c.g[A1][0] = c.g[SP][0];
                            call_ptr(c, 0x003a0e90, 0x001ce8b0)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                            if t {
                                break 'b_1ce9c4;
                            } else {
                                break 'b_1ce8b8;
                            }
                        }
                    }
                    'b_1ce920: {
                        c.cycles += 3;
                        c.g[V0][0] = 0x5;
                        let t = c.g[A0][0] != c.g[V0][0];
                        c.g[V0][0] = 0x6;
                        if t {
                            break 'b_1ce920;
                        } else {
                            'b_1ce8e4: {
                                c.cycles += 2;
                                let t = c.g[S0][0] != 0u64;
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_1ce8e4;
                                } else {
                                    c.cycles += 6;
                                    c.g[A1][0] = 0x460000;
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[RA][0] = sx(0x001ce8dc);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c40));
                                    call_ptr(c, 0x003a0c50, 0x001ce8dc)?;
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                                    if t {
                                        break 'b_1ce9c4;
                                    } else {
                                        break 'b_1ce8e4;
                                    }
                                }
                            }
                            'b_1ce900: {
                                c.cycles += 2;
                                let t = c.g[S0][0] != c.g[V0][0];
                                c.g[A1][0] = 0x460000;
                                if t {
                                    break 'b_1ce900;
                                } else {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[RA][0] = sx(0x001ce8f8);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c50));
                                    call_ptr(c, 0x003a0c50, 0x001ce8f8)?;
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                                    if t {
                                        break 'b_1ce9c4;
                                    } else {
                                        break 'b_1ce900;
                                    }
                                }
                            }
                            c.cycles += 2;
                            let t = c.g[S0][0] != c.g[S4][0];
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                            if t {
                                break 'b_1ce9c4;
                            } else {
                                c.cycles += 6;
                                c.g[A1][0] = 0x460000;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[RA][0] = sx(0x001ce918);
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c60));
                                call_ptr(c, 0x003a0c50, 0x001ce918)?;
                                let t = true;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                                if t {
                                    break 'b_1ce9c4;
                                } else {
                                    break 'b_1ce920;
                                }
                            }
                        }
                    }
                    'b_1ce934: {
                        c.cycles += 2;
                        let t = c.g[A0][0] != c.g[V0][0];
                        c.g[V0][0] = 0x7;
                        if t {
                            break 'b_1ce934;
                        } else {
                            c.cycles += 3;
                            c.g[A0][0] = 0x460000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c70));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce934;
                            }
                        }
                    }
                    'b_1ce948: {
                        c.cycles += 2;
                        let t = c.g[A0][0] != c.g[V0][0];
                        c.g[V0][0] = 0x8;
                        if t {
                            break 'b_1ce948;
                        } else {
                            c.cycles += 3;
                            c.g[A0][0] = 0x460000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c80));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce948;
                            }
                        }
                    }
                    'b_1ce95c: {
                        c.cycles += 2;
                        let t = c.g[A0][0] != c.g[V0][0];
                        c.g[V0][0] = 0x9;
                        if t {
                            break 'b_1ce95c;
                        } else {
                            c.cycles += 3;
                            c.g[A0][0] = 0x460000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c90));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce95c;
                            }
                        }
                    }
                    'b_1ce970: {
                        c.cycles += 2;
                        let t = c.g[A0][0] != c.g[V0][0];

                        if t {
                            break 'b_1ce970;
                        } else {
                            c.cycles += 3;
                            c.g[A0][0] = 0x460000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6ca8));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce970;
                            }
                        }
                    }
                    'b_1ce984: {
                        c.cycles += 2;
                        let t = c.g[A0][0] != c.g[T0][0];
                        c.g[V0][0] = 0xb;
                        if t {
                            break 'b_1ce984;
                        } else {
                            c.cycles += 3;
                            c.g[A0][0] = 0x460000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6cb8));
                            if t {
                                break 'b_1ce990;
                            } else {
                                break 'b_1ce984;
                            }
                        }
                    }
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[A0][0] = 0x460000;
                    if t {
                        break 'b_1ce9ac;
                    } else {
                        c.cycles += 1;
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6cc8));
                        break 'b_1ce990;
                    }
                }
                c.cycles += 7;
                c.g[RA][0] = sx(0x001ce998);
                call_ptr(c, 0x00317670, 0x001ce998)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001ce9a4);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x003a1000, 0x001ce9a4)?;
                let t = true;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
                if t {
                    break 'b_1ce9c4;
                } else {
                    break 'b_1ce9ac;
                }
            }
            c.cycles += 6;
            c.g[RA][0] = sx(0x001ce9b4);
            c.g[A0][0] = c.g[A3][0];
            call_ptr(c, 0x00144c60, 0x001ce9b4)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001ce9c0);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x003a0c50, 0x001ce9c0)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x220));
            break 'b_1ce9c4;
        }
        c.cycles += 7;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x210));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x200));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1f0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1e0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1d0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x230));
        c.pc = t;
        Ok(())
    })
}

/// `cFEStateTrophyRoom_SetEventStatText(widget, profile, char, peak, kind, idx)`
/// (0x1ce9e0): fill a trophy-room text widget with one event statistic.
/// The arguments arrive as a0 = text widget (s6), a1 = profile index (s3),
/// a2 = character id (s4), a3 = peak (s2), t0 = kind (s0), t1 = idx (s1).
/// Kind 3: "you earned $N"; kind 2: collectables found/total (idx 0) or
/// missions completed/total; kind 0: best time as `mm:ss`; kind 1: best
/// score. Each path formats a localised string through `sprintf` into a
/// `0x1d0(sp)` buffer and hands it to `cUIText_setUnicodeString` (0x3a0e90).
pub fn cfe_state_trophy_room_set_event_stat_text(c: &mut Cpu) {
    guest(c, |c| {
        'b_1ced68: {
            'b_1ced64: {
                'b_1cecd0: {
                    'b_1cecc0: {
                        'b_1cecb0: {
                            'b_1ceacc: {
                                c.cycles += 23;
                                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x220));
                                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x200));
                                c.g[S0][0] = c.g[T0][0];
                                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                                c.g[S1][0] = c.g[T1][0];
                                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                                c.g[S2][0] = c.g[A3][0];
                                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                                c.g[S3][0] = c.g[A1][0];
                                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                                c.g[S4][0] = c.g[A2][0];
                                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                                c.sd((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[RA][0]);
                                c.g[S6][0] = c.g[A0][0];
                                call_ptr(c, 0x0014dc80, 0x001cea20)?;
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A1][0] = 0xd;
                                call_ptr(c, 0x0014dd58, 0x001cea2c)?;
                                c.g[A0][0] = c.g[V0][0];
                                c.g[V0][0] = 0x3;
                                let t = c.g[S0][0] != c.g[V0][0];
                                c.g[V0][0] = 0x2;
                                if t {
                                    break 'b_1ceacc;
                                } else {
                                    c.cycles += 34;
                                    call_ptr(c, 0x0014dc80, 0x001cea44)?;
                                    c.g[A0][0] = c.g[V0][0];
                                    c.g[A1][0] = 0xb;
                                    call_ptr(c, 0x0014dd58, 0x001cea50)?;
                                    c.g[A2][0] = c.g[S4][0];
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[A0][0] = c.g[V0][0];
                                    call_ptr(c, 0x001509c0, 0x001cea60)?;
                                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    c.g[S2][0] = c.g[V0][0];
                                    c.g[A0][0] = 0x460000;
                                    c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8c));
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6ce0));
                                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                    c.g[S0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    call_ptr(c, 0x00317670, 0x001cea84)?;
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                    c.g[A1][0] = c.g[V0][0];
                                    let t = c.g[V1][0] as u32;
                                    c.g[A0][0] = c.g[S0][0];
                                    call_ptr(c, t, 0x001cea94)?;
                                    c.g[S0][0] = 0x4a0000;
                                    c.g[S1][0] = c.g[V0][0];
                                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1ee0));
                                    call_ptr(c, 0x00198af0, 0x001ceaac)?;
                                    c.g[A1][0] = c.g[S0][0];
                                    c.g[A2][0] = c.g[V0][0];
                                    c.g[A0][0] = c.g[S3][0];
                                    call_ptr(c, 0x002c27c0, 0x001ceabc)?;
                                    let t = c.g[S1][0] == 0u64;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                                    if t {
                                        break 'b_1ced68;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.g[A1][0] = c.g[S1][0];
                                        if t {
                                            break 'b_1cecb0;
                                        } else {
                                            break 'b_1ceacc;
                                        }
                                    }
                                }
                            }
                            'b_1cebe0: {
                                c.cycles += 2;
                                let t = c.g[S0][0] != c.g[V0][0];

                                if t {
                                    break 'b_1cebe0;
                                } else {
                                    'b_1ceb68: {
                                        c.cycles += 7;
                                        call_ptr(c, 0x0014dc80, 0x001ceadc)?;
                                        c.g[A0][0] = c.g[V0][0];
                                        c.g[A1][0] = 0xa;
                                        call_ptr(c, 0x0014dd58, 0x001ceae8)?;
                                        let t = c.g[S1][0] != 0u64;
                                        c.g[S0][0] = c.g[V0][0];
                                        if t {
                                            break 'b_1ceb68;
                                        } else {
                                            c.cycles += 24;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[A1][0] = c.g[S2][0];
                                            call_ptr(c, 0x00153390, 0x001ceafc)?;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[A1][0] = c.g[S3][0];
                                            c.g[A3][0] = c.g[S2][0];
                                            c.g[A2][0] = c.g[S4][0];
                                            c.g[S5][0] = c.g[V0][0];
                                            call_ptr(c, 0x00153688, 0x001ceb14)?;
                                            c.g[S2][0] = c.g[V0][0];
                                            c.g[A0][0] = 0x460000;
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_add(0x6cf8));
                                            c.g[S0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                            c.g[S1][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                            c.g[V0][0] =
                                                c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                            c.g[S0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            call_ptr(c, 0x00317670, 0x001ceb38)?;
                                            c.g[V1][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                            c.g[A0][0] = c.g[S0][0];
                                            let t = c.g[V1][0] as u32;
                                            c.g[A1][0] = c.g[V0][0];
                                            call_ptr(c, t, 0x001ceb48)?;
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[A0][0] = c.g[SP][0];
                                            if t {
                                                break 'b_1ced64;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A1][0] = c.g[V0][0];
                                                c.g[A2][0] = c.g[S2][0];
                                                c.g[A3][0] = c.g[S5][0];
                                                call_ptr(c, 0x002c26d0, 0x001ceb60)?;
                                                let t = true;
                                                c.g[A0][0] = c.g[S6][0];
                                                if t {
                                                    break 'b_1cecc0;
                                                } else {
                                                    break 'b_1ceb68;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 24;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = c.g[S2][0];
                                    call_ptr(c, 0x00154368, 0x001ceb74)?;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[A3][0] = c.g[S2][0];
                                    c.g[A2][0] = c.g[S4][0];
                                    c.g[S5][0] = c.g[V0][0];
                                    call_ptr(c, 0x001544d0, 0x001ceb8c)?;
                                    c.g[S2][0] = c.g[V0][0];
                                    c.g[A0][0] = 0x460000;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d10));
                                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                    c.g[S0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    call_ptr(c, 0x00317670, 0x001cebb0)?;
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                    c.g[A0][0] = c.g[S0][0];
                                    let t = c.g[V1][0] as u32;
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, t, 0x001cebc0)?;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[A0][0] = c.g[SP][0];
                                    if t {
                                        break 'b_1ced64;
                                    } else {
                                        c.cycles += 6;
                                        c.g[A1][0] = c.g[V0][0];
                                        c.g[A2][0] = c.g[S2][0];
                                        c.g[A3][0] = c.g[S5][0];
                                        call_ptr(c, 0x002c26d0, 0x001cebd8)?;
                                        let t = true;
                                        c.g[A0][0] = c.g[S6][0];
                                        if t {
                                            break 'b_1cecc0;
                                        } else {
                                            break 'b_1cebe0;
                                        }
                                    }
                                }
                            }
                            c.cycles += 2;
                            let t = c.g[S0][0] != 0u64;
                            c.g[V0][0] = 0x1;
                            if t {
                                break 'b_1cecd0;
                            } else {
                                'b_1cec30: {
                                    c.cycles += 18;
                                    c.g[A3][0] = 0x28;
                                    c.g[V1][0] = sx((c.g[S1][0] as u32) << 1);
                                    c.mult(0, 7, 18, 7);
                                    c.g[V0][0] = 0x460000;
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5528));
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[A2][0] = c.g[S4][0];
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                                    c.g[T1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A3][0] = c.lb(c.g[T1][0] as u32);
                                    c.g[T0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x1));
                                    call_ptr(c, 0x00158960, 0x001cec1c)?;
                                    c.g[V1][0] = 0x3c;
                                    c.g[A0][0] = 0x3c;
                                    c.divu(0, 2, 3);
                                    if c.g[V1][0] == 0u64 {
                                        break 'b_1cec30;
                                    } else {
                                        break 'b_1cec30;
                                    }
                                }
                                c.cycles += 31;
                                c.g[S0][0] = 0x460000;
                                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                                c.g[V0][0] = c.lo[0];
                                c.g[S2][0] = c.hi[0];
                                c.mtc1(2, 12);
                                c.cvt_s_w(12, 12);
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x6d28));
                                call_ptr(c, 0x00413af8, 0x001cec50)?;
                                c.mtc1(18, 12);
                                c.cvt_s_w(12, 12);
                                c.g[S1][0] = c.g[V0][0];
                                call_ptr(c, 0x00413af8, 0x001cec60)?;
                                c.g[A1][0] = c.g[S0][0];
                                c.g[A2][0] = c.g[S1][0];
                                c.g[A0][0] = c.g[S3][0];
                                c.g[A3][0] = c.g[V0][0];
                                call_ptr(c, 0x00417828, 0x001cec74)?;
                                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[A0][0] = 0x460000;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d38));
                                c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8c));
                                c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                c.g[S0][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                call_ptr(c, 0x00317670, 0x001cec94)?;
                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                c.g[A0][0] = c.g[S0][0];
                                let t = c.g[V1][0] as u32;
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, t, 0x001ceca4)?;
                                let t = c.g[V0][0] == 0u64;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                                if t {
                                    break 'b_1ced68;
                                } else {
                                    c.cycles += 1;
                                    c.g[A1][0] = c.g[V0][0];
                                    break 'b_1cecb0;
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A2][0] = c.g[S3][0];
                        call_ptr(c, 0x002c26d0, 0x001cecbc)?;
                        c.g[A0][0] = c.g[S6][0];
                        break 'b_1cecc0;
                    }
                    c.cycles += 4;
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x003a0e90, 0x001cecc8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                    if t {
                        break 'b_1ced68;
                    } else {
                        break 'b_1cecd0;
                    }
                }
                c.cycles += 2;
                if c.g[S0][0] != c.g[V0][0] {
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
                    break 'b_1ced68;
                } else {
                    c.cycles += 29;
                    c.g[A3][0] = 0x28;
                    c.g[V1][0] = sx((c.g[S1][0] as u32) << 1);
                    c.mult(0, 7, 18, 7);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xa));
                    c.g[V0][0] = 0x460000;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5528));
                    c.g[A2][0] = c.g[S4][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A3][0] = c.lb(c.g[T0][0] as u32);
                    c.g[T0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x00158960, 0x001ced10)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[A0][0] = 0x460000;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6d50));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x001ced34)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x001ced44)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        break 'b_1ced64;
                    } else {
                        c.cycles += 6;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[A2][0] = c.g[S2][0];
                        call_ptr(c, 0x002c26d0, 0x001ced58)?;
                        c.g[A0][0] = c.g[S6][0];
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x003a0e90, 0x001ced64)?;
                        break 'b_1ced64;
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x210));
            break 'b_1ced68;
        }
        c.cycles += 9;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x200));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1f0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1e0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1d0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1c0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1b0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1a0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x220));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_paths;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_13 as base_4;

    pub(crate) use crate::game::fe::feasyncfile::tests::fake_small;

    pub(crate) use crate::game::fe::feasyncfile::tests::game_globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::slot_9 as slot_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::IFACE;

    pub(crate) use crate::game::fe::feasyncfile::tests::SCRATCH;
    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_14 as SEEDS_4;
    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_16 as SEEDS_5;
    pub(crate) use crate::game::fe::feasyncfile::tests::W_4 as W;

    pub(crate) use crate::game::sound::icepick::worldtriggermanager::tests::oc770_install_fakes;

    use ssx3_ee as ee;

    pub(crate) const SEEDS: u32 = 100;

    /// A 32-bit word of test data.
    pub(crate) fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The BELibrary singleton (`gp - 0x1f04`) and a zeroed dummy object it
    /// points at: without it a library lookup tries to load from disc forever.
    pub(crate) fn belib(c: &mut Cpu) {
        w(c, GAME_GP - 0x1f04, DATA + 0x8000);
    }

    // ----------------------------------------------------- trophy room images

    #[test]
    fn cfe_state_trophy_room_release_trophy_images_matches() {
        check(
            ee::s04::f_001d4b20__generated,
            cfe_state_trophy_room_release_trophy_images,
            SEEDS_4,
            &|c, seed| {
                let _ = base_4(c, seed, 0x1d4b_20, 8);
                let obj = SCRATCH;
                c.g[A0][0] = obj as u64;
                // The five image handles: -1 or a live image id.
                for i in 0..6u32 {
                    w(
                        c,
                        obj + 0x74 + 4 * i,
                        if (seed as u32 + i) % 3 == 0 {
                            0xffff_ffff
                        } else {
                            i + 1
                        },
                    );
                }
                w(c, obj + 0x50, obj + 0x2000);
                // The world's rider array (empty) and the interface vtable the
                // first call goes through.
                w(c, W, 0);
                w(c, IFACE + 0x10d8, obj + 0x2100);
                slot_2(c, obj + 0x2100, 0x190, 0);
            },
        );
    }

    #[test]
    fn cfe_state_trophy_room_on_widget_action_matches() {
        check(
            ee::s04::f_001d4698__generated,
            cfe_state_trophy_room_on_widget_action,
            SEEDS_5,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1d46, 4);
                c.hooks.miss = fake_small;
                game_globals(c);
                let this = DATA;
                let item = DATA + 0x2000;
                c.g[A0][0] = this as u64;
                c.g[A1][0] = if seed % 4 == 0 { 0 } else { item as u64 };
                c.g[A2][0] = match seed % 3 {
                    0 => 1,
                    1 => 6,
                    _ => 2,
                };
                c.bus.write32(item + 0x18, seed % 5);
                let panel = DATA + 0x2400;
                c.bus.write32(this + 0x48, panel);
                let vt = vtable(c, &mut r, &[0x48]);
                c.bus.write32(panel + 8, vt);
                c.bus.write32(this + 0x10, DATA + 0x2800);
                c.bus.write32(DATA + 0x2800, DATA + 0x2c00);
                c.bus.write32(DATA + 0x2c00 + 4, vt);
                c.bus.write32(this + 0x54, seed % 3);
            },
        );
    }

    use crate::difftest::fakes;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use std::sync::atomic::AtomicUsize;

    // Fixture objects in DATA+0x200000 and up, clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return.

    /// Magic word at `OC770_CTRL`: while a machine holds it, the fakes of this
    /// module's callees are live (otherwise they run the body they replaced).
    pub(crate) const OC770_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC770_MAGIC: u32 = 0x4f43_3770;

    /// Fake-callee machine for this module's fixtures: scrambled registers,
    /// the miss hooks, a game-like gp, the fakes live, and a fake that
    /// unwinds at a random call among the first `calls`.
    pub(crate) fn oc770_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc770_install_fakes();
        let r = fakes::machine(c, seed, salt, calls);
        c.bus.write32(OC770_CTRL, OC770_MAGIC);
        r
    }

    /// `MemCardStateBase_InstallCallbacks`: the three sizing modes, fake
    /// callees, and unwinds at every call.
    #[test]
    fn mem_card_state_base_install_callbacks_matches() {
        const THIS: u32 = DATA + 0x2_0000;
        check(
            ee::s04::f_001d5488__generated,
            mem_card_state_base_install_callbacks,
            300,
            &|c, seed| {
                let mut r = oc770_machine(c, seed, 0x7704, 19);
                c.pc = 0x001d_5488;
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = (seed % 4) as u64;
                for off in (0x1a0..0x230).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(THIS + off, w);
                }
            },
        );
    }

    /// The word that arms oc784's callee fakes in a machine's RAM.
    pub(crate) const OC784_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC784_MAGIC: u32 = 0x0784_f4ce;

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc784_arm(c: &mut Cpu) {
        c.bus.write32(OC784_CTRL, OC784_MAGIC);
    }

    pub(crate) const OC784_OBJ: u32 = DATA + 0x1_0000;

    use crate::difftest::elf_image;

    use std::ptr::addr_of_mut;

    /// The fakes' gate word and its magic (each machine of a diff gets its own).
    pub(crate) const OC943_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC943_MAGIC: u32 = 0x4f43_3934;

    /// Forced results: entry `i` is `{flag, value}`; the fake sign-extends the value into v0.
    pub(crate) const OC943_MBOX: u32 = DATA + 0x2e_0100;

    /// Result table of the `GetHashValue32` fake, indexed by `a0 & 0xffffc`.
    pub(crate) const OC943_HASH: u32 = DATA + 0x60_0000;

    /// The widgets' shared vtable.
    pub(crate) const OC943_VT: u32 = DATA + 0x1_0000;

    macro_rules! oc943_fakes {
        ($install:ident; $(($idx:expr, $fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC943_CTRL) != OC943_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc943_fake_call(c, $idx, $addr);
                }
            )*
            pub(crate) fn $install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    /// A logged fake call, then the forced result of mailbox `idx` (if set) or, for
    /// `GetHashValue32`, the hash table entry of the string address.
    pub(crate) fn oc943_fake_call(c: &mut Cpu, idx: u32, addr: u32) {
        let a0 = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let mb = OC943_MBOX + 8 * idx;
        if c.bus.read32(mb) != 0 {
            c.g[V0][0] = sx(c.bus.read32(mb + 4));
        } else if addr == 0x0031_7670 {
            let h = c.bus.read32(OC943_HASH + (a0 & 0xf_fffc));
            if h != 0 {
                c.g[V0][0] = h as u64;
            }
        }
    }

    /// Force the result of fake `idx` (index in the `oc943_fakes!` table).
    pub(crate) fn oc943_force(c: &mut Cpu, idx: u32, v: u32) {
        c.bus.write32(OC943_MBOX + 8 * idx, 1);
        c.bus.write32(OC943_MBOX + 8 * idx + 4, v);
    }

    pub(crate) const OC943_GET_APP: u32 = 11;

    pub(crate) const OC943_NEW: u32 = 21;

    oc943_fakes!(
        oc943_install_fakes;
        (0, oc943_fake_0014dc80, OC943_PREV_0014DC80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, 0x0014_dc80),
        (1, oc943_fake_0014dd58, OC943_PREV_0014DD58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, 0x0014_dd58),
        (2, oc943_fake_0014e048, OC943_PREV_0014E048, ee::s01::OVERRIDE_0014E048, ee::s01::f_0014e048__generated, 0x0014_e048),
        (3, oc943_fake_0014e050, OC943_PREV_0014E050, ee::s01::OVERRIDE_0014E050, ee::s01::f_0014e050__generated, 0x0014_e050),
        (4, oc943_fake_00152950, OC943_PREV_00152950, ee::s01::OVERRIDE_00152950, ee::s01::f_00152950__generated, 0x0015_2950),
        (5, oc943_fake_00152ba8, OC943_PREV_00152BA8, ee::s01::OVERRIDE_00152BA8, ee::s01::f_00152ba8__generated, 0x0015_2ba8),
        (6, oc943_fake_00156a90, OC943_PREV_00156A90, ee::s01::OVERRIDE_00156A90, ee::s01::f_00156a90__generated, 0x0015_6a90),
        (7, oc943_fake_00156ae0, OC943_PREV_00156AE0, ee::s01::OVERRIDE_00156AE0, ee::s01::f_00156ae0__generated, 0x0015_6ae0),
        (8, oc943_fake_001d47a0, OC943_PREV_001D47A0, ee::s04::OVERRIDE_001D47A0, ee::s04::f_001d47a0__generated, 0x001d_47a0),
        (9, oc943_fake_001d9948, OC943_PREV_001D9948, ee::s04::OVERRIDE_001D9948, ee::s04::f_001d9948__generated, 0x001d_9948),
        (10, oc943_fake_001da110, OC943_PREV_001DA110, ee::s04::OVERRIDE_001DA110, ee::s04::f_001da110__generated, 0x001d_a110),
        (11, oc943_fake_00227f80, OC943_PREV_00227F80, ee::s05::OVERRIDE_00227F80, ee::s05::f_00227f80__generated, 0x0022_7f80),
        (12, oc943_fake_00241000, OC943_PREV_00241000, ee::s06::OVERRIDE_00241000, ee::s06::f_00241000__generated, 0x0024_1000),
        (13, oc943_fake_002412a0, OC943_PREV_002412A0, ee::s06::OVERRIDE_002412A0, ee::s06::f_002412a0__generated, 0x0024_12a0),
        (14, oc943_fake_00241aa0, OC943_PREV_00241AA0, ee::s06::OVERRIDE_00241AA0, ee::s06::f_00241aa0__generated, 0x0024_1aa0),
        (15, oc943_fake_00241d40, OC943_PREV_00241D40, ee::s06::OVERRIDE_00241D40, ee::s06::f_00241d40__generated, 0x0024_1d40),
        (16, oc943_fake_00241e18, OC943_PREV_00241E18, ee::s06::OVERRIDE_00241E18, ee::s06::f_00241e18__generated, 0x0024_1e18),
        (17, oc943_fake_00270e68, OC943_PREV_00270E68, ee::s07::OVERRIDE_00270E68, ee::s07::f_00270e68__generated, 0x0027_0e68),
        (18, oc943_fake_002c2540, OC943_PREV_002C2540, ee::s08::OVERRIDE_002C2540, ee::s08::f_002c2540__generated, 0x002c_2540),
        (19, oc943_fake_002c26d0, OC943_PREV_002C26D0, ee::s08::OVERRIDE_002C26D0, ee::s08::f_002c26d0__generated, 0x002c_26d0),
        (20, oc943_fake_00317670, OC943_PREV_00317670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated, 0x0031_7670),
        (21, oc943_fake_00317e30, OC943_PREV_00317E30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated, 0x0031_7e30),
        (22, oc943_fake_00317e98, OC943_PREV_00317E98, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated, 0x0031_7e98),
        (23, oc943_fake_00397cc0, OC943_PREV_00397CC0, ee::s13::OVERRIDE_00397CC0, ee::s13::f_00397cc0__generated, 0x0039_7cc0),
        (24, oc943_fake_00398380, OC943_PREV_00398380, ee::s13::OVERRIDE_00398380, ee::s13::f_00398380__generated, 0x0039_8380),
        (25, oc943_fake_0039c870, OC943_PREV_0039C870, ee::s13::OVERRIDE_0039C870, ee::s13::f_0039c870__generated, 0x0039_c870),
        (26, oc943_fake_003a0c50, OC943_PREV_003A0C50, ee::s13::OVERRIDE_003A0C50, ee::s13::f_003a0c50__generated, 0x003a_0c50),
        (27, oc943_fake_003a1000, OC943_PREV_003A1000, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated, 0x003a_1000),
        (28, oc943_fake_00144c60, OC943_PREV_00144C60, ee::s01::OVERRIDE_00144C60, ee::s01::f_00144c60__generated, 0x0014_4c60),
        (29, oc943_fake_001509c0, OC943_PREV_001509C0, ee::s01::OVERRIDE_001509C0, ee::s01::f_001509c0__generated, 0x0015_09c0),
        (30, oc943_fake_00153390, OC943_PREV_00153390, ee::s01::OVERRIDE_00153390, ee::s01::f_00153390__generated, 0x0015_3390),
        (31, oc943_fake_00153688, OC943_PREV_00153688, ee::s01::OVERRIDE_00153688, ee::s01::f_00153688__generated, 0x0015_3688),
        (32, oc943_fake_00154368, OC943_PREV_00154368, ee::s01::OVERRIDE_00154368, ee::s01::f_00154368__generated, 0x0015_4368),
        (33, oc943_fake_001544d0, OC943_PREV_001544D0, ee::s01::OVERRIDE_001544D0, ee::s01::f_001544d0__generated, 0x0015_44d0),
        (34, oc943_fake_00158960, OC943_PREV_00158960, ee::s01::OVERRIDE_00158960, ee::s01::f_00158960__generated, 0x0015_8960),
        (35, oc943_fake_00198af0, OC943_PREV_00198AF0, ee::s03::OVERRIDE_00198AF0, ee::s03::f_00198af0__generated, 0x0019_8af0),
        (36, oc943_fake_002c27c0, OC943_PREV_002C27C0, ee::s08::OVERRIDE_002C27C0, ee::s08::f_002c27c0__generated, 0x002c_27c0),
        (37, oc943_fake_003a0e90, OC943_PREV_003A0E90, ee::s13::OVERRIDE_003A0E90, ee::s13::f_003a0e90__generated, 0x003a_0e90),
        (38, oc943_fake_00413af8, OC943_PREV_00413AF8, ee::s15::OVERRIDE_00413AF8, ee::s15::f_00413af8__generated, 0x0041_3af8),
        (39, oc943_fake_00417828, OC943_PREV_00417828, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated, 0x0041_7828),
        (40, oc943_fake_001589b0, OC943_PREV_001589B0, ee::s01::OVERRIDE_001589B0, ee::s01::f_001589b0__generated, 0x0015_89b0),
        (41, oc943_fake_00158a50, OC943_PREV_00158A50, ee::s01::OVERRIDE_00158A50, ee::s01::f_00158a50__generated, 0x0015_8a50),
        (42, oc943_fake_00158910, OC943_PREV_00158910, ee::s01::OVERRIDE_00158910, ee::s01::f_00158910__generated, 0x0015_8910),
        (43, oc943_fake_00158af0, OC943_PREV_00158AF0, ee::s01::OVERRIDE_00158AF0, ee::s01::f_00158af0__generated, 0x0015_8af0),
    );

    /// Gate open, the widgets' vtable (`+0x40`, `+0x48` and `+0x120` slots are fake calls with
    /// a this-adjust of 0, 0x10 or 0x20).
    pub(crate) fn oc943_open(c: &mut Cpu, seed: u32) {
        c.bus.write32(OC943_CTRL, OC943_MAGIC);
        for (k, off) in [0x40u32, 0x48, 0x120].into_iter().enumerate() {
            c.bus.write16(OC943_VT + off, 0x10 * (seed % 3) as u16);
            c.bus.write32(OC943_VT + off + 4, FAKE + 0x10 * k as u32);
        }
    }

    /// A widget at `at` with the shared vtable.
    pub(crate) fn oc943_widget(c: &mut Cpu, at: u32) {
        c.bus.write32(at + 8, OC943_VT);
    }

    /// Hash table value of the string at `addr`.
    pub(crate) fn oc943_set_hash(c: &mut Cpu, addr: u32, h: u32) {
        c.bus.write32(OC943_HASH + (addr & 0xf_fffc), h);
    }

    /// `OnWidgetCreated(self, w)`: the widget's name hash picks the trophy image, the hidden
    /// button, the title text by peak, or one of the six challenge names / boxes (shown or
    /// hidden by the peak's entry count; entry 0 reads the peak name from the reward table).
    #[test]
    fn c_fe_state_trophy_room_on_widget_created_matches() {
        oc943_install_fakes();
        fakes::covered(
            ee::s04::f_001d43f0__generated,
            c_fe_state_trophy_room_on_widget_created,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1d43f0, 14);
                elf_image(c);
                oc943_open(c, seed);
                let this = DATA + 0x1000;
                let w = DATA + 0x3000;
                oc943_widget(c, w);
                // Strings of the loop tables (the tables are in the image: rewrite
                // them to known pointers) and their hashes.
                for i in 0..6u32 {
                    c.bus.write32(0x0044_1600 + 4 * i, 0x004a_3000 + 0x10 * i);
                    c.bus.write32(0x0044_1618 + 4 * i, 0x004a_3100 + 0x10 * i);
                    oc943_set_hash(c, 0x004a_3000 + 0x10 * i, 0x4000 + i);
                    oc943_set_hash(c, 0x004a_3100 + 0x10 * i, 0x5000 + i);
                }
                oc943_set_hash(c, 0x004a_1fe8, 0x1111);
                oc943_set_hash(c, 0x004a_1ff0, 0x2222);
                oc943_set_hash(c, 0x0046_6e60, 0x3333);
                let kind = seed % 20;
                let h = match kind {
                    0 => 0x1111,
                    1 => 0x2222,
                    2..=4 => 0x3333,
                    5..=10 => 0x4000 + (kind - 5),
                    11..=16 => 0x5000 + (kind - 11),
                    _ => 0x7777,
                };
                c.bus.write32(w + 0x38, h);
                c.bus.write32(this + 0x54, (seed / 7) % 3);
                c.bus.write32(this + 0x58, (seed / 20) % 5);
                c.bus.write32(this + 0x9c, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(w);
                c.pc = 0x001d_43f0;
            },
        );
    }

    /// `WriteSaveData()`: settings write (mode 2), replay write (mode 1: data size, file name,
    /// product code, formatted title) or profile write (other modes); then the "saving"
    /// popup unless a status popup is up or autosave is on, freeing the message buffer when
    /// it was allocated.
    #[test]
    fn mem_card_ui_write_save_data_matches() {
        oc943_install_fakes();
        fakes::covered(
            ee::s04::f_001d59a0__generated,
            mem_card_ui_write_save_data,
            160,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1d59a0, 24);
                oc943_open(c, seed);
                let inst = DATA + 0x1000;
                let app = DATA + 0x4000;
                let world = DATA + 0x5000;
                c.bus.write32(GAME_GP.wrapping_sub(0x10c8), inst);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                fill(c, &mut r, world + 0x80, 8);
                c.bus.write32(world + 0x84, DATA + 0x6000);
                fill(c, &mut r, DATA + 0x6000 + 0x20, 4);
                c.bus
                    .write32(inst + 0x1bc, [2, 1, 0, 3][(seed % 4) as usize]);
                c.bus.write32(inst + 0x1d4, r.next_u32());
                c.bus.write32(inst + 0x1cc, r.next_u32());
                c.bus.write32(inst + 0x208, (seed / 4) % 2);
                c.bus.write32(inst + 0x210, (seed / 8) % 2);
                oc943_widget(c, inst);
                c.bus.write32(app + 0xf8, r.next_u32());
                oc943_force(c, OC943_GET_APP, app);
                oc943_force(
                    c,
                    OC943_NEW,
                    if (seed / 16) % 2 == 0 {
                        0
                    } else {
                        DATA + 0x7000
                    },
                );
                c.pc = 0x001d_59a0;
            },
        );
    }

    /// The gate word of this module's fakes (in the machine's own RAM), its
    /// magic, and the forced results (one word per fake call: 0 keeps the
    /// fake's own value, otherwise the result is `word - 1`).
    pub(crate) const OC945_GATE: u32 = DATA + 0x1f_f000;

    pub(crate) const OC945_MAGIC: u32 = 0x0945_0a11;

    pub(crate) const OC945_RESULTS: u32 = OC945_GATE + 4;

    pub(crate) const OC945_CALLS: u32 = 16;

    /// Gated fake: logs the call like `fakes::fake`, then returns the forced
    /// result of this call index; with the gate off, runs the body it replaced.
    pub(crate) fn oc945_gated(c: &mut Cpu, target: u32, prev: &AtomicUsize, generated: GuestFn) {
        if c.bus.read32(OC945_GATE) != OC945_MAGIC {
            return fakes::fall_back(c, prev, generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        let call = c.bus.read32(fakes::LOG_COUNT) - 1;
        if call < OC945_CALLS && c.pc == ra {
            let word = c.bus.read32(OC945_RESULTS + 4 * call);
            if word != 0 {
                c.g[V0][0] = (word - 1) as u64;
            }
        }
    }

    /// Fakes for every callee of this module's replacements.
    macro_rules! oc945_fakes {
        ($( $name:ident => $target:expr, $slot:path, $generated:path; )*) => {
            $(
                pub(crate) fn $name(c: &mut Cpu) {
                    oc945_gated(c, $target, fakes::prev_cell($name), $generated)
                }
            )*

            /// Hooks the fakes into the override slots of their callees (once per process).
            pub(crate) fn oc945_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc945_fakes! {
        oc945_fake_14dc80 => 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc945_fake_14dd58 => 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc945_fake_157bf0 => 0x0015_7bf0, ee::s01::OVERRIDE_00157BF0, ee::s01::f_00157bf0__generated;
        oc945_fake_147488 => 0x0014_7488, ee::s01::OVERRIDE_00147488, ee::s01::f_00147488__generated;
        oc945_fake_156a90 => 0x0015_6a90, ee::s01::OVERRIDE_00156A90, ee::s01::f_00156a90__generated;
        oc945_fake_156ae0 => 0x0015_6ae0, ee::s01::OVERRIDE_00156AE0, ee::s01::f_00156ae0__generated;
        oc945_fake_39f400 => 0x0039_f400, ee::s13::OVERRIDE_0039F400, ee::s13::f_0039f400__generated;
        oc945_fake_3a1000 => 0x003a_1000, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated;
        oc945_fake_39e2a0 => 0x0039_e2a0, ee::s13::OVERRIDE_0039E2A0, ee::s13::f_0039e2a0__generated;
        oc945_fake_39e4c0 => 0x0039_e4c0, ee::s13::OVERRIDE_0039E4C0, ee::s13::f_0039e4c0__generated;
        oc945_fake_317670 => 0x0031_7670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated;
        oc945_fake_19da10 => 0x0019_da10, ee::s03::OVERRIDE_0019DA10, ee::s03::f_0019da10__generated;
        oc945_fake_19dc20 => 0x0019_dc20, ee::s03::OVERRIDE_0019DC20, ee::s03::f_0019dc20__generated;
        oc945_fake_19e238 => 0x0019_e238, ee::s03::OVERRIDE_0019E238, ee::s03::f_0019e238__generated;
        oc945_fake_19e2b0 => 0x0019_e2b0, ee::s03::OVERRIDE_0019E2B0, ee::s03::f_0019e2b0__generated;
        oc945_fake_1a1cd0 => 0x001a_1cd0, ee::s03::OVERRIDE_001A1CD0, ee::s03::f_001a1cd0__generated;
        oc945_fake_1d3ec8 => 0x001d_3ec8, ee::s04::OVERRIDE_001D3EC8, ee::s04::f_001d3ec8__generated;
        oc945_fake_1d3f80 => 0x001d_3f80, ee::s04::OVERRIDE_001D3F80, ee::s04::f_001d3f80__generated;
        oc945_fake_1d47a0 => 0x001d_47a0, ee::s04::OVERRIDE_001D47A0, ee::s04::f_001d47a0__generated;
        oc945_fake_1d4918 => 0x001d_4918, ee::s04::OVERRIDE_001D4918, ee::s04::f_001d4918__generated;
        oc945_fake_1d4f90 => 0x001d_4f90, ee::s04::OVERRIDE_001D4F90, ee::s04::f_001d4f90__generated;
    }

    /// The machine for one seed: scrambled registers, the gate set, no forced
    /// results (every fake returns its own value).
    pub(crate) fn oc945_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        oc945_install_fakes();
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(OC945_GATE, OC945_MAGIC);
        for k in 0..OC945_CALLS {
            c.bus.write32(OC945_RESULTS + 4 * k, 0);
        }
        r
    }

    /// Forces the result of the `k`-th fake call to `value`.
    pub(crate) fn oc945_force(c: &mut Cpu, k: u32, value: u32) {
        c.bus.write32(OC945_RESULTS + 4 * k, value.wrapping_add(1));
    }

    /// Forces the results of a few random calls to zero.
    pub(crate) fn oc945_zeros(c: &mut Cpu, r: &mut Rng) {
        for k in 0..OC945_CALLS {
            if r.next_u32() % 4 == 0 {
                oc945_force(c, k, 0);
            }
        }
    }

    #[test]
    fn cfe_state_trophy_room_request_trophy_images_matches() {
        check(
            ee::s04::f_001d4918__generated,
            cfe_state_trophy_room_request_trophy_images,
            300,
            &|c, seed| {
                let mut r = oc945_machine(c, seed, 0x4918);
                let obj = DATA + 0xb_3000;
                let world = DATA + 0xb_4000;
                let rec = DATA + 0xb_5000;
                c.g[A0][0] = sx(obj);
                c.pc = 0x001d_4918;
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(world + 0x7c, (seed % 4) * 0x10);
                c.bus.write32(obj + 0x54, r.next_u32());
                c.bus.write32(obj + 0x58, r.next_u32() % 6);
                c.bus.write32(obj + 0x50, r.next_u32());
                c.bus
                    .write32(rec + 4, if seed % 3 == 0 { 0 } else { DATA + 0xb_6000 });
                // The record pointer comes back from the table lookups (not
                // zeroed: those results are dereferenced).
                oc945_force(c, 2, rec);
                for k in (4..16).step_by(2) {
                    oc945_force(c, k, rec);
                }
            },
        );
    }

    /// Gate of the callee fakes: they answer only while this word holds
    /// `OC946_MAGIC` in the machine's RAM (otherwise the generated body runs).
    pub(crate) const OC946_CTRL: u32 = DATA + 0x0060_0000;

    pub(crate) const OC946_MAGIC: u32 = 0x0946_c0de;

    /// Forced results of the fakes that must return a chosen value (word `k`
    /// at `OC946_MBX + 4k`: 0 getDataSize, 1 getSaveData, 2 USTR_length).
    pub(crate) const OC946_MBX: u32 = DATA + 0x0060_1000;

    /// Fixture objects (self, LobbyMan, SSXApp, the card, the buffers), each
    /// within 0x4000 of this base.
    pub(crate) const OC946_OBJ: u32 = DATA + 0x0060_2000;

    /// Scrambled machine with the callee gate open.
    pub(crate) fn oc946_setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 3);
        c.bus.write32(OC946_CTRL, OC946_MAGIC);
        r
    }

    /// A callee fake: logs the call (`fake_call`) and returns the generated
    /// body when the gate is closed. `$mbx` names a forced-result word.
    macro_rules! oc946_fake {
        ($name:ident, $target:expr, $gen:path) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC946_CTRL) != OC946_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                fakes::fake_call(c, $target);
            }
        };
        ($name:ident, $target:expr, $gen:path, mbx $slot:expr) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC946_CTRL) != OC946_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                fakes::fake_call(c, $target);
                c.g[V0][0] = c.bus.read32(OC946_MBX + 4 * $slot) as u64;
            }
        };
    }

    oc946_fake!(
        oc946_fake_25c610,
        0x0025_c610,
        ee::s06::f_0025c610__generated
    );

    oc946_fake!(
        oc946_fake_25cd50,
        0x0025_cd50,
        ee::s06::f_0025cd50__generated
    );

    oc946_fake!(
        oc946_fake_25fd50,
        0x0025_fd50,
        ee::s06::f_0025fd50__generated
    );

    oc946_fake!(
        oc946_fake_1a8a40,
        0x001a_8a40,
        ee::s03::f_001a8a40__generated
    );

    oc946_fake!(
        oc946_fake_1bfbb8,
        0x001b_fbb8,
        ee::s03::f_001bfbb8__generated
    );

    oc946_fake!(
        oc946_fake_1bf228,
        0x001b_f228,
        ee::s03::f_001bf228__generated
    );

    oc946_fake!(
        oc946_fake_317d70,
        0x0031_7d70,
        ee::s10::f_00317d70__generated
    );

    oc946_fake!(
        oc946_fake_14dd58,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated
    );

    oc946_fake!(
        oc946_fake_227f80,
        0x0022_7f80,
        ee::s05::f_00227f80__generated
    );

    oc946_fake!(
        oc946_fake_14dc80,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated
    );

    oc946_fake!(
        oc946_fake_14e048,
        0x0014_e048,
        ee::s01::f_0014e048__generated,
        mbx 0
    );

    oc946_fake!(
        oc946_fake_152728,
        0x0015_2728,
        ee::s01::f_00152728__generated
    );

    oc946_fake!(
        oc946_fake_14e0c0,
        0x0014_e0c0,
        ee::s01::f_0014e0c0__generated
    );

    oc946_fake!(
        oc946_fake_241200,
        0x0024_1200,
        ee::s06::f_00241200__generated
    );

    oc946_fake!(
        oc946_fake_2710a8,
        0x0027_10a8,
        ee::s07::f_002710a8__generated,
        mbx 1
    );

    oc946_fake!(
        oc946_fake_241138,
        0x0024_1138,
        ee::s06::f_00241138__generated
    );

    oc946_fake!(oc946_fake_3dbca0, 0x003d_bca0, ee::s14::f_003dbca0__generated, mbx 2);

    oc946_fake!(
        oc946_fake_317e30,
        0x0031_7e30,
        ee::s10::f_00317e30__generated
    );

    oc946_fake!(
        oc946_fake_2c2688,
        0x002c_2688,
        ee::s08::f_002c2688__generated
    );

    oc946_fake!(
        oc946_fake_3a0d00,
        0x003a_0d00,
        ee::s13::f_003a0d00__generated
    );

    oc946_fake!(
        oc946_fake_317e98,
        0x0031_7e98,
        ee::s10::f_00317e98__generated
    );

    oc946_fake!(
        oc946_fake_2caa58,
        0x002c_aa58,
        ee::s09::f_002caa58__generated
    );

    oc946_fake!(
        oc946_fake_2ce418,
        0x002c_e418,
        ee::s09::f_002ce418__generated
    );

    oc946_fake!(
        oc946_fake_2ccf98,
        0x002c_cf98,
        ee::s09::f_002ccf98__generated
    );

    oc946_fake!(
        oc946_fake_2ccdf0,
        0x002c_cdf0,
        ee::s09::f_002ccdf0__generated
    );

    oc946_fake!(
        oc946_fake_2cbcc8,
        0x002c_bcc8,
        ee::s09::f_002cbcc8__generated
    );

    oc946_fake!(
        oc946_fake_416958,
        0x0041_6958,
        ee::s15::f_00416958__generated
    );

    /// Hooks every callee fake once per process.
    pub(crate) fn oc946_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025C610),
            oc946_fake_25c610,
            fakes::prev_cell(oc946_fake_25c610),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025CD50),
            oc946_fake_25cd50,
            fakes::prev_cell(oc946_fake_25cd50),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FD50),
            oc946_fake_25fd50,
            fakes::prev_cell(oc946_fake_25fd50),
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A8A40),
            oc946_fake_1a8a40,
            fakes::prev_cell(oc946_fake_1a8a40),
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001BFBB8),
            oc946_fake_1bfbb8,
            fakes::prev_cell(oc946_fake_1bfbb8),
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001BF228),
            oc946_fake_1bf228,
            fakes::prev_cell(oc946_fake_1bf228),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc946_fake_317d70,
            fakes::prev_cell(oc946_fake_317d70),
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc946_fake_14dd58,
            fakes::prev_cell(oc946_fake_14dd58),
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00227F80),
            oc946_fake_227f80,
            fakes::prev_cell(oc946_fake_227f80),
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc946_fake_14dc80,
            fakes::prev_cell(oc946_fake_14dc80),
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014E048),
            oc946_fake_14e048,
            fakes::prev_cell(oc946_fake_14e048),
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00152728),
            oc946_fake_152728,
            fakes::prev_cell(oc946_fake_152728),
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014E0C0),
            oc946_fake_14e0c0,
            fakes::prev_cell(oc946_fake_14e0c0),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241200),
            oc946_fake_241200,
            fakes::prev_cell(oc946_fake_241200),
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002710A8),
            oc946_fake_2710a8,
            fakes::prev_cell(oc946_fake_2710a8),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241138),
            oc946_fake_241138,
            fakes::prev_cell(oc946_fake_241138),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DBCA0),
            oc946_fake_3dbca0,
            fakes::prev_cell(oc946_fake_3dbca0),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc946_fake_317e30,
            fakes::prev_cell(oc946_fake_317e30),
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2688),
            oc946_fake_2c2688,
            fakes::prev_cell(oc946_fake_2c2688),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0D00),
            oc946_fake_3a0d00,
            fakes::prev_cell(oc946_fake_3a0d00),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc946_fake_317e98,
            fakes::prev_cell(oc946_fake_317e98),
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CAA58),
            oc946_fake_2caa58,
            fakes::prev_cell(oc946_fake_2caa58),
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CE418),
            oc946_fake_2ce418,
            fakes::prev_cell(oc946_fake_2ce418),
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CCF98),
            oc946_fake_2ccf98,
            fakes::prev_cell(oc946_fake_2ccf98),
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CCDF0),
            oc946_fake_2ccdf0,
            fakes::prev_cell(oc946_fake_2ccdf0),
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CBCC8),
            oc946_fake_2cbcc8,
            fakes::prev_cell(oc946_fake_2cbcc8),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416958),
            oc946_fake_416958,
            fakes::prev_cell(oc946_fake_416958),
        );
    }

    #[test]
    fn mem_card_ui_write_replay_save_block_matches() {
        oc946_install_fakes();
        check(
            ee::s04::f_001d5d78__generated,
            mem_card_ui_write_replay_save_block,
            200,
            &|c, seed| {
                let mut r = oc946_setup(c, seed, 0x5d78);
                c.g[A0][0] = r.next_u32() as u64;
                let card_slot = oc946_gp(c, 0x10c8);
                let ssx_slot = oc946_gp(c, 0x848);
                let card = OC946_OBJ + 0x3000;
                c.bus.write32(card_slot, card);
                c.bus.write32(ssx_slot, OC946_OBJ + 0x800);
                c.bus
                    .write32(card + 0x1bc, if seed % 4 == 0 { 2 } else { 1 });
                c.bus.write32(OC946_OBJ + 0x800 + 0x84, OC946_OBJ + 0x3800);
                c.bus.write32(OC946_OBJ + 0x3800 + 0x28, OC946_OBJ + 0x3c00);
                c.bus
                    .write32(OC946_MBX + 4, if seed % 3 == 0 { 0 } else { 1 });
            },
        );
    }

    // -----------------------------------------------------------------------
    // Kept tests for main's three save-flow drivers (`_r2`): the branch's
    // path-pin and unwind tests, pointed at main's bodies (all pass, so
    // main's ports match generated on these fixtures).

    use crate::game::fe::fememcardcallbacks::tests::memcardui_install_fakes as probe_install_fakes;

    use crate::game::fe::fememcardcallbacks::tests::memcardui_write_save_data_setup as probe_write_setup;

    #[test]
    fn mem_card_ui_write_save_data_r2_matches() {
        check_paths(
            ee::s04::f_001d59a0__generated,
            mem_card_ui_write_save_data,
            64,
            &[
                43, 45, 47, 49, 51, 53, 91, 103, 104, 114, 127, 129, 135, 145, 147, 151, 153, 156,
                157, 163, 165, 181, 195, 196, 206, 211, 225,
            ],
            &|c, seed| {
                probe_install_fakes();
                probe_write_setup(c, seed, u32::MAX);
            },
        );
    }

    #[test]
    fn mem_card_ui_write_save_data_r2_unwind_matches() {
        probe_install_fakes();
        crate::difftest::fakes::covered(
            ee::s04::f_001d59a0__generated,
            mem_card_ui_write_save_data,
            64,
            &|c, seed| probe_write_setup(c, seed, 0),
        );
        // Both sides return early with the frame still open: seed 0 (mode 2)
        // and seed 7 (profile arm) both unwind at the first fake call.
        for seed in [0u32, 7] {
            let mut a = crate::difftest::fresh();
            let mut b = crate::difftest::fresh();
            probe_write_setup(&mut a, seed, 0);
            probe_write_setup(&mut b, seed, 0);
            ee::s04::f_001d59a0__generated(&mut a);
            mem_card_ui_write_save_data(&mut b);
            for (side, c) in [("generated", &a), ("hand", &b)] {
                assert_eq!(c.pc, 0xdead_0000, "{side} seed {seed}");
                assert_eq!(
                    c.g[SP][0],
                    (crate::difftest::SP - 0x7a0) as u64,
                    "{side} seed {seed}"
                );
            }
        }
    }

    #[test]
    fn mem_card_ui_write_replay_save_block_r2_matches() {
        use crate::game::fe::fememcardcallbacks::tests::memcardui_fe_world as probe_fe_world;
        use crate::game::fe::fememcardcallbacks::tests::MEMCARDUI_APP as PROBE_APP;
        use crate::game::fe::fememcardcallbacks::tests::MEMCARDUI_FE as PROBE_FE;
        use crate::game::fe::fememcardcallbacks::tests::MEMCARDUI_GATE as PROBE_GATE;
        use crate::game::fe::fememcardcallbacks::tests::MEMCARDUI_MAGIC as PROBE_MAGIC;
        use crate::game::fe::fememcardcallbacks::tests::MEMCARDUI_WORLD as PROBE_WORLD;
        use crate::game::fe::fememcardcallbacks::tests::MEMCARD_UI_SAVE_OP as PROBE_SAVE_OP;
        use crate::game::fe::fememcardcallbacks::tests::R_MC_MANAGER_GET as PROBE_MGR;
        use crate::game::fe::fememcardcallbacks::tests::R_REPLAY_WRITE_SAVE_BLOCK as PROBE_BLOCK;
        check_paths(
            ee::s04::f_001d5d78__generated,
            mem_card_ui_write_replay_save_block,
            24,
            &[13, 32, 39, 40, 41, 42],
            &|c, seed| {
                probe_install_fakes();
                let mut r = machine(c, seed, 0x1d5d_78, 0);
                let mode = [1u64, 0, 2][seed as usize % 3];
                probe_fe_world(c, &mut r, PROBE_FE, PROBE_WORLD);
                c.bus.write32(PROBE_FE + PROBE_SAVE_OP, mode as u32);
                c.bus.write32(PROBE_GATE, PROBE_MAGIC);
                c.bus.write32(PROBE_MGR, PROBE_APP);
                c.bus
                    .write32(PROBE_BLOCK, if seed / 4 % 2 == 0 { 0 } else { 0x77 });
            },
        );
    }

    use crate::difftest::check_lohi;

    pub(crate) use crate::game::be::belibrary::tests::OC1528_BASE;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc1528_machine;
    pub(crate) use crate::game::fe::ovstatehud::tests::oc1529_delta;
    pub(crate) use crate::game::fe::ovstatehud::tests::oc1529_machine;
    pub(crate) use crate::game::fe::ovstatehud::tests::oc1529_paths;

    pub(crate) use crate::game::fe::ovstatehud::tests::OC1529_LOC;
    pub(crate) use crate::game::fe::ovstatehud::tests::OC1529_LOCRES;

    // ---- cFEStateTrophyRoom_SetEventName ---------------------------------

    /// `cFEStateTrophyRoom_SetEventName`: text calls are gated fakes; the
    /// medals table (`0x45aad8`) is filled with random types 0..13 so every
    /// type arm runs, `peak` 0..3, `kind` 0..3 and `idx` 0..4; the world's
    /// BE interface vtable (`gp-0x848` -> `+0x8c` -> `+4`) calls the miss hook.
    #[test]
    fn cfe_state_trophy_room_set_event_name_matches() {
        fakes::check_reaching(
            ee::s04::f_001ce758__generated,
            cfe_state_trophy_room_set_event_name,
            500,
            &[0x001c_e884, 0x001c_e894, 0x001c_e9b4, 0x001c_e998],
            &|c, seed| {
                let mut r = oc1528_machine(c, seed, 0x1ce758, 12);
                for off in 0..0x90u32 {
                    let v = if off % 2 == 0 {
                        r.next_u32() % 14
                    } else {
                        r.next_u32() % 0x20
                    };
                    c.bus.write8(0x0045_aad8 + off, v as u8);
                }
                let world = OC1528_BASE;
                let iface = OC1528_BASE + 0x100;
                let vt = OC1528_BASE + 0x200;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x8c, iface);
                c.bus.write32(iface + 4, vt);
                c.bus.write16(vt + 0x20, (r.next_u32() & 0x1c) as u16);
                c.bus.write32(vt + 0x24, fakes::FAKE);
                c.pc = 0x001c_e758;
                c.g[A0][0] = sx(OC1528_BASE + 0x400);
                c.g[A1][0] = (seed % 4) as u64;
                c.g[A2][0] = ((seed / 4) % 4) as u64;
                c.g[A3][0] = ((seed / 16) % 5) as u64;
            },
        );
    }

    /// Trophy-room stat text: kinds 0..5 (best time, best score, collect or
    /// mission counts by idx, money earned, unknown), a localised string that
    /// is empty or not, units from random peaks.
    pub(crate) fn trophy_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1529_machine(c, seed, 0x001c_e9e0, 8);
        let (w, m, v) = (DATA + 0x1000, DATA + 0x1100, DATA + 0x1200);
        fill(c, &mut r, w, 0x40);
        fill(c, &mut r, m, 0x40);
        fill(c, &mut r, v, 0x40);
        c.bus.write32(GAME_GP - 0x848, w);
        c.bus.write32(w + 0x8c, m);
        c.bus.write32(m + 4, v);
        let delta = oc1529_delta(&mut r);
        c.bus.write16(v + 0x20, delta);
        c.bus.write32(v + 0x24, OC1529_LOC);
        c.bus
            .write32(OC1529_LOCRES, if seed % 5 == 0 { 0 } else { DATA + 0x3000 });
        let kind = seed % 6;
        c.g[A0][0] = sx(DATA + 0x2000);
        c.g[A1][0] = sx(r.next_u32() % 4);
        c.g[A2][0] = sx(r.next_u32() % 16);
        c.g[A3][0] = sx(r.next_u32() % 3);
        c.g[T0][0] = sx(kind);
        c.g[T1][0] = sx((seed / 6) % 3 * (1 + (seed / 18) % 2));
    }

    /// `cFEStateTrophyRoom_SetEventStatText`: every kind arm, the empty and
    /// non-empty localised string, calls unwinding at random points.
    #[test]
    fn cfe_state_trophy_room_set_event_stat_text_matches() {
        fakes::covered(
            ee::s04::f_001ce9e0__generated,
            cfe_state_trophy_room_set_event_stat_text,
            200,
            &trophy_setup,
        );
        check_lohi(
            ee::s04::f_001ce9e0__generated,
            cfe_state_trophy_room_set_event_stat_text,
            100,
            &trophy_setup,
        );
        let n = oc1529_paths(ee::s04::f_001ce9e0__generated, 200, &trophy_setup);
        assert!(n >= 8, "fixture reaches too few paths: {n}");
    }
}
