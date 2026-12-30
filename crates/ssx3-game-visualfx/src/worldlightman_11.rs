//! `worldlightman_11` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-11`): the world-light manager destructor, the three
//! variadic debug-printf stubs, the four empty virtual effect leaves and the transition
//! manager's view-index getter from `src/visualfx/worldlightman.cpp`.
//!
//! `WorldLightMan_dtor` deletes the world-painter query at `this + 4` (when set) through the
//! virtual slot read from `query + 4`, purges the overlap lists and deletes the manager when
//! bit 0 of the whole 64-bit delete flag is set. The virtual target and the two still
//! register-level callees (`WorldLightMan_FreeOverlapLists`, `operator delete`) stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated body's.
//!
//! The debug-printf stubs spill their register/float varargs below `sp` and return their
//! whole 64-bit first argument; those saves are inside the stack window the boundary test
//! skips and are not reproduced. The four empty virtual methods leave `v0` and RAM untouched.
//! `cTransitionMan_Script_v09` returns the signed word at `this + 0x74`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! varargs save area below `sp`, volatile GPR/FPU leftovers, and stale argument lanes for
//! callees that ignore them. Kernel services: none.

use crate::abi::ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lighting::read_world_light_man;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `void WorldLightMan_FreeOverlapLists(WorldLightMan* self)` (0x002f_53b0).
const FREE_OVERLAP_LISTS: u32 = 0x002f_53b0;
/// `void operator delete(void* ptr)` (0x0031_7e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest fields and slot offsets. ------------------------------------------------------------

/// `WorldLightMan::m_pWPQuery` at `+4` (read through `read_world_light_man`; the fixture writes
/// it at this offset).
#[cfg(test)]
const WLM_WP_QUERY: u32 = 0x04;
/// The query object's v-table word at `+4`.
const WP_QUERY_VTABLE: u32 = 0x04;
/// The virtual slot `{ i16 delta; i16; u32 fn }` at `vt + 8` / `vt + 0xc`.
const QUERY_DTOR_SLOT: u32 = 0x08;
/// The virtual destructor call's second argument (`a1 = 3`).
const QUERY_DTOR_FLAGS: u64 = 0x3;
/// `cTransitionMan::mViewIndex` at `+0x74`.
const TRANSITION_VIEW_INDEX: u32 = 0x74;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- WorldLightMan_dtor (0x2f5230). ------------------------------------------------------------

/// `void WorldLightMan::~WorldLightMan(this, flags)` (0x2f5230): when `m_pWPQuery` is set,
/// call its virtual destructor with `a1 = 3` (signed slot delta applied to the query); then
/// call `WorldLightMan_FreeOverlapLists(this)`; then, when bit 0 of the whole 64-bit `flags`
/// is set, `operator delete(this)`. Leaves the delete callee's whole `v0`, or zero when the
/// delete flag is clear.
pub fn world_light_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    let query = read_world_light_man(c, this, |m| m.wp_query);
    if query != 0 {
        let vt = c.lw(query.wrapping_add(WP_QUERY_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(QUERY_DTOR_SLOT)) as u32;
        let target = c.lw(vt.wrapping_add(QUERY_DTOR_SLOT + 4)) as u32;
        let receiver = sx(query.wrapping_add(delta));
        call_full(c, target, [receiver, QUERY_DTOR_FLAGS, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, FREE_OVERLAP_LISTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if flags_full & 1 == 0 {
        return Ok(0);
    }
    call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- WorldLightMan_DebugPrintf (0x2f6b48). -----------------------------------------------------

/// `void* WorldLightMan_DebugPrintf(void* self, ...)` (0x2f6b48): variadic stub that returns
/// its whole 64-bit first argument unchanged.
pub fn world_light_man_debug_printf(this: u64) -> u64 {
    this
}

// --- VfxComponent_Update / Render / deferredRender (0x2f7c20, 0x2f7c28, 0x2f7c30). ------------

/// `void VfxComponent_Update(void*)` (0x2f7c20): empty base virtual method.
pub fn vfx_component_update_002f7c20() {}

/// `void VfxComponent_Render(void*)` (0x2f7c28): empty base virtual method.
pub fn vfx_component_render_002f7c28() {}

/// `void VfxComponent_v04(void*)` (0x2f7c30): empty base virtual method (`deferredRender`).
pub fn vfx_component_v04_002f7c30() {}

// --- cTransitionMan_Script_v09 (0x2f7ff0). -----------------------------------------------------

/// `int cTransitionMan_Script_v09(cTransitionMan* self)` (0x2f7ff0): returns the signed word at
/// `self + 0x74` (the manager's view index).
pub fn c_transition_man_script_v09_002f7ff0(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(TRANSITION_VIEW_INDEX)) as u32
}

// --- SnowFall_Save (0x2f8168). -----------------------------------------------------------------

/// `void SnowFall_Save(void*)` (0x2f8168): empty virtual method (`writeToReplayFrame`).
pub fn snow_fall_save_002f8168() {}

// --- AttachedEmitterFX_DebugPrintf (0x2f9000) and _2 (0x2fa600). ------------------------------

/// `void* AttachedEmitterFX_DebugPrintf(void* self, ...)` (0x2f9000): variadic stub that
/// returns its whole 64-bit first argument unchanged.
pub fn attached_emitter_fx_debug_printf(this: u64) -> u64 {
    this
}

/// `void* AttachedEmitterFX_DebugPrintf_2(void* self, ...)` (0x2fa600): variadic stub that
/// returns its whole 64-bit first argument unchanged.
pub fn attached_emitter_fx_debug_printf_2(this: u64) -> u64 {
    this
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_light_man_dtor(c: &mut Cpu) {
    adapt(c, e_world_light_man_dtor)
}

fn e_world_light_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_light_man_dtor(c, a.d(0), a.d(1))?))
}

fn a_world_light_man_debug_printf(c: &mut Cpu) {
    c.g[V0][0] = world_light_man_debug_printf(c.g[A0][0]);
    ret(c);
}

fn a_vfx_component_update_002f7c20(c: &mut Cpu) {
    vfx_component_update_002f7c20();
    ret(c);
}

fn a_vfx_component_render_002f7c28(c: &mut Cpu) {
    vfx_component_render_002f7c28();
    ret(c);
}

fn a_vfx_component_v04_002f7c30(c: &mut Cpu) {
    vfx_component_v04_002f7c30();
    ret(c);
}

fn a_c_transition_man_script_v09_002f7ff0(c: &mut Cpu) {
    adapt(c, e_c_transition_man_script_v09_002f7ff0)
}

fn e_c_transition_man_script_v09_002f7ff0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_transition_man_script_v09_002f7ff0(c, a.w(0))))
}

fn a_snow_fall_save_002f8168(c: &mut Cpu) {
    snow_fall_save_002f8168();
    ret(c);
}

fn a_attached_emitter_fx_debug_printf(c: &mut Cpu) {
    c.g[V0][0] = attached_emitter_fx_debug_printf(c.g[A0][0]);
    ret(c);
}

fn a_attached_emitter_fx_debug_printf_2(c: &mut Cpu) {
    c.g[V0][0] = attached_emitter_fx_debug_printf_2(c.g[A0][0]);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// WorldLightMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_light_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f5230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_light_man_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = world_light_man_dtor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002f_5230, a_world_light_man_dtor, "WorldLightMan_dtor"),
    (
        0x002f_6b48,
        a_world_light_man_debug_printf,
        "WorldLightMan_DebugPrintf",
    ),
    (
        0x002f_7c20,
        a_vfx_component_update_002f7c20,
        "VfxComponent_Update",
    ),
    (
        0x002f_7c28,
        a_vfx_component_render_002f7c28,
        "VfxComponent_Render",
    ),
    (
        0x002f_7c30,
        a_vfx_component_v04_002f7c30,
        "VfxComponent_v04",
    ),
    (
        0x002f_7ff0,
        a_c_transition_man_script_v09_002f7ff0,
        "cTransitionMan_Script_v09",
    ),
    (0x002f_8168, a_snow_fall_save_002f8168, "SnowFall_Save"),
    (
        0x002f_9000,
        a_attached_emitter_fx_debug_printf,
        "AttachedEmitterFX_DebugPrintf",
    ),
    (
        0x002f_a600,
        a_attached_emitter_fx_debug_printf_2,
        "AttachedEmitterFX_DebugPrintf_2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lighting::adopt_world_light_man;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_11`).
    const GATE: u32 = DATA + 0x3fd0;
    const MAGIC: u32 = 0x5e27_0035;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x3_ff00;
    /// The manager's block is `WLM .. WLM + 0x32a0`: the query and its v-table sit outside it,
    /// so adopting the manager does not take them over.
    const WLM: u32 = BASE + 0x100;
    const WLM_QUERY: u32 = BASE + 0x2_0000;
    const WLM_VT: u32 = BASE + 0x2_0100;
    const OBJ: u32 = BASE + 0x1000;

    const ENTRY_DTOR: u32 = 0x002f_5230;
    const ENTRY_DEBUG_PRINTF: u32 = 0x002f_6b48;
    const ENTRY_UPDATE: u32 = 0x002f_7c20;
    const ENTRY_RENDER: u32 = 0x002f_7c28;
    const ENTRY_DEFERRED: u32 = 0x002f_7c30;
    const ENTRY_VIEW_INDEX: u32 = 0x002f_7ff0;
    const ENTRY_SNOW_SAVE: u32 = 0x002f_8168;
    const ENTRY_EMITTER_DEBUG: u32 = 0x002f_9000;
    const ENTRY_EMITTER_DEBUG_2: u32 = 0x002f_a600;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    macro_rules! gated_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_002f53b0, 0x002f_53b0, ssx3_ee::s09::OVERRIDE_002F53B0, ssx3_game_base::difftest::fakes::deleted_body;
        fake_00317e50, 0x0031_7e50, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body;
    }

    macro_rules! pair_v0 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- WorldLightMan_dtor (0x2f5230). --------------------------------------------------------
    // Branches reached over 64 seeds: query null/present (seed % 4), delete flag bit 0
    // clear/set (seed % 2) crossed with both query branches; signed virtual-slot deltas 0,
    // +4, -4, 0x7ffc, i16::MIN and random aligned; virtual targets FAKE and FAKE+0x10; whole
    // 64-bit `this` and `flags` with zero/noncanonical upper words. All branches reached.
    // Half of the seeds adopt the manager before the typed side runs.

    fn new_world_light_man_dtor(c: &mut Cpu) {
        a_world_light_man_dtor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn dtor_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_DTOR);
        fill(c, &mut r, WLM, 0x40 / 4);
        fill(c, &mut r, WLM_QUERY, 0x20 / 4);
        fill(c, &mut r, WLM_VT, 0x20 / 4);
        let owner_null = seed % 4 < 2;
        let deleting = seed % 2 == 1;
        c.bus
            .write32(WLM + WLM_WP_QUERY, if owner_null { 0 } else { WLM_QUERY });
        c.bus.write32(WLM_QUERY + WP_QUERY_VTABLE, WLM_VT);
        let delta: i16 = match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        };
        c.bus.write16(WLM_VT + QUERY_DTOR_SLOT, delta as u16);
        let target = if seed % 3 == 0 {
            fakes::FAKE
        } else {
            fakes::FAKE + 0x10
        };
        c.bus.write32(WLM_VT + QUERY_DTOR_SLOT + 4, target);
        if r.next_u32() % 2 == 0 {
            adopt_world_light_man(c, WLM);
        }
        let flags = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xdead_beef_0000_0000,
            5 => 0xdead_beef_0000_0001,
            6 => 0xffff_ffff_ffff_fffe,
            _ => high_bits(&mut r, seed) | deleting as u64,
        };
        c.g[A0][0] = ptr_hi(WLM, high_bits(&mut r, seed));
        c.g[A1][0] = flags;
    }

    #[test]
    fn world_light_man_dtor_boundary() {
        fakes::boundary_mapped(
            new_world_light_man_dtor,
            64,
            &|c, seed| dtor_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Debug printf stubs (0x2f6b48, 0x2f9000, 0x2fa600). ------------------------------------
    // Straight line, no branches: first argument zero, 1, all-ones, pointer with high words,
    // low-word zero with high word set and random whole 64-bit; a1..a3/t0..t3 and f12/f14/
    // f16/f18 varied. The register-save stores below sp are in the skipped stack window.

    fn debug_printf_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        c.g[A0][0] = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff_ffff_ffff,
            3 => ptr_hi(BASE + 0x2000, high_bits(&mut r, seed)),
            4 => (r.next_u32() as u64) << 32,
            _ => full64(&mut r),
        };
        for reg in [A1, A2, A3, T0, T1, T2, T3] {
            c.g[reg][0] = full64(&mut r);
        }
        for i in [12, 14, 16, 18] {
            c.f[i] = r.edge_f32();
        }
    }

    pair_v0!(
        new_world_light_man_debug_printf,
        a_world_light_man_debug_printf
    );

    #[test]
    fn world_light_man_debug_printf_boundary() {
        fakes::boundary_mapped(
            new_world_light_man_debug_printf,
            48,
            &|c, seed| debug_printf_fixture(c, seed, ENTRY_DEBUG_PRINTF),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Empty virtual leaves (0x2f7c20, 0x2f7c28, 0x2f7c30, 0x2f8168). ------------------------
    // Leaf no-ops: no branches, no calls, no memory writes; v0 and all RAM unchanged.

    fn empty_leaf_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x100 / 4);
        c.g[A0][0] = ptr_hi(OBJ + 4 * (seed % 8), high_bits(&mut r, seed));
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_v0!(new_vfx_component_update, a_vfx_component_update_002f7c20);

    #[test]
    fn vfx_component_update_002f7c20_boundary() {
        fakes::boundary_mapped(
            new_vfx_component_update,
            24,
            &|c, seed| empty_leaf_fixture(c, seed, ENTRY_UPDATE),
            fakes::kernel_map,
            &[],
        );
    }

    pair_v0!(new_vfx_component_render, a_vfx_component_render_002f7c28);

    #[test]
    fn vfx_component_render_002f7c28_boundary() {
        fakes::boundary_mapped(
            new_vfx_component_render,
            24,
            &|c, seed| empty_leaf_fixture(c, seed, ENTRY_RENDER),
            fakes::kernel_map,
            &[],
        );
    }

    pair_v0!(new_vfx_component_v04, a_vfx_component_v04_002f7c30);

    #[test]
    fn vfx_component_v04_002f7c30_boundary() {
        fakes::boundary_mapped(
            new_vfx_component_v04,
            24,
            &|c, seed| empty_leaf_fixture(c, seed, ENTRY_DEFERRED),
            fakes::kernel_map,
            &[],
        );
    }

    pair_v0!(new_snow_fall_save, a_snow_fall_save_002f8168);

    #[test]
    fn snow_fall_save_002f8168_boundary() {
        fakes::boundary_mapped(
            new_snow_fall_save,
            24,
            &|c, seed| empty_leaf_fixture(c, seed, ENTRY_SNOW_SAVE),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_Script_v09 (0x2f7ff0). -------------------------------------------------
    // Leaf: word at this + 0x74 with values 0, 1, -1, 0x7fffffff, 0x80000000 and random
    // (sign extension checked through the whole-result RAM diff); pointer high words varied,
    // this aligned within the filled object; a1..a3 varied. No branches.

    pair_v0!(
        new_c_transition_man_script_v09,
        a_c_transition_man_script_v09_002f7ff0
    );

    fn view_index_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_VIEW_INDEX);
        fill(c, &mut r, OBJ, 0x100 / 4);
        let this = OBJ + 4 * (seed % 8);
        let word = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x7fff_ffff,
            4 => 0x8000_0000,
            _ => r.next_u32(),
        };
        c.bus
            .write32(this.wrapping_add(TRANSITION_VIEW_INDEX), word);
        c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    #[test]
    fn c_transition_man_script_v09_002f7ff0_boundary() {
        fakes::boundary_mapped(
            new_c_transition_man_script_v09,
            48,
            &|c, seed| view_index_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- AttachedEmitterFX_DebugPrintf / _2 (0x2f9000, 0x2fa600). ------------------------------

    pair_v0!(
        new_attached_emitter_fx_debug_printf,
        a_attached_emitter_fx_debug_printf
    );

    #[test]
    fn attached_emitter_fx_debug_printf_boundary() {
        fakes::boundary_mapped(
            new_attached_emitter_fx_debug_printf,
            48,
            &|c, seed| debug_printf_fixture(c, seed, ENTRY_EMITTER_DEBUG),
            fakes::kernel_map,
            &[],
        );
    }

    pair_v0!(
        new_attached_emitter_fx_debug_printf_2,
        a_attached_emitter_fx_debug_printf_2
    );

    #[test]
    fn attached_emitter_fx_debug_printf_2_boundary() {
        fakes::boundary_mapped(
            new_attached_emitter_fx_debug_printf_2,
            48,
            &|c, seed| debug_printf_fixture(c, seed, ENTRY_EMITTER_DEBUG_2),
            fakes::kernel_map,
            &[],
        );
    }
}
