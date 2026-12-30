//! A rider's seven attributes, and how far each one is along the character's maximum.

use crate::abi::arg64;
use crate::guest_calls::{R, answer, call};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// BECharInt_GetAttrib3Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib3_factor_148d80(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00148d80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib3_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 3)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib3Factor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib3_factor_148e68(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00148e68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib3_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 3)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib5Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib5_factor_148f50(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00148f50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib5_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 5)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib5Factor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib5_factor_149038(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00149038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib5_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 5)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib6Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib6_factor_149120(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00149120;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib6_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 6)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib6Factor_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib6_factor_149208(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00149208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib6_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 6)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib1Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib1_factor(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001493d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib1_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 1)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib0Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib0_factor(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001494c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib0_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 0)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib4Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib4_factor(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001495a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib4_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 4)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BECharInt_GetAttrib2Factor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attrib2_factor(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00149690;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(attrib2_factor)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (player, value) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2) as i64);
        factor(c, player, value, 2)
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_8410, attrib0, "BECharInt_GetAttrib0"),
    (0x0014_84e0, attrib1, "BECharInt_GetAttrib1"),
    (0x0014_85b0, attrib2, "BECharInt_GetAttrib2"),
    (0x0014_8680, attrib3, "BECharInt_GetAttrib3"),
    (0x0014_8750, attrib4, "BECharInt_GetAttrib4"),
    (0x0014_8820, attrib5, "BECharInt_GetAttrib5"),
    (0x0014_88f0, attrib6, "BECharInt_GetAttrib6"),
    (0x0014_8d80, attrib3_factor, "BECharInt_GetAttrib3Factor"),
    (0x0014_8e68, attrib3_factor, "BECharInt_GetAttrib3Factor_2"),
    (0x0014_8f50, attrib5_factor, "BECharInt_GetAttrib5Factor"),
    (0x0014_9038, attrib5_factor, "BECharInt_GetAttrib5Factor_2"),
    (0x0014_9120, attrib6_factor, "BECharInt_GetAttrib6Factor"),
    (0x0014_9208, attrib6_factor, "BECharInt_GetAttrib6Factor_2"),
    (0x0014_92f0, attrib6_factor, "BECharInt_GetAttrib6Factor_3"),
    (0x0014_93d8, attrib1_factor, "BECharInt_GetAttrib1Factor"),
    (0x0014_94c0, attrib0_factor, "BECharInt_GetAttrib0Factor"),
    (0x0014_95a8, attrib4_factor, "BECharInt_GetAttrib4Factor"),
    (0x0014_9690, attrib2_factor, "BECharInt_GetAttrib2Factor"),
];

/// `BE_GetRiderProfile(player)`.
const GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
/// `BE_GetRiderCharacter(player)`.
const GET_RIDER_CHARACTER: u32 = 0x0014_a080;
/// `BENewPlayerInt_IsSharingCharRecord(player)`.
const IS_SHARING_CHAR_RECORD: u32 = 0x0014_77e8;

/// Signed attribute bytes: ten characters of seven attributes for each profile.
const ATTRIBUTES: u32 = 0x0053_5538;
const ATTRIBUTES_PER_CHARACTER: u32 = 7;
const PROFILE_SIZE: u32 = 70;
/// The maxima, signed bytes inside the character records.
const MAXIMA: u32 = 0x0053_08d8 + 8;
const CHARACTER_RECORD_SIZE: u32 = 15;

fn load_attribute(c: &mut Cpu, profile: u64, character: u64, index: u32) -> u64 {
    let record = (profile as u32)
        .wrapping_mul(PROFILE_SIZE)
        .wrapping_add((character as u32).wrapping_mul(ATTRIBUTES_PER_CHARACTER));
    c.lb(ATTRIBUTES.wrapping_add(record).wrapping_add(index))
}

fn be_char_int_get_attrib(c: &mut Cpu, player: u64, index: u32) -> R<u64> {
    let profile = call(c, GET_RIDER_PROFILE, &[(A0, player)])?;
    let character = call(c, GET_RIDER_CHARACTER, &[(A0, player)])?;
    Ok(load_attribute(c, profile, character, index))
}

/// `value / maximum` for one attribute, or a half when two players share the character's record.
/// A `value` of zero or less stands for a fifth of the rider's own attribute. Also returns `v0`,
/// which holds the maximum or the nonzero sharing answer.
fn be_char_int_get_attrib_factor(
    c: &mut Cpu,
    player: u64,
    value: i64,
    index: u32,
) -> R<(u64, FpuF32)> {
    const HALF: FpuF32 = FpuF32(0x3f00_0000);
    let profile = call(c, GET_RIDER_PROFILE, &[(A0, player)])?;
    let character = call(c, GET_RIDER_CHARACTER, &[(A0, player)])?;
    let sharing = call(c, IS_SHARING_CHAR_RECORD, &[(A0, player)])?;
    if sharing != 0 {
        return Ok((sharing, HALF));
    }
    let value = if value > 0 {
        value as i32
    } else {
        load_attribute(c, profile, character, index) as i32 / 5
    };
    let record = (character as u32).wrapping_mul(CHARACTER_RECORD_SIZE);
    let maximum = c.lb(MAXIMA.wrapping_add(record).wrapping_add(index));
    let factor = FpuF32::from_i32(value).div(FpuF32::from_i32(maximum as i32));
    Ok((maximum, factor))
}

fn attrib(c: &mut Cpu, index: u32) {
    let player = arg64(c, 1);
    answer(c, |c| be_char_int_get_attrib(c, player, index));
}

fn factor(c: &mut Cpu, player: u64, value: i64, index: u32) {
    answer(c, |c| {
        let (v0, factor) = be_char_int_get_attrib_factor(c, player, value, index)?;
        c.f[0] = factor.0;
        Ok(v0)
    });
}

macro_rules! entries {
    ($($name:ident $body:ident $index:literal;)*) => {
        $(fn $name(c: &mut Cpu) {
            $body(c, $index)
        })*
    };
}

macro_rules! factor_entries {
    ($($name:ident $index:literal;)*) => {
        $(fn $name(c: &mut Cpu) {
            let (player, value) = (arg64(c, 1), arg64(c, 2) as i64);
            factor(c, player, value, $index)
        })*
    };
}

entries! {
    attrib0 attrib 0;
    attrib1 attrib 1;
    attrib2 attrib 2;
    attrib3 attrib 3;
    attrib4 attrib 4;
    attrib5 attrib 5;
    attrib6 attrib 6;
}

factor_entries! {
    attrib0_factor 0;
    attrib1_factor 1;
    attrib2_factor 2;
    attrib3_factor 3;
    attrib4_factor 4;
    attrib5_factor 5;
    attrib6_factor 6;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, RA as CALLER};
    use crate::guest_calls::stack_token;

    /// The fakes run while this word holds `MAGIC`; the real bodies run otherwise.
    const GATE: u32 = DATA + 0x100;
    const MAGIC: u32 = 0x51e6_0148;
    const CALLS: u32 = DATA + 0x104;
    const EXPECTED: u32 = DATA + 0x108;
    /// The call that unwinds, or `NEVER`.
    const STOP_AT: u32 = DATA + 0x10c;
    const NEVER: u32 = u32::MAX;
    const TURN: u32 = DATA + 0x110;
    /// The profile, the character and the sharing answer.
    const ANSWERS: u32 = DATA + 0x120;
    const SEEN: u32 = DATA + 0x200;
    const RESULT: u32 = DATA + 0x300;
    const UNWOUND: u32 = 0xdead_0000;

    const LEVELS: [i8; 9] = [0, 4, 5, 9, 127, -1, -4, -5, -128];
    const PEAKS: [i8; 8] = [0, 1, 3, 7, 100, 127, -1, -128];

    /// Every attribute and maximum of the rider differs from its neighbours, and moves at each call.
    fn plant(c: &mut Cpu, turn: u32) {
        let profile = c.bus.read32(ANSWERS);
        let character = c.bus.read32(ANSWERS + 8);
        let levels = 0x0053_5538u32
            .wrapping_add(profile.wrapping_mul(70))
            .wrapping_add(character.wrapping_mul(7));
        let peaks = 0x0053_08e0u32.wrapping_add(character.wrapping_mul(15));
        for n in 0..7 {
            let level = LEVELS[(turn + n) as usize % 9];
            let peak = PEAKS[(turn / 9 + n) as usize % 8];
            c.bus.write8(levels.wrapping_add(n), level as u8);
            c.bus.write8(peaks.wrapping_add(n), peak as u8);
        }
    }

    fn callee(c: &mut Cpu, target: u32) {
        let k = c.bus.read32(CALLS);
        c.bus.write32(CALLS, k + 1);
        let seen = [
            target as u64,
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            stack_token(c.g[SP][0]),
        ];
        for (i, v) in seen.into_iter().enumerate() {
            c.bus.write64(SEEN + 0x40 * k + 8 * i as u32, v);
        }
        let turn = c.bus.read32(TURN);
        plant(c, turn + k + 1);
        c.g[V0][0] = c.bus.read64(ANSWERS + 8 * k);
        // No caller may count on an argument register after a call.
        c.g[A0][0] = 0x5a5a_5a5a_0bad_0000 | k as u64;
        c.pc = if k == c.bus.read32(STOP_AT) {
            UNWOUND | k
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $body:ident $address:literal;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                callee(c, $address)
            })*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s01::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_profile OVERRIDE_0014A0E0 f_0014a0e0__generated 0x0014_a0e0;
        fake_character OVERRIDE_0014A080 f_0014a080__generated 0x0014_a080;
        fake_sharing OVERRIDE_001477E8 f_001477e8__generated 0x0014_77e8;
    }

    fn journal(c: &mut Cpu) {
        let (calls, stop) = (c.bus.read32(CALLS), c.bus.read32(STOP_AT));
        let expected = c.bus.read32(EXPECTED);
        if stop < expected {
            assert_eq!((c.pc, calls), (UNWOUND | stop, stop + 1));
        } else {
            assert_eq!((c.pc, calls), (CALLER, expected));
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, stack_token(c.g[SP][0]));
        c.bus.write32(RESULT + 16, c.f[0]);
    }

    /// The replacement installed at `address`, so that its index is part of the test.
    fn installed(address: u32) -> GuestFn {
        let row = TYPED.iter().find(|row| row.0 == address);
        row.expect("an entry of this module").1
    }

    /// Every value with every attribute level and with every maximum (zero included), then the
    /// sharing answers, then each call unwinding.
    fn check(typed: GuestFn, entry: u32, calls: u32) {
        const VALUES: [u64; 8] = [
            0,
            1,
            u64::MAX,
            40,
            0x1_0000_0000,
            0x1_8000_0000,
            0xffff_ffff_0000_0005,
            0x7fff_ffff,
        ];
        const RECORDS: [u64; 5] = [0, 1, 2, 9, u64::MAX];
        const SHARING: [u64; 4] = [1, 0x5a5a_5a5a_0000_0000, u64::MAX, 0x8000_0000];
        /// Values by levels by maxima.
        const NOT_SHARING: u32 = 8 * 9 * 2;
        let setup = |c: &mut Cpu, seed: u32, stop: u32| {
            let mut r = fakes::machine(c, seed, 0x4a77, 0);
            arm(c);
            c.pc = entry;
            c.bus.write32(STOP_AT, stop);
            c.bus.write32(EXPECTED, calls);
            c.bus.write32(TURN, seed);
            c.g[A2][0] = VALUES[seed as usize % 8];
            let mut answers = [
                RECORDS[seed as usize % 5],
                RECORDS[seed as usize / 5 % 5],
                0,
            ];
            if seed % 2 == 1 {
                for answer in &mut answers[..2] {
                    *answer = (r.next_u32() as u64) << 32 | *answer & 0xffff_ffff;
                }
            }
            if seed >= NOT_SHARING {
                answers[2] = SHARING[(seed - NOT_SHARING) as usize];
            }
            for (i, answer) in answers.into_iter().enumerate() {
                c.bus.write64(ANSWERS + 8 * i as u32, answer);
            }
            plant(c, seed);
        };
        let run = |seeds, stop| {
            fakes::boundary_mapped(
                typed,
                seeds,
                &|c, seed| setup(c, seed, stop),
                fakes::kernel_map,
                &[],
            );
        };
        run(NOT_SHARING + 4, NEVER);
        for stop in 0..calls {
            run(4, stop);
        }
    }

    macro_rules! boundaries {
        ($($name:ident $address:literal $old:ident $calls:literal;)*) => {
            $(#[test]
            fn $name() {
                check(
                    |c| {
                        installed($address)(c);
                        journal(c)
                    },
                    $address,
                    $calls,
                );
            })*
        };
    }

    boundaries! {
        be_char_int_get_attrib0_boundary 0x0014_8410 f_00148410__generated 2;
        be_char_int_get_attrib1_boundary 0x0014_84e0 f_001484e0__generated 2;
        be_char_int_get_attrib2_boundary 0x0014_85b0 f_001485b0__generated 2;
        be_char_int_get_attrib3_boundary 0x0014_8680 f_00148680__generated 2;
        be_char_int_get_attrib4_boundary 0x0014_8750 f_00148750__generated 2;
        be_char_int_get_attrib5_boundary 0x0014_8820 f_00148820__generated 2;
        be_char_int_get_attrib6_boundary 0x0014_88f0 f_001488f0__generated 2;
        be_char_int_get_attrib3_factor_boundary 0x0014_8d80 f_00148d80__generated 3;
        be_char_int_get_attrib3_factor_2_boundary 0x0014_8e68 f_00148e68__generated 3;
        be_char_int_get_attrib5_factor_boundary 0x0014_8f50 f_00148f50__generated 3;
        be_char_int_get_attrib5_factor_2_boundary 0x0014_9038 f_00149038__generated 3;
        be_char_int_get_attrib6_factor_boundary 0x0014_9120 f_00149120__generated 3;
        be_char_int_get_attrib6_factor_2_boundary 0x0014_9208 f_00149208__generated 3;
        be_char_int_get_attrib6_factor_3_boundary 0x0014_92f0 f_001492f0__generated 3;
        be_char_int_get_attrib1_factor_boundary 0x0014_93d8 f_001493d8__generated 3;
        be_char_int_get_attrib0_factor_boundary 0x0014_94c0 f_001494c0__generated 3;
        be_char_int_get_attrib4_factor_boundary 0x0014_95a8 f_001495a8__generated 3;
        be_char_int_get_attrib2_factor_boundary 0x0014_9690 f_00149690__generated 3;
    }
}
