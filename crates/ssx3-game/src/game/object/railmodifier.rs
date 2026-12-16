//! `src/object/railmodifier.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::ai::computer::sd;
pub(crate) use crate::game::be::beintnetwork::ldl;
pub(crate) use crate::game::be::beintnetwork::sdl;

pub(crate) use crate::game::fe::fepopup::at as at_3;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw_4;
pub(crate) use crate::game::fe::fepopup::sh;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw;

pub(crate) use crate::game::visualfx::worldlightman::DELETE;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_4360,
        defer_man_emit_default_state,
        "DeferMan_EmitDefaultState",
    ),
    (0x0036_1248, intersect_info_ctor_5, "IntersectInfo_ctor_5"),
    (0x0036_1300, intersect_info_ctor_6, "IntersectInfo_ctor_6"),
    (0x0036_1500, conveyor_node_ctor, "Conveyor_v01"),
    (0x0036_1530, counter_node_ctor, "Counter_v01"),
    (0x0036_1cd8, roller_modifier_v10, "RollerModifier_v10"),
    (
        0x0036_1e10,
        world_objects_global_ctors,
        "WorldObjects_GlobalCtors",
    ),
    (0x0036_1f40, intc_table_shutdown, "IntcTable_Shutdown"),
    (0x0036_2120, intc_handler_save_regs, "IntcHandler_SaveRegs"),
    (
        0x0036_2230,
        intc_handler_restore_regs,
        "IntcHandler_RestoreRegs",
    ),
    (0x0036_2478, gs_pkt_add_alpha, "GsPkt_AddAlpha"),
    (
        0x0036_3c20,
        defer_man_emit_state_change,
        "DeferMan_EmitStateChange",
    ),
    (0x0035_da70, roller_modifier_ctor, "RollerModifier_ctor"),
    (0x0035_df70, roller_modifier_ctor_2, "RollerModifier_ctor_2"),
    (
        0x0035_edc8,
        roller_modifier_collide,
        "RollerModifier_CollideWorld",
    ),
    (
        0x0036_6e30,
        vram_heap_free_texture_blocks_port,
        "VramHeap_FreeTextureBlocks",
    ),
    (0x0036_69f0, vram_heap_evict_range, "VramHeap_EvictRange"),
    (0x0035_cfe0, rail_modifier_v04_0035cfe0, "RailModifier_v04"),
    (
        0x0035_fdd0,
        sync_process_return_self,
        "SyncProcess_ReturnSelf",
    ),
    (
        0x0036_0720,
        game_process_update_00360720,
        "GameProcess_Update",
    ),
    (
        0x0036_0730,
        game_process_render_00360730,
        "GameProcess_Render",
    ),
    (0x0036_0738, game_process_v05_00360738, "GameProcess_v05"),
    (
        0x0036_0740,
        game_process_id_less_equal_00360740,
        "GameProcess_IdLessEqual",
    ),
    (
        0x0036_0748,
        game_process_id_equals_00360748,
        "GameProcess_IdEquals",
    ),
    (
        0x0036_0750,
        game_process_get_id_00360750,
        "GameProcess_GetId",
    ),
    (0x0036_0758, game_process_v09_00360758, "GameProcess_v09"),
    (
        0x0036_0760,
        game_process_is_type_00360760,
        "GameProcess_IsType",
    ),
    (0x0036_0778, game_process_save_00360778, "GameProcess_Save"),
    (0x0036_0780, game_process_v13_00360780, "GameProcess_v13"),
    (
        0x0036_0788,
        typed_process_update_00360788,
        "TypedProcess_Update",
    ),
    (
        0x0036_0790,
        typed_process_render_00360790,
        "TypedProcess_Render",
    ),
    (0x0036_0798, typed_process_v14_00360798, "TypedProcess_v14"),
    (
        0x0036_0880,
        sync_process_get_id_00360880,
        "SyncProcess_GetId",
    ),
    (0x0036_0910, world_obj_v15_00360910, "WorldObj_v15"),
    (0x0036_0918, world_obj_v16_00360918, "WorldObj_v16"),
    (0x0036_0920, world_obj_v11_00360920, "WorldObj_v11"),
    (0x0036_0930, world_obj_v17_00360930, "WorldObj_v17"),
    (0x0036_0938, world_obj_v18_00360938, "WorldObj_v18"),
    (0x0036_0940, world_obj_v19_00360940, "WorldObj_v19"),
    (0x0036_0948, world_obj_v20_00360948, "WorldObj_v20"),
    (0x0036_0950, world_obj_v21_00360950, "WorldObj_v21"),
    (0x0036_0958, world_obj_v22_00360958, "WorldObj_v22"),
    (0x0036_0960, world_obj_v23_00360960, "WorldObj_v23"),
    (0x0036_0980, world_obj_v25_00360980, "WorldObj_v25"),
    (0x0036_09a0, world_obj_v28_003609a0, "WorldObj_v28"),
    (
        0x0036_09a8,
        world_obj_get_matrix_at_003609a8,
        "WorldObj_GetMatrixAt",
    ),
    (0x0036_09b0, world_obj_v30_003609b0, "WorldObj_v30"),
    (0x0036_09c0, world_obj_v31_003609c0, "WorldObj_v31"),
    (0x0036_09c8, world_obj_v32_003609c8, "WorldObj_v32"),
    (
        0x0036_09d0,
        world_obj_handle_event_003609d0,
        "WorldObj_HandleEvent",
    ),
    (0x0036_09d8, world_obj_v37_003609d8, "WorldObj_v37"),
    (0x0036_09e0, world_obj_v38_003609e0, "WorldObj_v38"),
    (0x0036_09e8, world_obj_v39_003609e8, "WorldObj_v39"),
    (0x0036_09f0, world_obj_v40_003609f0, "WorldObj_v40"),
    (0x0036_09f8, world_obj_v41_003609f8, "WorldObj_v41"),
    (
        0x0036_0a00,
        world_obj_get_contact_velocity_00360a00,
        "WorldObj_GetContactVelocity",
    ),
    (
        0x0036_0a08,
        world_obj_apply_impulse_00360a08,
        "WorldObj_ApplyImpulse",
    ),
    (0x0036_0a20, world_obj_v46_00360a20, "WorldObj_v46"),
    (
        0x0036_0a50,
        dead_node_kill_restorable_00360a50,
        "DeadNode_KillRestorable",
    ),
    (0x0036_0a58, dead_node_kill_00360a58, "DeadNode_Kill"),
    (
        0x0036_0a60,
        dead_node_handle_event_00360a60,
        "DeadNode_HandleEvent",
    ),
    (
        0x0036_0a68,
        dead_fade_handle_event_00360a68,
        "DeadFade_HandleEvent",
    ),
    (
        0x0036_0a98,
        hide_kill_restorable_00360a98,
        "Hide_KillRestorable",
    ),
    (0x0036_0aa0, hide_kill_00360aa0, "Hide_Kill"),
    (0x0036_0aa8, hide_handle_event_00360aa8, "Hide_HandleEvent"),
    (0x0036_0ab0, hide_v40_00360ab0, "Hide_v40"),
    (
        0x0036_0ae0,
        restore_node_kill_restorable_00360ae0,
        "RestoreNode_KillRestorable",
    ),
    (
        0x0036_0ae8,
        restore_node_handle_event_00360ae8,
        "RestoreNode_HandleEvent",
    ),
    (
        0x0036_0b30,
        transform_modifier_update_00360b30,
        "TransformModifier_Update",
    ),
    (
        0x0036_0b38,
        transform_modifier_update_transform_00360b38,
        "TransformModifier_UpdateTransform",
    ),
    (
        0x0036_0b40,
        transform_modifier_post_update_00360b40,
        "TransformModifier_PostUpdate",
    ),
    (
        0x0036_0b50,
        transform_modifier_is_transform_finished_00360b50,
        "TransformModifier_IsTransformFinished",
    ),
    (
        0x0036_0b58,
        transform_modifier_clear_transform_finished_00360b58,
        "TransformModifier_ClearTransformFinished",
    ),
    (
        0x0036_0b60,
        transform_modifier_v08_00360b60,
        "TransformModifier_v08",
    ),
    (
        0x0036_0b68,
        transform_modifier_v09_00360b68,
        "TransformModifier_v09",
    ),
    (
        0x0036_0b70,
        transform_modifier_v10_00360b70,
        "TransformModifier_v10",
    ),
    (
        0x0036_0b78,
        transform_modifier_render_00360b78,
        "TransformModifier_Render",
    ),
    (
        0x0036_0b88,
        transform_modifier_set_transform_bounds_00360b88,
        "TransformModifier_SetTransformBounds",
    ),
    (
        0x0036_0b90,
        transform_modifier_get_transform_radius_00360b90,
        "TransformModifier_GetTransformRadius",
    ),
    (
        0x0036_0ba0,
        transform_modifier_set_transform_radius_00360ba0,
        "TransformModifier_SetTransformRadius",
    ),
    (
        0x0036_0ba8,
        transform_modifier_v16_00360ba8,
        "TransformModifier_v16",
    ),
    (
        0x0036_0bb0,
        transform_modifier_has_transform_changed_00360bb0,
        "TransformModifier_HasTransformChanged",
    ),
    (
        0x0036_0bc0,
        transform_modifier_v19_00360bc0,
        "TransformModifier_v19",
    ),
    (
        0x0036_0bc8,
        transform_modifier_v20_00360bc8,
        "TransformModifier_v20",
    ),
    (
        0x0036_0bd0,
        transform_modifier_v21_00360bd0,
        "TransformModifier_v21",
    ),
    (
        0x0036_0bd8,
        transform_modifier_v22_00360bd8,
        "TransformModifier_v22",
    ),
    (
        0x0036_0be0,
        transform_modifier_v23_00360be0,
        "TransformModifier_v23",
    ),
    (
        0x0036_0be8,
        transform_modifier_v24_00360be8,
        "TransformModifier_v24",
    ),
    (
        0x0036_0bf0,
        transform_modifier_v25_00360bf0,
        "TransformModifier_v25",
    ),
    (
        0x0036_0bf8,
        transform_modifier_get_type_00360bf8,
        "TransformModifier_GetType",
    ),
    (
        0x0036_0c00,
        transform_modifier_save_00360c00,
        "TransformModifier_Save",
    ),
    (
        0x0036_0c58,
        boost_modifier_base_v02_00360c58,
        "BoostModifier_BaseV02",
    ),
    (
        0x0036_0c68,
        boost_modifier_base_v04_00360c68,
        "BoostModifier_BaseV04",
    ),
    (
        0x0036_0c70,
        boost_modifier_base_get_type_00360c70,
        "BoostModifier_BaseGetType",
    ),
    (
        0x0036_0ce8,
        modifier_list_node_get_type_00360ce8,
        "ModifierListNode_GetType",
    ),
    (
        0x0036_0cf0,
        modifier_list_node_on_transfer_00360cf0,
        "ModifierListNode_OnTransfer",
    ),
    (
        0x0036_0cf8,
        modifier_list_node_save_00360cf8,
        "ModifierListNode_Save",
    ),
    (
        0x0036_0d00,
        particle_modifier_base_update_00360d00,
        "ParticleModifier_BaseUpdate",
    ),
    (
        0x0036_0d08,
        particle_modifier_base_render_00360d08,
        "ParticleModifier_BaseRender",
    ),
    (
        0x0036_0d20,
        particle_modifier_get_type_00360d20,
        "ParticleModifier_GetType",
    ),
    (
        0x0036_0d28,
        dynamic_particle_modifier_get_type_00360d28,
        "DynamicParticleModifier_GetType",
    ),
    (
        0x0036_0d38,
        halo_modifier_get_type_00360d38,
        "HaloModifier_GetType",
    ),
    (
        0x0036_0d90,
        rail_modifier_list_node_v02_00360d90,
        "RailModifierListNode_v02",
    ),
    (0x0036_0dc8, mod_obj_v47_00360dc8, "ModObj_v47"),
    (
        0x0036_0dd0,
        mod_obj_accepts_modifiers_00360dd0,
        "ModObj_AcceptsModifiers",
    ),
    (
        0x0036_1060,
        anim_object_base_v15_00361060,
        "AnimObject_BaseV15",
    ),
    (
        0x0036_1080,
        anim_object_base_v53_00361080,
        "AnimObject_BaseV53",
    ),
    (0x0036_1150, anim_object_v19_00361150, "AnimObject_v19"),
    (0x0036_1198, anim_object_v17_00361198, "AnimObject_v17"),
    (0x0036_1458, anim_teeter_v19_00361458, "AnimTeeter_v19"),
    (
        0x0036_14b8,
        boost_modifier_get_type_003614b8,
        "BoostModifier_GetType",
    ),
    (0x0036_14f8, debounce_v40_003614f8, "Debounce_v40"),
    (0x0036_1528, conveyor_v19_00361528, "Conveyor_v19"),
    (0x0036_1558, flex_bridge_v19_00361558, "FlexBridge_v19"),
    (0x0036_1560, flex_bridge_v38_00361560, "FlexBridge_v38"),
    (0x0036_1578, flex_rail_v47_00361578, "FlexRail_v47"),
    (0x0036_1580, flex_rail_v48_00361580, "FlexRail_v48"),
    (
        0x0036_1588,
        flex_rail_apply_impulse_00361588,
        "FlexRail_ApplyImpulse",
    ),
    (
        0x0036_1590,
        flex_rail_get_contact_velocity_00361590,
        "FlexRail_GetContactVelocity",
    ),
    (0x0036_1598, flex_rail_v49_00361598, "FlexRail_v49"),
    (0x0036_15a0, flex_rail_v46_003615a0, "FlexRail_v46"),
    (0x0036_1768, floating_v19_00361768, "Floating_v19"),
    (
        0x0036_18f8,
        position_modifier_update_003618f8,
        "PositionModifier_Update",
    ),
    (
        0x0036_1900,
        position_modifier_has_transform_changed_00361900,
        "PositionModifier_HasTransformChanged",
    ),
    (
        0x0036_1908,
        position_modifier_get_type_00361908,
        "PositionModifier_GetType",
    ),
    (
        0x0036_1930,
        position_modifier_get_transform_radius_00361930,
        "PositionModifier_GetTransformRadius",
    ),
    (
        0x0036_1938,
        position_modifier_set_transform_radius_00361938,
        "PositionModifier_SetTransformRadius",
    ),
    (
        0x0036_19b8,
        parent_modifier_update_003619b8,
        "ParentModifier_Update",
    ),
    (
        0x0036_19c8,
        parent_modifier_v16_003619c8,
        "ParentModifier_v16",
    ),
    (
        0x0036_19d0,
        parent_modifier_get_type_003619d0,
        "ParentModifier_GetType",
    ),
    (
        0x0036_1a10,
        magnet_modifier_has_transform_changed_00361a10,
        "MagnetModifier_HasTransformChanged",
    ),
    (
        0x0036_1a48,
        magnet_modifier_get_transform_radius_00361a48,
        "MagnetModifier_GetTransformRadius",
    ),
    (
        0x0036_1a50,
        magnet_modifier_set_transform_radius_00361a50,
        "MagnetModifier_SetTransformRadius",
    ),
    (
        0x0036_1a58,
        magnet_modifier_get_type_00361a58,
        "MagnetModifier_GetType",
    ),
    (
        0x0036_1af8,
        ava_spline_modifier_get_transform_radius_00361af8,
        "AvaSplineModifier_GetTransformRadius",
    ),
    (
        0x0036_1b00,
        ava_spline_modifier_set_transform_radius_00361b00,
        "AvaSplineModifier_SetTransformRadius",
    ),
    (
        0x0036_1b08,
        ava_spline_modifier_get_type_00361b08,
        "AvaSplineModifier_GetType",
    ),
    (
        0x0036_1b10,
        ava_spline_modifier_get_matrix_00361b10,
        "AvaSplineModifier_GetMatrix",
    ),
    (
        0x0036_1b48,
        spline_modifier_is_transform_finished_00361b48,
        "SplineModifier_IsTransformFinished",
    ),
    (
        0x0036_1b50,
        spline_modifier_clear_transform_finished_00361b50,
        "SplineModifier_ClearTransformFinished",
    ),
    (
        0x0036_1b78,
        spline_modifier_get_transform_radius_00361b78,
        "SplineModifier_GetTransformRadius",
    ),
    (
        0x0036_1b80,
        spline_modifier_set_transform_radius_00361b80,
        "SplineModifier_SetTransformRadius",
    ),
    (
        0x0036_1b88,
        spline_modifier_has_transform_changed_00361b88,
        "SplineModifier_HasTransformChanged",
    ),
    (
        0x0036_1bd8,
        spline_modifier_get_type_00361bd8,
        "SplineModifier_GetType",
    ),
    (
        0x0036_1c10,
        multi_spline_modifier_get_transform_radius_00361c10,
        "MultiSplineModifier_GetTransformRadius",
    ),
    (
        0x0036_1c18,
        multi_spline_modifier_set_transform_radius_00361c18,
        "MultiSplineModifier_SetTransformRadius",
    ),
    (
        0x0036_1c70,
        multi_spline_modifier_get_type_00361c70,
        "MultiSplineModifier_GetType",
    ),
    (
        0x0036_1ca8,
        roller_modifier_v08_00361ca8,
        "RollerModifier_v08",
    ),
    (
        0x0036_1cf8,
        roller_modifier_v09_00361cf8,
        "RollerModifier_v09",
    ),
    (
        0x0036_1d20,
        roller_modifier_get_transform_radius_00361d20,
        "RollerModifier_GetTransformRadius",
    ),
    (
        0x0036_1d28,
        roller_modifier_set_transform_radius_00361d28,
        "RollerModifier_SetTransformRadius",
    ),
    (
        0x0036_1d40,
        roller_modifier_get_type_00361d40,
        "RollerModifier_GetType",
    ),
    (0x0036_1d88, anim_combo_v19_00361d88, "AnimCombo_v19"),
    (0x0036_1e08, anim_delta_v19_00361e08, "AnimDelta_v19"),
    (0x0036_2de8, deferman_build_buckets, "DeferMan_BuildBuckets"),
    (
        0x0036_3490,
        ps2_graphics_man_render_frame,
        "PS2GraphicsMan_RenderFrame",
    ),
];

/// The matrix record table of `DeferMan_InternMatrixRecord`.
pub(crate) mod matrix {}

// ---------------------------------------------------------------- UV scroll

/// `UVScrollModifier` fields.
pub(crate) mod uv {}

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::fe::fepopup::callee::C003625C0;
    pub(crate) use crate::game::fe::fepopup::callee::C003626D8;
    pub(crate) use crate::game::fe::fepopup::callee::C003627A8;
    pub(crate) use crate::game::fe::fepopup::callee::C00364CD0;

    pub(crate) use crate::game::fe::fepopup::callee::C00362478;
    pub(crate) use crate::game::fe::fepopup::callee::C00362660;
}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// UV scroll modifier.

// ---------------------------------------------------------------------------
// AnimObject / AnimDelta destructors.

// ---------------------------------------------------------------------------
// World objects.

/// Direct callees of `RollerModifier_Update`.
mod roller_callee {}

/// `RollerModifier` fields used by the update.
mod roller {}

// ---------------------------------------------------------------------------
// SyncProcess_IdLessEqual.

// ---------------------------------------------------------------------------
// DeferMan_ComputeSortKey.

// ---------------------------------------------------------------------------
// The "reset the vtable, then delete when asked" destructor shape.

/// `*(void**)((char*)self + DISP) = VTABLE; if (flags & 1) operator delete(self);`
/// — the body of the seventeen object/table destructors below. The `0x490000`
/// page is loaded into `v0` first (the literal the compiler shared across the
/// object files), then the final vtable address.
pub(crate) fn reset_vtable_and_delete(c: &mut Cpu, ret: u32, vtable: u32, disp: u32) -> Flow {
    c.cycles += 7;
    c.g[V0][0] = 0x0049_0000;
    let frame = Frame::open(c, 0x10);
    c.g[V0][0] = sx(vtable);
    frame.save_ra(c, 0);
    c.g[A1][0] &= 0x1;
    let keep = c.g[A1][0] == 0;
    Addr(r32(c, A0).wrapping_add(disp)).sw(c, c.g[V0][0]);
    if !keep {
        c.cycles += 2;
        call_ptr(c, DELETE, ret)?;
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// IntcTable_Vu1Handler.

// ---------------------------------------------------------------------------
// Interrupts and textures.

// ---------------------------------------------------------------------------
// Graphics (s12).

// ---------------------------------------------------------------------------
// Processes, rail modifiers and anim objects.

// ---------------------------------------------------------------------------
// Objects, audio and script.

// ---------------------------------------------------------------------------
// Texture flip modifier.

// ---------------------------------------------------------------------------
// Interrupts, VRAM and graphics.

// ---------------------------------------------------------------------------
// Replay, audio, INI, mission scan, lobby and widget hooks.

// ---------------------------------------------------------------------------
// Modifiers and misc leaf-ish helpers.

// ---------------------------------------------------------------------------
// Roller modifier.

// ---------------------------------------------------------------------------
// Heap, parser and engine teardown.

// ---------------------------------------------------------------------------
// Roller modifier.

// ---------------------------------------------------------------------------
// Vram heap.

// ---------------------------------------------------------------------------
// Tex-flip modifier.

// ---------------------------------------------------------------------------
// Functions.

// ---------------------------------------------------------------------------
// Rail roller modifier.

/// `void func_00364360(void* self, void** pp)` (0x364360): emit the default
/// render state: a state packet from the GS state word, the alpha, clamp,
/// zbuffer and test packets for both passes, and the finishing packet.
pub fn defer_man_emit_default_state(c: &mut Cpu) {
    let frame = Frame::open(c, 0x90);
    c.cycles += 16;
    c.g[A2][0] = 0xffffffffffffffff;
    frame.save(c, S2, 0x60);
    c.g[V1][0] = sx(at_3(c, SP, 0x10));
    frame.save(c, S3, 0x50);
    c.g[S2][0] = c.g[A1][0];
    frame.save(c, S4, 0x40);
    c.g[A1][0] = 0u64;
    frame.save(c, S1, 0x70);
    c.g[S4][0] = c.g[A0][0];
    frame.save(c, S0, 0x80);
    c.g[A0][0] = c.g[SP][0];
    frame.save_ra(c, 0x30);
    c.g[S1][0] = sx(at_3(c, SP, 0x20));
    c.g[S3][0] = lw_4(c, at_3(c, GP, 0x2a90));
    'l_3643a0: loop {
        c.cycles += 7;
        sh(c, r32(c, V1), c.g[A2][0]);
        c.g[A1][0] = sx(at_3(c, A1, 0x1));
        c.g[V0][0] = (c.g[A1][0] < 0x2u64) as u64;
        let t = c.g[V0][0] != 0u64;
        c.g[V1][0] = sx(at_3(c, V1, 0x2));
        if t {
            if event_due(c) {
                deliver_event_here(c, 0x003643a0);
            }
            continue 'l_3643a0;
        } else {
            c.cycles += 126;
            c.g[A1][0] = 0u64;
            c.g[RA][0] = sx(0x003643c8);
            c.g[A2][0] = 0x10;
            if call_ptr(c, 0x00416210, 0x003643c8).is_err() {
                return;
            }
            c.g[S0][0] = 0xf0000;
            c.g[A0][0] = lw_4(c, r32(c, S2));
            c.g[V0][0] = 0x500000;
            c.g[T0][0] = sx(at_3(c, V0, 0x1420));
            ldl(c, 5, r32(c, T0));
            ldl(c, 6, at_3(c, T0, 0x8));
            c.g[A3][0] = lw_4(c, at_3(c, T0, 0x10));
            sdl(c, 5, r32(c, SP));
            sdl(c, 6, at_3(c, SP, 0x8));
            sw(c, at_3(c, SP, 0x10), c.g[A3][0]);
            c.g[V1][0] = 0x10000000;
            c.g[V1][0] = c.g[V1][0] | 0x1;
            sd(c, r32(c, A0), c.g[V1][0]);
            c.g[A1][0] = 0x8000;
            c.g[A1][0] = c.g[A1][0] << 45;
            c.g[T1][0] = 0x3fff0000;
            c.g[T0][0] = c.g[S2][0];
            c.g[V1][0] = lw_4(c, r32(c, S2));
            c.g[T1][0] = c.g[T1][0] | 0xffff;
            c.g[A0][0] = c.g[S4][0];
            c.g[A2][0] = 0u64;
            sd(c, at_3(c, V1, 0x8), 0u64);
            c.g[S0][0] = c.g[S0][0] | 0xf000;
            c.g[V0][0] = lw_4(c, r32(c, S2));
            sd(c, at_3(c, V0, 0x10), 0u64);
            c.g[V1][0] = lw_4(c, r32(c, S2));
            sd(c, at_3(c, V1, 0x18), c.g[A1][0]);
            c.g[A1][0] = lw_4(c, r32(c, SP));
            c.g[V0][0] = lw_4(c, r32(c, S2));
            c.g[A3][0] = lw_4(c, at_3(c, SP, 0xc));
            c.g[A1][0] = c.g[A1][0] & 0x3c0;
            c.g[V0][0] = sx(at_3(c, V0, 0x20));
            c.g[A1][0] = sx(r32(c, A1) >> 6);
            c.g[A3][0] = c.g[A3][0] & c.g[T1][0];
            c.g[RA][0] = sx(0x00364468);
            sw(c, r32(c, S2), c.g[V0][0]);
            if callee::C00364CD0.call(c, 0x00364468).is_err() {
                return;
            }
            c.g[V1][0] = lw_4(c, r32(c, S2));
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = lw_4(c, r32(c, SP));
            c.g[A2][0] = 0u64;
            c.g[V0][0] = sx(at_3(c, V1, 0x30));
            sw(c, at_3(c, SP, 0x20), 0u64);
            c.g[A1][0] = c.g[A1][0] & 0xc;
            sw(c, at_3(c, SP, 0x24), c.g[V0][0]);
            sw(c, at_3(c, SP, 0x28), c.g[V1][0]);
            c.g[RA][0] = sx(0x00364494);
            c.g[A1][0] = sx(r32(c, A1) >> 2);
            if callee::C003625C0.call(c, 0x00364494).is_err() {
                return;
            }
            c.g[A1][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = lw_4(c, r32(c, SP));
            c.g[A3][0] = 0u64;
            c.g[A1][0] = c.g[A1][0] & 0x7c;
            c.g[A2][0] = sx(r32(c, A2) >> 12);
            c.g[A1][0] = sx(r32(c, A1) >> 2);
            c.g[RA][0] = sx(0x003644b8);
            c.g[A2][0] = c.g[A2][0] & 0xff;
            if callee::C00362478.call(c, 0x003644b8).is_err() {
                return;
            }
            c.g[A3][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = lw_4(c, at_3(c, S3, 0x5a80));
            c.g[T0][0] = 0u64;
            c.g[A2][0] = lw_4(c, at_3(c, S3, 0x5a40));
            c.g[A3][0] = sx(r32(c, A3) >> 22);
            c.g[RA][0] = sx(0x003644d8);
            c.g[A3][0] = c.g[A3][0] & 0x1;
            if callee::C00362660.call(c, 0x003644d8).is_err() {
                return;
            }
            c.g[A2][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[T0][0] = 0u64;
            c.g[A0][0] = c.g[S1][0];
            c.g[A3][0] = c.g[A2][0] & c.g[S0][0];
            c.g[A1][0] = sx(r32(c, A2) >> 23);
            c.g[A2][0] = sx(r32(c, A2) >> 20);
            c.g[A3][0] = sx(r32(c, A3) >> 12);
            c.g[A1][0] = c.g[A1][0] & 0x3;
            c.g[RA][0] = sx(0x00364500);
            c.g[A2][0] = c.g[A2][0] & 0x3;
            if callee::C003626D8.call(c, 0x00364500).is_err() {
                return;
            }
            c.g[A1][0] = lw_4(c, r32(c, SP));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = 0x1;
            c.g[A1][0] = c.g[A1][0] & 0x30;
            c.g[RA][0] = sx(0x00364518);
            c.g[A1][0] = sx(r32(c, A1) >> 4);
            if callee::C003625C0.call(c, 0x00364518).is_err() {
                return;
            }
            c.g[A1][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = lw_4(c, r32(c, SP));
            c.g[A3][0] = 0x1;
            c.g[A1][0] = c.g[A1][0] & 0xf80;
            c.g[A2][0] = sx(r32(c, A2) >> 20);
            c.g[A1][0] = sx(r32(c, A1) >> 7);
            c.g[RA][0] = sx(0x0036453c);
            c.g[A2][0] = c.g[A2][0] & 0xff;
            if callee::C00362478.call(c, 0x0036453c).is_err() {
                return;
            }
            c.g[A3][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = lw_4(c, at_3(c, S3, 0x5a40));
            c.g[T0][0] = 0x1;
            c.g[A1][0] = lw_4(c, at_3(c, S3, 0x5a80));
            c.g[A3][0] = sx(r32(c, A3) >> 23);
            c.g[RA][0] = sx(0x0036455c);
            c.g[A3][0] = c.g[A3][0] & 0x1;
            if callee::C00362660.call(c, 0x0036455c).is_err() {
                return;
            }
            c.g[A2][0] = lw_4(c, at_3(c, SP, 0x4));
            c.g[A0][0] = c.g[S1][0];
            c.g[T0][0] = 0x1;
            c.g[S0][0] = c.g[A2][0] & c.g[S0][0];
            c.g[A1][0] = sx(r32(c, A2) >> 25);
            c.g[A2][0] = sx(r32(c, A2) >> 22);
            c.g[A3][0] = sx(r32(c, S0) >> 12);
            c.g[A1][0] = c.g[A1][0] & 0x3;
            c.g[RA][0] = sx(0x00364584);
            c.g[A2][0] = c.g[A2][0] & 0x3;
            if callee::C003626D8.call(c, 0x00364584).is_err() {
                return;
            }
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x00364594);
            c.g[A2][0] = 0x1;
            if callee::C003627A8.call(c, 0x00364594).is_err() {
                return;
            }
            frame.restore(c, S0, 0x80);
            frame.restore(c, S1, 0x70);
            frame.restore(c, S2, 0x60);
            frame.restore(c, S3, 0x50);
            frame.restore(c, S4, 0x40);
            c.g[RA][0] = ld(c, at_3(c, SP, 0x30));
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx(at_3(c, SP, 0x90));
            c.pc = t;
            return;
        }
    }
}

pub(crate) mod uv_scroll {}

pub(crate) mod oc230_defer {}

// ---------------------------------------------------------------------------
// TexMan_ResetUsageTable (0x3666f8)

// ---------------------------------------------------------------------------
// PositionModifier_GetMatrix (0x361940)

// ------------------------------------------------ RailModifier_UpdateBounds

// ---------------------------------------------------------------------------
// ModObj_GetMatrices (0x361098)

// ---------------------------------------------------------------------------
// VramHeap_NodesFromScratchpad (railmodifier.cpp).

// ------------------------------------------------ VramHeap_NodesToScratchpad

// ---------------------------------------------------------------------------
// UVScrollModifier_Save (0x35fd98)

// ---------------------------------------------------------------------------
// ModifierBlock_FreeTransform (0x3530d0)

// ---------------------------------------------------------------------------
// ModifierBlock_FreeBoost (0x353188).

// ---------------------------------------------------------------------------
// SyncProcess_IdEquals (0x360840)

// ---------------------------------------------------------------------------
// ModifierBlock_FreeTexFlip (0x353150)

// ----------------------------------------------- ModifierBlock_FreeUVScroll

// ---------------------------------------------------------------------------
// RailModifier_BuildRailNodes (0x35c0e8)

// ---------------------------------------------------------------------------
// Object_v01 (0x361038)

// ---------------------------------------------------------------------------
// IntersectInfo_dtor_2 (0x361290)

// ---------------------------------------------------------------------------
// IntersectInfo_ResetMatrix (0x3612c0)

// ---------------------------------------------------------------------------
// Particle_v01 (0x361d50)

// ---------------------------------------------------- SplineModifier_v01

// ---------------------------------------------------------------------------
// Debounce_v01 (0x3614d0)

// ---------------------------------------------------------------------------
// RestoreNode_dtor (0x360ab8)

// ---------------------------------------------------------------------------
// RailModifier_FindClosestPoint (0x35c698)

// --------------------------------------------- RailModifier_GetWorldMatrix

/// A guest address for one of the body's memory operations: absolute, or
/// relative to the stack pointer after the prologue.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) enum WoMem {
    Abs(u32),
    Sp(u32),
    Gp(u32),
}

/// One step of the static-init body, in the generated order. Registers are
/// the generated body's values: a constant (`Gpr`), or the stack pointer plus
/// an offset (`GprSp`). Float literals come from the literal pool at
/// `gp - off` (`Lit`), so the test's pool contents decide the stored bits.
#[derive(Clone, Copy)]
#[allow(dead_code)]
pub(crate) enum WoOp {
    Gpr(usize, u64),
    GprSp(usize, u32),
    GprGp(usize, u32),
    Fpr(usize, u32),
    Lit(usize, u32),
    Lwc1(usize, WoMem),
    Swc1(usize, WoMem),
    Sw(WoMem, u64),
    Ldl(usize, WoMem),
    Ldr(usize, WoMem),
    Sdl(usize, WoMem),
    Sdr(usize, WoMem),
}

// Calls made with `call_ptr` (the original's `call_indirect`).

/// `cAnimFrame_init(this)`.
pub(crate) const CANIMFRAME_INIT_ADDR: u32 = 0x0035_13d0;

/// Base constructor of the conveyor and counter nodes.
pub(crate) const NODE_BASE_CTOR_ADDR: u32 = 0x0034_fbf0;

/// Called by the roller modifier's collide wrapper.
pub(crate) const ROLLER_CALL_ADDR: u32 = 0x0035_dde8;

// Direct calls (the original's `jal`).

pub(crate) const INTERSECT_RESET_MATRIX: Callee = Callee {
    addr: 0x0036_12c0,
    f: ee::s12::f_003612c0,
};

pub(crate) const WORLD_OBJECTS_STATIC_INIT: Callee = Callee {
    addr: 0x0035_fe10,
    f: ee::s12::f_0035fe10,
};

pub(crate) const INTC_REMOVE_VIF_VU_HANDLERS: Callee = Callee {
    addr: 0x0036_1e80,
    f: ee::s12::f_00361e80,
};

/// The `cAnimFrame` vtable the constructors store at `this+0x84` (0x490af0),
/// and the `cMeshAnimFrame`/`cCamAnimFrame` variants' words (0x490ad0, 0x490ab0).
pub(crate) const ANIMFRAME_VTBL: u32 = 0x0049_0af0;

pub(crate) const MESHANIMFRAME_VTBL: u32 = 0x0049_0ad0;

pub(crate) const CAMANIMFRAME_VTBL: u32 = 0x0049_0ab0;

/// `cMeshAnimFrame` constructor (0x361248): the `cAnimFrame` init, then the
/// mesh vtable word, then `IntersectInfo_ResetMatrix(this)`. Returns `this`.
pub fn intersect_info_ctor_5(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x20);
        abi::set_word(c, V0, ANIMFRAME_VTBL);
        frame.save(c, S0, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        let vt = c.g[V0][0];
        Addr(c.g[S0][0] as u32).off(0x84).sw(c, vt);
        call_ptr(c, CANIMFRAME_INIT_ADDR, 0x0036_1268)?;
        abi::set_word(c, V0, MESHANIMFRAME_VTBL);
        c.g[A0][0] = c.g[S0][0];
        let vt2 = c.g[V0][0];
        Addr(c.g[S0][0] as u32).off(0x84).sw(c, vt2);
        INTERSECT_RESET_MATRIX.call(c, 0x0036_127c)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0);
        frame.restore(c, S0, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `cCamAnimFrame` constructor (0x361300): the `cAnimFrame` init, then the
/// camera vtable word (left in v1) stored at `this+0x84`. Returns `this`.
pub fn intersect_info_ctor_6(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x20);
        abi::set_word(c, V0, ANIMFRAME_VTBL);
        frame.save(c, S0, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        let vt = c.g[V0][0];
        Addr(c.g[S0][0] as u32).off(0x84).sw(c, vt);
        call_ptr(c, CANIMFRAME_INIT_ADDR, 0x0036_1320)?;
        abi::set_word(c, V1, CAMANIMFRAME_VTBL);
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0);
        let vt2 = c.g[V1][0];
        Addr(c.g[S0][0] as u32).off(0x84).sw(c, vt2);
        frame.restore(c, S0, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// Shared shape of the conveyor and counter node constructors: store the
/// node's vtable word at `this+0xc` (`this` is kept in v1), then call the
/// base constructor with a0 as it came in.
pub(crate) fn node_ctor(c: &mut Cpu, vtbl: u32, ret_addr: u32) -> crate::call::Flow {
    let frame = Frame::open(c, 0x10);
    frame.save_ra(c, 0);
    c.g[V1][0] = c.g[A0][0];
    abi::set_word(c, V0, vtbl);
    let this = c.g[V1][0] as u32;
    let vt = c.g[V0][0];
    Addr(this).off(0xc).sw(c, vt);
    call_ptr(c, NODE_BASE_CTOR_ADDR, ret_addr)?;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// `cConveyorNode` constructor (0x361500).
pub fn conveyor_node_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        node_ctor(c, 0x0049_0570, 0x0036_151c)
    })
}

/// `cCounterNode` constructor (0x361530).
pub fn counter_node_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        node_ctor(c, 0x0049_03f0, 0x0036_154c)
    })
}

/// `cRollerModifier::collide` stub (0x361cd8): clears the word at +0x20 of
/// the object, then calls the function at 0x35dde8 with the object as a0.
pub fn roller_modifier_v10(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        let obj = c.g[V0][0] as u32;
        Addr(obj).off(0x20).sw(c, 0);
        call_ptr(c, ROLLER_CALL_ADDR, 0x0036_1cec)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `WorldObjects_GlobalCtors` (0x361e10): the static initialiser of the
/// world objects, `WorldObjects_StaticInit(1, 0xffff)`.
pub fn world_objects_global_ctors(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x10);
        c.g[A0][0] = 1;
        frame.save_ra(c, 0);
        c.g[A1][0] = 0xffff;
        WORLD_OBJECTS_STATIC_INIT.call(c, 0x0036_1e24)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `IntcTable_Shutdown` (0x361f40): removes the VIF/VU interrupt handlers.
pub fn intc_table_shutdown(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        INTC_REMOVE_VIF_VU_HANDLERS.call(c, 0x0036_1f50)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `IntcHandler_SaveRegs(u64 *buf)` (0x362120): stores the 32 FPU registers
/// f0..f31 as sign-extended doublewords at buf[0..32] (`mfc1` each).
pub fn intc_handler_save_regs(c: &mut Cpu) {
    c.cycles += 67;
    abi::set_gpr128(c, V0, 0);
    let buf = abi::arg(c, 0);
    for i in 0..32usize {
        let v = abi::mfc1(FpuF32(c.f[i]));
        abi::set_reg(c, V0, v);
        Addr(buf).off(8 * i as u32).sd(c, v);
    }
    abi::ret(c);
}

/// `IntcHandler_RestoreRegs(u64 *buf)` (0x362230): the reverse of
/// [`intc_handler_save_regs`]: loads buf[0..32] into f0..f31 (`mtc1`, the low
/// word of each doubleword).
pub fn intc_handler_restore_regs(c: &mut Cpu) {
    c.cycles += 67;
    abi::set_gpr128(c, V0, 0);
    let buf = abi::arg(c, 0);
    for i in 0..32usize {
        let v = Addr(buf).off(8 * i as u32).ld(c);
        abi::set_reg(c, V0, v);
        abi::set_fpr(c, i, FpuF32(v as u32));
    }
    abi::ret(c);
}

/// The callees of the state emitter, each reached through its override slot.
pub(crate) const CHG_MATERIAL_SETUP: Callee = Callee {
    addr: 0x0036_4cd0,
    f: ee::s12::DeferMan_EmitMaterialSetup,
};

pub(crate) const CHG_SCISSOR: Callee = Callee {
    addr: 0x0036_23d8,
    f: ee::s12::GsPkt_AddScissor,
};

pub(crate) const CHG_ZBUF: Callee = Callee {
    addr: 0x0036_2660,
    f: ee::s12::GsPkt_AddZbuf,
};

pub(crate) const CHG_TEST: Callee = Callee {
    addr: 0x0036_26d8,
    f: ee::s12::GsPkt_AddTest,
};

pub(crate) const CHG_CLAMP: Callee = Callee {
    addr: 0x0036_25c0,
    f: ee::s12::GsPkt_AddClamp,
};

pub(crate) const CHG_ALPHA: Callee = Callee {
    addr: 0x0036_2478,
    f: ee::s12::GsPkt_AddAlpha,
};

pub(crate) const CHG_FINISH: Callee = Callee {
    addr: 0x0036_27a8,
    f: ee::s12::GsPkt_Finish,
};

/// `void DeferMan_EmitStateChange(DeferMan* self, u32* state, int layer,
/// void** pp)` (0x363c20): writes the packets that take the GS state from the
/// last emitted one (the context block at `self + 0x68000`) to `state`. The
/// material setup comes first (mode 0 when the material changed, mode 1 when
/// only the layer changed, mode 2 when the key word changed), then one
/// scissor, zbuffer, test, clamp and alpha packet for each field that
/// differs, then the finish packet. `state` becomes the last state.
pub fn defer_man_emit_state_change(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x80);
        c.cycles += 32;
        c.g[V1][0] = 0x1000_0001;
        frame.save(c, S1, 0x60);
        frame.save(c, S3, 0x40);
        c.g[S1][0] = c.g[A2][0];
        frame.save(c, S4, 0x30);
        c.g[S3][0] = c.g[A1][0];
        frame.save(c, S5, 0x20);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S0, 0x70);
        c.g[S5][0] = c.g[A3][0];
        frame.save(c, S2, 0x50);
        c.g[A3][0] = 0x8000u64 << 45;
        frame.save_ra(c, 0x10);

        // The packet header: the GIF tag 0x10000001 at the write pointer, two
        // zero quadwords, the A+D tag 0x1000000000000000 at +0x18, and the
        // write pointer moved by 0x20.
        c.g[V0][0] = c.lw(r32(c, S5));
        c.sd(r32(c, V0), c.g[V1][0]);
        c.g[V0][0] = c.lw(r32(c, S5));
        c.sd(r32(c, V0).wrapping_add(0x8), 0);
        c.g[V1][0] = c.lw(r32(c, S5));
        c.sd(r32(c, V1).wrapping_add(0x10), 0);
        c.g[A0][0] = c.lw(r32(c, S5));
        c.sd(r32(c, A0).wrapping_add(0x18), c.g[A3][0]);
        c.g[V0][0] = c.lw(r32(c, S5));
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x20));
        c.sw(r32(c, S5), c.g[V0][0]);

        material_section(c)?;
        scissor_section(c)?;
        zbuf_section(c)?;
        test_section(c)?;
        clamp_wrap_s(c)?;
        alpha_wrap_7c(c)?;
        clamp_wrap_t(c)?;
        alpha_wrap_f80(c)?;

        // The last state becomes `state` (a 128-bit unaligned copy of its
        // first quadword, then the words at +0x10), then the finish packet.
        c.cycles += 25;
        c.g[A1][0] = c.g[S5][0];
        c.g[V0][0] = c.g[V0][0] | 0x8000;
        c.g[A0][0] = c.g[SP][0];
        c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.ldl(V1, r32(c, S3).wrapping_add(0x7));
        c.ldr(V1, r32(c, S3));
        c.ldl(A3, r32(c, S3).wrapping_add(0xf));
        c.ldr(A3, r32(c, S3).wrapping_add(0x8));
        c.g[T0][0] = c.lw(r32(c, S3).wrapping_add(0x10));
        c.sdl(V1, r32(c, V0).wrapping_add(0x1caf));
        c.sdr(V1, r32(c, V0).wrapping_add(0x1ca8));
        c.sdl(A3, r32(c, V0).wrapping_add(0x1cb7));
        c.sdr(A3, r32(c, V0).wrapping_add(0x1cb0));
        c.sw(r32(c, V0).wrapping_add(0x1cb8), c.g[T0][0]);
        c.g[A2][0] = 0x1;
        CHG_FINISH.call(c, 0x0036_402c)?;

        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore(c, S5, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The material block: the material index is bits 6..9 of the state's first
/// word. Nothing happens for material 0. Otherwise the last material key
/// (`+0x69cbc`) and layer (`+0x69cc0`) decide which of the three setup modes
/// runs.
pub(crate) fn material_section(c: &mut Cpu) -> Flow {
    'b_363d7c: {
        c.g[V1][0] = c.lw(r32(c, S3));
        c.g[V1][0] = c.g[V1][0] & 0x3c0;
        c.g[A2][0] = sx(r32(c, V1) >> 6);
        let t = c.g[A2][0] == 0u64;
        c.g[V1][0] = 0x6_0000;
        if t {
            break 'b_363d7c;
        }
        'b_363d44: {
            'b_363d04: {
                c.cycles += 10;
                c.g[A0][0] = 0x3fff_0000;
                c.g[V1][0] = c.g[V1][0] | 0x9ca8;
                c.g[A1][0] = c.lw(r32(c, S3).wrapping_add(0xc));
                c.g[V1][0] = sx(r32(c, S4).wrapping_add(r32(c, V1)));
                c.g[A0][0] = c.g[A0][0] | 0xffff;
                c.g[V0][0] = c.lw(r32(c, V1));
                c.g[V0][0] = c.g[V0][0] & 0x3c0;
                c.g[V0][0] = sx(r32(c, V0) >> 6);
                let t = c.g[V0][0] == c.g[A2][0];
                c.g[S0][0] = c.g[A1][0] & c.g[A0][0];
                if t {
                    break 'b_363d04;
                }
                // Mode 0: the material changed.
                c.cycles += 15;
                c.g[V0][0] = 0x6_0000;
                c.g[A0][0] = c.g[S4][0];
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[A2][0] = 0u64;
                c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
                c.g[A3][0] = c.g[S0][0];
                c.sw(r32(c, V0).wrapping_add(0x1cbc), c.g[S0][0]);
                c.g[T0][0] = c.g[S5][0];
                c.sw(r32(c, V0).wrapping_add(0x1cc0), c.g[S1][0]);
                c.g[A1][0] = c.lw(r32(c, S3));
                c.g[A1][0] = c.g[A1][0] & 0x3c0;
                c.g[A1][0] = sx(r32(c, A1) >> 6);
                CHG_MATERIAL_SETUP.call(c, 0x0036_3cfc)?;
                c.g[V0][0] = 0x6_0000;
                break 'b_363d44;
            }
            'b_363d40: {
                // Mode 1: the material kept, the layer changed.
                c.cycles += 6;
                c.g[V0][0] = 0x6_0000;
                c.g[V0][0] = c.g[V0][0] | 0x8000;
                c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
                c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x1cc0));
                let t = c.g[S1][0] == c.g[V1][0];
                c.g[A0][0] = c.g[S4][0];
                if t {
                    break 'b_363d40;
                }
                c.cycles += 9;
                c.sw(r32(c, V0).wrapping_add(0x1cbc), c.g[S0][0]);
                c.sw(r32(c, V0).wrapping_add(0x1cc0), c.g[S1][0]);
                c.g[A2][0] = 0x1;
                c.g[A3][0] = c.g[S0][0];
                c.g[T0][0] = c.g[S5][0];
                c.g[A1][0] = c.lw(r32(c, S3));
                c.g[A1][0] = c.g[A1][0] & 0x3c0;
                c.g[A1][0] = sx(r32(c, A1) >> 6);
                CHG_MATERIAL_SETUP.call(c, 0x0036_3d40)?;
                break 'b_363d40;
            }
            c.cycles += 1;
            c.g[V0][0] = 0x6_0000;
        }
        // Mode 2: the key word changed.
        c.cycles += 5;
        c.g[V0][0] = c.g[V0][0] | 0x8000;
        c.g[V0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x1cbc));
        let t = c.g[V1][0] == c.g[S0][0];
        c.g[A3][0] = c.g[S0][0];
        if t {
            break 'b_363d7c;
        }
        c.cycles += 9;
        c.sw(r32(c, V0).wrapping_add(0x1cc0), c.g[S1][0]);
        c.sw(r32(c, V0).wrapping_add(0x1cbc), c.g[S0][0]);
        c.g[A0][0] = c.g[S4][0];
        c.g[A2][0] = 0x2;
        c.g[T0][0] = c.g[S5][0];
        c.g[A1][0] = c.lw(r32(c, S3));
        c.g[A1][0] = c.g[A1][0] & 0x3c0;
        c.g[A1][0] = sx(r32(c, A1) >> 6);
        CHG_MATERIAL_SETUP.call(c, 0x0036_3d7c)?;
    }
    Ok(())
}

/// The scissor packet: the state's third word (its low five bits) indexes
/// the scissor rectangle table at `self + 0x68000 + 8 * index`, used when the
/// index differs from the last one (`+0x69cc4`).
pub(crate) fn scissor_section(c: &mut Cpu) -> Flow {
    'b_363de8: {
        c.cycles += 13;
        c.g[A0][0] = c.lw(r32(c, S5));
        c.g[V0][0] = 0x6_0000;
        c.sw(r32(c, SP), 0);
        c.g[V0][0] = c.g[V0][0] | 0x8000;
        c.g[V1][0] = sx(r32(c, A0).wrapping_add(0x30));
        c.sw(r32(c, SP).wrapping_add(0x8), c.g[A0][0]);
        c.sw(r32(c, SP).wrapping_add(0x4), c.g[V1][0]);
        c.g[A1][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(0x8));
        c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(0x1cc4));
        c.g[V0][0] = c.g[V0][0] & 0x1f;
        if c.g[V0][0] == c.g[V1][0] {
            c.g[V0][0] = 0x6_0000;
            break 'b_363de8;
        }
        'b_363de4: {
            c.cycles += 2;
            let t = (c.g[V0][0] as i64) < 0;
            c.sw(r32(c, A1).wrapping_add(0x1cc4), c.g[V0][0]);
            if t {
                break 'b_363de4;
            }
            c.cycles += 11;
            c.g[V0][0] = sx(r32(c, V0) << 3);
            c.g[A0][0] = c.g[SP][0];
            c.g[T1][0] = sx(r32(c, A1).wrapping_add(r32(c, V0)));
            c.g[V1][0] = c.g[T1][0];
            c.g[T0][0] = c.lhu(r32(c, T1).wrapping_add(0x2eda));
            c.g[A3][0] = c.g[V1][0];
            c.g[V0][0] = c.g[V1][0];
            c.g[A2][0] = c.lhu(r32(c, A3).wrapping_add(0x2ed8));
            c.g[A1][0] = c.lhu(r32(c, V1).wrapping_add(0x2ed4));
            c.g[A3][0] = c.lhu(r32(c, V0).wrapping_add(0x2ed6));
            CHG_SCISSOR.call(c, 0x0036_3de4)?;
        }
        c.cycles += 1;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// The zbuffer packet, when the zbuffer-enable bit (0x400000 of word 1)
/// changed: two `GsPkt_AddZbuf` calls, for context 0 and then 1, from the
/// zbuffer object at `*(gp + 0x2a90)`.
pub(crate) fn zbuf_section(c: &mut Cpu) -> Flow {
    'b_363e44: {
        c.cycles += 9;
        c.g[V1][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
        c.g[S1][0] = 0x40_0000;
        c.g[S2][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.g[V1][0] & c.g[S1][0];
        c.g[V0][0] = c.lw(r32(c, S2).wrapping_add(0x4));
        c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
        let t = c.g[V0][0] == c.g[V1][0];
        c.g[A3][0] = sx(r32(c, V1) >> 22);
        if t {
            break 'b_363e44;
        }
        c.cycles += 14;
        c.g[S0][0] = c.lw(r32(c, GP).wrapping_add(0x2a90));
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0u64;
        c.g[A1][0] = c.lw(r32(c, S0).wrapping_add(0x5a80));
        c.g[A2][0] = c.lw(r32(c, S0).wrapping_add(0x5a40));
        CHG_ZBUF.call(c, 0x0036_3e24)?;
        c.g[A3][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = c.lw(r32(c, S0).wrapping_add(0x5a40));
        c.g[T0][0] = 0x1;
        c.g[A3][0] = c.g[A3][0] & c.g[S1][0];
        c.g[A1][0] = c.lw(r32(c, S0).wrapping_add(0x5a80));
        c.g[A3][0] = sx(r32(c, A3) >> 22);
        CHG_ZBUF.call(c, 0x0036_3e44)?;
    }
    Ok(())
}

/// The test packets (alpha test and depth test fields of word 1, the two
/// contexts), when the bits 0x1800000, 0x300000 or 0xff000 of word 1 differ
/// from the last state. Nothing is written when none differ.
pub(crate) fn test_section(c: &mut Cpu) -> Flow {
    'b_363ef0: {
        'b_363e90: {
            c.cycles += 7;
            c.g[A1][0] = c.lw(r32(c, S2).wrapping_add(0x4));
            c.g[V0][0] = 0x180_0000;
            c.g[A0][0] = c.lw(r32(c, S3).wrapping_add(0x4));
            c.g[V1][0] = c.g[A1][0] & c.g[V0][0];
            c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
            if c.g[V1][0] != c.g[V0][0] {
                c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
                break 'b_363e90;
            }
            c.cycles += 5;
            c.g[V0][0] = 0x30_0000;
            c.g[V1][0] = c.g[A0][0] & c.g[V0][0];
            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
            if c.g[V0][0] != c.g[V1][0] {
                c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
                break 'b_363e90;
            }
            c.cycles += 6;
            c.g[V0][0] = 0xf0000;
            c.g[V0][0] = c.g[V0][0] | 0xf000;
            c.g[V1][0] = c.g[A0][0] & c.g[V0][0];
            c.g[V0][0] = c.g[A1][0] & c.g[V0][0];
            let t = c.g[V0][0] == c.g[V1][0];
            c.g[V0][0] = 0x6_0000;
            if t {
                break 'b_363ef0;
            }
            c.cycles += 1;
            c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        }
        c.cycles += 24;
        c.g[S0][0] = 0xf0000;
        c.g[S1][0] = 0x180_0000;
        c.g[S0][0] = c.g[S0][0] | 0xf000;
        c.g[A1][0] = c.g[A2][0] & c.g[S1][0];
        c.g[A3][0] = c.g[A2][0] & c.g[S0][0];
        c.g[S2][0] = 0x30_0000;
        c.g[A1][0] = sx(r32(c, A1) >> 23);
        c.g[A2][0] = c.g[A2][0] & c.g[S2][0];
        c.g[A3][0] = sx(r32(c, A3) >> 12);
        c.g[A2][0] = sx(r32(c, A2) >> 20);
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0u64;
        CHG_TEST.call(c, 0x0036_3ec4)?;
        c.g[A2][0] = c.lw(r32(c, S3).wrapping_add(0x4));
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] = 0x1;
        c.g[S0][0] = c.g[A2][0] & c.g[S0][0];
        c.g[S1][0] = c.g[A2][0] & c.g[S1][0];
        c.g[A2][0] = c.g[A2][0] & c.g[S2][0];
        c.g[A1][0] = sx(r32(c, S1) >> 23);
        c.g[A2][0] = sx(r32(c, A2) >> 20);
        c.g[A3][0] = sx(r32(c, S0) >> 12);
        CHG_TEST.call(c, 0x0036_3eec)?;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// The first wrap-mode clamp packet (word 0, bits 2..3), when it differs.
pub(crate) fn clamp_wrap_s(c: &mut Cpu) -> Flow {
    'b_363f1c: {
        c.cycles += 8;
        c.g[V1][0] = c.lw(r32(c, S3));
        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
        c.g[S0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.g[V1][0] & 0xc;
        c.g[V0][0] = c.lw(r32(c, S0));
        c.g[V0][0] = c.g[V0][0] & 0xc;
        let t = c.g[V0][0] == c.g[V1][0];
        c.g[A1][0] = sx(r32(c, V1) >> 2);
        if t {
            break 'b_363f1c;
        }
        c.cycles += 3;
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 0u64;
        CHG_CLAMP.call(c, 0x0036_3f1c)?;
    }
    Ok(())
}

/// The first alpha packet (word 1 bits 2..6 and word 0 bits 12..19): the
/// first check compares the alpha bits; the second skips the packet when the
/// alpha value also matches.
pub(crate) fn alpha_wrap_7c(c: &mut Cpu) -> Flow {
    'b_363f70: {
        'b_363f54: {
            c.cycles += 6;
            c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(0x4));
            c.g[V1][0] = c.lw(r32(c, S0).wrapping_add(0x4));
            c.g[V0][0] = c.g[V0][0] & 0x7c;
            c.g[V1][0] = c.g[V1][0] & 0x7c;
            let t = c.g[V1][0] != c.g[V0][0];
            c.g[A1][0] = sx(r32(c, V0) >> 2);
            if t {
                break 'b_363f54;
            }
            c.cycles += 8;
            c.g[V1][0] = c.lw(r32(c, S0));
            c.g[V0][0] = c.lw(r32(c, S3));
            c.g[V1][0] = sx(r32(c, V1) >> 12);
            c.g[V0][0] = sx(r32(c, V0) >> 12);
            c.g[V1][0] = c.g[V1][0] & 0xff;
            c.g[V0][0] = c.g[V0][0] & 0xff;
            let t = c.g[V1][0] == c.g[V0][0];
            c.g[V0][0] = 0x6_0000;
            if t {
                break 'b_363f70;
            }
        }
        c.cycles += 7;
        c.g[A2][0] = c.lw(r32(c, S3));
        c.g[A0][0] = c.g[SP][0];
        c.g[A3][0] = 0u64;
        c.g[A2][0] = sx(r32(c, A2) >> 12);
        c.g[A2][0] = c.g[A2][0] & 0xff;
        CHG_ALPHA.call(c, 0x0036_3f6c)?;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// The second wrap-mode clamp packet (word 0, bits 4..5), when it differs.
pub(crate) fn clamp_wrap_t(c: &mut Cpu) -> Flow {
    'b_363f9c: {
        c.cycles += 8;
        c.g[V1][0] = c.lw(r32(c, S3));
        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
        c.g[S0][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.g[V1][0] & 0x30;
        c.g[V0][0] = c.lw(r32(c, S0));
        c.g[V0][0] = c.g[V0][0] & 0x30;
        let t = c.g[V0][0] == c.g[V1][0];
        c.g[A1][0] = sx(r32(c, V1) >> 4);
        if t {
            break 'b_363f9c;
        }
        c.cycles += 3;
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 0x1;
        CHG_CLAMP.call(c, 0x0036_3f9c)?;
    }
    Ok(())
}

/// The second alpha packet (word 1 bits 7..11 and word 0 bits 20..27), with
/// the same two checks as `alpha_wrap_7c`.
pub(crate) fn alpha_wrap_f80(c: &mut Cpu) -> Flow {
    'b_363fec: {
        'b_363fd4: {
            c.cycles += 7;
            c.g[V0][0] = c.lw(r32(c, S3).wrapping_add(0x4));
            c.g[V1][0] = c.lw(r32(c, S0).wrapping_add(0x4));
            c.g[V0][0] = c.g[V0][0] & 0xf80;
            c.g[A2][0] = c.lw(r32(c, S3));
            c.g[V1][0] = c.g[V1][0] & 0xf80;
            let t = c.g[V1][0] != c.g[V0][0];
            c.g[A1][0] = sx(r32(c, V0) >> 7);
            if t {
                break 'b_363fd4;
            }
            c.cycles += 7;
            c.g[V0][0] = c.lw(r32(c, S0));
            c.g[V1][0] = sx(r32(c, A2) >> 20);
            c.g[V1][0] = c.g[V1][0] & 0xff;
            c.g[V0][0] = sx(r32(c, V0) >> 20);
            c.g[V0][0] = c.g[V0][0] & 0xff;
            let t = c.g[V0][0] == c.g[V1][0];
            c.g[V0][0] = 0x6_0000;
            if t {
                break 'b_363fec;
            }
        }
        c.cycles += 6;
        c.g[A2][0] = sx(r32(c, A2) >> 20);
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = c.g[A2][0] & 0xff;
        c.g[A3][0] = 0x1;
        CHG_ALPHA.call(c, 0x0036_3fe8)?;
        c.g[V0][0] = 0x6_0000;
    }
    Ok(())
}

/// `GsPkt_AddAlpha` (0x00362478): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn gs_pkt_add_alpha(c: &mut Cpu) {
    if c.pc != 0x00362478 {
        return gs_pkt_add_alpha_resume(c);
    }
    guest(c, |c| {
        'b_36249c: {
            'b_362498: {
                'b_362494: {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[T0][0] = c.g[A0][0];
                    if t {
                        break 'b_362494;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = 0x1;
                        let t = c.g[A3][0] != c.g[V0][0];
                        c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                        if t {
                            break 'b_362498;
                        } else {
                            c.cycles += 2;
                            let t = true;
                            c.g[V0][0] = 0x43;
                            if t {
                                break 'b_36249c;
                            } else {
                                break 'b_362494;
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                break 'b_362498;
            }
            c.cycles += 1;
            c.g[V0][0] = 0x42;
            break 'b_36249c;
        }
        'b_3625a0: {
            c.cycles += 4;
            c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[V0][0] = (c.g[A1][0] < 0x16u64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[V0][0] = 0x490000;
            if t {
                break 'b_3625a0;
            } else {
                'b_36259c: {
                    'b_362594: {
                        'b_362588: {
                            'b_36257c: {
                                'b_362568: {
                                    'b_36255c: {
                                        'b_362550: {
                                            'b_362540: {
                                                'b_362530: {
                                                    'b_362524: {
                                                        'b_362518: {
                                                            'b_36250c: {
                                                                'b_362500: {
                                                                    'b_3624f4: {
                                                                        'b_3624e8: {
                                                                            'b_3624dc: {
                                                                                'b_3624d0: {
                                                                                    c.cycles += 6;
                                                                                    c.g[V1][0] = sx(
                                                                                        (c.g[A1][0]
                                                                                            as u32)
                                                                                            << 2,
                                                                                    );
                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1fb0));
                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                    c.g[A0][0] = c
                                                                                        .lw(
                                                                                        c.g[V1][0]
                                                                                            as u32,
                                                                                    );
                                                                                    let t = c.g[A0]
                                                                                        [0]
                                                                                        as u32;
                                                                                    match t {
0x003624c4 => {
c.cycles += 3;
c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
let t = true;
c.g[V0][0] = 0xaa;
if t {
break 'b_36259c;
} else {
break 'b_3624d0;
}
}
0x003624d0 => {
break 'b_3624d0;
}
0x003624dc => {
break 'b_3624dc;
}
0x003624e8 => {
break 'b_3624e8;
}
0x003624f4 => {
break 'b_3624f4;
}
0x00362500 => {
break 'b_362500;
}
0x0036250c => {
break 'b_36250c;
}
0x00362518 => {
break 'b_362518;
}
0x00362524 => {
break 'b_362524;
}
0x00362530 => {
break 'b_362530;
}
0x00362540 => {
break 'b_362540;
}
0x00362550 => {
break 'b_362550;
}
0x00362568 => {
break 'b_362568;
}
0x0036257c => {
break 'b_36257c;
}
0x00362588 => {
break 'b_362588;
}
0x00362594 => {
break 'b_362594;
}
0x003625a0 => {
break 'b_3625a0;
}
_ => { c.jump_out(t, 0x00362478, 0x003625bc); return Ok(()); }
}
                                                                                }
                                                                                c.cycles += 3;
                                                                                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                                                                                let t = true;
                                                                                c.g[V0][0] = 0x2a;
                                                                                if t {
                                                                                    break 'b_36259c;
                                                                                } else {
                                                                                    break 'b_3624dc;
                                                                                }
                                                                            }
                                                                            c.cycles += 3;
                                                                            c.g[V1][0] = c.lw((c.g
                                                                                [T0][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                            let t = true;
                                                                            c.g[V0][0] = 0x44;
                                                                            if t {
                                                                                break 'b_36259c;
                                                                            } else {
                                                                                break 'b_3624e8;
                                                                            }
                                                                        }
                                                                        c.cycles += 3;
                                                                        c.g[V1][0] = c
                                                                            .lw((c.g[T0][0]
                                                                                as u32)
                                                                                .wrapping_add(0x4));
                                                                        let t = true;
                                                                        c.g[V0][0] = 0x46;
                                                                        if t {
                                                                            break 'b_36259c;
                                                                        } else {
                                                                            break 'b_3624f4;
                                                                        }
                                                                    }
                                                                    c.cycles += 3;
                                                                    c.g[V1][0] = c
                                                                        .lw((c.g[T0][0] as u32)
                                                                            .wrapping_add(0x4));
                                                                    let t = true;
                                                                    c.g[V0][0] = 0x48;
                                                                    if t {
                                                                        break 'b_36259c;
                                                                    } else {
                                                                        break 'b_362500;
                                                                    }
                                                                }
                                                                c.cycles += 3;
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[T0][0] as u32)
                                                                        .wrapping_add(0x4));
                                                                let t = true;
                                                                c.g[V0][0] = 0x81;
                                                                if t {
                                                                    break 'b_36259c;
                                                                } else {
                                                                    break 'b_36250c;
                                                                }
                                                            }
                                                            c.cycles += 3;
                                                            c.g[V1][0] = c.lw((c.g[T0][0] as u32)
                                                                .wrapping_add(0x4));
                                                            let t = true;
                                                            c.g[V0][0] = 0x42;
                                                            if t {
                                                                break 'b_36259c;
                                                            } else {
                                                                break 'b_362518;
                                                            }
                                                        }
                                                        c.cycles += 3;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[T0][0] as u32)
                                                                .wrapping_add(0x4));
                                                        let t = true;
                                                        c.g[V0][0] = 0x89;
                                                        if t {
                                                            break 'b_36259c;
                                                        } else {
                                                            break 'b_362524;
                                                        }
                                                    }
                                                    c.cycles += 3;
                                                    c.g[V1][0] =
                                                        c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                                                    let t = true;
                                                    c.g[V0][0] = 0x6a;
                                                    if t {
                                                        break 'b_36259c;
                                                    } else {
                                                        break 'b_362530;
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.g[V0][0] = c.g[A2][0] << 32;
                                                c.g[A0][0] =
                                                    c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                                                let t = true;
                                                c.g[V1][0] = 0x64;
                                                if t {
                                                    break 'b_36255c;
                                                } else {
                                                    break 'b_362540;
                                                }
                                            }
                                            c.cycles += 4;
                                            c.g[V0][0] = c.g[A2][0] << 32;
                                            c.g[A0][0] =
                                                c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                                            let t = true;
                                            c.g[V1][0] = 0x68;
                                            if t {
                                                break 'b_36255c;
                                            } else {
                                                break 'b_362550;
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[V0][0] = c.g[A2][0] << 32;
                                        c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                                        c.g[V1][0] = 0x88;
                                        break 'b_36255c;
                                    }
                                    c.cycles += 3;
                                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                    let t = true;
                                    c.sd(c.g[A0][0] as u32, c.g[V0][0]);
                                    if t {
                                        break 'b_3625a0;
                                    } else {
                                        break 'b_362568;
                                    }
                                }
                                c.cycles += 5;
                                c.g[V0][0] = 0x80;
                                c.g[V0][0] = c.g[V0][0] << 32;
                                c.g[V0][0] = c.g[V0][0] | 0x68;
                                let t = true;
                                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                                if t {
                                    break 'b_36259c;
                                } else {
                                    break 'b_36257c;
                                }
                            }
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                            let t = true;
                            c.g[V0][0] = 0x98;
                            if t {
                                break 'b_36259c;
                            } else {
                                break 'b_362588;
                            }
                        }
                        c.cycles += 3;
                        c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                        let t = true;
                        c.g[V0][0] = 0x58;
                        if t {
                            break 'b_36259c;
                        } else {
                            break 'b_362594;
                        }
                    }
                    c.cycles += 2;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = 0x49;
                    break 'b_36259c;
                }
                c.cycles += 1;
                c.sd(c.g[V1][0] as u32, c.g[V0][0]);
                break 'b_3625a0;
            }
        }
        c.cycles += 7;
        c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
        c.g[V1][0] = c.lw(c.g[T0][0] as u32);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
        c.sw((c.g[T0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
        let t = c.g[RA][0] as u32;
        c.sw(c.g[T0][0] as u32, c.g[V1][0]);
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `gs_pkt_add_alpha` (converted from the `entries` body): any entry
/// other than 0x00362478, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn gs_pkt_add_alpha_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00362478 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[T0][0] = c.g[A0][0];
                    if t {
                        pc = 0x00362494;
                        continue;
                    }
                    pc = 0x00362480;
                    continue;
                }
                0x00362480 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[A3][0] != c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00362498;
                        continue;
                    }
                    pc = 0x0036248c;
                    continue;
                }
                0x0036248c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x43;
                    if t {
                        pc = 0x0036249c;
                        continue;
                    }
                    pc = 0x00362494;
                    continue;
                }
                0x00362494 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    pc = 0x00362498;
                    continue;
                }
                0x00362498 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x42;
                    pc = 0x0036249c;
                    continue;
                }
                0x0036249c => {
                    c.cycles += 4;
                    c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V0][0] = (c.g[A1][0] < 0x16u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003625a0;
                        continue;
                    }
                    pc = 0x003624ac;
                    continue;
                }
                0x003624ac => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1fb0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003624c4 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0xaa;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x003624d0;
                    continue;
                }
                0x003624d0 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x2a;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x003624dc;
                    continue;
                }
                0x003624dc => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x44;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x003624e8;
                    continue;
                }
                0x003624e8 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x46;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x003624f4;
                    continue;
                }
                0x003624f4 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x48;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x00362500;
                    continue;
                }
                0x00362500 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x81;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x0036250c;
                    continue;
                }
                0x0036250c => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x42;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x00362518;
                    continue;
                }
                0x00362518 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x89;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x00362524;
                    continue;
                }
                0x00362524 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x6a;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x00362530;
                    continue;
                }
                0x00362530 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.g[A2][0] << 32;
                    c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V1][0] = 0x64;
                    if t {
                        pc = 0x0036255c;
                        continue;
                    }
                    pc = 0x00362540;
                    continue;
                }
                0x00362540 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.g[A2][0] << 32;
                    c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V1][0] = 0x68;
                    if t {
                        pc = 0x0036255c;
                        continue;
                    }
                    pc = 0x00362550;
                    continue;
                }
                0x00362550 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[A2][0] << 32;
                    c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = 0x88;
                    pc = 0x0036255c;
                    continue;
                }
                0x0036255c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    let t = true;
                    c.sd(c.g[A0][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x003625a0;
                        continue;
                    }
                    pc = 0x00362568;
                    continue;
                }
                0x00362568 => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x80;
                    c.g[V0][0] = c.g[V0][0] << 32;
                    c.g[V0][0] = c.g[V0][0] | 0x68;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x0036257c;
                    continue;
                }
                0x0036257c => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x98;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x00362588;
                    continue;
                }
                0x00362588 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.g[V0][0] = 0x58;
                    if t {
                        pc = 0x0036259c;
                        continue;
                    }
                    pc = 0x00362594;
                    continue;
                }
                0x00362594 => {
                    c.cycles += 2;
                    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = 0x49;
                    pc = 0x0036259c;
                    continue;
                }
                0x0036259c => {
                    c.cycles += 1;
                    c.sd(c.g[V1][0] as u32, c.g[V0][0]);
                    pc = 0x003625a0;
                    continue;
                }
                0x003625a0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw(c.g[T0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[T0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    let t = c.g[RA][0] as u32;
                    c.sw(c.g[T0][0] as u32, c.g[V1][0]);
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00362478, 0x003625bc);
                    return Ok(());
                }
            }
        }
    });
}

/// `RollerModifier_MemberCtorStub` (0x35cfe8): the member constructor for the
/// body at `this + 0x30`.
pub(crate) const ROLLER_MEMBER_CTOR_STUB: u32 = 0x0035_cfe8;

/// `SphereTree_ctor` (0x32c508): the bounding sphere tree at `this + 0xe0`.
pub(crate) const SPHERE_TREE_CTOR: u32 = 0x0032_c508;

/// `RollerModifier_CopyMatrixBlock` (0x327cc8): copy a 4x4 block into the
/// bounding sphere tree.
pub(crate) const ROLLER_COPY_MATRIX_BLOCK: u32 = 0x0032_7cc8;

/// `Mat4_ToPosQuat` (0x31b748).
pub(crate) const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;

/// `RollerModifier_GetPose` (0x35e770).
pub(crate) const ROLLER_GET_POSE: u32 = 0x0035_e770;

/// `RollerModifier_UpdateInertia` (0x35e248).
pub(crate) const ROLLER_UPDATE_INERTIA: u32 = 0x0035_e248;

/// `RollerModifier_UpdateMomentum` (0x35d288).
pub(crate) const ROLLER_UPDATE_MOMENTUM: u32 = 0x0035_d288;

/// `RollerModifier_InitBody` (0x35dde8).
pub(crate) const ROLLER_INIT_BODY: u32 = 0x0035_dde8;

/// `RollerModifier_LoadBody` (0x35da38), the replay-frame load.
pub(crate) const ROLLER_LOAD_BODY: u32 = 0x0035_da38;

/// `cRollerModifier::cRollerModifier(const tAddRollerData& rdata,
/// const tIntersectInfo* ii, const tCollideInfo* ci)` (0x35da70): build the
/// modifier at `this` (a0). It sets the vtable, constructs the member body at
/// `this + 0x30` and the bounding tree at `this + 0xe0`, copies the matrix
/// block from the intersect info (`ii + 0x48`), derives the body's inverse
/// radius from the rdata (`rdata + 4`) and copies the sample pose from the
/// body at `ii + 0x50` (quad moves and the VU0 transform of the inertia), then
/// computes the pose and inertia and initialises the body with the collide
/// info (`ci`).
pub fn roller_modifier_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 221;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
        let frame_sp = c.g[SP][0] as u32;
        c.g[V0][0] = 0x490000;
        c.sq(16, frame_sp.wrapping_add(0xd0));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x13f8));
        c.g[S0][0] = c.g[A0][0];
        let this = c.g[S0][0] as u32;
        c.sq(21, frame_sp.wrapping_add(0x80));
        c.sq(17, frame_sp.wrapping_add(0xc0));
        c.g[S5][0] = sx(this.wrapping_add(0x30));
        c.sq(18, frame_sp.wrapping_add(0xb0));
        c.g[A0][0] = c.g[S5][0];
        c.sq(19, frame_sp.wrapping_add(0xa0));
        c.g[S2][0] = c.g[A1][0];
        c.sq(20, frame_sp.wrapping_add(0x90));
        c.g[S1][0] = sx(this.wrapping_add(0xe0));
        c.sq(22, frame_sp.wrapping_add(0x70));
        c.g[S4][0] = c.g[A2][0];
        c.sd(frame_sp.wrapping_add(0x60), c.g[RA][0]);
        c.g[S6][0] = c.g[A3][0];
        c.sw(this, c.g[V0][0]);
        c.g[S3][0] = sx(this.wrapping_add(0x4));
        call_ptr(c, ROLLER_MEMBER_CTOR_STUB, 0x0035_dac4)?;

        c.g[V0][0] = 0x490000;
        c.g[A0][0] = c.g[S1][0];
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xf80));
        c.sw(this, c.g[V0][0]);
        call_ptr(c, SPHERE_TREE_CTOR, 0x0035_dad8)?;

        c.sw(this.wrapping_add(0x20), 0);
        c.g[A0][0] = c.g[S1][0];
        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x50));
        c.sw(this.wrapping_add(0xd0), c.g[V0][0]);
        c.g[A1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x48));
        call_ptr(c, ROLLER_COPY_MATRIX_BLOCK, 0x0035_daf0)?;

        c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x4));
        c.g[A0][0] = sx(frame_sp.wrapping_add(0x10));
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 1);
        c.swc1(0, this.wrapping_add(0x8));
        c.g[V1][0] = c.lw(this.wrapping_add(0x178));
        c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x8));
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(1, 3);
        c.swc1(2, this.wrapping_add(0xc));
        c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
        c.div_s(1, 1, 0);
        c.swc1(1, this.wrapping_add(0x70));
        let body = c.g[V1][0] as u32;
        c.lwc1(0, body.wrapping_add(0x2c));
        c.swc1(0, frame_sp);
        c.lwc1(1, body.wrapping_add(0x30));
        c.swc1(1, frame_sp.wrapping_add(0x4));
        c.lwc1(0, body.wrapping_add(0x34));
        c.sw(frame_sp.wrapping_add(0xc), 0);
        c.swc1(0, frame_sp.wrapping_add(0x8));
        // The 12-byte sample (x, y, z, w) is moved with unaligned quad moves.
        c.lq(2, frame_sp);
        c.sq(2, this.wrapping_add(0x2b0));
        c.ldl(2, body.wrapping_add(0x63));
        c.ldr(2, body.wrapping_add(0x5c));
        c.ldl(5, body.wrapping_add(0x6b));
        c.ldr(5, body.wrapping_add(0x64));
        c.ldl(6, body.wrapping_add(0x73));
        c.ldr(6, body.wrapping_add(0x6c));
        c.ldl(7, body.wrapping_add(0x7b));
        c.ldr(7, body.wrapping_add(0x74));
        c.sdl(2, this.wrapping_add(0x287));
        c.sdr(2, this.wrapping_add(0x280));
        c.sdl(5, this.wrapping_add(0x28f));
        c.sdr(5, this.wrapping_add(0x288));
        c.sdl(6, this.wrapping_add(0x297));
        c.sdr(6, this.wrapping_add(0x290));
        c.sdl(7, this.wrapping_add(0x29f));
        c.sdr(7, this.wrapping_add(0x298));
        c.g[V0][0] = c.lw(body.wrapping_add(0x7c));
        c.sw(this.wrapping_add(0x2a0), c.g[V0][0]);
        // Scale the four halves of the sample by 0.5 (f3).
        c.lwc1(5, this.wrapping_add(0x280));
        c.lwc1(7, this.wrapping_add(0x284));
        c.lwc1(8, this.wrapping_add(0x288));
        c.mul_s(5, 5, 3);
        c.lwc1(6, this.wrapping_add(0x28c));
        c.mul_s(7, 7, 3);
        c.lwc1(4, this.wrapping_add(0x290));
        c.mul_s(8, 8, 3);
        c.lwc1(2, this.wrapping_add(0x294));
        c.mul_s(6, 6, 3);
        c.lwc1(0, this.wrapping_add(0x298));
        c.mul_s(4, 4, 3);
        c.lwc1(1, this.wrapping_add(0x29c));
        c.mul_s(2, 2, 3);
        c.mul_s(0, 0, 3);
        c.swc1(5, this.wrapping_add(0x280));
        c.mul_s(1, 1, 3);
        c.swc1(7, this.wrapping_add(0x284));
        c.swc1(8, this.wrapping_add(0x288));
        c.swc1(6, this.wrapping_add(0x28c));
        c.swc1(4, this.wrapping_add(0x290));
        c.swc1(2, this.wrapping_add(0x294));
        c.swc1(0, this.wrapping_add(0x298));
        c.swc1(1, this.wrapping_add(0x29c));
        c.lwc1(0, this.wrapping_add(0x2a0));
        c.g[A1][0] = c.lw(this.wrapping_add(0xd0));
        c.mul_s(0, 0, 3);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
        c.swc1(0, this.wrapping_add(0x2a0));
        call_ptr(c, MAT4_TO_POS_QUAT, 0x0035_dc08)?;

        // Quaternion to matrix (VU0): the pose at sp+0x10 and the sample.
        c.lqc2(4, frame_sp.wrapping_add(0x20));
        c.lqc2(5, this.wrapping_add(0x2b0));
        c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
        c.vu0().opmula(4, 5);
        c.vu0().opmsub(6, 5, 4);
        c.vu0().opmula(4, 6);
        c.vu0().opmsub(7, 6, 4);
        c.vu0().mula(0b1110, 5, Src::Bc(0, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 7, Src::Bc(0, W));
        c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
        c.sqc2(8, frame_sp.wrapping_add(0x30));
        c.g[A0][0] = sx(frame_sp.wrapping_add(0x30));
        c.lq(2, frame_sp.wrapping_add(0x30));
        c.g[A1][0] = c.g[S0][0];
        c.sq(2, frame_sp);
        c.lqc2(4, frame_sp.wrapping_add(0x20));
        c.lqc2(5, frame_sp);
        c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
        c.vu0().opmula(4, 5);
        c.vu0().opmsub(6, 5, 4);
        c.vu0().opmula(4, 6);
        c.vu0().opmsub(7, 6, 4);
        c.vu0().mula(0b1110, 5, Src::Bc(0, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 6, Src::Bc(4, W));
        c.vu0().madda(0b1110, 7, Src::Bc(0, W));
        c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
        c.sqc2(8, frame_sp.wrapping_add(0x50));
        c.lq(2, frame_sp.wrapping_add(0x50));
        c.sq(2, frame_sp.wrapping_add(0x40));
        c.lqc2(3, frame_sp.wrapping_add(0x10));
        c.lqc2(4, frame_sp.wrapping_add(0x40));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame_sp.wrapping_add(0x10));
        c.lq(2, frame_sp.wrapping_add(0x10));
        c.lq(3, frame_sp.wrapping_add(0x20));
        c.sq(2, this.wrapping_add(0x30));
        c.sq(3, this.wrapping_add(0x40));
        call_ptr(c, ROLLER_GET_POSE, 0x0035_dcac)?;

        // Pose matrix into the body's transform block at +0x240.
        c.g[V0][0] = sx(this.wrapping_add(0x240));
        c.lqc2(4, frame_sp.wrapping_add(0x40));
        c.lqc2(3, frame_sp.wrapping_add(0x30));
        c.vu0().add(0b1110, 1, 0, Src::Bc(0, W));
        c.vu0().add(0b1110, 5, 4, Src::Vec(4));
        c.vu0().sub(0b0001, 10, 10, Src::Vec(10));
        c.vu0().sub(0b0001, 11, 11, Src::Vec(11));
        c.vu0().sub(0b0001, 12, 12, Src::Vec(12));
        c.vu0().mul(0b1110, 6, 5, Src::Vec(4));
        c.vu0().mul(0b1110, 7, 5, Src::Bc(4, W));
        c.vu0().opmula(5, 4);
        c.vu0().madd(0b1110, 8, 0, Src::Vec(0));
        c.vu0().suba(0b1000, 1, Src::Bc(6, Y));
        c.vu0().msub(0b1000, 10, 1, Src::Bc(6, Z));
        c.vu0().suba(0b0100, 1, Src::Bc(6, Z));
        c.vu0().msub(0b0100, 11, 1, Src::Bc(6, X));
        c.vu0().suba(0b0010, 1, Src::Bc(6, X));
        c.vu0().msub(0b0010, 12, 1, Src::Bc(6, Y));
        c.vu0().adda(0b0100, 0, Src::Bc(8, Z));
        c.vu0().madd(0b0100, 10, 1, Src::Bc(7, Z));
        c.vu0().adda(0b0010, 0, Src::Bc(8, X));
        c.vu0().madd(0b0010, 11, 1, Src::Bc(7, X));
        c.vu0().adda(0b0100, 0, Src::Bc(8, X));
        c.vu0().msub(0b0100, 12, 1, Src::Bc(7, X));
        c.vu0().adda(0b0010, 0, Src::Bc(8, Y));
        c.vu0().msub(0b0010, 10, 1, Src::Bc(7, Y));
        c.vu0().adda(0b1000, 0, Src::Bc(8, Z));
        c.vu0().msub(0b1000, 11, 1, Src::Bc(7, Z));
        c.vu0().adda(0b1000, 0, Src::Bc(8, Y));
        c.vu0().madd(0b1000, 12, 1, Src::Bc(7, Y));
        let pose = c.g[V0][0] as u32;
        c.sqc2(3, pose.wrapping_add(0x30));
        c.sqc2(10, pose);
        c.sqc2(11, pose.wrapping_add(0x10));
        c.sqc2(12, pose.wrapping_add(0x20));

        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, ROLLER_UPDATE_INERTIA, 0x0035_dd3c)?;
        c.g[A0][0] = c.g[S5][0];
        call_ptr(c, ROLLER_UPDATE_MOMENTUM, 0x0035_dd44)?;

        // Default damping and limits from the globals, then the body init.
        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x29fc));
        c.g[A3][0] = 0xffff_ffff_ffff_0000;
        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x29f8));
        c.g[A3][0] = c.g[A3][0] | 0xffdf;
        c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x29f4));
        c.g[T0][0] = 0xffff_ffff_ffff_0000;
        c.swc1(0, this.wrapping_add(0x14));
        c.g[T0][0] = c.g[T0][0] | 0xfffd;
        c.swc1(1, this.wrapping_add(0x18));
        c.g[A1][0] = c.g[S6][0];
        c.swc1(2, this.wrapping_add(0x1c));
        c.g[A2][0] = c.g[S4][0];
        c.sw(this.wrapping_add(0x10), 0);
        c.g[A0][0] = c.g[S0][0];
        c.g[V1][0] = c.lw(this.wrapping_add(0xd0));
        let owner_body = c.g[V1][0] as u32;
        c.g[V0][0] = c.lw(owner_body.wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
        c.g[V0][0] = c.g[V0][0] | 0x40;
        c.sw(owner_body.wrapping_add(0x8), c.g[V0][0]);
        c.g[A3][0] = c.lw(this.wrapping_add(0xd0));
        let a3_body = c.g[A3][0] as u32;
        c.g[V0][0] = c.lw(a3_body.wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
        c.g[V0][0] = c.g[V0][0] | 0x4;
        c.sw(a3_body.wrapping_add(0x8), c.g[V0][0]);
        c.g[V1][0] = c.lw(this.wrapping_add(0xd0));
        let v1_body = c.g[V1][0] as u32;
        c.g[V0][0] = c.lw(v1_body.wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] | 0x1;
        c.sw(v1_body.wrapping_add(0x8), c.g[V0][0]);
        call_ptr(c, ROLLER_INIT_BODY, 0x0035_ddb8)?;

        c.g[V0][0] = c.g[S0][0];
        c.lq(17, frame_sp.wrapping_add(0xc0));
        c.lq(16, frame_sp.wrapping_add(0xd0));
        c.lq(18, frame_sp.wrapping_add(0xb0));
        c.lq(19, frame_sp.wrapping_add(0xa0));
        c.lq(20, frame_sp.wrapping_add(0x90));
        c.lq(21, frame_sp.wrapping_add(0x80));
        c.lq(22, frame_sp.wrapping_add(0x70));
        c.g[RA][0] = c.ld(frame_sp.wrapping_add(0x60));
        c.g[SP][0] = sx(frame_sp.wrapping_add(0xe0));
        ret(c);
        Ok(())
    })
}

/// `cRollerModifier::cRollerModifier(cReplayFramePtr* s)` (0x35df70): the
/// replay-frame constructor. It builds the same member body and bounding tree
/// as [`roller_modifier_ctor`], loads the body from the replay frame
/// (`RollerModifier_LoadBody`), copies the sample and the matrix block from
/// the frame's record (`*s` at `+0x50`, `+0x48`), recomputes the pose and the
/// inertia, and returns the object in `v0`.
pub fn roller_modifier_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 156;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        let frame_sp = c.g[SP][0] as u32;
        c.g[V0][0] = 0x490000;
        c.sq(16, frame_sp.wrapping_add(0x70));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x13f8));
        c.g[S0][0] = c.g[A0][0];
        let this = c.g[S0][0] as u32;
        c.sq(19, frame_sp.wrapping_add(0x40));
        c.sq(17, frame_sp.wrapping_add(0x60));
        c.g[S3][0] = sx(this.wrapping_add(0x30));
        c.sq(18, frame_sp.wrapping_add(0x50));
        c.g[S1][0] = c.g[A1][0];
        c.sd(frame_sp.wrapping_add(0x30), c.g[RA][0]);
        c.g[A0][0] = c.g[S3][0];
        c.sw(this, c.g[V0][0]);
        c.g[S2][0] = sx(this.wrapping_add(0xe0));
        call_ptr(c, ROLLER_MEMBER_CTOR_STUB, 0x0035_dfac)?;

        c.g[V1][0] = 0x490000;
        c.g[A0][0] = c.g[S2][0];
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xf80));
        c.sw(this, c.g[V1][0]);
        call_ptr(c, SPHERE_TREE_CTOR, 0x0035_dfc0)?;

        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, ROLLER_LOAD_BODY, 0x0035_dfcc)?;

        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        c.g[A2][0] = 0x28;
        c.g[A1][0] = sx(this.wrapping_add(0x4));
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
        c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
        let t = c.g[A3][0] as u32;
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0035_dfe8)?;

        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x18));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
        let t = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0035_dffc)?;

        c.sw(this.wrapping_add(0xd0), c.g[V0][0]);
        call_ptr(c, 0x002d_1bd8, 0x0035_e004)?; // World_GetInstance
        c.g[A1][0] = c.lw(this.wrapping_add(0xd0));
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x003a_6cd8, 0x0035_e010)?; // World_GetObjectSectionData_2
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x003a_6ce8, 0x0035_e01c)?; // World_GetSphereTreeAt
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, ROLLER_COPY_MATRIX_BLOCK, 0x0035_e028)?;

        c.g[V1][0] = c.lw(this.wrapping_add(0x178));
        c.g[A1][0] = c.g[S0][0];
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(1, 2);
        c.g[A0][0] = sx(frame_sp.wrapping_add(0x10));
        let body = c.g[V1][0] as u32;
        c.lwc1(0, body.wrapping_add(0x2c));
        c.swc1(0, frame_sp);
        c.lwc1(1, body.wrapping_add(0x30));
        c.swc1(1, frame_sp.wrapping_add(0x4));
        c.lwc1(0, body.wrapping_add(0x34));
        c.sw(frame_sp.wrapping_add(0xc), 0);
        c.swc1(0, frame_sp.wrapping_add(0x8));
        c.lq(2, frame_sp);
        c.sq(2, this.wrapping_add(0x2b0));
        c.ldl(2, body.wrapping_add(0x63));
        c.ldr(2, body.wrapping_add(0x5c));
        c.ldl(6, body.wrapping_add(0x6b));
        c.ldr(6, body.wrapping_add(0x64));
        c.ldl(7, body.wrapping_add(0x73));
        c.ldr(7, body.wrapping_add(0x6c));
        c.ldl(8, body.wrapping_add(0x7b));
        c.ldr(8, body.wrapping_add(0x74));
        c.sdl(2, this.wrapping_add(0x287));
        c.sdr(2, this.wrapping_add(0x280));
        c.sdl(6, this.wrapping_add(0x28f));
        c.sdr(6, this.wrapping_add(0x288));
        c.sdl(7, this.wrapping_add(0x297));
        c.sdr(7, this.wrapping_add(0x290));
        c.sdl(8, this.wrapping_add(0x29f));
        c.sdr(8, this.wrapping_add(0x298));
        c.g[V0][0] = c.lw(body.wrapping_add(0x7c));
        c.sw(this.wrapping_add(0x2a0), c.g[V0][0]);
        // Scale the sample halves by 0.5 (f2).
        c.lwc1(6, this.wrapping_add(0x280));
        c.lwc1(8, this.wrapping_add(0x284));
        c.lwc1(9, this.wrapping_add(0x288));
        c.mul_s(6, 6, 2);
        c.lwc1(7, this.wrapping_add(0x28c));
        c.mul_s(8, 8, 2);
        c.lwc1(5, this.wrapping_add(0x290));
        c.mul_s(9, 9, 2);
        c.lwc1(4, this.wrapping_add(0x294));
        c.mul_s(7, 7, 2);
        c.lwc1(3, this.wrapping_add(0x298));
        c.mul_s(5, 5, 2);
        c.lwc1(1, this.wrapping_add(0x29c));
        c.mul_s(4, 4, 2);
        c.lwc1(0, this.wrapping_add(0x2a0));
        c.mul_s(3, 3, 2);
        c.mul_s(1, 1, 2);
        c.swc1(6, this.wrapping_add(0x280));
        c.mul_s(0, 0, 2);
        c.swc1(8, this.wrapping_add(0x284));
        c.swc1(9, this.wrapping_add(0x288));
        c.swc1(7, this.wrapping_add(0x28c));
        c.swc1(5, this.wrapping_add(0x290));
        c.swc1(4, this.wrapping_add(0x294));
        c.swc1(3, this.wrapping_add(0x298));
        c.swc1(1, this.wrapping_add(0x29c));
        c.swc1(0, this.wrapping_add(0x2a0));
        call_ptr(c, ROLLER_GET_POSE, 0x0035_e118)?;

        c.g[A1][0] = sx(this.wrapping_add(0x240));
        c.lqc2(4, frame_sp.wrapping_add(0x20));
        c.lqc2(3, frame_sp.wrapping_add(0x10));
        c.vu0().add(0b1110, 1, 0, Src::Bc(0, W));
        c.vu0().add(0b1110, 5, 4, Src::Vec(4));
        c.vu0().sub(0b0001, 10, 10, Src::Vec(10));
        c.vu0().sub(0b0001, 11, 11, Src::Vec(11));
        c.vu0().sub(0b0001, 12, 12, Src::Vec(12));
        c.vu0().mul(0b1110, 6, 5, Src::Vec(4));
        c.vu0().mul(0b1110, 7, 5, Src::Bc(4, W));
        c.vu0().opmula(5, 4);
        c.vu0().madd(0b1110, 8, 0, Src::Vec(0));
        c.vu0().suba(0b1000, 1, Src::Bc(6, Y));
        c.vu0().msub(0b1000, 10, 1, Src::Bc(6, Z));
        c.vu0().suba(0b0100, 1, Src::Bc(6, Z));
        c.vu0().msub(0b0100, 11, 1, Src::Bc(6, X));
        c.vu0().suba(0b0010, 1, Src::Bc(6, X));
        c.vu0().msub(0b0010, 12, 1, Src::Bc(6, Y));
        c.vu0().adda(0b0100, 0, Src::Bc(8, Z));
        c.vu0().madd(0b0100, 10, 1, Src::Bc(7, Z));
        c.vu0().adda(0b0010, 0, Src::Bc(8, X));
        c.vu0().madd(0b0010, 11, 1, Src::Bc(7, X));
        c.vu0().adda(0b0100, 0, Src::Bc(8, X));
        c.vu0().msub(0b0100, 12, 1, Src::Bc(7, X));
        c.vu0().adda(0b0010, 0, Src::Bc(8, Y));
        c.vu0().msub(0b0010, 10, 1, Src::Bc(7, Y));
        c.vu0().adda(0b1000, 0, Src::Bc(8, Z));
        c.vu0().msub(0b1000, 11, 1, Src::Bc(7, Z));
        c.vu0().adda(0b1000, 0, Src::Bc(8, Y));
        c.vu0().madd(0b1000, 12, 1, Src::Bc(7, Y));
        let pose = c.g[A1][0] as u32;
        c.sqc2(3, pose.wrapping_add(0x30));
        c.sqc2(10, pose);
        c.sqc2(11, pose.wrapping_add(0x10));
        c.sqc2(12, pose.wrapping_add(0x20));
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 12);
        c.g[A0][0] = c.g[S2][0];
        call_ptr(c, 0x0032_c648, 0x0035_e1b0)?; // SphereTree_SetTransform
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, ROLLER_UPDATE_INERTIA, 0x0035_e1b8)?;
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, ROLLER_UPDATE_MOMENTUM, 0x0035_e1c0)?;

        c.g[V0][0] = c.g[S0][0];
        c.lq(17, frame_sp.wrapping_add(0x60));
        c.lq(16, frame_sp.wrapping_add(0x70));
        c.lq(18, frame_sp.wrapping_add(0x50));
        c.lq(19, frame_sp.wrapping_add(0x40));
        c.g[RA][0] = c.ld(frame_sp.wrapping_add(0x30));
        c.g[SP][0] = sx(frame_sp.wrapping_add(0x80));
        ret(c);
        Ok(())
    })
}

/// `cRollerModifier::collide(void)` (0x35edc8): one collision step of a roller
/// against the world. It builds a temporary bounding tree at the stack, finds
/// the closest contact of the roller's nash (`World_GetNash`) within the
/// radius, moves the roller out of the contact (`RollerModifier_Translate`,
/// `RollerModifier_ResolveContact`) and updates the contact's depth and
/// timer, then destroys the temporary tree.
pub fn roller_modifier_collide(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1a0));
        let frame_sp = c.g[SP][0] as u32;
        c.g[A2][0] = 0x1;
        c.sq(18, frame_sp.wrapping_add(0x160));
        c.sq(16, frame_sp.wrapping_add(0x180));
        c.g[S2][0] = c.g[A0][0];
        let this = c.g[S2][0] as u32;
        c.sq(17, frame_sp.wrapping_add(0x170));
        c.g[S0][0] = sx(frame_sp.wrapping_add(0x80));
        c.g[S1][0] = sx(this.wrapping_add(0xe0));
        c.sq(19, frame_sp.wrapping_add(0x150));
        c.swc1(21, frame_sp.wrapping_add(0x198));
        c.g[A0][0] = c.g[S0][0];
        c.swc1(20, frame_sp.wrapping_add(0x190));
        c.g[A1][0] = c.g[S1][0];
        c.sd(frame_sp.wrapping_add(0x140), c.g[RA][0]);
        c.g[S3][0] = c.g[S0][0];
        call_ptr(c, 0x0033_03f0, 0x0035_ee08)?; // CollSphereTree_ctor

        c.mtc1(0, 21);
        call_ptr(c, 0x002d_1be0, 0x0035_ee14)?; // World_GetNash
        c.g[A0][0] = c.g[V0][0];
        c.g[A3][0] = sx(this.wrapping_add(0x2c0));
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x0033_6850, 0x0035_ee28)?; // Nash_FindClosestContact
        c.mov_s(20, 0);
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0032_c5a8, 0x0035_ee34)?; // SphereTree_GetHalfLeafRadius
        c.sub_s(20, 20, 0);
        c.c_lt_s(21, 20);
        let t = !c.fcc();
        c.g[A0][0] = c.g[S2][0];
        'b088: {
            'b084: {
                if t {
                    break 'b084;
                }
                c.cycles += 110;
                c.g[AT][0] = 0x4000_0000;
                c.mtc1(1, 0);
                c.g[A1][0] = sx(frame_sp.wrapping_add(0xf0));
                c.add_s(0, 20, 0);
                c.mfc1(3, 0);
                c.lqc2(4, frame_sp.wrapping_add(0x10));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame_sp.wrapping_add(0x100));
                c.lq(2, frame_sp.wrapping_add(0x100));
                c.sq(2, frame_sp.wrapping_add(0xf0));
                call_ptr(c, 0x0035_ed90, 0x0035_ee78)?; // RollerModifier_Translate
                c.lwc1(10, (c.g[GP][0] as u32).wrapping_sub(0x29d4));
                c.g[A0][0] = sx(this.wrapping_add(0x30));
                c.mfc1(3, 10);
                c.lqc2(4, this.wrapping_add(0x60));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame_sp.wrapping_add(0x110));
                c.lq(2, frame_sp.wrapping_add(0x110));
                c.lwc1(4, this.wrapping_add(0x80));
                c.sq(2, this.wrapping_add(0x60));
                c.lwc1(9, this.wrapping_add(0x8c));
                c.lwc1(1, this.wrapping_add(0x60));
                c.lwc1(5, this.wrapping_add(0x64));
                c.lwc1(2, this.wrapping_add(0x84));
                c.mul_s(4, 4, 1);
                c.lwc1(6, this.wrapping_add(0x90));
                c.mul_s(9, 9, 5);
                c.lwc1(0, this.wrapping_add(0x88));
                c.mul_s(2, 2, 1);
                c.lwc1(3, this.wrapping_add(0x94));
                c.mul_s(6, 6, 5);
                c.mul_s(0, 0, 1);
                c.lwc1(7, this.wrapping_add(0x68));
                c.mul_s(3, 3, 5);
                c.lwc1(8, this.wrapping_add(0x98));
                c.lwc1(5, this.wrapping_add(0x9c));
                c.add_s(2, 2, 6);
                c.lwc1(1, this.wrapping_add(0xa0));
                c.add_s(4, 4, 9);
                c.add_s(0, 0, 3);
                c.lwc1(6, this.wrapping_add(0x6c));
                c.mul_s(1, 1, 7);
                c.sq(2, frame_sp.wrapping_add(0x100));
                c.mul_s(8, 8, 7);
                c.swc1(6, frame_sp.wrapping_add(0x13c));
                c.mul_s(5, 5, 7);
                c.add_s(0, 0, 1);
                c.add_s(4, 4, 8);
                c.add_s(2, 2, 5);
                c.swc1(0, frame_sp.wrapping_add(0x138));
                c.swc1(4, frame_sp.wrapping_add(0x130));
                c.swc1(2, frame_sp.wrapping_add(0x134));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, this.wrapping_add(0xc0));
                c.sq(2, frame_sp.wrapping_add(0x120));
                c.mfc1(3, 10);
                c.lqc2(4, this.wrapping_add(0xb0));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame_sp.wrapping_add(0x110));
                c.lq(2, frame_sp.wrapping_add(0x110));
                c.sq(2, frame_sp.wrapping_add(0x100));
                c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x40));
                c.mfc1(2, 0);
                c.qmtc2(2, 3);
                c.vu0().div(0, 3, 3, 0);
                c.lqc2(4, frame_sp.wrapping_add(0x100));
                c.vu0().waitq();
                c.vu0().mul(0b1111, 4, 4, Src::Q);
                c.sqc2(4, frame_sp.wrapping_add(0x120));
                c.lq(3, frame_sp.wrapping_add(0x120));
                c.lq(2, frame_sp.wrapping_add(0x100));
                c.sq(3, this.wrapping_add(0x50));
                c.sq(2, this.wrapping_add(0xb0));
                c.sq(3, frame_sp.wrapping_add(0x110));
                c.lqc2(3, frame_sp);
                c.lqc2(4, this.wrapping_add(0x30));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame_sp.wrapping_add(0x130));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, frame_sp.wrapping_add(0x120));
                c.lqc2(4, this.wrapping_add(0xc0));
                c.lqc2(5, frame_sp.wrapping_add(0x120));
                c.vu0().opmula(4, 5);
                c.vu0().opmsub(6, 5, 4);
                c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                c.sqc2(6, frame_sp.wrapping_add(0x130));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, frame_sp.wrapping_add(0x110));
                c.lqc2(3, this.wrapping_add(0xb0));
                c.lqc2(4, frame_sp.wrapping_add(0x110));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame_sp.wrapping_add(0x130));
                c.lq(2, frame_sp.wrapping_add(0x130));
                c.sq(2, frame_sp.wrapping_add(0x100));
                c.lqc2(3, frame_sp.wrapping_add(0x100));
                c.lqc2(5, frame_sp.wrapping_add(0x10));
                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                c.qmfc2(3, 4);
                c.mtc1(3, 0);
                c.c_lt_s(0, 21);
                if !c.fcc() {
                    c.g[A0][0] = c.g[S3][0];
                    break 'b088;
                }
                'b044: {
                    c.cycles += 16;
                    c.lwc1(0, this.wrapping_add(0x1c));
                    c.lqc2(3, this.wrapping_add(0xb0));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().sqrt(4, 0);
                    c.vu0().waitq();
                    c.cfc2(2, 22);
                    c.mtc1(2, 1);
                    c.lwc1(12, this.wrapping_add(0x14));
                    c.c_lt_s(1, 0);
                    let t = !c.fcc();
                    c.lwc1(13, this.wrapping_add(0x18));
                    if t {
                        break 'b044;
                    }
                    c.cycles += 1;
                    c.mov_s(12, 21);
                }
                c.cycles += 13;
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = sx(frame_sp.wrapping_add(0x10));
                call_ptr(c, 0x0035_d4a0, 0x0035_f050)?; // RollerModifier_ResolveContact
                c.lwc1(0, this.wrapping_add(0x28));
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x29d0));
                c.lwc1(3, this.wrapping_add(0x20));
                c.g[AT][0] = 0x40a0_0000;
                c.mtc1(1, 1);
                c.add_s(0, 0, 2);
                c.c_lt_s(1, 3);
                let t = !c.fcc();
                c.swc1(0, this.wrapping_add(0x28));
                if t {
                    break 'b084;
                }
                c.cycles += 3;
                c.g[AT][0] = 0x4120_0000;
                c.mtc1(1, 0);
                c.swc1(0, this.wrapping_add(0x20));
            }
            c.cycles += 1;
            c.g[A0][0] = c.g[S3][0];
        }
        c.cycles += 11;
        c.g[RA][0] = sx(0x0035_f090);
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x0033_04e8, 0x0035_f090)?; // CollSphereTree_dtor
        c.lq(16, frame_sp.wrapping_add(0x180));
        c.lq(17, frame_sp.wrapping_add(0x170));
        c.lq(18, frame_sp.wrapping_add(0x160));
        c.lq(19, frame_sp.wrapping_add(0x150));
        c.g[RA][0] = c.ld(frame_sp.wrapping_add(0x140));
        c.lwc1(21, frame_sp.wrapping_add(0x198));
        c.lwc1(20, frame_sp.wrapping_add(0x190));
        c.g[SP][0] = sx(frame_sp.wrapping_add(0x1a0));
        ret(c);
        Ok(())
    })
}

/// `void VramHeap_FreeTextureBlocks(VramHeap* heap, int index)` (0x366e30):
/// the texture block in slot `index` of the heap's table (the table pointer
/// at `heap+0x23e8`, 4 bytes per slot) gives up its two sub-blocks. Each id
/// stored at `+0x30` and `+0x34` that is non-negative is freed with
/// `VramHeap_FreeBlock(heap, id)`; a negative id is an empty sub-block.
pub fn vram_heap_free_texture_blocks_port(c: &mut Cpu) {
    const FREE_BLOCK: Callee = Callee {
        addr: 0x0036_63d8,
        f: ee::s12::f_003663d8,
    };
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x30);
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        let heap = c.g[S0][0] as u32;
        c.g[V0][0] = Addr(heap.wrapping_add(0x23e8)).lw(c);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[S1][0] = Addr(c.g[A1][0] as u32).lw(c);
        let blk = c.g[S1][0] as u32;
        c.g[A1][0] = Addr(blk.wrapping_add(0x30)).lw(c);
        if (c.g[A1][0] as i64) >= 0 {
            c.cycles += 3;
            FREE_BLOCK.call(c, 0x0036_6e68)?;
        }
        let blk = c.g[S1][0] as u32;
        c.g[A1][0] = Addr(blk.wrapping_add(0x34)).lw(c);
        c.cycles += 2;
        if (c.g[A1][0] as i64) >= 0 {
            c.cycles += 3;
            c.g[A0][0] = c.g[S0][0];
            FREE_BLOCK.call(c, 0x0036_6e7c)?;
        }
        frame.restore(c, S0, 0x20);
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

/// `void VramHeap_EvictRange(VramHeap* h, int size, int skip_a, int skip_b, int
/// level)` (0x3669f0): slides a window over the heap's address-ordered block
/// chain looking for the cheapest run of blocks (>= `size` bytes, no locked
/// block, owner neither `skip_a` nor `skip_b`, cost from the owner table at
/// 0x53ab80), then frees every used block of that run (`VramHeap_FreeBlock`
/// for each, collected in a 292-entry frame array first).
pub fn vram_heap_evict_range(c: &mut Cpu) {
    guest(c, |c| -> Flow {
        'b_366a90: {
            'b_366a8c: {
                c.cycles += 15;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4d0));
                c.g[V0][0] = 0x1c;
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x4a0));
                c.g[T7][0] = 0x7fff0000;
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x4c0));
                c.g[S2][0] = c.g[A0][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x4b0));
                c.g[T8][0] = 0xffffffffffffffff;
                c.sd((c.g[SP][0] as u32).wrapping_add(0x490), c.g[RA][0]);
                c.g[T7][0] = c.g[T7][0] | 0xffff;
                c.g[T2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x23c0));
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                c.mult(0, 2, 10, 2);
                let t = (c.g[T2][0] as i64) < 0;
                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                if t {
                    break 'b_366a8c;
                } else {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V0][0] = c.g[V1][0] & 0x1;
                    let t = c.g[V0][0] == 0u64;
                    c.g[T3][0] = c.g[T2][0];
                    if t {
                        break 'b_366a90;
                    } else {
                        c.cycles += 3;
                        c.g[T1][0] = 0x1c;
                        c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32 >> 1) as u32);
                        'l_366a48: loop {
                            'b_366a6c: {
                                c.cycles += 3;
                                c.g[V0][0] = c.g[V0][0] & 0x1;
                                if c.g[V0][0] != 0u64 {
                                    c.g[T2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
                                    break 'b_366a6c;
                                } else {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                    if c.g[V0][0] == c.g[A2][0] {
                                        c.g[T2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
                                        break 'b_366a6c;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] != c.g[A3][0];
                                        c.g[T3][0] = c.g[T2][0];
                                        if t {
                                            break 'b_366a90;
                                        } else {
                                            c.cycles += 1;
                                            c.g[T2][0] =
                                                c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
                                            break 'b_366a6c;
                                        }
                                    }
                                }
                            }
                            c.cycles += 4;
                            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                            c.mult(0, 2, 10, 9);
                            let t = (c.g[T2][0] as i64) < 0;
                            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            if t {
                                break 'b_366a8c;
                            } else {
                                c.cycles += 4;
                                c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                c.g[V0][0] = c.g[V1][0] & 0x1;
                                let t = c.g[V0][0] != 0u64;
                                c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32 >> 1) as u32);
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x00366a48);
                                    }
                                    continue 'l_366a48;
                                } else {
                                    break 'b_366a8c;
                                }
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[T3][0] = c.g[T2][0];
            break 'b_366a90;
        }
        'b_366c28: {
            'b_366c24: {
                c.cycles += 4;
                c.g[T4][0] = c.g[A0][0];
                c.g[T6][0] = 0u64;
                let t = (c.g[T2][0] as i64) < 0;
                c.g[T5][0] = 0u64;
                if t {
                    break 'b_366c24;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = 0x540000;
                    c.g[S0][0] = 0x1c;
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5480));
                    'l_366ab0: loop {
                        'b_366c14: {
                            'b_366b1c: {
                                c.cycles += 3;
                                c.g[V0][0] = ((c.g[T6][0] as i64) < (c.g[A1][0] as i64)) as u64;
                                if c.g[V0][0] != 0u64 {
                                    c.g[V0][0] = c.lw(c.g[T4][0] as u32);
                                    break 'b_366b1c;
                                } else {
                                    'b_366ad0: {
                                        c.cycles += 3;
                                        c.g[V0][0] =
                                            ((c.g[T5][0] as i64) < (c.g[T7][0] as i64)) as u64;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                        if t {
                                            break 'b_366ad0;
                                        } else {
                                            c.cycles += 2;
                                            c.g[T8][0] = c.g[T2][0];
                                            c.g[T7][0] = c.g[T5][0];
                                            break 'b_366ad0;
                                        }
                                    }
                                    'b_366b0c: {
                                        'b_366b08: {
                                            c.cycles += 7;
                                            c.g[T2][0] =
                                                c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
                                            c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                            c.g[T1][0] =
                                                sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[S1][0] as u32));
                                            c.g[V1][0] = c.g[V1][0] & 0x1;
                                            let t = c.g[V1][0] == 0u64;
                                            c.g[T6][0] =
                                                sx((c.g[T6][0] as u32)
                                                    .wrapping_sub(c.g[T2][0] as u32));
                                            if t {
                                                break 'b_366b08;
                                            } else {
                                                c.cycles += 4;
                                                c.g[V0][0] = c.lw(c.g[T1][0] as u32);
                                                c.g[V0][0] = ((c.g[T0][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                if c.g[V0][0] == 0u64 {
                                                    c.g[T2][0] = c
                                                        .lw((c.g[A0][0] as u32).wrapping_add(0x10));
                                                    break 'b_366b0c;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                                                    c.mult(0, 2, 10, 2);
                                                    c.g[T5][0] = sx((c.g[T5][0] as u32)
                                                        .wrapping_sub(c.g[V0][0] as u32));
                                                    break 'b_366b08;
                                                }
                                            }
                                        }
                                        c.cycles += 1;
                                        c.g[T2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
                                        break 'b_366b0c;
                                    }
                                    c.cycles += 4;
                                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                                    c.mult(0, 2, 10, 16);
                                    let t = true;
                                    c.g[A0][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    if t {
                                        break 'b_366c14;
                                    } else {
                                        break 'b_366b1c;
                                    }
                                }
                            }
                            'b_366bd4: {
                                'b_366bcc: {
                                    c.cycles += 4;
                                    c.g[V1][0] = c.g[V0][0];
                                    c.g[V0][0] = c.g[V0][0] & 0x1;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32 >> 1) as u32);
                                    if t {
                                        break 'b_366bcc;
                                    } else {
                                        'b_366b50: {
                                            c.cycles += 3;
                                            c.g[V0][0] = c.g[V0][0] & 0x1;
                                            if c.g[V0][0] != 0u64 {
                                                c.g[T2][0] =
                                                    c.lw((c.g[T4][0] as u32).wrapping_add(0x10));
                                                break 'b_366b50;
                                            } else {
                                                c.cycles += 3;
                                                c.g[V0][0] =
                                                    c.lw((c.g[T4][0] as u32).wrapping_add(0x8));
                                                if c.g[V0][0] == c.g[A2][0] {
                                                    c.g[T2][0] = c
                                                        .lw((c.g[T4][0] as u32).wrapping_add(0x10));
                                                    break 'b_366b50;
                                                } else {
                                                    c.cycles += 2;
                                                    if c.g[V0][0] != c.g[A3][0] {
                                                        c.g[V1][0] = c.g[V1][0] & 0x1;
                                                        break 'b_366bd4;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.g[T2][0] = c
                                                            .lw((c.g[T4][0] as u32)
                                                                .wrapping_add(0x10));
                                                        break 'b_366b50;
                                                    }
                                                }
                                            }
                                        }
                                        'b_366bbc: {
                                            'b_366bb8: {
                                                c.cycles += 4;
                                                c.g[T1][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                                                c.mult(0, 2, 10, 16);
                                                let t = (c.g[T2][0] as i64) < 0;
                                                c.g[A0][0] = sx((c.g[T1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                if t {
                                                    break 'b_366bb8;
                                                } else {
                                                    c.cycles += 4;
                                                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                                    c.g[V0][0] = c.g[V1][0] & 0x1;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[T3][0] = c.g[T1][0];
                                                    if t {
                                                        break 'b_366bb8;
                                                    } else {
                                                        c.cycles += 2;
                                                        c.g[T1][0] = 0x1c;
                                                        c.g[V0][0] =
                                                            sx(((c.g[V1][0] as u32) as i32 >> 1)
                                                                as u32);
                                                        'l_366b78: loop {
                                                            'b_366b9c: {
                                                                c.cycles += 3;
                                                                c.g[V0][0] = c.g[V0][0] & 0x1;
                                                                if c.g[V0][0] != 0u64 {
                                                                    c.g[T2][0] = c
                                                                        .lw((c.g[A0][0] as u32)
                                                                            .wrapping_add(0x10));
                                                                    break 'b_366b9c;
                                                                } else {
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[A0][0] as u32)
                                                                            .wrapping_add(0x8));
                                                                    if c.g[V0][0] == c.g[A2][0] {
                                                                        c.g[T2][0] = c.lw((c.g[A0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x10));
                                                                        break 'b_366b9c;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] != c.g[A3][0]
                                                                        {
                                                                            c.g[T3][0] = c.g[T2][0];
                                                                            break 'b_366bbc;
                                                                        } else {
                                                                            c.cycles += 1;
                                                                            c.g[T2][0] = c.lw((c.g
                                                                                [A0][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x10,
                                                                                ));
                                                                            break 'b_366b9c;
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 3;
                                                            c.mult(0, 2, 10, 9);
                                                            let t = (c.g[T2][0] as i64) < 0;
                                                            c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[T3][0] as u32));
                                                            if t {
                                                                break 'b_366bb8;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.g[V1][0] =
                                                                    c.lw(c.g[A0][0] as u32);
                                                                c.g[V0][0] = c.g[V1][0] & 0x1;
                                                                let t = c.g[V0][0] != 0u64;
                                                                c.g[V0][0] =
                                                                    sx(((c.g[V1][0] as u32) as i32
                                                                        >> 1)
                                                                        as u32);
                                                                if t {
                                                                    if event_due(c) {
                                                                        deliver_event_here(
                                                                            c, 0x00366b78,
                                                                        );
                                                                    }
                                                                    continue 'l_366b78;
                                                                } else {
                                                                    break 'b_366bb8;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[T3][0] = c.g[T2][0];
                                            break 'b_366bbc;
                                        }
                                        c.cycles += 4;
                                        c.g[T4][0] = c.g[A0][0];
                                        c.g[T6][0] = 0u64;
                                        let t = true;
                                        c.g[T5][0] = 0u64;
                                        if t {
                                            break 'b_366c14;
                                        } else {
                                            break 'b_366bcc;
                                        }
                                    }
                                }
                                c.cycles += 2;
                                c.g[V0][0] = c.lw((c.g[T4][0] as u32).wrapping_add(0x8));
                                c.g[V1][0] = c.g[V1][0] & 0x1;
                                break 'b_366bd4;
                            }
                            'b_366c08: {
                                'b_366c04: {
                                    c.cycles += 5;
                                    c.g[T3][0] = c.lw((c.g[T4][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                    c.g[T1][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[S1][0] as u32));
                                    let t = c.g[V1][0] == 0u64;
                                    c.g[T6][0] =
                                        sx((c.g[T6][0] as u32).wrapping_add(c.g[T3][0] as u32));
                                    if t {
                                        break 'b_366c04;
                                    } else {
                                        c.cycles += 4;
                                        c.g[V0][0] = c.lw(c.g[T1][0] as u32);
                                        c.g[V0][0] =
                                            ((c.g[T0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[T3][0] =
                                                c.lw((c.g[T4][0] as u32).wrapping_add(0x10));
                                            break 'b_366c08;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                                            c.mult(0, 3, 11, 2);
                                            c.g[T5][0] =
                                                sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[T5][0] as u32));
                                            break 'b_366c04;
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[T3][0] = c.lw((c.g[T4][0] as u32).wrapping_add(0x10));
                                break 'b_366c08;
                            }
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                            c.mult(0, 2, 11, 16);
                            c.g[T4][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            break 'b_366c14;
                        }
                        c.cycles += 2;
                        let t = (c.g[T3][0] as i64) < 0;
                        c.g[V0][0] = ((c.g[T6][0] as i64) < (c.g[A1][0] as i64)) as u64;
                        if t {
                            break 'b_366c28;
                        } else {
                            c.cycles += 2;
                            let t = (c.g[T7][0] as i64) > 0;

                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x00366ab0);
                                }
                                continue 'l_366ab0;
                            } else {
                                break 'b_366c24;
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = ((c.g[T6][0] as i64) < (c.g[A1][0] as i64)) as u64;
            break 'b_366c28;
        }
        'b_366c40: {
            c.cycles += 2;
            let t = c.g[V0][0] != 0u64;
            c.g[A3][0] = c.g[T8][0];
            if t {
                break 'b_366c40;
            } else {
                'b_366c3c: {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[T5][0] as i64) < (c.g[T7][0] as i64)) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.g[T8][0] = c.g[T2][0];
                        break 'b_366c3c;
                    } else {
                        break 'b_366c3c;
                    }
                }
                c.cycles += 1;
                c.g[A3][0] = c.g[T8][0];
                break 'b_366c40;
            }
        }
        'b_366ca0: {
            c.cycles += 3;
            c.g[T1][0] = 0u64;
            let t = (c.g[A1][0] as i64) <= 0;
            c.g[T0][0] = 0u64;
            if t {
                break 'b_366ca0;
            } else {
                c.cycles += 5;
                c.g[T2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                c.g[T3][0] = 0x1c;
                c.g[A2][0] = c.g[SP][0];
                c.mult(0, 4, 7, 11);
                'l_366c60: loop {
                    'b_366c84: {
                        c.cycles += 5;
                        c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T2][0] as u32));
                        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                        c.g[V0][0] = c.g[V0][0] & 0x1;
                        if c.g[V0][0] == 0u64 {
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                            break 'b_366c84;
                        } else {
                            c.cycles += 4;
                            c.sw(c.g[A2][0] as u32, c.g[A3][0]);
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ff0));
                            break 'b_366c84;
                        }
                    }
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = ((c.g[T1][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.mult(0, 4, 7, 11);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00366c60);
                        }
                        continue 'l_366c60;
                    } else {
                        break 'b_366ca0;
                    }
                }
            }
        }
        'b_366cc8: {
            c.cycles += 2;
            let t = (c.g[T0][0] as i64) <= 0;
            c.g[S1][0] = c.g[T0][0];
            if t {
                break 'b_366cc8;
            } else {
                c.cycles += 2;
                c.g[S0][0] = c.g[SP][0];
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                'l_366cb0: loop {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x00366cc0);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    Callee {
                        addr: 0x003663d8,
                        f: ee::s12::VramHeap_FreeBlock,
                    }
                    .call(c, 0x00366cc0)?;
                    if c.g[S1][0] != 0u64 {
                        c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                        if event_due(c) {
                            deliver_event_here(c, 0x00366cb0);
                        }
                        continue 'l_366cb0;
                    } else {
                        break 'b_366cc8;
                    }
                }
            }
        }
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x4c0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x4b0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x4a0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x490));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4d0));
        c.pc = t;
        return Ok(());
    });
}

/// `void PS2GraphicsMan_RenderFrame(cPS2DeferManager* self, int* pktAddr, int* out1, int* path, int* out2)`
/// (0x00363490): the frame's draw-packet builder. Sorts the deferred draw
/// buckets by pass, emits state changes, texture binds and DMA tags per
/// bucket, and runs the depth-fog, bloom and colour-filter passes at the
/// pass boundaries. Converted from the generated body (every register, cycle
/// and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ps2_graphics_man_render_frame(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_363b08: {
            c.cycles += 68;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[FP][0] = c.g[A0][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), c.g[A2][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[T0][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A1][0]);
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
            c.g[RA][0] = sx(0x003634d4);
            c.g[S5][0] = c.g[A3][0];
            Callee {
                addr: 0x00362de8,
                f: ee::s12::DeferMan_BuildBuckets,
            }
            .call(c, 0x003634d4)?;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
            c.g[A2][0] = 0x30000000;
            c.g[V1][0] = 0x60000;
            c.g[A3][0] = 0x500000;
            c.sw(c.g[V0][0] as u32, 0u64);
            c.g[V1][0] = c.g[V1][0] | 0x9ca8;
            c.g[V1][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
            c.sw(c.g[A0][0] as u32, 0u64);
            c.g[A0][0] = c.g[FP][0];
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
            c.g[V0][0] = c.lw(c.g[A1][0] as u32);
            c.g[V0][0] = c.g[V0][0] | c.g[A2][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
            c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1420));
            c.ldl(6, (c.g[V0][0] as u32).wrapping_add(0x7));
            c.ldr(6, c.g[V0][0] as u32);
            c.ldl(8, (c.g[V0][0] as u32).wrapping_add(0xf));
            c.ldr(8, (c.g[V0][0] as u32).wrapping_add(0x8));
            c.g[T1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
            c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.sdr(6, c.g[V1][0] as u32);
            c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0xf));
            c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x8));
            c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T1][0]);
            c.g[RA][0] = sx(0x00363540);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            Callee {
                addr: 0x00364360,
                f: ee::s12::DeferMan_EmitDefaultState,
            }
            .call(c, 0x00363540)?;
            c.g[RA][0] = sx(0x00363548);
            c.g[A0][0] = c.g[FP][0];
            Callee {
                addr: 0x00364050,
                f: ee::s12::DeferMan_SortBuckets,
            }
            .call(c, 0x00363548)?;
            c.g[RA][0] = sx(0x00363550);
            Callee {
                addr: 0x003666f8,
                f: ee::s12::TexMan_ResetUsageTable,
            }
            .call(c, 0x00363550)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            c.g[A1][0] = 0x5;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x34), c.g[V1][0]);
            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x38), c.g[A0][0]);
            c.g[RA][0] = sx(0x0036356c);
            c.g[A0][0] = c.g[V1][0];
            Callee {
                addr: 0x0038f300,
                f: ee::s12::SprStream_SetMode,
            }
            .call(c, 0x0036356c)?;
            c.g[S3][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a90));
            c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x18f4));
            c.g[A0][0] = c.g[A1][0];
            c.g[RA][0] = sx(0x00363580);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x3c), c.g[A1][0]);
            call_ptr(c, 0x00396128, 0x00363580)?;
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
            c.g[RA][0] = sx(0x0036358c);
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1f60));
            Callee {
                addr: 0x00365f68,
                f: ee::s12::VramHeap_NodesToScratchpad,
            }
            .call(c, 0x0036358c)?;
            c.g[V0][0] = 0x60000;
            c.g[A0][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x7ca4));
            let t = c.g[V0][0] == 0u64;
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            if t {
                break 'b_363b08;
            } else {
                'b_363640: {
                    c.cycles += 4;
                    c.g[V1][0] = 0u64;
                    c.g[S2][0] = 0u64;
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x58), c.g[A3][0]);
                    if t {
                        break 'b_363640;
                    } else {
                        c.cycles += 4;
                        c.g[T1][0] = c.g[A0][0];
                        c.g[T3][0] = 0x540000;
                        c.g[T2][0] = sx((c.g[T1][0] as u32).wrapping_add(0x7cac));
                        c.g[V0][0] = sx((c.g[V1][0] as u32) << 3);
                        'l_3635c0: loop {
                            'b_36362c: {
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[T2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                let t = c.g[A1][0] == 0u64;
                                c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_36362c;
                                } else {
                                    c.cycles += 2;
                                    c.g[A2][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x5480));
                                    c.g[A3][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
                                    'l_3635d8: loop {
                                        'b_3635fc: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lh((c.g[A1][0] as u32).wrapping_add(0x4));
                                            let t = (c.g[V0][0] as i64) < 0;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                            if t {
                                                break 'b_3635fc;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                                c.sw(c.g[A0][0] as u32, c.g[S2][0]);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A3][0] as u32));
                                                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                                c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                                                break 'b_3635fc;
                                            }
                                        }
                                        'b_363620: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lh((c.g[A1][0] as u32).wrapping_add(0x6));
                                            let t = (c.g[V0][0] as i64) < 0;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                            if t {
                                                break 'b_363620;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                                c.sw(c.g[A0][0] as u32, c.g[S2][0]);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A3][0] as u32));
                                                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                                c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                                                break 'b_363620;
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x18));
                                        let t = c.g[A1][0] != 0u64;
                                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x003635d8);
                                            }
                                            continue 'l_3635d8;
                                        } else {
                                            break 'b_36362c;
                                        }
                                    }
                                }
                            }
                            c.cycles += 5;
                            c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x7ca4));
                            c.g[V1][0] = c.g[T0][0];
                            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 3);
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x003635c0);
                                }
                                continue 'l_3635c0;
                            } else {
                                break 'b_363640;
                            }
                        }
                    }
                }
                c.cycles += 12;
                c.g[V0][0] = 0x4a0000;
                c.g[V1][0] = 0x60000;
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4058));
                c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                c.ldr(8, c.g[A1][0] as u32);
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x7));
                c.sdr(8, c.g[SP][0] as u32);
                c.g[T7][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[A0][0] = 0u64;
                c.g[S1][0] = c.g[T7][0];
                c.g[T5][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[S0][0] = c.g[T5][0];
                'l_363670: loop {
                    'b_36368c: {
                        'b_363688: {
                            c.cycles += 2;
                            let t = c.g[A0][0] == 0u64;
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                            if t {
                                break 'b_363688;
                            } else {
                                c.cycles += 4;
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                c.g[V0][0] =
                                    sx((c.g[T5][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                let t = true;
                                c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                                if t {
                                    break 'b_36368c;
                                } else {
                                    break 'b_363688;
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[A3][0] = 0u64;
                        break 'b_36368c;
                    }
                    'b_363708: {
                        c.cycles += 9;
                        c.g[T0][0] = c.lw((c.g[T7][0] as u32).wrapping_add(0x7ca4));
                        c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                        c.g[T1][0] = c.g[V0][0];
                        c.g[T6][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = sx((c.g[T5][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = sx((c.g[T0][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                        c.g[V1][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                        let t = c.g[V1][0] != 0u64;
                        c.sw(c.g[V0][0] as u32, 0u64);
                        if t {
                            break 'b_363708;
                        } else {
                            c.cycles += 4;
                            c.g[T4][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[T1][0] as u32));
                            c.g[T3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x7cac));
                            c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[T1][0] as u32));
                            c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[T0][0] as u32));
                            'l_3636c0: loop {
                                'b_3636f8: {
                                    c.cycles += 13;
                                    c.g[A2][0] = sx(((c.g[V0][0] as u32) as i32 >> 1) as u32);
                                    c.sw(c.g[T4][0] as u32, c.g[A2][0]);
                                    c.g[V1][0] = sx((c.g[A2][0] as u32) << 3);
                                    c.g[V1][0] =
                                        sx((c.g[T3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    c.g[A1][0] = c.lw(c.g[T2][0] as u32);
                                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                                    c.g[V0][0] = c.g[V0][0] & 0x3e0;
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 5);
                                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[A3][0] = c.g[A2][0];
                                        break 'b_3636f8;
                                    } else {
                                        c.cycles += 1;
                                        c.g[T0][0] = c.g[A2][0];
                                        break 'b_3636f8;
                                    }
                                }
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[T0][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                                c.g[V0][0] = ((c.g[V0][0] as i64) < 2i64) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[T0][0] as u32));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x003636c0);
                                    }
                                    continue 'l_3636c0;
                                } else {
                                    break 'b_363708;
                                }
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[T5][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[A0][0] = c.g[T6][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 2i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.sw(c.g[V1][0] as u32, c.g[T0][0]);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00363670);
                        }
                        continue 'l_363670;
                    } else {
                        c.cycles += 19;
                        c.g[V0][0] = 0x60000;
                        c.g[V1][0] = 0x60000;
                        c.g[V0][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = c.g[V1][0] | 0x8000;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                        c.g[V1][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[A1][0] = 0xffffffffffffffff;
                        c.g[T2][0] = 0u64;
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x7ca4));
                        c.g[S2][0] = 0u64;
                        c.g[V0][0] = 0x60000;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x48), c.g[V1][0]);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                        c.g[V0][0] = c.g[V0][0] | 0x9ca8;
                        c.sw((c.g[V1][0] as u32).wrapping_add(0x1cc4), c.g[A1][0]);
                        c.g[V0][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[V0][0]);
                        c.g[A0][0] = 0u64;
                        'l_363768: loop {
                            'b_363788: {
                                'b_363784: {
                                    c.cycles += 2;
                                    let t = c.g[A0][0] == 0u64;
                                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                                    if t {
                                        break 'b_363784;
                                    } else {
                                        c.cycles += 5;
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x58));
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                        c.g[V0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        let t = true;
                                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                        if t {
                                            break 'b_363788;
                                        } else {
                                            break 'b_363784;
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[V1][0] = 0u64;
                                break 'b_363788;
                            }
                            'b_363898: {
                                c.cycles += 9;
                                c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x58));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[S7][0] = c.lw(c.g[V0][0] as u32);
                                c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S7][0] as i64)) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x50), c.g[A0][0]);
                                if t {
                                    break 'b_363898;
                                } else {
                                    c.cycles += 5;
                                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x40));
                                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x7cac));
                                    c.sw((c.g[SP][0] as u32).wrapping_add(0x44), c.g[T0][0]);
                                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                                    'l_3637c0: loop {
                                        'b_363888: {
                                            c.cycles += 5;
                                            c.g[V0][0] = sx((c.g[V1][0] as u32) << 3);
                                            c.g[V0][0] =
                                                sx((c.g[T1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                                            let t = c.g[S1][0] == 0u64;
                                            c.g[S6][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                            if t {
                                                break 'b_363888;
                                            } else {
                                                c.cycles += 3;
                                                c.g[S4][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x24));
                                                c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                                                'l_3637e0: loop {
                                                    'b_3637fc: {
                                                        c.cycles += 2;
                                                        let t = c.g[S0][0] == c.g[T2][0];
                                                        c.g[A0][0] = c.g[FP][0];
                                                        if t {
                                                            break 'b_3637fc;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[A2][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[A1][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x003637f8);
                                                            c.g[A3][0] = sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            Callee { addr: 0x00363c20, f: ee::s12::DeferMan_EmitStateChange }.call(c, 0x003637f8)?;
                                                            c.g[T2][0] = c.g[S0][0];
                                                            break 'b_3637fc;
                                                        }
                                                    }
                                                    'b_36387c: {
                                                        c.cycles += 16;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x4));
                                                        c.g[A3][0] = c.g[S2][0];
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x3c));
                                                        c.g[T0][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                        c.sw(
                                                            (c.g[SP][0] as u32).wrapping_add(0x24),
                                                            c.g[V0][0],
                                                        );
                                                        c.g[T1][0] = c.g[S5][0];
                                                        c.g[S2][0] =
                                                            sx((c.g[S2][0] as u32)
                                                                .wrapping_add(0x1));
                                                        c.g[A2][0] = c.lhu(
                                                            (c.g[S4][0] as u32).wrapping_add(0x2),
                                                        );
                                                        c.g[A1][0] = c
                                                            .lh((c.g[SP][0] as u32)
                                                                .wrapping_add(0x24));
                                                        c.g[A2][0] = sx((c.g[A2][0] as u32) << 16);
                                                        c.sq(
                                                            10,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        c.g[RA][0] = sx(0x00363830);
                                                        c.g[A2][0] =
                                                            sx(((c.g[A2][0] as u32) as i32 >> 16)
                                                                as u32);
                                                        Callee {
                                                            addr: 0x00368660,
                                                            f: ee::s12::TexMan_BindTextures,
                                                        }
                                                        .call(c, 0x00363830)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0xc));
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.lq(
                                                            10,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        if t {
                                                            break 'b_36387c;
                                                        } else {
                                                            c.cycles += 16;
                                                            c.g[A0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            c.g[V1][0] = 0x50000000;
                                                            c.g[V0][0] = c.g[V0][0] << 32;
                                                            c.g[A1][0] = 0x60000000;
                                                            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                            c.sd(c.g[A0][0] as u32, c.g[V0][0]);
                                                            c.g[A0][0] = 0x30000000;
                                                            c.g[V1][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            c.sd(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                0u64,
                                                            );
                                                            c.g[V0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x20));
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
                                                            c.sd(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                0u64,
                                                            );
                                                            c.sd(c.g[V1][0] as u32, c.g[A1][0]);
                                                            break 'b_36387c;
                                                        }
                                                    }
                                                    c.cycles += 3;
                                                    c.g[S1][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                                    if c.g[S1][0] != 0u64 {
                                                        c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x003637e0);
                                                        }
                                                        continue 'l_3637e0;
                                                    } else {
                                                        break 'b_363888;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[V1][0] = c.g[S6][0];
                                        c.g[V0][0] =
                                            ((c.g[V1][0] as i64) < (c.g[S7][0] as i64)) as u64;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x003637c0);
                                            }
                                            continue 'l_3637c0;
                                        } else {
                                            break 'b_363898;
                                        }
                                    }
                                }
                            }
                            'b_363b00: {
                                'b_363af8: {
                                    'b_36398c: {
                                        'b_3638c0: {
                                            c.cycles += 6;
                                            c.g[A2][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x54));
                                            c.g[V1][0] = 0x6;
                                            c.g[V0][0] =
                                                sx((c.g[SP][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                            c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                            let t = c.g[A0][0] == c.g[V1][0];
                                            c.g[V0][0] = 0x9;
                                            if t {
                                                break 'b_3638c0;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[A0][0] == c.g[V0][0];
                                                c.g[A0][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x50));
                                                if t {
                                                    break 'b_36398c;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.g[V0][0] =
                                                        ((c.g[A0][0] as i64) < 3i64) as u64;
                                                    if t {
                                                        break 'b_363b00;
                                                    } else {
                                                        break 'b_3638c0;
                                                    }
                                                }
                                            }
                                        }
                                        'b_3638fc: {
                                            c.cycles += 5;
                                            c.g[A3][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                            c.g[S0][0] = 0u64;
                                            c.g[V0][0] =
                                                c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                            let t = (c.g[V0][0] as i64) <= 0;
                                            c.g[S1][0] =
                                                sx((c.g[A3][0] as u32).wrapping_add(0x1f4c));
                                            if t {
                                                break 'b_3638fc;
                                            } else {
                                                c.cycles += 1;
                                                c.g[A1][0] = c.g[S0][0];
                                                'l_3638d8: loop {
                                                    c.cycles += 9;
                                                    c.g[A0][0] = c.g[S3][0];
                                                    c.g[A2][0] =
                                                        sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                                    c.g[RA][0] = sx(0x003638e8);
                                                    c.g[A3][0] = c.g[S5][0];
                                                    Callee {
                                                        addr: 0x0036ac00,
                                                        f: ee::s12::PS2GraphicsMan_RenderDepthFog,
                                                    }
                                                    .call(c, 0x003638e8)?;
                                                    c.g[S0][0] =
                                                        sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S3][0] as u32)
                                                            .wrapping_add(0x59c0));
                                                    c.g[V0][0] = ((c.g[S0][0] as i64)
                                                        < (c.g[V0][0] as i64))
                                                        as u64;
                                                    let t = c.g[V0][0] != 0u64;
                                                    c.g[A1][0] = c.g[S0][0];
                                                    if t {
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x003638d8);
                                                        }
                                                        continue 'l_3638d8;
                                                    } else {
                                                        break 'b_3638fc;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 25;
                                        c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                                        c.g[T1][0] = 0xffffffffffffffff;
                                        c.g[V1][0] = 0x500000;
                                        c.g[T2][0] = 0u64;
                                        c.sw((c.g[T0][0] as u32).wrapping_add(0x1cc4), c.g[T1][0]);
                                        c.g[A0][0] = c.g[FP][0];
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                                        c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1420));
                                        c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0x7));
                                        c.ldr(5, c.g[T0][0] as u32);
                                        c.ldl(6, (c.g[T0][0] as u32).wrapping_add(0xf));
                                        c.ldr(6, (c.g[T0][0] as u32).wrapping_add(0x8));
                                        c.g[A3][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                                        c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                                        c.sdr(5, c.g[V0][0] as u32);
                                        c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                                        c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                                        c.sw((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                                        c.sq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                        c.g[RA][0] = sx(0x00363950);
                                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                        Callee {
                                            addr: 0x00364360,
                                            f: ee::s12::DeferMan_EmitDefaultState,
                                        }
                                        .call(c, 0x00363950)?;
                                        c.lq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                        c.g[A0][0] = 0xffffffffffffffff;
                                        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                        c.g[V1][0] = 0x1;
                                        'l_363960: loop {
                                            c.cycles += 7;
                                            c.sw(c.g[V0][0] as u32, c.g[A0][0]);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                            let t = (c.g[V1][0] as i64) >= 0;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x00363960);
                                                }
                                                continue 'l_363960;
                                            } else {
                                                c.cycles += 4;
                                                c.g[T1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                                c.g[V0][0] = 0xffffffffffffffff;
                                                let t = true;
                                                c.sw(
                                                    (c.g[T1][0] as u32).wrapping_add(0x1f54),
                                                    c.g[V0][0],
                                                );
                                                if t {
                                                    break 'b_363af8;
                                                } else {
                                                    break 'b_36398c;
                                                }
                                            }
                                        }
                                    }
                                    'b_363a34: {
                                        c.cycles += 31;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[V1][0] = 0x70000000;
                                        c.g[A0][0] = 0x20000000;
                                        c.g[A3][0] = 0x70000000;
                                        c.sd(c.g[V0][0] as u32, c.g[V1][0]);
                                        c.g[A1][0] = 0xfff0000;
                                        c.g[A1][0] = c.g[A1][0] | 0xffff;
                                        c.g[S0][0] = 0u64;
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                        c.sd((c.g[V0][0] as u32).wrapping_add(0x8), 0u64);
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                                        c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                                        c.sd((c.g[V0][0] as u32).wrapping_add(0x8), 0u64);
                                        c.sd(c.g[V0][0] as u32, c.g[A3][0]);
                                        c.g[V1][0] = c.lw(c.g[S5][0] as u32);
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                                        c.sw(c.g[S5][0] as u32, c.g[V1][0]);
                                        c.g[A0][0] = c.g[A0][0] & c.g[A1][0];
                                        c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                                        c.sw(c.g[T0][0] as u32, c.g[A0][0]);
                                        c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                                        c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.sw(c.g[T1][0] as u32, c.g[V0][0]);
                                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.g[S1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1f4c));
                                        if t {
                                            break 'b_363a34;
                                        } else {
                                            c.cycles += 2;
                                            c.g[A1][0] = c.g[S0][0];
                                            'l_363a10: loop {
                                                c.cycles += 9;
                                                c.g[A0][0] = c.g[S3][0];
                                                c.g[A2][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                                c.g[RA][0] = sx(0x00363a20);
                                                c.g[A3][0] = c.g[S5][0];
                                                Callee {
                                                    addr: 0x0036c790,
                                                    f: ee::s12::PS2GraphicsMan_RenderBloom,
                                                }
                                                .call(c, 0x00363a20)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                c.g[V0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                                c.g[V0][0] = ((c.g[S0][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[A1][0] = c.g[S0][0];
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x00363a10);
                                                    }
                                                    continue 'l_363a10;
                                                } else {
                                                    break 'b_363a34;
                                                }
                                            }
                                        }
                                    }
                                    'b_363a6c: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                        let t = (c.g[V0][0] as i64) <= 0;
                                        c.g[S0][0] = 0u64;
                                        if t {
                                            break 'b_363a6c;
                                        } else {
                                            c.cycles += 2;
                                            c.g[A1][0] = c.g[S0][0];
                                            'l_363a48: loop {
                                                c.cycles += 9;
                                                c.g[A0][0] = c.g[S3][0];
                                                c.g[A2][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                                c.g[RA][0] = sx(0x00363a58);
                                                c.g[A3][0] = c.g[S5][0];
                                                Callee {
                                                    addr: 0x003904a0,
                                                    f: ee::s12::PS2GraphicsMan_RenderColorFilter,
                                                }
                                                .call(c, 0x00363a58)?;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                c.g[V0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x59c0));
                                                c.g[V0][0] = ((c.g[S0][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                if c.g[V0][0] != 0u64 {
                                                    c.g[A1][0] = c.g[S0][0];
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x00363a48);
                                                    }
                                                    continue 'l_363a48;
                                                } else {
                                                    break 'b_363a6c;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 25;
                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = 0xffffffffffffffff;
                                    c.g[A2][0] = 0x500000;
                                    c.g[T2][0] = 0u64;
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1cc4), c.g[V1][0]);
                                    c.g[A0][0] = c.g[FP][0];
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1420));
                                    c.ldl(7, (c.g[V0][0] as u32).wrapping_add(0x7));
                                    c.ldr(7, c.g[V0][0] as u32);
                                    c.ldl(8, (c.g[V0][0] as u32).wrapping_add(0xf));
                                    c.ldr(8, (c.g[V0][0] as u32).wrapping_add(0x8));
                                    c.g[T1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                                    c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
                                    c.sdr(7, c.g[A1][0] as u32);
                                    c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0xf));
                                    c.sdr(8, (c.g[A1][0] as u32).wrapping_add(0x8));
                                    c.sw((c.g[A1][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                                    c.sq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    c.g[RA][0] = sx(0x00363ac0);
                                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                    Callee {
                                        addr: 0x00364360,
                                        f: ee::s12::DeferMan_EmitDefaultState,
                                    }
                                    .call(c, 0x00363ac0)?;
                                    c.lq(10, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    c.g[A0][0] = 0xffffffffffffffff;
                                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                    c.g[V1][0] = 0x1;
                                    'l_363ad0: loop {
                                        c.cycles += 7;
                                        c.sw(c.g[V0][0] as u32, c.g[A0][0]);
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                        let t = (c.g[V1][0] as i64) >= 0;
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                                        if t {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x00363ad0);
                                            }
                                            continue 'l_363ad0;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
                                            c.g[A0][0] = 0xffffffffffffffff;
                                            c.sw(
                                                (c.g[V1][0] as u32).wrapping_add(0x1f54),
                                                c.g[A0][0],
                                            );
                                            break 'b_363af8;
                                        }
                                    }
                                }
                                c.cycles += 2;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x50));
                                c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                                break 'b_363b00;
                            }
                            c.cycles += 2;
                            let t = c.g[V0][0] != 0u64;

                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x00363768);
                                }
                                continue 'l_363768;
                            } else {
                                break 'b_363b08;
                            }
                        }
                    }
                }
            }
        }
        'b_363b4c: {
            c.cycles += 4;
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
            c.g[V0][0] = c.lw(c.g[A1][0] as u32);
            let t = c.g[V0][0] != 0u64;
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
            if t {
                break 'b_363b4c;
            } else {
                c.cycles += 13;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = 0x70000000;
                c.g[A0][0] = 0xfff0000;
                c.sd(c.g[V1][0] as u32, c.g[V0][0]);
                c.g[A0][0] = c.g[A0][0] | 0xffff;
                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.g[V0][0] & c.g[A0][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                c.sw(c.g[A1][0] as u32, c.g[A0][0]);
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                break 'b_363b4c;
            }
        }
        'b_363b80: {
            c.cycles += 3;
            c.g[V0][0] = c.lw(c.g[A2][0] as u32);
            let t = c.g[V0][0] != 0u64;
            c.g[V1][0] = c.lw(c.g[S5][0] as u32);
            if t {
                break 'b_363b80;
            } else {
                c.cycles += 10;
                c.g[V0][0] = 0x20000000;
                c.g[A0][0] = 0x70000000;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                c.sd(c.g[V1][0] as u32, c.g[A0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
                c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                c.sw(c.g[S5][0] as u32, c.g[V0][0]);
                c.sw(c.g[A2][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.lw(c.g[S5][0] as u32);
                break 'b_363b80;
            }
        }
        c.cycles += 39;
        c.g[V0][0] = 0x20000000;
        c.g[A2][0] = 0x70000000;
        c.g[A0][0] = 0xfff0000;
        c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
        c.g[A0][0] = c.g[A0][0] | 0xffff;
        c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
        c.sd(c.g[V1][0] as u32, c.g[A2][0]);
        c.g[V0][0] = c.lw(c.g[S5][0] as u32);
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
        c.sw(c.g[S5][0] as u32, c.g[V0][0]);
        c.sd(c.g[A1][0] as u32, c.g[A2][0]);
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd((c.g[V1][0] as u32).wrapping_add(0x8), 0u64);
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
        c.g[A0][0] = c.g[V0][0] & c.g[A0][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
        c.sw(c.g[A3][0] as u32, c.g[A0][0]);
        c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3c));
        c.g[RA][0] = sx(0x00363be0);
        c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1f60));
        Callee {
            addr: 0x00365fa8,
            f: ee::s12::VramHeap_NodesFromScratchpad,
        }
        .call(c, 0x00363be0)?;
        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x34));
        c.g[RA][0] = sx(0x00363bec);
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x38));
        Callee {
            addr: 0x0038f300,
            f: ee::s12::SprStream_SetMode,
        }
        .call(c, 0x00363bec)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
        c.pc = t;
        return Ok(());
    });
}

/// `DeferMan_BuildBuckets` (0x00362de8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn deferman_build_buckets(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_362e90: {
            c.cycles += 42;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xd0));
            c.g[V0][0] = 0x60000;
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[S6][0] = c.g[A0][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x80));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[A0][0] = c.g[S0][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            c.sw((c.g[V0][0] as u32).wrapping_add(0x7ca0), 0u64);
            c.g[A1][0] = c.lw(c.g[S6][0] as u32);
            c.g[A1][0] = sx((c.g[A1][0] as u32) << 7);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S6][0] as u32));
            c.g[RA][0] = sx(0x00362e40);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7f));
            call_ptr(c, 0x00424698, 0x00362e40)?;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
            c.g[A1][0] = c.g[S0][0];
            c.g[A3][0] = 0x4;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
            c.g[V1][0] = c.lw(c.g[S6][0] as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
            c.g[V0][0] = sx((c.g[V0][0] as u32) >> 7);
            c.div(0, 3, 2);
            c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 7);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[V1][0]);
            c.g[A2][0] = c.g[V1][0];
            c.g[V0][0] = c.lo[0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
            if c.g[V0][0] == 0u64 {
                break 'b_362e90;
            } else {
                break 'b_362e90;
            }
        }
        'b_363190: {
            c.cycles += 7;
            c.g[RA][0] = sx(0x00362e98);
            Callee {
                addr: 0x0038f4f8,
                f: ee::s12::SprStream_BeginBlockUpload,
            }
            .call(c, 0x00362e98)?;
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
            c.g[S0][0] = c.g[V0][0];
            c.g[A1][0] = 0u64;
            let t = (c.g[V1][0] as i64) <= 0;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
            if t {
                break 'b_363190;
            } else {
                c.cycles += 1;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                'l_362eb0: loop {
                    'b_363168: {
                        c.cycles += 13;
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x24), c.g[A1][0]);
                        c.g[A3][0] = 0x4;
                        c.mult(0, 5, 5, 2);
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18));
                        c.g[A1][0] = sx((c.g[A1][0] as u32) << 7);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x80));
                        c.g[RA][0] = sx(0x00362ed8);
                        c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[A1][0] as u32));
                        Callee {
                            addr: 0x0038f4f8,
                            f: ee::s12::SprStream_BeginBlockUpload,
                        }
                        .call(c, 0x00362ed8)?;
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                        let t = c.g[V1][0] == 0u64;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                        if t {
                            break 'b_363168;
                        } else {
                            c.cycles += 7;
                            c.g[V0][0] = 0x50000;
                            c.g[V1][0] = 0x60000;
                            c.g[S7][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                            c.g[FP][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.g[S4][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V1][0] as u32));
                            c.g[S1][0] = c.g[S0][0];
                            'l_362f00: loop {
                                'b_363014: {
                                    'b_362f98: {
                                        c.cycles += 36;
                                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                        c.g[A0][0] = c.g[S6][0];
                                        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                        c.g[A1][0] = c.g[S1][0];
                                        c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                        c.g[V0][0] = c.g[V0][0] ^ c.g[A2][0];
                                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                        c.g[V0][0] = c.g[V0][0] ^ c.g[A3][0];
                                        c.g[V0][0] = c.g[V0][0] ^ c.g[V1][0];
                                        c.g[A3][0] = sx(((c.g[V0][0] as u32) as i32 >> 8) as u32);
                                        c.g[T0][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
                                        c.g[A3][0] = sx((c.g[A3][0] as u32) << 5);
                                        c.g[T0][0] = sx((c.g[T0][0] as u32) << 5);
                                        c.g[A3][0] =
                                            sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A2][0] = sx((c.g[V0][0] as u32) << 5);
                                        c.g[V1][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                                        c.g[A2][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A3][0] = sx(((c.g[A3][0] as u32) as i32 >> 8) as u32);
                                        c.g[T0][0] =
                                            sx((c.g[T0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                                        c.g[A2][0] = c.g[A2][0] ^ c.g[A3][0];
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[T0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                                        c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 24) as u32);
                                        c.g[A2][0] = c.g[A2][0] ^ c.g[T0][0];
                                        c.g[A2][0] = c.g[A2][0] ^ c.g[V1][0];
                                        c.g[RA][0] = sx(0x00362f70);
                                        c.g[A2][0] = c.g[A2][0] & 0xff;
                                        call_ptr(c, 0x00394ed0, 0x00362f70)?;
                                        c.g[S3][0] = c.g[V0][0];
                                        c.g[V1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x12));
                                        c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x10));
                                        c.sh((c.g[SP][0] as u32).wrapping_add(0x2), c.g[V1][0]);
                                        c.sh(c.g[SP][0] as u32, c.g[V0][0]);
                                        c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1e));
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[S2][0] = c.lw(c.g[SP][0] as u32);
                                        if t {
                                            break 'b_362f98;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[S5][0] = 0u64;
                                            if t {
                                                break 'b_363014;
                                            } else {
                                                break 'b_362f98;
                                            }
                                        }
                                    }
                                    c.cycles += 31;
                                    c.g[V0][0] = sx(((c.g[S2][0] as u32) as i32 >> 16) as u32);
                                    c.g[V1][0] = sx((c.g[S2][0] as u32) << 16);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2));
                                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 16) as u32);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                                    c.g[T0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1c));
                                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                                    c.g[A0][0] = c.g[S6][0];
                                    c.g[V1][0] = c.g[S3][0] ^ c.g[V1][0];
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[A2][0] = sx(((c.g[V1][0] as u32) as i32 >> 8) as u32);
                                    c.g[T1][0] = sx(((c.g[V1][0] as u32) as i32 >> 16) as u32);
                                    c.g[A2][0] = sx((c.g[A2][0] as u32) << 5);
                                    c.g[T1][0] = sx((c.g[T1][0] as u32) << 5);
                                    c.g[A2][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A3][0] = sx((c.g[V1][0] as u32) << 5);
                                    c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32 >> 24) as u32);
                                    c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 8) as u32);
                                    c.g[A3][0] =
                                        sx((c.g[A3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[T1][0] =
                                        sx((c.g[T1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                                    c.g[A3][0] = c.g[A3][0] ^ c.g[A2][0];
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[T1][0] = sx(((c.g[T1][0] as u32) as i32 >> 16) as u32);
                                    c.g[A3][0] = c.g[A3][0] ^ c.g[T1][0];
                                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                                    c.g[A3][0] = c.g[A3][0] ^ c.g[V0][0];
                                    c.g[A2][0] = c.g[S2][0];
                                    c.g[RA][0] = sx(0x00363010);
                                    c.g[A3][0] = c.g[A3][0] & 0xff;
                                    call_ptr(c, 0x00395000, 0x00363010)?;
                                    c.g[S5][0] = c.g[V0][0];
                                    break 'b_363014;
                                }
                                'b_36312c: {
                                    c.cycles += 2;
                                    if c.g[S5][0] != 0u64 {
                                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_36312c;
                                    } else {
                                        'b_363128: {
                                            'b_363078: {
                                                c.cycles += 18;
                                                c.g[A0][0] =
                                                    c.lw((c.g[FP][0] as u32).wrapping_add(0x7494));
                                                c.g[V1][0] = 0x50000;
                                                c.g[V1][0] = c.g[V1][0] | 0x7498;
                                                c.g[A1][0] =
                                                    c.lh((c.g[S1][0] as u32).wrapping_add(0x1c));
                                                c.g[V0][0] = sx((c.g[A0][0] as u32) << 5);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                                c.g[S0][0] = sx((c.g[S6][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.sw(
                                                    (c.g[FP][0] as u32).wrapping_add(0x7494),
                                                    c.g[A0][0],
                                                );
                                                c.sw(
                                                    (c.g[S0][0] as u32).wrapping_add(0x8),
                                                    c.g[A1][0],
                                                );
                                                c.sw(c.g[S0][0] as u32, c.g[S3][0]);
                                                c.sw(
                                                    (c.g[S0][0] as u32).wrapping_add(0x4),
                                                    c.g[S2][0],
                                                );
                                                c.sw((c.g[S0][0] as u32).wrapping_add(0xc), 0u64);
                                                c.sw((c.g[S0][0] as u32).wrapping_add(0x14), 0u64);
                                                c.sw((c.g[S0][0] as u32).wrapping_add(0x18), 0u64);
                                                c.g[V0][0] =
                                                    c.lh((c.g[S1][0] as u32).wrapping_add(0x1e));
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[S5][0] = c.g[S0][0];
                                                if t {
                                                    break 'b_363078;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S4][0] as u32)
                                                            .wrapping_add(0x7ca0));
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[A0][0] = 0x1;
                                                    if t {
                                                        break 'b_363078;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = true;
                                                        c.sw(
                                                            (c.g[S5][0] as u32).wrapping_add(0x14),
                                                            c.g[A0][0],
                                                        );
                                                        if t {
                                                            break 'b_363128;
                                                        } else {
                                                            break 'b_363078;
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 44;
                                            c.g[A0][0] = c.g[S3][0];
                                            c.g[RA][0] = sx(0x00363084);
                                            c.g[A1][0] = c.g[S2][0];
                                            Callee {
                                                addr: 0x00364240,
                                                f: ee::s12::DeferMan_ComputeSortKey,
                                            }
                                            .call(c, 0x00363084)?;
                                            c.g[V1][0] =
                                                sx(((c.g[S2][0] as u32) as i32 >> 16) as u32);
                                            c.g[A0][0] = sx((c.g[S2][0] as u32) << 16);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2));
                                            c.g[A0][0] =
                                                sx(((c.g[A0][0] as u32) as i32 >> 16) as u32);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 16);
                                            c.g[T0][0] =
                                                sx((c.g[S4][0] as u32).wrapping_add(0x78a0));
                                            c.g[A0][0] = c.g[A0][0] | c.g[V1][0];
                                            c.g[A0][0] = c.g[S3][0] ^ c.g[A0][0];
                                            c.g[A2][0] =
                                                sx(((c.g[A0][0] as u32) as i32 >> 8) as u32);
                                            c.g[A3][0] =
                                                sx(((c.g[A0][0] as u32) as i32 >> 16) as u32);
                                            c.g[A2][0] = sx((c.g[A2][0] as u32) << 5);
                                            c.g[V1][0] = sx((c.g[A0][0] as u32) << 5);
                                            c.g[A2][0] =
                                                sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            c.g[A1][0] =
                                                sx(((c.g[A0][0] as u32) as i32 >> 24) as u32);
                                            c.g[A3][0] = sx((c.g[A3][0] as u32) << 5);
                                            c.g[V1][0] =
                                                sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            c.g[A3][0] =
                                                sx((c.g[A3][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            c.g[A2][0] =
                                                sx(((c.g[A2][0] as u32) as i32 >> 8) as u32);
                                            c.g[A1][0] = sx((c.g[A1][0] as u32) << 5);
                                            c.g[V1][0] = c.g[V1][0] ^ c.g[A2][0];
                                            c.g[A1][0] =
                                                sx((c.g[A1][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            c.g[A3][0] =
                                                sx(((c.g[A3][0] as u32) as i32 >> 16) as u32);
                                            c.g[V1][0] = c.g[V1][0] ^ c.g[A3][0];
                                            c.g[A1][0] =
                                                sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                                            c.g[V1][0] = c.g[V1][0] ^ c.g[A1][0];
                                            c.g[V1][0] = c.g[V1][0] & 0xff;
                                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                            c.g[T0][0] =
                                                sx((c.g[T0][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                            c.g[A0][0] = c.lw(c.g[T0][0] as u32);
                                            c.sw(
                                                (c.g[S0][0] as u32).wrapping_add(0x1c),
                                                c.g[A0][0],
                                            );
                                            c.sw(c.g[T0][0] as u32, c.g[S0][0]);
                                            c.g[V1][0] =
                                                c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca4));
                                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 3);
                                            c.g[V1][0] =
                                                sx((c.g[S4][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                            c.sw(
                                                (c.g[V1][0] as u32).wrapping_add(0x7ca8),
                                                c.g[V0][0],
                                            );
                                            c.g[A0][0] =
                                                c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca4));
                                            c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
                                            c.g[V0][0] =
                                                sx((c.g[S4][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                            c.sw(
                                                (c.g[V0][0] as u32).wrapping_add(0x7cac),
                                                c.g[S0][0],
                                            );
                                            c.sw(
                                                (c.g[S4][0] as u32).wrapping_add(0x7ca4),
                                                c.g[A0][0],
                                            );
                                            break 'b_363128;
                                        }
                                        c.cycles += 1;
                                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                                        break 'b_36312c;
                                    }
                                }
                                'b_36315c: {
                                    c.cycles += 6;
                                    c.g[A0][0] = c.g[S5][0];
                                    c.g[RA][0] = sx(0x00363138);
                                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                    Callee {
                                        addr: 0x00362978,
                                        f: ee::s12::DeferMan_AppendPacket,
                                    }
                                    .call(c, 0x00363138)?;
                                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1e));
                                    if c.g[V0][0] == 0u64 {
                                        c.sw((c.g[S4][0] as u32).wrapping_add(0x7ca0), c.g[S5][0]);
                                        break 'b_36315c;
                                    } else {
                                        'b_363158: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca0));
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[V1][0] = 0x1;
                                            if t {
                                                break 'b_363158;
                                            } else {
                                                c.cycles += 2;
                                                c.sw(
                                                    (c.g[V0][0] as u32).wrapping_add(0x18),
                                                    c.g[S5][0],
                                                );
                                                c.sw(
                                                    (c.g[V0][0] as u32).wrapping_add(0x14),
                                                    c.g[V1][0],
                                                );
                                                break 'b_363158;
                                            }
                                        }
                                        c.cycles += 1;
                                        c.sw((c.g[S4][0] as u32).wrapping_add(0x7ca0), c.g[S5][0]);
                                        break 'b_36315c;
                                    }
                                }
                                c.cycles += 3;
                                c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x1));
                                let t = c.g[S7][0] != 0u64;
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x80));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x00362f00);
                                    }
                                    continue 'l_362f00;
                                } else {
                                    break 'b_363168;
                                }
                            }
                        }
                    }
                    c.cycles += 10;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x00363174);
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c));
                    Callee {
                        addr: 0x0038f6a8,
                        f: ee::s12::SprStream_NextIndex,
                    }
                    .call(c, 0x00363174)?;
                    c.g[RA][0] = sx(0x0036317c);
                    Callee {
                        addr: 0x0038f7b0,
                        f: ee::s12::Dma_WaitToScratchpad,
                    }
                    .call(c, 0x0036317c)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00362eb0);
                        }
                        continue 'l_362eb0;
                    } else {
                        break 'b_363190;
                    }
                }
            }
        }
        'b_363454: {
            c.cycles += 9;
            c.g[RA][0] = sx(0x00363198);
            c.g[S7][0] = 0u64;
            Callee {
                addr: 0x0038f7b0,
                f: ee::s12::Dma_WaitToScratchpad,
            }
            .call(c, 0x00363198)?;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.mult(0, 3, 2, 4);
            c.g[V0][0] = c.lw(c.g[S6][0] as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[V0][0] = 0x50000;
            if t {
                break 'b_363454;
            } else {
                c.cycles += 7;
                c.g[V1][0] = 0x60000;
                c.g[FP][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[S4][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4));
                c.g[S1][0] = c.g[S0][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                'l_3631d0: loop {
                    'b_3632e8: {
                        'b_36326c: {
                            c.cycles += 37;
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.g[S6][0];
                            c.g[A3][0] = c.lw(c.g[S1][0] as u32);
                            c.g[A1][0] = c.g[S1][0];
                            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            c.g[A3][0] = c.g[A3][0] ^ c.g[V1][0];
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[A3][0] = c.g[A3][0] ^ c.g[A2][0];
                            c.g[A3][0] = c.g[A3][0] ^ c.g[V0][0];
                            c.g[V1][0] = sx(((c.g[A3][0] as u32) as i32 >> 8) as u32);
                            c.g[T0][0] = sx(((c.g[A3][0] as u32) as i32 >> 16) as u32);
                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                            c.g[T0][0] = sx((c.g[T0][0] as u32) << 5);
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                            c.g[A2][0] = sx((c.g[A3][0] as u32) << 5);
                            c.g[V0][0] = sx(((c.g[A3][0] as u32) as i32 >> 24) as u32);
                            c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 8) as u32);
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A3][0] as u32));
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                            c.g[A2][0] = c.g[A2][0] ^ c.g[V1][0];
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                            c.g[T0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                            c.g[A2][0] = c.g[A2][0] ^ c.g[T0][0];
                            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                            c.g[A2][0] = c.g[A2][0] ^ c.g[V0][0];
                            c.g[RA][0] = sx(0x00363240);
                            c.g[A2][0] = c.g[A2][0] & 0xff;
                            call_ptr(c, 0x00394ed0, 0x00363240)?;
                            c.g[S3][0] = c.g[V0][0];
                            c.g[V1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x12));
                            c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x10));
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                            c.sh((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                            c.sh((c.g[A0][0] as u32).wrapping_add(0x2), c.g[V1][0]);
                            c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1e));
                            let t = c.g[V0][0] == 0u64;
                            c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                            if t {
                                break 'b_36326c;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                c.g[S5][0] = 0u64;
                                if t {
                                    break 'b_3632e8;
                                } else {
                                    break 'b_36326c;
                                }
                            }
                        }
                        c.cycles += 31;
                        c.g[V0][0] = sx(((c.g[S2][0] as u32) as i32 >> 16) as u32);
                        c.g[A2][0] = sx((c.g[S2][0] as u32) << 16);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2));
                        c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 16) as u32);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 16);
                        c.g[T0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1c));
                        c.g[A2][0] = c.g[A2][0] | c.g[V0][0];
                        c.g[A0][0] = c.g[S6][0];
                        c.g[A2][0] = c.g[S3][0] ^ c.g[A2][0];
                        c.g[A1][0] = c.g[S3][0];
                        c.g[V1][0] = sx(((c.g[A2][0] as u32) as i32 >> 8) as u32);
                        c.g[T1][0] = sx(((c.g[A2][0] as u32) as i32 >> 16) as u32);
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                        c.g[A3][0] = sx((c.g[A2][0] as u32) << 5);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[V0][0] = sx(((c.g[A2][0] as u32) as i32 >> 24) as u32);
                        c.g[T1][0] = sx((c.g[T1][0] as u32) << 5);
                        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 8) as u32);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                        c.g[A3][0] = c.g[A3][0] ^ c.g[V1][0];
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[T1][0] = sx(((c.g[T1][0] as u32) as i32 >> 16) as u32);
                        c.g[A3][0] = c.g[A3][0] ^ c.g[T1][0];
                        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                        c.g[A3][0] = c.g[A3][0] ^ c.g[V0][0];
                        c.g[A2][0] = c.g[S2][0];
                        c.g[RA][0] = sx(0x003632e4);
                        c.g[A3][0] = c.g[A3][0] & 0xff;
                        call_ptr(c, 0x00395000, 0x003632e4)?;
                        c.g[S5][0] = c.g[V0][0];
                        break 'b_3632e8;
                    }
                    'b_363400: {
                        c.cycles += 2;
                        if c.g[S5][0] != 0u64 {
                            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                            break 'b_363400;
                        } else {
                            'b_3633fc: {
                                'b_36334c: {
                                    c.cycles += 18;
                                    c.g[A0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x7494));
                                    c.g[V1][0] = 0x50000;
                                    c.g[V1][0] = c.g[V1][0] | 0x7498;
                                    c.g[A1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1c));
                                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 5);
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                    c.g[S0][0] =
                                        sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.sw((c.g[FP][0] as u32).wrapping_add(0x7494), c.g[A0][0]);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                                    c.sw(c.g[S0][0] as u32, c.g[S3][0]);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[S2][0]);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), 0u64);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x14), 0u64);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), 0u64);
                                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1e));
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[S5][0] = c.g[S0][0];
                                    if t {
                                        break 'b_36334c;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca0));
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_36334c;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.sw(
                                                (c.g[S5][0] as u32).wrapping_add(0x14),
                                                c.g[V0][0],
                                            );
                                            if t {
                                                break 'b_3633fc;
                                            } else {
                                                break 'b_36334c;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 44;
                                c.g[A0][0] = c.g[S3][0];
                                c.g[RA][0] = sx(0x00363358);
                                c.g[A1][0] = c.g[S2][0];
                                Callee {
                                    addr: 0x00364240,
                                    f: ee::s12::DeferMan_ComputeSortKey,
                                }
                                .call(c, 0x00363358)?;
                                c.g[V1][0] = sx(((c.g[S2][0] as u32) as i32 >> 16) as u32);
                                c.g[A1][0] = sx((c.g[S2][0] as u32) << 16);
                                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2));
                                c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 16) as u32);
                                c.g[V1][0] = sx((c.g[V1][0] as u32) << 16);
                                c.g[T0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x78a0));
                                c.g[A1][0] = c.g[A1][0] | c.g[V1][0];
                                c.g[A1][0] = c.g[S3][0] ^ c.g[A1][0];
                                c.g[A2][0] = sx(((c.g[A1][0] as u32) as i32 >> 8) as u32);
                                c.g[A3][0] = sx(((c.g[A1][0] as u32) as i32 >> 16) as u32);
                                c.g[A2][0] = sx((c.g[A2][0] as u32) << 5);
                                c.g[A3][0] = sx((c.g[A3][0] as u32) << 5);
                                c.g[A2][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                c.g[V1][0] = sx((c.g[A1][0] as u32) << 5);
                                c.g[A0][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 8) as u32);
                                c.g[A3][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                c.g[A0][0] = sx((c.g[A0][0] as u32) << 5);
                                c.g[V1][0] = c.g[V1][0] ^ c.g[A2][0];
                                c.g[A0][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                c.g[A3][0] = sx(((c.g[A3][0] as u32) as i32 >> 16) as u32);
                                c.g[A0][0] = sx(((c.g[A0][0] as u32) as i32 >> 24) as u32);
                                c.g[V1][0] = c.g[V1][0] ^ c.g[A3][0];
                                c.g[V1][0] = c.g[V1][0] ^ c.g[A0][0];
                                c.g[V1][0] = c.g[V1][0] & 0xff;
                                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                c.g[T0][0] =
                                    sx((c.g[T0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                c.g[A0][0] = c.lw(c.g[T0][0] as u32);
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                                c.sw(c.g[T0][0] as u32, c.g[S0][0]);
                                c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca4));
                                c.g[V1][0] = sx((c.g[V1][0] as u32) << 3);
                                c.g[V1][0] =
                                    sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                c.sw((c.g[V1][0] as u32).wrapping_add(0x7ca8), c.g[V0][0]);
                                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca4));
                                c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
                                c.g[V0][0] =
                                    sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                c.sw((c.g[V0][0] as u32).wrapping_add(0x7cac), c.g[S0][0]);
                                c.sw((c.g[S4][0] as u32).wrapping_add(0x7ca4), c.g[A0][0]);
                                break 'b_3633fc;
                            }
                            c.cycles += 1;
                            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                            break 'b_363400;
                        }
                    }
                    'b_363430: {
                        c.cycles += 6;
                        c.g[A0][0] = c.g[S5][0];
                        c.g[RA][0] = sx(0x0036340c);
                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                        Callee {
                            addr: 0x00362978,
                            f: ee::s12::DeferMan_AppendPacket,
                        }
                        .call(c, 0x0036340c)?;
                        c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x1e));
                        if c.g[V0][0] == 0u64 {
                            c.sw((c.g[S4][0] as u32).wrapping_add(0x7ca0), c.g[S5][0]);
                            break 'b_363430;
                        } else {
                            'b_36342c: {
                                c.cycles += 3;
                                c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x7ca0));
                                let t = c.g[V0][0] == 0u64;
                                c.g[V1][0] = 0x1;
                                if t {
                                    break 'b_36342c;
                                } else {
                                    c.cycles += 2;
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x18), c.g[S5][0]);
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x14), c.g[V1][0]);
                                    break 'b_36342c;
                                }
                            }
                            c.cycles += 1;
                            c.sw((c.g[S4][0] as u32).wrapping_add(0x7ca0), c.g[S5][0]);
                            break 'b_363430;
                        }
                    }
                    c.cycles += 9;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    c.mult(0, 3, 4, 2);
                    c.g[V0][0] = c.lw(c.g[S6][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x80));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x003631d0);
                        }
                        continue 'l_3631d0;
                    } else {
                        break 'b_363454;
                    }
                }
            }
        }
        c.cycles += 14;
        c.g[RA][0] = sx(0x0036345c);
        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
        Callee {
            addr: 0x0038f6a8,
            f: ee::s12::SprStream_NextIndex,
        }
        .call(c, 0x0036345c)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
        c.pc = t;
        return Ok(());
    });
}

/// `RailModifier_v04` (0x0035_cfe0): straight-line leaf. Mechanical port of the generated body.
pub fn rail_modifier_v04_0035cfe0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `SyncProcess_ReturnSelf` (0x0035_fdd0): straight-line leaf: 11 store(s). Mechanical port of the generated body.
pub fn sync_process_return_self(c: &mut Cpu) {
    c.cycles += 15;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
    c.g[V0][0] = c.g[A0][0];
    c.sd((c.g[SP][0] as u32).wrapping_add(0x48), c.g[A1][0]);
    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[A2][0]);
    c.sd((c.g[SP][0] as u32).wrapping_add(0x58), c.g[A3][0]);
    c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[T0][0]);
    c.sd((c.g[SP][0] as u32).wrapping_add(0x68), c.g[T1][0]);
    c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[T2][0]);
    c.sd((c.g[SP][0] as u32).wrapping_add(0x78), c.g[T3][0]);
    c.swc1(12, (c.g[SP][0] as u32).wrapping_add(0x38));
    c.swc1(14, (c.g[SP][0] as u32).wrapping_add(0x3c));
    c.swc1(16, (c.g[SP][0] as u32).wrapping_add(0x40));
    c.swc1(18, (c.g[SP][0] as u32).wrapping_add(0x44));
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
    ret(c);
}

/// `GameProcess_Update` (0x0036_0720): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_update_00360720(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `GameProcess_Render` (0x0036_0730): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_render_00360730(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `GameProcess_v05` (0x0036_0738): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_v05_00360738(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `GameProcess_IdLessEqual` (0x0036_0740): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_id_less_equal_00360740(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `GameProcess_IdEquals` (0x0036_0748): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_id_equals_00360748(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `GameProcess_GetId` (0x0036_0750): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_get_id_00360750(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `GameProcess_v09` (0x0036_0758): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_v09_00360758(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `GameProcess_IsType` (0x0036_0760): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_is_type_00360760(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `GameProcess_Save` (0x0036_0778): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_save_00360778(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `GameProcess_v13` (0x0036_0780): straight-line leaf. Mechanical port of the generated body.
pub fn game_process_v13_00360780(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TypedProcess_Update` (0x0036_0788): straight-line leaf. Mechanical port of the generated body.
pub fn typed_process_update_00360788(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TypedProcess_Render` (0x0036_0790): straight-line leaf. Mechanical port of the generated body.
pub fn typed_process_render_00360790(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TypedProcess_v14` (0x0036_0798): straight-line leaf. Mechanical port of the generated body.
pub fn typed_process_v14_00360798(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `SyncProcess_GetId` (0x0036_0880): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn sync_process_get_id_00360880(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
    ret(c);
}

/// `WorldObj_v15` (0x0036_0910): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v15_00360910(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `WorldObj_v16` (0x0036_0918): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v16_00360918(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v11` (0x0036_0920): straight-line leaf: 2 load(s). Mechanical port of the generated body.
pub fn world_obj_v11_00360920(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
    c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x78));
    ret(c);
}

/// `WorldObj_v17` (0x0036_0930): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v17_00360930(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `WorldObj_v18` (0x0036_0938): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v18_00360938(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_v19` (0x0036_0940): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v19_00360940(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v20` (0x0036_0948): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v20_00360948(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v21` (0x0036_0950): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v21_00360950(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v22` (0x0036_0958): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v22_00360958(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v23` (0x0036_0960): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v23_00360960(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v25` (0x0036_0980): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn world_obj_v25_00360980(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
    ret(c);
}

/// `WorldObj_v28` (0x0036_09a0): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v28_003609a0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_GetMatrixAt` (0x0036_09a8): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_get_matrix_at_003609a8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v30` (0x0036_09b0): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v30_003609b0(c: &mut Cpu) {
    c.cycles += 3;
    c.mtc1(0, 0);
    ret(c);
}

/// `WorldObj_v31` (0x0036_09c0): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v31_003609c0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v32` (0x0036_09c8): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v32_003609c8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_HandleEvent` (0x0036_09d0): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_handle_event_003609d0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_v37` (0x0036_09d8): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v37_003609d8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_v38` (0x0036_09e0): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v38_003609e0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v39` (0x0036_09e8): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v39_003609e8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `WorldObj_v40` (0x0036_09f0): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v40_003609f0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_v41` (0x0036_09f8): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v41_003609f8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_GetContactVelocity` (0x0036_0a00): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_get_contact_velocity_00360a00(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_ApplyImpulse` (0x0036_0a08): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_apply_impulse_00360a08(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `WorldObj_v46` (0x0036_0a20): straight-line leaf. Mechanical port of the generated body.
pub fn world_obj_v46_00360a20(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `DeadNode_KillRestorable` (0x0036_0a50): straight-line leaf. Mechanical port of the generated body.
pub fn dead_node_kill_restorable_00360a50(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `DeadNode_Kill` (0x0036_0a58): straight-line leaf. Mechanical port of the generated body.
pub fn dead_node_kill_00360a58(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `DeadNode_HandleEvent` (0x0036_0a60): straight-line leaf. Mechanical port of the generated body.
pub fn dead_node_handle_event_00360a60(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `DeadFade_HandleEvent` (0x0036_0a68): straight-line leaf. Mechanical port of the generated body.
pub fn dead_fade_handle_event_00360a68(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `Hide_KillRestorable` (0x0036_0a98): straight-line leaf. Mechanical port of the generated body.
pub fn hide_kill_restorable_00360a98(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `Hide_Kill` (0x0036_0aa0): straight-line leaf. Mechanical port of the generated body.
pub fn hide_kill_00360aa0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `Hide_HandleEvent` (0x0036_0aa8): straight-line leaf. Mechanical port of the generated body.
pub fn hide_handle_event_00360aa8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `Hide_v40` (0x0036_0ab0): straight-line leaf. Mechanical port of the generated body.
pub fn hide_v40_00360ab0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `RestoreNode_KillRestorable` (0x0036_0ae0): straight-line leaf. Mechanical port of the generated body.
pub fn restore_node_kill_restorable_00360ae0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `RestoreNode_HandleEvent` (0x0036_0ae8): straight-line leaf. Mechanical port of the generated body.
pub fn restore_node_handle_event_00360ae8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_Update` (0x0036_0b30): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_update_00360b30(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_UpdateTransform` (0x0036_0b38): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_update_transform_00360b38(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_PostUpdate` (0x0036_0b40): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_post_update_00360b40(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_IsTransformFinished` (0x0036_0b50): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_is_transform_finished_00360b50(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_ClearTransformFinished` (0x0036_0b58): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_clear_transform_finished_00360b58(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_v08` (0x0036_0b60): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v08_00360b60(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `TransformModifier_v09` (0x0036_0b68): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v09_00360b68(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `TransformModifier_v10` (0x0036_0b70): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v10_00360b70(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_Render` (0x0036_0b78): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_render_00360b78(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_SetTransformBounds` (0x0036_0b88): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_set_transform_bounds_00360b88(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_GetTransformRadius` (0x0036_0b90): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_get_transform_radius_00360b90(c: &mut Cpu) {
    c.cycles += 3;
    c.mtc1(0, 0);
    ret(c);
}

/// `TransformModifier_SetTransformRadius` (0x0036_0ba0): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_set_transform_radius_00360ba0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_v16` (0x0036_0ba8): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v16_00360ba8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_HasTransformChanged` (0x0036_0bb0): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_has_transform_changed_00360bb0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_v19` (0x0036_0bc0): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v19_00360bc0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_v20` (0x0036_0bc8): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v20_00360bc8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_v21` (0x0036_0bd0): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v21_00360bd0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_v22` (0x0036_0bd8): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v22_00360bd8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_v23` (0x0036_0be0): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v23_00360be0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_v24` (0x0036_0be8): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v24_00360be8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `TransformModifier_v25` (0x0036_0bf0): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_v25_00360bf0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_GetType` (0x0036_0bf8): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_get_type_00360bf8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `TransformModifier_Save` (0x0036_0c00): straight-line leaf. Mechanical port of the generated body.
pub fn transform_modifier_save_00360c00(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `BoostModifier_BaseV02` (0x0036_0c58): straight-line leaf. Mechanical port of the generated body.
pub fn boost_modifier_base_v02_00360c58(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `BoostModifier_BaseV04` (0x0036_0c68): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn boost_modifier_base_v04_00360c68(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw(c.g[A0][0] as u32);
    ret(c);
}

/// `BoostModifier_BaseGetType` (0x0036_0c70): straight-line leaf. Mechanical port of the generated body.
pub fn boost_modifier_base_get_type_00360c70(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `ModifierListNode_GetType` (0x0036_0ce8): straight-line leaf. Mechanical port of the generated body.
pub fn modifier_list_node_get_type_00360ce8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `ModifierListNode_OnTransfer` (0x0036_0cf0): straight-line leaf. Mechanical port of the generated body.
pub fn modifier_list_node_on_transfer_00360cf0(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `ModifierListNode_Save` (0x0036_0cf8): straight-line leaf. Mechanical port of the generated body.
pub fn modifier_list_node_save_00360cf8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `ParticleModifier_BaseUpdate` (0x0036_0d00): straight-line leaf. Mechanical port of the generated body.
pub fn particle_modifier_base_update_00360d00(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `ParticleModifier_BaseRender` (0x0036_0d08): straight-line leaf. Mechanical port of the generated body.
pub fn particle_modifier_base_render_00360d08(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `ParticleModifier_GetType` (0x0036_0d20): straight-line leaf. Mechanical port of the generated body.
pub fn particle_modifier_get_type_00360d20(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `DynamicParticleModifier_GetType` (0x0036_0d28): straight-line leaf. Mechanical port of the generated body.
pub fn dynamic_particle_modifier_get_type_00360d28(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x2;
    ret(c);
}

/// `HaloModifier_GetType` (0x0036_0d38): straight-line leaf. Mechanical port of the generated body.
pub fn halo_modifier_get_type_00360d38(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x3;
    ret(c);
}

/// `RailModifierListNode_v02` (0x0036_0d90): straight-line leaf. Mechanical port of the generated body.
pub fn rail_modifier_list_node_v02_00360d90(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `ModObj_v47` (0x0036_0dc8): straight-line leaf. Mechanical port of the generated body.
pub fn mod_obj_v47_00360dc8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `ModObj_AcceptsModifiers` (0x0036_0dd0): straight-line leaf. Mechanical port of the generated body.
pub fn mod_obj_accepts_modifiers_00360dd0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `AnimObject_BaseV15` (0x0036_1060): straight-line leaf. Mechanical port of the generated body.
pub fn anim_object_base_v15_00361060(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `AnimObject_BaseV53` (0x0036_1080): straight-line leaf. Mechanical port of the generated body.
pub fn anim_object_base_v53_00361080(c: &mut Cpu) {
    c.cycles += 3;
    c.mtc1(0, 0);
    ret(c);
}

/// `AnimObject_v19` (0x0036_1150): straight-line leaf. Mechanical port of the generated body.
pub fn anim_object_v19_00361150(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.g[A0][0];
    ret(c);
}

/// `AnimObject_v17` (0x0036_1198): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn anim_object_v17_00361198(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
    ret(c);
}

/// `AnimTeeter_v19` (0x0036_1458): straight-line leaf. Mechanical port of the generated body.
pub fn anim_teeter_v19_00361458(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.g[A0][0];
    ret(c);
}

/// `BoostModifier_GetType` (0x0036_14b8): straight-line leaf. Mechanical port of the generated body.
pub fn boost_modifier_get_type_003614b8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `Debounce_v40` (0x0036_14f8): straight-line leaf. Mechanical port of the generated body.
pub fn debounce_v40_003614f8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `Conveyor_v19` (0x0036_1528): straight-line leaf. Mechanical port of the generated body.
pub fn conveyor_v19_00361528(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1c));
    ret(c);
}

/// `FlexBridge_v19` (0x0036_1558): straight-line leaf. Mechanical port of the generated body.
pub fn flex_bridge_v19_00361558(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.g[A0][0];
    ret(c);
}

/// `FlexBridge_v38` (0x0036_1560): straight-line leaf. Mechanical port of the generated body.
pub fn flex_bridge_v38_00361560(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `FlexRail_v47` (0x0036_1578): straight-line leaf. Mechanical port of the generated body.
pub fn flex_rail_v47_00361578(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `FlexRail_v48` (0x0036_1580): straight-line leaf. Mechanical port of the generated body.
pub fn flex_rail_v48_00361580(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `FlexRail_ApplyImpulse` (0x0036_1588): straight-line leaf. Mechanical port of the generated body.
pub fn flex_rail_apply_impulse_00361588(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `FlexRail_GetContactVelocity` (0x0036_1590): straight-line leaf. Mechanical port of the generated body.
pub fn flex_rail_get_contact_velocity_00361590(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `FlexRail_v49` (0x0036_1598): straight-line leaf. Mechanical port of the generated body.
pub fn flex_rail_v49_00361598(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `FlexRail_v46` (0x0036_15a0): straight-line leaf. Mechanical port of the generated body.
pub fn flex_rail_v46_003615a0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `Floating_v19` (0x0036_1768): straight-line leaf. Mechanical port of the generated body.
pub fn floating_v19_00361768(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2c));
    ret(c);
}

/// `PositionModifier_Update` (0x0036_18f8): straight-line leaf. Mechanical port of the generated body.
pub fn position_modifier_update_003618f8(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `PositionModifier_HasTransformChanged` (0x0036_1900): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn position_modifier_has_transform_changed_00361900(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x44));
    ret(c);
}

/// `PositionModifier_GetType` (0x0036_1908): straight-line leaf. Mechanical port of the generated body.
pub fn position_modifier_get_type_00361908(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x3;
    ret(c);
}

/// `PositionModifier_GetTransformRadius` (0x0036_1930): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn position_modifier_get_transform_radius_00361930(c: &mut Cpu) {
    c.cycles += 2;
    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x40));
    ret(c);
}

/// `PositionModifier_SetTransformRadius` (0x0036_1938): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn position_modifier_set_transform_radius_00361938(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(12, (c.g[A0][0] as u32).wrapping_add(0x40));
    ret(c);
}

/// `ParentModifier_Update` (0x0036_19b8): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn parent_modifier_update_003619b8(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = 0x1;
    c.sw((c.g[A0][0] as u32).wrapping_add(0x44), c.g[V0][0]);
    ret(c);
}

/// `ParentModifier_v16` (0x0036_19c8): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn parent_modifier_v16_003619c8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x90));
    ret(c);
}

/// `ParentModifier_GetType` (0x0036_19d0): straight-line leaf. Mechanical port of the generated body.
pub fn parent_modifier_get_type_003619d0(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x4;
    ret(c);
}

/// `MagnetModifier_HasTransformChanged` (0x0036_1a10): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn magnet_modifier_has_transform_changed_00361a10(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x50));
    c.g[V0][0] = (0u64 < c.g[V0][0]) as u64;
    ret(c);
}

/// `MagnetModifier_GetTransformRadius` (0x0036_1a48): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn magnet_modifier_get_transform_radius_00361a48(c: &mut Cpu) {
    c.cycles += 2;
    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x40));
    ret(c);
}

/// `MagnetModifier_SetTransformRadius` (0x0036_1a50): straight-line leaf. Mechanical port of the generated body.
pub fn magnet_modifier_set_transform_radius_00361a50(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `MagnetModifier_GetType` (0x0036_1a58): straight-line leaf. Mechanical port of the generated body.
pub fn magnet_modifier_get_type_00361a58(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x6;
    ret(c);
}

/// `AvaSplineModifier_GetTransformRadius` (0x0036_1af8): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn ava_spline_modifier_get_transform_radius_00361af8(c: &mut Cpu) {
    c.cycles += 2;
    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x30));
    ret(c);
}

/// `AvaSplineModifier_SetTransformRadius` (0x0036_1b00): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn ava_spline_modifier_set_transform_radius_00361b00(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(12, (c.g[A0][0] as u32).wrapping_add(0x30));
    ret(c);
}

/// `AvaSplineModifier_GetType` (0x0036_1b08): straight-line leaf. Mechanical port of the generated body.
pub fn ava_spline_modifier_get_type_00361b08(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x7;
    ret(c);
}

/// `AvaSplineModifier_GetMatrix` (0x0036_1b10): straight-line leaf. Mechanical port of the generated body.
pub fn ava_spline_modifier_get_matrix_00361b10(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
    ret(c);
}

/// `SplineModifier_IsTransformFinished` (0x0036_1b48): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn spline_modifier_is_transform_finished_00361b48(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x50));
    ret(c);
}

/// `SplineModifier_ClearTransformFinished` (0x0036_1b50): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn spline_modifier_clear_transform_finished_00361b50(c: &mut Cpu) {
    c.cycles += 2;
    c.sw((c.g[A0][0] as u32).wrapping_add(0x50), 0u64);
    ret(c);
}

/// `SplineModifier_GetTransformRadius` (0x0036_1b78): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn spline_modifier_get_transform_radius_00361b78(c: &mut Cpu) {
    c.cycles += 2;
    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x4c));
    ret(c);
}

/// `SplineModifier_SetTransformRadius` (0x0036_1b80): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn spline_modifier_set_transform_radius_00361b80(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(12, (c.g[A0][0] as u32).wrapping_add(0x4c));
    ret(c);
}

/// `SplineModifier_HasTransformChanged` (0x0036_1b88): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn spline_modifier_has_transform_changed_00361b88(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x58));
    ret(c);
}

/// `SplineModifier_GetType` (0x0036_1bd8): straight-line leaf. Mechanical port of the generated body.
pub fn spline_modifier_get_type_00361bd8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x1;
    ret(c);
}

/// `MultiSplineModifier_GetTransformRadius` (0x0036_1c10): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn multi_spline_modifier_get_transform_radius_00361c10(c: &mut Cpu) {
    c.cycles += 2;
    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x18));
    ret(c);
}

/// `MultiSplineModifier_SetTransformRadius` (0x0036_1c18): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn multi_spline_modifier_set_transform_radius_00361c18(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(12, (c.g[A0][0] as u32).wrapping_add(0x18));
    ret(c);
}

/// `MultiSplineModifier_GetType` (0x0036_1c70): straight-line leaf. Mechanical port of the generated body.
pub fn multi_spline_modifier_get_type_00361c70(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x2;
    ret(c);
}

/// `RollerModifier_v08` (0x0036_1ca8): straight-line leaf. Mechanical port of the generated body.
pub fn roller_modifier_v08_00361ca8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `RollerModifier_v09` (0x0036_1cf8): straight-line leaf. Mechanical port of the generated body.
pub fn roller_modifier_v09_00361cf8(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    ret(c);
}

/// `RollerModifier_GetTransformRadius` (0x0036_1d20): straight-line leaf: 1 load(s). Mechanical port of the generated body.
pub fn roller_modifier_get_transform_radius_00361d20(c: &mut Cpu) {
    c.cycles += 2;
    c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x24));
    ret(c);
}

/// `RollerModifier_SetTransformRadius` (0x0036_1d28): straight-line leaf: 1 store(s). Mechanical port of the generated body.
pub fn roller_modifier_set_transform_radius_00361d28(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(12, (c.g[A0][0] as u32).wrapping_add(0x24));
    ret(c);
}

/// `RollerModifier_GetType` (0x0036_1d40): straight-line leaf. Mechanical port of the generated body.
pub fn roller_modifier_get_type_00361d40(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0x5;
    ret(c);
}

/// `AnimCombo_v19` (0x0036_1d88): straight-line leaf. Mechanical port of the generated body.
pub fn anim_combo_v19_00361d88(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.g[A0][0];
    ret(c);
}

/// `AnimDelta_v19` (0x0036_1e08): straight-line leaf. Mechanical port of the generated body.
pub fn anim_delta_v19_00361e08(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = c.g[A0][0];
    ret(c);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::put_words;
    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::ai::ai::tests::be_library;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_9;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ UV scroll

    /// The shared destructor fixture: half the seeds free a null object (the
    /// `operator delete` path stays off the heap manager) and half keep a real
    /// pointer with the flag cleared.
    pub(crate) fn destructor_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 2);
        be_library(c);
        if seed % 2 == 1 {
            c.g[A0][0] = 0;
            c.g[A1][0] = 1;
        } else {
            c.g[A0][0] = sx(DATA + (r.next_u32() & 0xfff0));
            c.g[A1][0] = sx(r.next_u32() & !1);
        }
    }

    // -----------------------------------------------------------------------
    // 0x3617b8 Floating_v27.

    // ------------------------------------------------------------------
    // Interrupts and textures.

    // ------------------------------------------------------------------
    // Graphics.

    pub(crate) fn h(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    // ------------------------------------------------------- object transforms

    // ------------------------------------------------------------------
    // Misc.

    // returns 1

    // ------------------------------------------------------------- momentum

    // -------------------------------------------------------- tex flip

    pub(crate) const DEFER: u32 = DATA + 0x1_0000;

    #[test]
    fn defer_man_emit_default_state_matches() {
        check_all(
            ee::s12::f_00364360__generated,
            defer_man_emit_default_state,
            20,
            &|c, seed| {
                let mut r = base_9(c, seed, 0x3643_60, 10);
                let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
                let pp = DATA + 0x1_1000;
                c.g[A0][0] = sx(DEFER);
                c.g[A1][0] = sx(pp);
                c.bus.write32(pp, DATA + 0x1_2000);
                // The GS state words the packet is built from.
                put_words(
                    c,
                    0x0050_1420,
                    &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                );
                put_words(c, DATA + 0x1_2000, &[0, 0, 0, 0, 0, 0, 0, 0]);
                put_words(c, 0x0050_1400, &[0, 0, 0, 0]);
                let _ = sp;
            },
        );
    }

    // ------------------------------------------------ RailModifier_UpdateBounds

    // (fakes imported above)

    // ------------------------------------------------------- vram heap

    // -- 0x00361290 IntersectInfo_dtor_2 -------------------------------------

    // -- 0x3612c0 IntersectInfo_ResetMatrix --------------------------------

    // -- Particle_v01 --------------------------------------------------------

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // -------------------------------------------- RailModifier_GetWorldMatrix

    // ------------------------------------------------------- FXLoader_ctor.

    // ------------------------------------------------ TexMan_CopyToTempTex.

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) const SELF: u32 = DATA;

    pub(crate) const PP: u32 = DATA + 0x10_0000;

    pub(crate) const PKT: u32 = DATA + 0x10_0100;

    /// `(self, type, mode, view)` with the jump table (0x492040) the game
    /// binary holds, the view-state index and a packet cursor.
    pub(crate) fn setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x4cd0, 0);
        let table = [
            0x365e20u32,
            0x364d3c,
            0x364e38,
            0x365190,
            0x365314,
            0x365624,
            0x3658d4,
            0x365d7c,
            0x365e20,
        ];
        for (i, t) in table.iter().enumerate() {
            c.bus.write32(0x0049_2040 + 4 * i as u32, *t);
        }
        for i in 0..0x400u32 {
            c.bus.write32(SELF + 0x69_cc0 + 4 * i, r.next_u32());
        }
        c.bus.write32(SELF + 0x69_cc0, r.next_u32() % 4);
        c.bus.write32(PP, PKT);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = (seed % 10) as u64;
        c.g[A2][0] = (seed / 10 % 3) as u64;
        c.g[A3][0] = (r.next_u32() % 3) as u64;
        c.g[T0][0] = PP as u64;
        c.pc = 0x0036_4cd0;
    }

    #[test]
    fn defer_man_emit_material_setup_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let mut c = fresh();
            setup(&mut c, seed);
            let b = c.cycles;
            run_generated(&mut c, ee::s12::f_00364cd0__generated);
            seen.insert(c.cycles - b);
        }
        assert!(seen.len() >= 12, "paths: {seen:?}");
    }

    use crate::game::fe::fepopup::tests::base_14;

    #[test]
    fn intersect_info_ctor_5_matches() {
        check(
            ee::s12::f_00361248__generated,
            intersect_info_ctor_5,
            150,
            &|c, seed| {
                let mut r = Rng(0x0036_1248 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1248;
                c.g[A0][0] = sx(DATA + 0x100 * (seed % 2));
                c.bus
                    .write32(DATA + 0x100 * (seed % 2) + 0x84, r.next_u32());
            },
        );
    }

    #[test]
    fn intersect_info_ctor_6_matches() {
        check(
            ee::s12::f_00361300__generated,
            intersect_info_ctor_6,
            150,
            &|c, seed| {
                let mut r = Rng(0x0036_1300 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1300;
                c.g[A0][0] = sx(DATA + 0x100 * (seed % 2));
                c.bus
                    .write32(DATA + 0x100 * (seed % 2) + 0x84, r.next_u32());
            },
        );
    }

    #[test]
    fn conveyor_node_ctor_matches() {
        check(
            ee::s12::f_00361500__generated,
            conveyor_node_ctor,
            150,
            &|c, seed| {
                let mut r = Rng(0x0036_1500 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1500;
                c.g[A0][0] = sx(DATA + 0x100 * (seed % 2));
            },
        );
    }

    #[test]
    fn counter_node_ctor_matches() {
        check(
            ee::s12::f_00361530__generated,
            counter_node_ctor,
            150,
            &|c, seed| {
                let mut r = Rng(0x0036_1530 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1530;
                c.g[A0][0] = sx(DATA + 0x100 * (seed % 2));
            },
        );
    }

    #[test]
    fn roller_modifier_v10_matches() {
        check(
            ee::s12::f_00361cd8__generated,
            roller_modifier_v10,
            150,
            &|c, seed| {
                let mut r = Rng(0x0036_1cd8 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1cd8;
                c.g[A0][0] = sx(DATA + 0x100 * (seed % 2));
                c.bus
                    .write32(DATA + 0x100 * (seed % 2) + 0x20, r.next_u32());
            },
        );
    }

    #[test]
    fn world_objects_global_ctors_matches() {
        check(
            ee::s12::f_00361e10__generated,
            world_objects_global_ctors,
            100,
            &|c, seed| {
                let mut r = Rng(0x0036_1e10 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1e10;
            },
        );
    }

    #[test]
    fn intc_table_shutdown_matches() {
        check(
            ee::s12::f_00361f40__generated,
            intc_table_shutdown,
            100,
            &|c, seed| {
                let mut r = Rng(0x0036_1f40 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0036_1f40;
            },
        );
    }

    #[test]
    fn intc_handler_save_regs_matches() {
        check(
            ee::s12::f_00362120__generated,
            intc_handler_save_regs,
            200,
            &|c, seed| {
                let mut r = Rng(0x0036_2120 ^ seed as u64);
                scramble(c, &mut r);
                for i in 0..32 {
                    c.f[i] = r.next_u32();
                }
                c.pc = 0x0036_2120;
                c.g[A0][0] = sx(DATA);
            },
        );
    }

    #[test]
    fn intc_handler_restore_regs_matches() {
        check(
            ee::s12::f_00362230__generated,
            intc_handler_restore_regs,
            200,
            &|c, seed| {
                let mut r = Rng(0x0036_2230 ^ seed as u64);
                scramble(c, &mut r);
                fill(c, &mut r, DATA, 64);
                c.pc = 0x0036_2230;
                c.g[A0][0] = sx(DATA);
            },
        );
    }

    /// The render state (`this`): its context block is at `this + 0x68000`.
    pub(crate) const THIS: u32 = DATA;

    /// The three words of the state (param 2).
    pub(crate) const STATE: u32 = DATA + 0x7_0000;

    /// The write pointer slot (`pp`) and the packet buffer it points at.
    pub(crate) const PP_2: u32 = DATA + 0x7_1000;

    pub(crate) const PKT_2: u32 = DATA + 0x7_2000;

    /// The zbuffer object that `*(gp + 0x2a90)` points at.
    pub(crate) const ZBUF_OBJ: u32 = DATA + 0x7_3000;

    /// The jump table of `DeferMan_EmitMaterialSetup` (0x492040).
    pub(crate) const MATERIAL_TABLE: [u32; 9] = [
        0x365e20, 0x364d3c, 0x364e38, 0x365190, 0x365314, 0x365624, 0x3658d4, 0x365d7c, 0x365e20,
    ];

    /// Random render state, last-state words equal to the new ones in some
    /// fields and random in others, every material index 0..=8 (0 takes the
    /// early exit), every layer, and the three setup modes.
    pub(crate) fn setup_2(c: &mut Cpu, seed: u32) {
        let mut r = base_14(c, seed, 0x363c20, 0);
        for (i, t) in MATERIAL_TABLE.iter().enumerate() {
            c.bus.write32(0x0049_2040 + 4 * i as u32, *t);
        }
        for i in 0..0x400u32 {
            c.bus.write32(THIS + 0x69_cc0 + 4 * i, r.next_u32());
        }
        for i in 0..0x80u32 {
            c.bus
                .write32(THIS + 0x68000 + 0x2ec0 + 4 * i, r.next_u32() & 0xffff);
        }
        c.bus.write32(GAME_GP + 0x2a90, ZBUF_OBJ);

        let mat = seed % 9;
        let mut state = [0u32; 5];
        for w in state.iter_mut() {
            *w = r.next_u32();
        }
        state[0] = (state[0] & !0x3c0) | (mat << 6);
        put_words(c, STATE, &state);
        for k in 0..5u32 {
            let v = if (seed >> k) & 1 == 0 {
                state[k as usize]
            } else {
                r.next_u32()
            };
            c.bus.write32(THIS + 0x69ca8 + 4 * k, v);
        }
        let layer = (seed / 2) % 3;
        c.bus.write32(
            THIS + 0x69cbc,
            if seed % 3 == 0 {
                state[3] & 0x3fff_ffff
            } else {
                r.next_u32()
            },
        );
        c.bus.write32(
            THIS + 0x69cc0,
            if seed % 4 < 2 {
                layer
            } else {
                r.next_u32() % 3
            },
        );
        c.bus.write32(
            THIS + 0x69cc4,
            if seed % 5 < 2 {
                state[2] & 0x1f
            } else {
                r.next_u32() % 32
            },
        );
        c.bus.write32(PP_2, PKT_2);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(STATE);
        c.g[A2][0] = layer as u64;
        c.g[A3][0] = sx(PP_2);
        c.pc = 0x0036_3c20;
    }

    #[test]
    fn defer_man_emit_state_change_matches() {
        check(
            ee::s12::f_00363c20__generated,
            defer_man_emit_state_change,
            200,
            &setup_2,
        );
    }

    #[test]
    fn gs_pkt_add_alpha_matches() {
        check(
            ee::s12::f_00362478__generated,
            gs_pkt_add_alpha,
            200,
            &|c, seed| {
                machine(c, seed, 0x2478, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x00362478;
            },
        );
    }

    #[test]
    fn roller_modifier_ctor_matches() {
        check(
            ee::s11::f_0035da70__generated,
            roller_modifier_ctor,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35da_70, 0);
                let this = DATA + 0x1000;
                let rdata = DATA + 0x2000;
                let ii = DATA + 0x3000;
                let ci = DATA + 0x3800;
                let body = DATA + 0x5000;
                let owner = DATA + 0x6000;
                let matrix = DATA + 0x7000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(rdata);
                c.g[A2][0] = sx(ii);
                c.g[A3][0] = sx(ci);
                fill(c, &mut r, this, 0x80);
                fill(c, &mut r, rdata, 0x10);
                fill(c, &mut r, ii, 0x40);
                fill(c, &mut r, ci, 0x40);
                fill(c, &mut r, body, 0x40);
                fill(c, &mut r, owner, 0x40);
                fill(c, &mut r, matrix, 0x40);
                c.bus.write32(this + 0x178, body);
                c.bus.write32(ii + 0x50, owner);
                c.bus.write32(ii + 0x48, matrix);
                c.bus.write32(rdata + 4, r.edge_f32());
                c.bus.write32(rdata + 8, r.edge_f32());
                for g in [0x29fc, 0x29f8, 0x29f4] {
                    c.bus.write32(GAME_GP - g, r.edge_f32());
                }
            },
        );
    }

    #[test]
    fn roller_modifier_ctor_2_matches() {
        check(
            ee::s11::f_0035df70__generated,
            roller_modifier_ctor_2,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35df_70, 0);
                let this = DATA + 0x1000;
                let frame = DATA + 0x3000;
                let body = DATA + 0x5000;
                let owner = DATA + 0x6000;
                let matrix = DATA + 0x7000;
                let inner = DATA + 0x8000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(frame);
                fill(c, &mut r, this, 0x80);
                fill(c, &mut r, frame, 0x40);
                fill(c, &mut r, body, 0x40);
                fill(c, &mut r, owner, 0x40);
                fill(c, &mut r, matrix, 0x40);
                fill(c, &mut r, inner, 0x40);
                // The replay frame: a body pointer at +0 and a load-body record.
                c.bus.write32(frame, body);
                c.bus.write32(body + 0x10, owner);
                c.bus.write32(body + 0x1c, 0);
                c.bus.write32(this + 0x178, body);
                c.bus.write32(this + 0xd0, owner);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), inner);
                for g in [0x29fc, 0x29f8, 0x29f4] {
                    c.bus.write32(GAME_GP - g, r.edge_f32());
                }
            },
        );
    }

    #[test]
    fn roller_modifier_collide_matches() {
        check(
            ee::s11::f_0035edc8__generated,
            roller_modifier_collide,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35ed_c8, 0);
                let this = DATA + 0x1000;
                let world = DATA + 0x8000;
                c.g[A0][0] = sx(this);
                fill(c, &mut r, this, 0xc0);
                fill(c, &mut r, world, 0x40);
                for off in (0..0x300u32).step_by(4) {
                    c.bus.write32(this + off, r.f32(4.0));
                }
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                for g in [0x29d4, 0x29d0] {
                    c.bus.write32(GAME_GP - g, r.edge_f32());
                }
            },
        );
    }

    /// Fixture layout in the test data area: the slot table, the blocks, and
    /// the gate word that switches the `VramHeap_FreeBlock` fake on.
    pub(crate) const OC666_TABLE: u32 = DATA + 0x2_0000;

    pub(crate) const OC666_BLOCKS: u32 = DATA + 0x3_0000;

    pub(crate) const OC666_CTRL: u32 = DATA + 0x20_1000;

    pub(crate) const OC666_MAGIC: u32 = 0x0666_0666;

    /// `VramHeap_FreeBlock` fake, gated on [`OC666_CTRL`]: logs the call and
    /// returns to `ra`; with the gate off it runs the body the slot held.
    pub(crate) fn oc666_fake_free_block(c: &mut Cpu) {
        if c.bus.read32(OC666_CTRL) != OC666_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc666_fake_free_block),
                ee::s12::f_003663d8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0036_63d8, ra);
    }

    pub(crate) fn oc666_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003663D8),
            oc666_fake_free_block,
            fakes::prev_cell(oc666_fake_free_block),
        );
    }

    /// A sub-block id, negative (an empty sub-block) when `negative`.
    pub(crate) fn oc666_block_id(r: &mut Rng, negative: bool) -> u32 {
        let v = r.next_u32() & 0x7fff_ffff;
        if negative {
            v | 0x8000_0000
        } else {
            v
        }
    }

    /// `VramHeap_FreeTextureBlocks` against the generated body: a random
    /// slot, both sub-block ids negative or not (all four combinations),
    /// `VramHeap_FreeBlock` as the gated fake.
    #[test]
    fn vram_heap_free_texture_blocks_port_matches() {
        oc666_install_fakes();
        fakes::covered(
            ee::s12::f_00366e30__generated,
            vram_heap_free_texture_blocks_port,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x0036_6e30, 2);
                c.bus.write32(OC666_CTRL, OC666_MAGIC);
                let heap = DATA;
                let idx = r.next_u32() % 8;
                let blk = OC666_BLOCKS + 0x100 * idx;
                c.bus.write32(heap + 0x23e8, OC666_TABLE);
                c.bus.write32(OC666_TABLE + 4 * idx, blk);
                let first = oc666_block_id(&mut r, (seed & 1) != 0);
                let second = oc666_block_id(&mut r, (seed & 2) != 0);
                c.bus.write32(blk + 0x30, first);
                c.bus.write32(blk + 0x34, second);
                c.g[A0][0] = sx(heap);
                c.g[A1][0] = sx(idx);
            },
        );
    }

    pub(crate) use crate::game::object::flexrailnode::tests::FIX;

    pub(crate) use crate::game::object::flexrailnode::tests::oc687_gate;
    pub(crate) use crate::game::object::flexrailnode::tests::oc687_install_fakes;

    pub(crate) const OC687_VRAM_OWNERS: u32 = 0x0053_ab80;

    /// `VramHeap_EvictRange`: 1..10 blocks of a chain (used, free, locked,
    /// owners equal to the skipped ones, owner costs), a size that fits
    /// somewhere or not; `VramHeap_FreeBlock` is a fake.
    #[test]
    fn vram_heap_evict_range_matches() {
        oc687_install_fakes();
        fakes::covered(
            ee::s12::f_003669f0__generated,
            vram_heap_evict_range,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x36_69f0, 3);
                oc687_gate(c);
                c.pc = 0x0036_69f0;
                let (heap, nodes) = (FIX, FIX + 0x4000);
                let n = 1 + r.next_u32() % 10;
                c.bus.write32(heap + 0x1ff0, nodes);
                c.bus.write32(heap + 0x23c0, 0);
                // The node before the first one (index -1): not used, huge.
                c.bus.write32(nodes - 0x1c, 0);
                c.bus.write32(nodes - 0x18, 0x7fff_ffff);
                c.bus.write32(nodes - 0x14, 0);
                c.bus.write32(nodes - 0x0c, u32::MAX);
                let skip_a = r.next_u32() % 8;
                let skip_b = r.next_u32() % 8;
                let mut total = 0;
                for i in 0..n {
                    let nd = nodes + 0x1c * i;
                    let used = r.next_u32() % 3 != 0;
                    let locked = r.next_u32() % 4 == 0;
                    c.bus.write32(nd, used as u32 | (locked as u32) << 1);
                    let size = 0x100 * (1 + r.next_u32() % 4);
                    total += size;
                    c.bus.write32(nd + 4, size);
                    let owner = match r.next_u32() % 4 {
                        0 => skip_a,
                        1 => skip_b,
                        _ => r.next_u32() % 8,
                    };
                    c.bus.write32(nd + 8, owner);
                    c.bus
                        .write32(nd + 0x10, if i + 1 < n { i + 1 } else { u32::MAX });
                }
                for i in 0..8 {
                    c.bus.write32(OC687_VRAM_OWNERS + 8 * i, r.next_u32() % 8);
                    c.bus
                        .write32(OC687_VRAM_OWNERS + 8 * i + 4, r.next_u32() % 50);
                }
                c.g[A0][0] = heap as u64;
                c.g[A1][0] = match seed % 6 {
                    0 => 0x100,
                    1 => total as u64,
                    2 => (total + 0x100) as u64,
                    _ => (0x100 * (1 + r.next_u32() % 8)) as u64,
                };
                c.g[A2][0] = skip_a as u64;
                c.g[A3][0] = if seed % 5 == 0 {
                    0x7fff_ffff
                } else {
                    skip_b as u64
                };
                c.g[T0][0] = (r.next_u32() % 8) as u64;
            },
        );
    }

    use crate::difftest::fakes::check_reaching;
    use crate::difftest::SP as OC1473_SP0;
    use crate::difftest::SP as STACK_TOP;

    pub(crate) const OC1473_CTRL: u32 = DATA + 0x7_f800;

    pub(crate) const OC1473_MAGIC: u32 = 0x1473_c0de;

    pub(crate) const OC1473_SELF: u32 = DATA;

    pub(crate) const OC1473_GS: u32 = DATA + 0x7_0000;

    pub(crate) const OC1473_TEXMAN: u32 = DATA + 0x7_8000;

    pub(crate) const OC1473_STATES: u32 = DATA + 0x7_c000;

    pub(crate) const OC1473_NODES: u32 = DATA + 0x7_d000;

    pub(crate) const OC1473_TAILS: u32 = DATA + 0x7_e000;

    pub(crate) const OC1473_CELLS: u32 = DATA + 0x7_f000;

    pub(crate) const OC1473_PKT: u32 = DATA + 0x8_0000;

    /// Gated fake of a callee slot: logs the call (all registers) like
    /// `fakes::fake`, only when this test's gate word is set.
    macro_rules! oc1473_fake {
        ($name:ident, $prev:ident, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1473_CTRL) != OC1473_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let target = c.pc;
                let ret = c.g[RA][0] as u32;
                fakes::fake(c, target, ret);
            }
        };
    }

    oc1473_fake!(
        oc1473_f_build,
        OC1473_P_BUILD,
        ee::s12::f_00362de8__generated
    );

    oc1473_fake!(
        oc1473_f_default,
        OC1473_P_DEFAULT,
        ee::s12::f_00364360__generated
    );

    oc1473_fake!(oc1473_f_sort, OC1473_P_SORT, ee::s12::f_00364050__generated);

    oc1473_fake!(
        oc1473_f_reset,
        OC1473_P_RESET,
        ee::s12::f_003666f8__generated
    );

    oc1473_fake!(oc1473_f_mode, OC1473_P_MODE, ee::s12::f_0038f300__generated);

    oc1473_fake!(
        oc1473_f_to_spr,
        OC1473_P_TO_SPR,
        ee::s12::f_00365f68__generated
    );

    oc1473_fake!(
        oc1473_f_state,
        OC1473_P_STATE,
        ee::s12::f_00363c20__generated
    );

    oc1473_fake!(oc1473_f_bind, OC1473_P_BIND, ee::s12::f_00368660__generated);

    oc1473_fake!(oc1473_f_fog, OC1473_P_FOG, ee::s12::f_0036ac00__generated);

    oc1473_fake!(
        oc1473_f_bloom,
        OC1473_P_BLOOM,
        ee::s12::f_0036c790__generated
    );

    oc1473_fake!(
        oc1473_f_filter,
        OC1473_P_FILTER,
        ee::s12::f_003904a0__generated
    );

    oc1473_fake!(
        oc1473_f_from_spr,
        OC1473_P_FROM_SPR,
        ee::s12::f_00365fa8__generated
    );

    oc1473_fake!(
        oc1473_f_invalidate,
        OC1473_P_INV,
        ee::s13::f_00396128__generated
    );

    pub(crate) fn oc1473_install() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00362DE8),
            oc1473_f_build,
            &OC1473_P_BUILD,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00364360),
            oc1473_f_default,
            &OC1473_P_DEFAULT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00364050),
            oc1473_f_sort,
            &OC1473_P_SORT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003666F8),
            oc1473_f_reset,
            &OC1473_P_RESET,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F300),
            oc1473_f_mode,
            &OC1473_P_MODE,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00365F68),
            oc1473_f_to_spr,
            &OC1473_P_TO_SPR,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00363C20),
            oc1473_f_state,
            &OC1473_P_STATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00368660),
            oc1473_f_bind,
            &OC1473_P_BIND,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0036AC00),
            oc1473_f_fog,
            &OC1473_P_FOG,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0036C790),
            oc1473_f_bloom,
            &OC1473_P_BLOOM,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003904A0),
            oc1473_f_filter,
            &OC1473_P_FILTER,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00365FA8),
            oc1473_f_from_spr,
            &OC1473_P_FROM_SPR,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00396128),
            oc1473_f_invalidate,
            &OC1473_P_INV,
        );
    }

    pub(crate) fn oc1473_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// 0..5 buckets of 0..3 nodes each (some empty), nodes sharing a few
    /// states and texture keys (with and without a packet), pass types from a
    /// table that includes the fog (6) and bloom/filter (9) passes, 0..2
    /// views; fakes for every callee, unwinding at call `calls` (0: never).
    pub(crate) fn oc1473_setup(c: &mut Cpu, seed: u32, calls: u32) {
        oc1473_install();
        let mut r: Rng = fakes::machine(c, seed, 0x1473, calls);
        c.pc = 0x0036_3490;
        oc1473_w(c, OC1473_CTRL, OC1473_MAGIC);
        let gp = GAME_GP;
        oc1473_w(c, gp + 0x2a90, OC1473_GS);
        oc1473_w(c, gp + 0x1384, OC1473_CELLS + 0x100);
        let ring = r.next_u32();
        oc1473_w(c, OC1473_CELLS + 0x100, ring);
        oc1473_w(c, OC1473_GS + 0x18f4, OC1473_TEXMAN);
        oc1473_w(c, OC1473_GS + 0x59c0, (seed / 3) % 3);
        let n = seed % 5;
        oc1473_w(c, OC1473_SELF + 0x6_7ca4, n);
        let pa = [3u32, 6, 6, 9, 12, 0][(r.next_u32() % 6) as usize];
        let pb = [6u32, 9, 9, 3, 31, 9][(r.next_u32() % 6) as usize];
        let pc = [0u32, 6, 9, 5][(r.next_u32() % 4) as usize];
        oc1473_w(c, 0x004a_4058, pa);
        oc1473_w(c, 0x004a_405c, pb);
        oc1473_w(c, OC1473_SP0 - 0x110 + 8, pc);
        for s in 0..4u32 {
            let bits = (r.next_u32() % 32) << 5 | (r.next_u32() & !0x3e0);
            oc1473_w(c, OC1473_STATES + 0x40 * s + 8, bits);
        }
        let tex = |r: &mut Rng| -> u32 {
            if r.next_u32() % 4 == 0 {
                0xffff
            } else {
                r.next_u32() % 16
            }
        };
        let mut k = 0u32;
        for i in 0..n {
            let len = if r.next_u32() % 6 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            let head = if len == 0 { 0 } else { OC1473_NODES + 0x40 * k };
            oc1473_w(c, OC1473_SELF + 0x6_7cac + 8 * i, head);
            for j in 0..len {
                let node = OC1473_NODES + 0x40 * k;
                let state = OC1473_STATES + 0x40 * (r.next_u32() % 4);
                oc1473_w(c, node, state);
                let key = tex(&mut r) | tex(&mut r) << 16;
                oc1473_w(c, node + 4, key);
                oc1473_w(c, node + 8, r.next_u32());
                let packet = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                oc1473_w(c, node + 0xc, packet);
                oc1473_w(c, node + 0x10, OC1473_TAILS + 0x10 * k);
                let link = if j + 1 < len {
                    OC1473_NODES + 0x40 * (k + 1)
                } else {
                    0
                };
                oc1473_w(c, node + 0x18, link);
                k += 1;
            }
        }
        oc1473_w(c, OC1473_CELLS, OC1473_PKT + 0x10 * (r.next_u32() % 4));
        c.g[A0][0] = sx(OC1473_SELF);
        c.g[A1][0] = sx(OC1473_CELLS);
        c.g[A2][0] = sx(OC1473_CELLS + 0x10);
        c.g[A3][0] = sx(OC1473_CELLS + 0x30);
        c.g[T0][0] = sx(OC1473_CELLS + 0x20);
    }

    /// `PS2GraphicsMan_RenderFrame` against the generated body, fakes
    /// unwinding after any call.
    #[test]
    fn ps2_graphics_man_render_frame_matches() {
        fakes::covered(
            ee::s12::f_00363490__generated,
            ps2_graphics_man_render_frame,
            300,
            &|c, seed| oc1473_setup(c, seed, 40),
        );
    }

    /// Every call arm of the body is reached (return addresses of the calls).
    #[test]
    fn ps2_graphics_man_render_frame_reaches_every_call() {
        fakes::check_reaching(
            ee::s12::f_00363490__generated,
            ps2_graphics_man_render_frame,
            300,
            &[
                0x0036_34d4,
                0x0036_3540,
                0x0036_3548,
                0x0036_3550,
                0x0036_356c,
                0x0036_3580,
                0x0036_358c,
                0x0036_37f8,
                0x0036_3830,
                0x0036_38e8,
                0x0036_3950,
                0x0036_3a20,
                0x0036_3a58,
                0x0036_3ac0,
                0x0036_3be0,
                0x0036_3bec,
            ],
            &|c, seed| oc1473_setup(c, seed, 0),
        );
    }

    /// The seeds make many different paths (distinct cycle totals).
    #[test]
    fn ps2_graphics_man_render_frame_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1473_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s12::f_00363490__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 30, "only {} distinct paths", seen.len());
    }

    /// Gate word of the callee fakes (they answer only while it holds the magic).
    pub(crate) const OC1474_CTRL: u32 = DATA + 0x000e_0000;

    pub(crate) const OC1474_MAGIC: u32 = 0x4244_4d31;

    /// FindBucket results, one word per call index.
    pub(crate) const OC1474_FIND1: u32 = DATA + 0x000e_0100;

    /// The defer manager (`count` at +0, records at +0x80, batch state at +0x60000).
    pub(crate) const OC1474_MAN: u32 = DATA;

    /// Scratchpad stream ring (word at +0x10 sizes the chunks) and the buffer it hands out.
    pub(crate) const OC1474_RING: u32 = DATA + 0x0008_0000;

    pub(crate) const OC1474_BUF: u32 = DATA + 0x0007_0000;

    pub(crate) static OC1474_PREV_SYNC: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_BEGIN: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_NEXT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_WAIT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_INTERN: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_FIND1: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_SORT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1474_PREV_APPEND: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1474_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC1474_CTRL) == OC1474_MAGIC
    }

    pub(crate) fn oc1474_fake_sync(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_SYNC, ee::s15::f_00424698__generated);
        }
        fakes::fake_call(c, 0x0042_4698);
    }

    /// `SprStream_BeginBlockUpload`: answers the fixed record buffer.
    pub(crate) fn oc1474_fake_begin(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_BEGIN, ee::s12::f_0038f4f8__generated);
        }
        fakes::fake_call(c, 0x0038_f4f8);
        c.g[V0][0] = sx(OC1474_BUF);
    }

    pub(crate) fn oc1474_fake_next(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_NEXT, ee::s12::f_0038f6a8__generated);
        }
        fakes::fake_call(c, 0x0038_f6a8);
    }

    pub(crate) fn oc1474_fake_wait(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_WAIT, ee::s12::f_0038f7b0__generated);
        }
        fakes::fake_call(c, 0x0038_f7b0);
    }

    pub(crate) fn oc1474_fake_intern(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_INTERN, ee::s13::f_00394ed0__generated);
        }
        fakes::fake_call(c, 0x0039_4ed0);
    }

    /// `DeferMan_FindBucket`: the seeded result, 0 (no bucket yet) or a node pointer.
    pub(crate) fn oc1474_fake_find1(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_FIND1, ee::s13::f_00395000__generated);
        }
        let n = c.bus.read32(fakes::LOG_COUNT);
        let result = c.bus.read32(OC1474_FIND1 + 4 * (n % 64));
        fakes::fake_call(c, 0x0039_5000);
        c.g[V0][0] = result as u64;
    }

    pub(crate) fn oc1474_fake_sort(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_SORT, ee::s12::f_00364240__generated);
        }
        fakes::fake_call(c, 0x0036_4240);
    }

    pub(crate) fn oc1474_fake_append(c: &mut Cpu) {
        if !oc1474_gated(c) {
            return fakes::fall_back(c, &OC1474_PREV_APPEND, ee::s12::f_00362978__generated);
        }
        fakes::fake_call(c, 0x0036_2978);
    }

    pub(crate) fn oc1474_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00424698),
            oc1474_fake_sync,
            &OC1474_PREV_SYNC,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F4F8),
            oc1474_fake_begin,
            &OC1474_PREV_BEGIN,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F6A8),
            oc1474_fake_next,
            &OC1474_PREV_NEXT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F7B0),
            oc1474_fake_wait,
            &OC1474_PREV_WAIT,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00394ED0),
            oc1474_fake_intern,
            &OC1474_PREV_INTERN,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00395000),
            oc1474_fake_find1,
            &OC1474_PREV_FIND1,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00364240),
            oc1474_fake_sort,
            &OC1474_PREV_SORT,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00362978),
            oc1474_fake_append,
            &OC1474_PREV_APPEND,
        );
    }

    /// `DeferMan_BuildBuckets`: files the frame's 0x80-byte draw records into
    /// buckets, streaming them through the scratchpad ring in chunks (a
    /// chunk loop and a tail loop). Random chunk sizes (including 0, which
    /// divides by zero), record counts with and without a tail, records with
    /// and without a continuation flag, `FindBucket` answering "none" and a
    /// node, and an unwind in any callee.
    #[test]
    fn deferman_build_buckets_matches() {
        oc1474_install_fakes();
        check_reaching(
            ee::s12::f_00362de8__generated,
            deferman_build_buckets,
            400,
            &[
                0x0036_2e40,
                0x0036_2e98,
                0x0036_2ed8,
                0x0036_2f70,
                0x0036_3010,
                0x0036_3084,
                0x0036_3138,
                0x0036_3174,
                0x0036_317c,
                0x0036_3198,
                0x0036_3240,
                0x0036_32e4,
                0x0036_3358,
                0x0036_340c,
                0x0036_345c,
            ],
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1474_0000, 30);
                c.pc = 0x0036_2de8;
                c.g[SP][0] = sx(STACK_TOP);
                c.bus.write32(OC1474_CTRL, OC1474_MAGIC);
                c.g[A0][0] = sx(OC1474_MAN);
                // Ring: chunk = word(+0x10) / 8 records (0 now and then).
                c.bus.write32(GAME_GP + 0x1384, OC1474_RING);
                let chunk = if seed % 13 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 6
                };
                c.bus
                    .write32(OC1474_RING + 0x10, chunk * 8 + r.next_u32() % 8);
                let count = r.next_u32() % 22;
                c.bus.write32(OC1474_MAN, count);
                // The record buffer the stream hands out: random states and
                // textures, continuation flag (+0x1e) set in about 40%.
                fill(c, &mut r, OC1474_BUF, 0x80 * 8 / 4);
                for k in 0..8u32 {
                    let cont = if r.next_u32() % 5 < 2 {
                        1 + (r.next_u32() & 0xff) as u16
                    } else {
                        0
                    };
                    c.bus.write16(OC1474_BUF + 0x80 * k + 0x1e, cont);
                }
                // FindBucket: no bucket (0) or an existing node.
                for n in 0..64u32 {
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        OC1474_MAN + 0x5_7498 + 0x20 * (r.next_u32() % 8)
                    };
                    c.bus.write32(OC1474_FIND1 + 4 * n, v);
                }
            },
        );
    }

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

    /// `RailModifier_v04` (0x0035_cfe0) against the generated body.
    #[test]
    fn rail_modifier_v04_0035cfe0_matches() {
        check(
            ee::s11::f_0035cfe0__generated,
            rail_modifier_v04_0035cfe0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x35cfe0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SyncProcess_ReturnSelf` (0x0035_fdd0) against the generated body.
    #[test]
    fn sync_process_return_self_matches() {
        check(
            ee::s12::f_0035fdd0__generated,
            sync_process_return_self,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x35fdd0, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[A1][0] = leaf_val(&mut r);
                c.g[A2][0] = leaf_val(&mut r);
                c.g[A3][0] = leaf_val(&mut r);
                c.g[T0][0] = leaf_val(&mut r);
                c.g[T1][0] = leaf_val(&mut r);
                c.g[T2][0] = leaf_val(&mut r);
                c.g[T3][0] = leaf_val(&mut r);
                c.f[12] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[16] = r.edge_f32();
                c.f[18] = r.edge_f32();
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_Update` (0x0036_0720) against the generated body.
    #[test]
    fn game_process_update_00360720_matches() {
        check(
            ee::s12::f_00360720__generated,
            game_process_update_00360720,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360720, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_Render` (0x0036_0730) against the generated body.
    #[test]
    fn game_process_render_00360730_matches() {
        check(
            ee::s12::f_00360730__generated,
            game_process_render_00360730,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360730, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_v05` (0x0036_0738) against the generated body.
    #[test]
    fn game_process_v05_00360738_matches() {
        check(
            ee::s12::f_00360738__generated,
            game_process_v05_00360738,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360738, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_IdLessEqual` (0x0036_0740) against the generated body.
    #[test]
    fn game_process_id_less_equal_00360740_matches() {
        check(
            ee::s12::f_00360740__generated,
            game_process_id_less_equal_00360740,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360740, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_IdEquals` (0x0036_0748) against the generated body.
    #[test]
    fn game_process_id_equals_00360748_matches() {
        check(
            ee::s12::f_00360748__generated,
            game_process_id_equals_00360748,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360748, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_GetId` (0x0036_0750) against the generated body.
    #[test]
    fn game_process_get_id_00360750_matches() {
        check(
            ee::s12::f_00360750__generated,
            game_process_get_id_00360750,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360750, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_v09` (0x0036_0758) against the generated body.
    #[test]
    fn game_process_v09_00360758_matches() {
        check(
            ee::s12::f_00360758__generated,
            game_process_v09_00360758,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360758, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_IsType` (0x0036_0760) against the generated body.
    #[test]
    fn game_process_is_type_00360760_matches() {
        check(
            ee::s12::f_00360760__generated,
            game_process_is_type_00360760,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360760, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_Save` (0x0036_0778) against the generated body.
    #[test]
    fn game_process_save_00360778_matches() {
        check(
            ee::s12::f_00360778__generated,
            game_process_save_00360778,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360778, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `GameProcess_v13` (0x0036_0780) against the generated body.
    #[test]
    fn game_process_v13_00360780_matches() {
        check(
            ee::s12::f_00360780__generated,
            game_process_v13_00360780,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360780, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TypedProcess_Update` (0x0036_0788) against the generated body.
    #[test]
    fn typed_process_update_00360788_matches() {
        check(
            ee::s12::f_00360788__generated,
            typed_process_update_00360788,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360788, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TypedProcess_Render` (0x0036_0790) against the generated body.
    #[test]
    fn typed_process_render_00360790_matches() {
        check(
            ee::s12::f_00360790__generated,
            typed_process_render_00360790,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360790, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TypedProcess_v14` (0x0036_0798) against the generated body.
    #[test]
    fn typed_process_v14_00360798_matches() {
        check(
            ee::s12::f_00360798__generated,
            typed_process_v14_00360798,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360798, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SyncProcess_GetId` (0x0036_0880) against the generated body.
    #[test]
    fn sync_process_get_id_00360880_matches() {
        check(
            ee::s12::f_00360880__generated,
            sync_process_get_id_00360880,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x360880, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v15` (0x0036_0910) against the generated body.
    #[test]
    fn world_obj_v15_00360910_matches() {
        check(
            ee::s12::f_00360910__generated,
            world_obj_v15_00360910,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360910, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v16` (0x0036_0918) against the generated body.
    #[test]
    fn world_obj_v16_00360918_matches() {
        check(
            ee::s12::f_00360918__generated,
            world_obj_v16_00360918,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360918, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v11` (0x0036_0920) against the generated body.
    #[test]
    fn world_obj_v11_00360920_matches() {
        check(
            ee::s12::f_00360920__generated,
            world_obj_v11_00360920,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x360920, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, true, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v17` (0x0036_0930) against the generated body.
    #[test]
    fn world_obj_v17_00360930_matches() {
        check(
            ee::s12::f_00360930__generated,
            world_obj_v17_00360930,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360930, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v18` (0x0036_0938) against the generated body.
    #[test]
    fn world_obj_v18_00360938_matches() {
        check(
            ee::s12::f_00360938__generated,
            world_obj_v18_00360938,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360938, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v19` (0x0036_0940) against the generated body.
    #[test]
    fn world_obj_v19_00360940_matches() {
        check(
            ee::s12::f_00360940__generated,
            world_obj_v19_00360940,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360940, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v20` (0x0036_0948) against the generated body.
    #[test]
    fn world_obj_v20_00360948_matches() {
        check(
            ee::s12::f_00360948__generated,
            world_obj_v20_00360948,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360948, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v21` (0x0036_0950) against the generated body.
    #[test]
    fn world_obj_v21_00360950_matches() {
        check(
            ee::s12::f_00360950__generated,
            world_obj_v21_00360950,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360950, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v22` (0x0036_0958) against the generated body.
    #[test]
    fn world_obj_v22_00360958_matches() {
        check(
            ee::s12::f_00360958__generated,
            world_obj_v22_00360958,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360958, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v23` (0x0036_0960) against the generated body.
    #[test]
    fn world_obj_v23_00360960_matches() {
        check(
            ee::s12::f_00360960__generated,
            world_obj_v23_00360960,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360960, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v25` (0x0036_0980) against the generated body.
    #[test]
    fn world_obj_v25_00360980_matches() {
        check(
            ee::s12::f_00360980__generated,
            world_obj_v25_00360980,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x360980, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v28` (0x0036_09a0) against the generated body.
    #[test]
    fn world_obj_v28_003609a0_matches() {
        check(
            ee::s12::f_003609a0__generated,
            world_obj_v28_003609a0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609a0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_GetMatrixAt` (0x0036_09a8) against the generated body.
    #[test]
    fn world_obj_get_matrix_at_003609a8_matches() {
        check(
            ee::s12::f_003609a8__generated,
            world_obj_get_matrix_at_003609a8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609a8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v30` (0x0036_09b0) against the generated body.
    #[test]
    fn world_obj_v30_003609b0_matches() {
        check(
            ee::s12::f_003609b0__generated,
            world_obj_v30_003609b0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609b0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v31` (0x0036_09c0) against the generated body.
    #[test]
    fn world_obj_v31_003609c0_matches() {
        check(
            ee::s12::f_003609c0__generated,
            world_obj_v31_003609c0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609c0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v32` (0x0036_09c8) against the generated body.
    #[test]
    fn world_obj_v32_003609c8_matches() {
        check(
            ee::s12::f_003609c8__generated,
            world_obj_v32_003609c8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609c8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_HandleEvent` (0x0036_09d0) against the generated body.
    #[test]
    fn world_obj_handle_event_003609d0_matches() {
        check(
            ee::s12::f_003609d0__generated,
            world_obj_handle_event_003609d0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609d0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v37` (0x0036_09d8) against the generated body.
    #[test]
    fn world_obj_v37_003609d8_matches() {
        check(
            ee::s12::f_003609d8__generated,
            world_obj_v37_003609d8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609d8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v38` (0x0036_09e0) against the generated body.
    #[test]
    fn world_obj_v38_003609e0_matches() {
        check(
            ee::s12::f_003609e0__generated,
            world_obj_v38_003609e0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609e0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v39` (0x0036_09e8) against the generated body.
    #[test]
    fn world_obj_v39_003609e8_matches() {
        check(
            ee::s12::f_003609e8__generated,
            world_obj_v39_003609e8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609e8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v40` (0x0036_09f0) against the generated body.
    #[test]
    fn world_obj_v40_003609f0_matches() {
        check(
            ee::s12::f_003609f0__generated,
            world_obj_v40_003609f0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609f0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v41` (0x0036_09f8) against the generated body.
    #[test]
    fn world_obj_v41_003609f8_matches() {
        check(
            ee::s12::f_003609f8__generated,
            world_obj_v41_003609f8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3609f8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_GetContactVelocity` (0x0036_0a00) against the generated body.
    #[test]
    fn world_obj_get_contact_velocity_00360a00_matches() {
        check(
            ee::s12::f_00360a00__generated,
            world_obj_get_contact_velocity_00360a00,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a00, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_ApplyImpulse` (0x0036_0a08) against the generated body.
    #[test]
    fn world_obj_apply_impulse_00360a08_matches() {
        check(
            ee::s12::f_00360a08__generated,
            world_obj_apply_impulse_00360a08,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a08, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `WorldObj_v46` (0x0036_0a20) against the generated body.
    #[test]
    fn world_obj_v46_00360a20_matches() {
        check(
            ee::s12::f_00360a20__generated,
            world_obj_v46_00360a20,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a20, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `DeadNode_KillRestorable` (0x0036_0a50) against the generated body.
    #[test]
    fn dead_node_kill_restorable_00360a50_matches() {
        check(
            ee::s12::f_00360a50__generated,
            dead_node_kill_restorable_00360a50,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a50, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `DeadNode_Kill` (0x0036_0a58) against the generated body.
    #[test]
    fn dead_node_kill_00360a58_matches() {
        check(
            ee::s12::f_00360a58__generated,
            dead_node_kill_00360a58,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a58, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `DeadNode_HandleEvent` (0x0036_0a60) against the generated body.
    #[test]
    fn dead_node_handle_event_00360a60_matches() {
        check(
            ee::s12::f_00360a60__generated,
            dead_node_handle_event_00360a60,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a60, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `DeadFade_HandleEvent` (0x0036_0a68) against the generated body.
    #[test]
    fn dead_fade_handle_event_00360a68_matches() {
        check(
            ee::s12::f_00360a68__generated,
            dead_fade_handle_event_00360a68,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a68, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Hide_KillRestorable` (0x0036_0a98) against the generated body.
    #[test]
    fn hide_kill_restorable_00360a98_matches() {
        check(
            ee::s12::f_00360a98__generated,
            hide_kill_restorable_00360a98,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360a98, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Hide_Kill` (0x0036_0aa0) against the generated body.
    #[test]
    fn hide_kill_00360aa0_matches() {
        check(
            ee::s12::f_00360aa0__generated,
            hide_kill_00360aa0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360aa0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Hide_HandleEvent` (0x0036_0aa8) against the generated body.
    #[test]
    fn hide_handle_event_00360aa8_matches() {
        check(
            ee::s12::f_00360aa8__generated,
            hide_handle_event_00360aa8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360aa8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Hide_v40` (0x0036_0ab0) against the generated body.
    #[test]
    fn hide_v40_00360ab0_matches() {
        check(
            ee::s12::f_00360ab0__generated,
            hide_v40_00360ab0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360ab0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RestoreNode_KillRestorable` (0x0036_0ae0) against the generated body.
    #[test]
    fn restore_node_kill_restorable_00360ae0_matches() {
        check(
            ee::s12::f_00360ae0__generated,
            restore_node_kill_restorable_00360ae0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360ae0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RestoreNode_HandleEvent` (0x0036_0ae8) against the generated body.
    #[test]
    fn restore_node_handle_event_00360ae8_matches() {
        check(
            ee::s12::f_00360ae8__generated,
            restore_node_handle_event_00360ae8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360ae8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_Update` (0x0036_0b30) against the generated body.
    #[test]
    fn transform_modifier_update_00360b30_matches() {
        check(
            ee::s12::f_00360b30__generated,
            transform_modifier_update_00360b30,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b30, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_UpdateTransform` (0x0036_0b38) against the generated body.
    #[test]
    fn transform_modifier_update_transform_00360b38_matches() {
        check(
            ee::s12::f_00360b38__generated,
            transform_modifier_update_transform_00360b38,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b38, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_PostUpdate` (0x0036_0b40) against the generated body.
    #[test]
    fn transform_modifier_post_update_00360b40_matches() {
        check(
            ee::s12::f_00360b40__generated,
            transform_modifier_post_update_00360b40,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b40, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_IsTransformFinished` (0x0036_0b50) against the generated body.
    #[test]
    fn transform_modifier_is_transform_finished_00360b50_matches() {
        check(
            ee::s12::f_00360b50__generated,
            transform_modifier_is_transform_finished_00360b50,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b50, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_ClearTransformFinished` (0x0036_0b58) against the generated body.
    #[test]
    fn transform_modifier_clear_transform_finished_00360b58_matches() {
        check(
            ee::s12::f_00360b58__generated,
            transform_modifier_clear_transform_finished_00360b58,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b58, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v08` (0x0036_0b60) against the generated body.
    #[test]
    fn transform_modifier_v08_00360b60_matches() {
        check(
            ee::s12::f_00360b60__generated,
            transform_modifier_v08_00360b60,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b60, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v09` (0x0036_0b68) against the generated body.
    #[test]
    fn transform_modifier_v09_00360b68_matches() {
        check(
            ee::s12::f_00360b68__generated,
            transform_modifier_v09_00360b68,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b68, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v10` (0x0036_0b70) against the generated body.
    #[test]
    fn transform_modifier_v10_00360b70_matches() {
        check(
            ee::s12::f_00360b70__generated,
            transform_modifier_v10_00360b70,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b70, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_Render` (0x0036_0b78) against the generated body.
    #[test]
    fn transform_modifier_render_00360b78_matches() {
        check(
            ee::s12::f_00360b78__generated,
            transform_modifier_render_00360b78,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b78, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_SetTransformBounds` (0x0036_0b88) against the generated body.
    #[test]
    fn transform_modifier_set_transform_bounds_00360b88_matches() {
        check(
            ee::s12::f_00360b88__generated,
            transform_modifier_set_transform_bounds_00360b88,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b88, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_GetTransformRadius` (0x0036_0b90) against the generated body.
    #[test]
    fn transform_modifier_get_transform_radius_00360b90_matches() {
        check(
            ee::s12::f_00360b90__generated,
            transform_modifier_get_transform_radius_00360b90,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360b90, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_SetTransformRadius` (0x0036_0ba0) against the generated body.
    #[test]
    fn transform_modifier_set_transform_radius_00360ba0_matches() {
        check(
            ee::s12::f_00360ba0__generated,
            transform_modifier_set_transform_radius_00360ba0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360ba0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v16` (0x0036_0ba8) against the generated body.
    #[test]
    fn transform_modifier_v16_00360ba8_matches() {
        check(
            ee::s12::f_00360ba8__generated,
            transform_modifier_v16_00360ba8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360ba8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_HasTransformChanged` (0x0036_0bb0) against the generated body.
    #[test]
    fn transform_modifier_has_transform_changed_00360bb0_matches() {
        check(
            ee::s12::f_00360bb0__generated,
            transform_modifier_has_transform_changed_00360bb0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bb0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v19` (0x0036_0bc0) against the generated body.
    #[test]
    fn transform_modifier_v19_00360bc0_matches() {
        check(
            ee::s12::f_00360bc0__generated,
            transform_modifier_v19_00360bc0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bc0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v20` (0x0036_0bc8) against the generated body.
    #[test]
    fn transform_modifier_v20_00360bc8_matches() {
        check(
            ee::s12::f_00360bc8__generated,
            transform_modifier_v20_00360bc8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bc8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v21` (0x0036_0bd0) against the generated body.
    #[test]
    fn transform_modifier_v21_00360bd0_matches() {
        check(
            ee::s12::f_00360bd0__generated,
            transform_modifier_v21_00360bd0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bd0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v22` (0x0036_0bd8) against the generated body.
    #[test]
    fn transform_modifier_v22_00360bd8_matches() {
        check(
            ee::s12::f_00360bd8__generated,
            transform_modifier_v22_00360bd8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bd8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v23` (0x0036_0be0) against the generated body.
    #[test]
    fn transform_modifier_v23_00360be0_matches() {
        check(
            ee::s12::f_00360be0__generated,
            transform_modifier_v23_00360be0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360be0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v24` (0x0036_0be8) against the generated body.
    #[test]
    fn transform_modifier_v24_00360be8_matches() {
        check(
            ee::s12::f_00360be8__generated,
            transform_modifier_v24_00360be8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360be8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_v25` (0x0036_0bf0) against the generated body.
    #[test]
    fn transform_modifier_v25_00360bf0_matches() {
        check(
            ee::s12::f_00360bf0__generated,
            transform_modifier_v25_00360bf0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bf0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_GetType` (0x0036_0bf8) against the generated body.
    #[test]
    fn transform_modifier_get_type_00360bf8_matches() {
        check(
            ee::s12::f_00360bf8__generated,
            transform_modifier_get_type_00360bf8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360bf8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `TransformModifier_Save` (0x0036_0c00) against the generated body.
    #[test]
    fn transform_modifier_save_00360c00_matches() {
        check(
            ee::s12::f_00360c00__generated,
            transform_modifier_save_00360c00,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360c00, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `BoostModifier_BaseV02` (0x0036_0c58) against the generated body.
    #[test]
    fn boost_modifier_base_v02_00360c58_matches() {
        check(
            ee::s12::f_00360c58__generated,
            boost_modifier_base_v02_00360c58,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360c58, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `BoostModifier_BaseV04` (0x0036_0c68) against the generated body.
    #[test]
    fn boost_modifier_base_v04_00360c68_matches() {
        check(
            ee::s12::f_00360c68__generated,
            boost_modifier_base_v04_00360c68,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x360c68, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `BoostModifier_BaseGetType` (0x0036_0c70) against the generated body.
    #[test]
    fn boost_modifier_base_get_type_00360c70_matches() {
        check(
            ee::s12::f_00360c70__generated,
            boost_modifier_base_get_type_00360c70,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360c70, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ModifierListNode_GetType` (0x0036_0ce8) against the generated body.
    #[test]
    fn modifier_list_node_get_type_00360ce8_matches() {
        check(
            ee::s12::f_00360ce8__generated,
            modifier_list_node_get_type_00360ce8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360ce8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ModifierListNode_OnTransfer` (0x0036_0cf0) against the generated body.
    #[test]
    fn modifier_list_node_on_transfer_00360cf0_matches() {
        check(
            ee::s12::f_00360cf0__generated,
            modifier_list_node_on_transfer_00360cf0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360cf0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ModifierListNode_Save` (0x0036_0cf8) against the generated body.
    #[test]
    fn modifier_list_node_save_00360cf8_matches() {
        check(
            ee::s12::f_00360cf8__generated,
            modifier_list_node_save_00360cf8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360cf8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ParticleModifier_BaseUpdate` (0x0036_0d00) against the generated body.
    #[test]
    fn particle_modifier_base_update_00360d00_matches() {
        check(
            ee::s12::f_00360d00__generated,
            particle_modifier_base_update_00360d00,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360d00, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ParticleModifier_BaseRender` (0x0036_0d08) against the generated body.
    #[test]
    fn particle_modifier_base_render_00360d08_matches() {
        check(
            ee::s12::f_00360d08__generated,
            particle_modifier_base_render_00360d08,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360d08, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ParticleModifier_GetType` (0x0036_0d20) against the generated body.
    #[test]
    fn particle_modifier_get_type_00360d20_matches() {
        check(
            ee::s12::f_00360d20__generated,
            particle_modifier_get_type_00360d20,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360d20, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `DynamicParticleModifier_GetType` (0x0036_0d28) against the generated body.
    #[test]
    fn dynamic_particle_modifier_get_type_00360d28_matches() {
        check(
            ee::s12::f_00360d28__generated,
            dynamic_particle_modifier_get_type_00360d28,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360d28, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `HaloModifier_GetType` (0x0036_0d38) against the generated body.
    #[test]
    fn halo_modifier_get_type_00360d38_matches() {
        check(
            ee::s12::f_00360d38__generated,
            halo_modifier_get_type_00360d38,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360d38, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RailModifierListNode_v02` (0x0036_0d90) against the generated body.
    #[test]
    fn rail_modifier_list_node_v02_00360d90_matches() {
        check(
            ee::s12::f_00360d90__generated,
            rail_modifier_list_node_v02_00360d90,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360d90, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ModObj_v47` (0x0036_0dc8) against the generated body.
    #[test]
    fn mod_obj_v47_00360dc8_matches() {
        check(
            ee::s12::f_00360dc8__generated,
            mod_obj_v47_00360dc8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360dc8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ModObj_AcceptsModifiers` (0x0036_0dd0) against the generated body.
    #[test]
    fn mod_obj_accepts_modifiers_00360dd0_matches() {
        check(
            ee::s12::f_00360dd0__generated,
            mod_obj_accepts_modifiers_00360dd0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x360dd0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimObject_BaseV15` (0x0036_1060) against the generated body.
    #[test]
    fn anim_object_base_v15_00361060_matches() {
        check(
            ee::s12::f_00361060__generated,
            anim_object_base_v15_00361060,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361060, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimObject_BaseV53` (0x0036_1080) against the generated body.
    #[test]
    fn anim_object_base_v53_00361080_matches() {
        check(
            ee::s12::f_00361080__generated,
            anim_object_base_v53_00361080,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361080, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimObject_v19` (0x0036_1150) against the generated body.
    #[test]
    fn anim_object_v19_00361150_matches() {
        check(
            ee::s12::f_00361150__generated,
            anim_object_v19_00361150,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361150, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimObject_v17` (0x0036_1198) against the generated body.
    #[test]
    fn anim_object_v17_00361198_matches() {
        check(
            ee::s12::f_00361198__generated,
            anim_object_v17_00361198,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361198, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimTeeter_v19` (0x0036_1458) against the generated body.
    #[test]
    fn anim_teeter_v19_00361458_matches() {
        check(
            ee::s12::f_00361458__generated,
            anim_teeter_v19_00361458,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361458, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `BoostModifier_GetType` (0x0036_14b8) against the generated body.
    #[test]
    fn boost_modifier_get_type_003614b8_matches() {
        check(
            ee::s12::f_003614b8__generated,
            boost_modifier_get_type_003614b8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3614b8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Debounce_v40` (0x0036_14f8) against the generated body.
    #[test]
    fn debounce_v40_003614f8_matches() {
        check(
            ee::s12::f_003614f8__generated,
            debounce_v40_003614f8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3614f8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Conveyor_v19` (0x0036_1528) against the generated body.
    #[test]
    fn conveyor_v19_00361528_matches() {
        check(
            ee::s12::f_00361528__generated,
            conveyor_v19_00361528,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361528, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexBridge_v19` (0x0036_1558) against the generated body.
    #[test]
    fn flex_bridge_v19_00361558_matches() {
        check(
            ee::s12::f_00361558__generated,
            flex_bridge_v19_00361558,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361558, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexBridge_v38` (0x0036_1560) against the generated body.
    #[test]
    fn flex_bridge_v38_00361560_matches() {
        check(
            ee::s12::f_00361560__generated,
            flex_bridge_v38_00361560,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361560, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexRail_v47` (0x0036_1578) against the generated body.
    #[test]
    fn flex_rail_v47_00361578_matches() {
        check(
            ee::s12::f_00361578__generated,
            flex_rail_v47_00361578,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361578, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexRail_v48` (0x0036_1580) against the generated body.
    #[test]
    fn flex_rail_v48_00361580_matches() {
        check(
            ee::s12::f_00361580__generated,
            flex_rail_v48_00361580,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361580, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexRail_ApplyImpulse` (0x0036_1588) against the generated body.
    #[test]
    fn flex_rail_apply_impulse_00361588_matches() {
        check(
            ee::s12::f_00361588__generated,
            flex_rail_apply_impulse_00361588,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361588, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexRail_GetContactVelocity` (0x0036_1590) against the generated body.
    #[test]
    fn flex_rail_get_contact_velocity_00361590_matches() {
        check(
            ee::s12::f_00361590__generated,
            flex_rail_get_contact_velocity_00361590,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361590, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexRail_v49` (0x0036_1598) against the generated body.
    #[test]
    fn flex_rail_v49_00361598_matches() {
        check(
            ee::s12::f_00361598__generated,
            flex_rail_v49_00361598,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361598, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `FlexRail_v46` (0x0036_15a0) against the generated body.
    #[test]
    fn flex_rail_v46_003615a0_matches() {
        check(
            ee::s12::f_003615a0__generated,
            flex_rail_v46_003615a0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3615a0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `Floating_v19` (0x0036_1768) against the generated body.
    #[test]
    fn floating_v19_00361768_matches() {
        check(
            ee::s12::f_00361768__generated,
            floating_v19_00361768,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361768, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `PositionModifier_Update` (0x0036_18f8) against the generated body.
    #[test]
    fn position_modifier_update_003618f8_matches() {
        check(
            ee::s12::f_003618f8__generated,
            position_modifier_update_003618f8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3618f8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `PositionModifier_HasTransformChanged` (0x0036_1900) against the generated body.
    #[test]
    fn position_modifier_has_transform_changed_00361900_matches() {
        check(
            ee::s12::f_00361900__generated,
            position_modifier_has_transform_changed_00361900,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361900, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `PositionModifier_GetType` (0x0036_1908) against the generated body.
    #[test]
    fn position_modifier_get_type_00361908_matches() {
        check(
            ee::s12::f_00361908__generated,
            position_modifier_get_type_00361908,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361908, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `PositionModifier_GetTransformRadius` (0x0036_1930) against the generated body.
    #[test]
    fn position_modifier_get_transform_radius_00361930_matches() {
        check(
            ee::s12::f_00361930__generated,
            position_modifier_get_transform_radius_00361930,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361930, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `PositionModifier_SetTransformRadius` (0x0036_1938) against the generated body.
    #[test]
    fn position_modifier_set_transform_radius_00361938_matches() {
        check(
            ee::s12::f_00361938__generated,
            position_modifier_set_transform_radius_00361938,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361938, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.f[12] = r.edge_f32();
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ParentModifier_Update` (0x0036_19b8) against the generated body.
    #[test]
    fn parent_modifier_update_003619b8_matches() {
        check(
            ee::s12::f_003619b8__generated,
            parent_modifier_update_003619b8,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3619b8, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ParentModifier_v16` (0x0036_19c8) against the generated body.
    #[test]
    fn parent_modifier_v16_003619c8_matches() {
        check(
            ee::s12::f_003619c8__generated,
            parent_modifier_v16_003619c8,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3619c8, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `ParentModifier_GetType` (0x0036_19d0) against the generated body.
    #[test]
    fn parent_modifier_get_type_003619d0_matches() {
        check(
            ee::s12::f_003619d0__generated,
            parent_modifier_get_type_003619d0,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x3619d0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MagnetModifier_HasTransformChanged` (0x0036_1a10) against the generated body.
    #[test]
    fn magnet_modifier_has_transform_changed_00361a10_matches() {
        check(
            ee::s12::f_00361a10__generated,
            magnet_modifier_has_transform_changed_00361a10,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361a10, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MagnetModifier_GetTransformRadius` (0x0036_1a48) against the generated body.
    #[test]
    fn magnet_modifier_get_transform_radius_00361a48_matches() {
        check(
            ee::s12::f_00361a48__generated,
            magnet_modifier_get_transform_radius_00361a48,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361a48, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MagnetModifier_SetTransformRadius` (0x0036_1a50) against the generated body.
    #[test]
    fn magnet_modifier_set_transform_radius_00361a50_matches() {
        check(
            ee::s12::f_00361a50__generated,
            magnet_modifier_set_transform_radius_00361a50,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361a50, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MagnetModifier_GetType` (0x0036_1a58) against the generated body.
    #[test]
    fn magnet_modifier_get_type_00361a58_matches() {
        check(
            ee::s12::f_00361a58__generated,
            magnet_modifier_get_type_00361a58,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361a58, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AvaSplineModifier_GetTransformRadius` (0x0036_1af8) against the generated body.
    #[test]
    fn ava_spline_modifier_get_transform_radius_00361af8_matches() {
        check(
            ee::s12::f_00361af8__generated,
            ava_spline_modifier_get_transform_radius_00361af8,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361af8, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AvaSplineModifier_SetTransformRadius` (0x0036_1b00) against the generated body.
    #[test]
    fn ava_spline_modifier_set_transform_radius_00361b00_matches() {
        check(
            ee::s12::f_00361b00__generated,
            ava_spline_modifier_set_transform_radius_00361b00,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b00, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.f[12] = r.edge_f32();
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AvaSplineModifier_GetType` (0x0036_1b08) against the generated body.
    #[test]
    fn ava_spline_modifier_get_type_00361b08_matches() {
        check(
            ee::s12::f_00361b08__generated,
            ava_spline_modifier_get_type_00361b08,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361b08, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AvaSplineModifier_GetMatrix` (0x0036_1b10) against the generated body.
    #[test]
    fn ava_spline_modifier_get_matrix_00361b10_matches() {
        check(
            ee::s12::f_00361b10__generated,
            ava_spline_modifier_get_matrix_00361b10,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b10, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SplineModifier_IsTransformFinished` (0x0036_1b48) against the generated body.
    #[test]
    fn spline_modifier_is_transform_finished_00361b48_matches() {
        check(
            ee::s12::f_00361b48__generated,
            spline_modifier_is_transform_finished_00361b48,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b48, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SplineModifier_ClearTransformFinished` (0x0036_1b50) against the generated body.
    #[test]
    fn spline_modifier_clear_transform_finished_00361b50_matches() {
        check(
            ee::s12::f_00361b50__generated,
            spline_modifier_clear_transform_finished_00361b50,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b50, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SplineModifier_GetTransformRadius` (0x0036_1b78) against the generated body.
    #[test]
    fn spline_modifier_get_transform_radius_00361b78_matches() {
        check(
            ee::s12::f_00361b78__generated,
            spline_modifier_get_transform_radius_00361b78,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b78, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SplineModifier_SetTransformRadius` (0x0036_1b80) against the generated body.
    #[test]
    fn spline_modifier_set_transform_radius_00361b80_matches() {
        check(
            ee::s12::f_00361b80__generated,
            spline_modifier_set_transform_radius_00361b80,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b80, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.f[12] = r.edge_f32();
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SplineModifier_HasTransformChanged` (0x0036_1b88) against the generated body.
    #[test]
    fn spline_modifier_has_transform_changed_00361b88_matches() {
        check(
            ee::s12::f_00361b88__generated,
            spline_modifier_has_transform_changed_00361b88,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361b88, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `SplineModifier_GetType` (0x0036_1bd8) against the generated body.
    #[test]
    fn spline_modifier_get_type_00361bd8_matches() {
        check(
            ee::s12::f_00361bd8__generated,
            spline_modifier_get_type_00361bd8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361bd8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MultiSplineModifier_GetTransformRadius` (0x0036_1c10) against the generated body.
    #[test]
    fn multi_spline_modifier_get_transform_radius_00361c10_matches() {
        check(
            ee::s12::f_00361c10__generated,
            multi_spline_modifier_get_transform_radius_00361c10,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361c10, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MultiSplineModifier_SetTransformRadius` (0x0036_1c18) against the generated body.
    #[test]
    fn multi_spline_modifier_set_transform_radius_00361c18_matches() {
        check(
            ee::s12::f_00361c18__generated,
            multi_spline_modifier_set_transform_radius_00361c18,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361c18, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.f[12] = r.edge_f32();
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `MultiSplineModifier_GetType` (0x0036_1c70) against the generated body.
    #[test]
    fn multi_spline_modifier_get_type_00361c70_matches() {
        check(
            ee::s12::f_00361c70__generated,
            multi_spline_modifier_get_type_00361c70,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361c70, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RollerModifier_v08` (0x0036_1ca8) against the generated body.
    #[test]
    fn roller_modifier_v08_00361ca8_matches() {
        check(
            ee::s12::f_00361ca8__generated,
            roller_modifier_v08_00361ca8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361ca8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RollerModifier_v09` (0x0036_1cf8) against the generated body.
    #[test]
    fn roller_modifier_v09_00361cf8_matches() {
        check(
            ee::s12::f_00361cf8__generated,
            roller_modifier_v09_00361cf8,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361cf8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RollerModifier_GetTransformRadius` (0x0036_1d20) against the generated body.
    #[test]
    fn roller_modifier_get_transform_radius_00361d20_matches() {
        check(
            ee::s12::f_00361d20__generated,
            roller_modifier_get_transform_radius_00361d20,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361d20, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RollerModifier_SetTransformRadius` (0x0036_1d28) against the generated body.
    #[test]
    fn roller_modifier_set_transform_radius_00361d28_matches() {
        check(
            ee::s12::f_00361d28__generated,
            roller_modifier_set_transform_radius_00361d28,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361d28, 0);
                leaf_fill(c, &mut r, 0x0080_2000, 0x2000, false, 0x0080_2000);
                c.g[A0][0] = sx(0x0080_2000 + 16 * (r.next_u32() % 32));
                c.f[12] = r.edge_f32();
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `RollerModifier_GetType` (0x0036_1d40) against the generated body.
    #[test]
    fn roller_modifier_get_type_00361d40_matches() {
        check(
            ee::s12::f_00361d40__generated,
            roller_modifier_get_type_00361d40,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x361d40, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimCombo_v19` (0x0036_1d88) against the generated body.
    #[test]
    fn anim_combo_v19_00361d88_matches() {
        check(
            ee::s12::f_00361d88__generated,
            anim_combo_v19_00361d88,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361d88, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    /// `AnimDelta_v19` (0x0036_1e08) against the generated body.
    #[test]
    fn anim_delta_v19_00361e08_matches() {
        check(
            ee::s12::f_00361e08__generated,
            anim_delta_v19_00361e08,
            120,
            &|c, seed| {
                let mut r = machine(c, seed, 0x361e08, 0);
                c.g[A0][0] = leaf_val(&mut r);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }
}
