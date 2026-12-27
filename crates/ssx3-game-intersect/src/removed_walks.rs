//! Walks of the world's cell tree that nothing calls any more. `overlap_gather`, `cell_walk` and
//! the focus (`ssx3-game-ai`) walk the tree in Rust, without a call for the cells below, and no
//! code asked for the rest (the gathers of objects or instances alone, the nearest rail in the
//! whole world). Their addresses keep a port, as every function has one: it halts with a message.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

fn a_removed_walk(c: &mut Cpu) {
    c.fatal(
        c.pc,
        "a walk of the cell tree that was removed: nothing called it",
    );
    crate::abi::set_ret(c, 0);
    crate::abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_1a28, a_removed_walk, "FocusMan_CollectNodeObjects"),
    (0x0014_4368, a_removed_walk, "FocusMan_CollectOctreeNode"),
    (
        0x0017_4848,
        a_removed_walk,
        "CameraTriggerMan_CollectOctreeTriggersInBox",
    ),
    (
        0x0017_6890,
        a_removed_walk,
        "CameraTriggerMan_CollectOctreeNodeTriggers",
    ),
    (0x002b_83f8, a_removed_walk, "cWorldSound_QueryTreeNode"),
    (0x0033_09d8, a_removed_walk, "Cell_GatherObjects"),
    (0x0033_0ba8, a_removed_walk, "OverlapList_GatherObjects"),
    (
        0x0033_1e90,
        a_removed_walk,
        "OverlapList_GatherObjectsAndInstances",
    ),
    (0x0033_7a48, a_removed_walk, "Nash_FindNearestRail"),
    (0x0033_8920, a_removed_walk, "Cell_GatherObjectsRecursive"),
    (0x0033_9598, a_removed_walk, "Cell_GatherType2Recursive"),
    (0x0033_a3d8, a_removed_walk, "Cell_GatherObjInstRecursive"),
    (0x0033_b748, a_removed_walk, "Cell_GatherAllRecursive"),
    (0x0033_ccf8, a_removed_walk, "Cell_CollideVolumeRecursive"),
    (0x0033_dbe8, a_removed_walk, "Cell_CollideColumnRecursive"),
    (0x0033_dfd8, a_removed_walk, "Cell_CollideObjectsRecursive"),
    (0x0033_ed60, a_removed_walk, "Cell_FindRailRecursive"),
    (0x0034_0a40, a_removed_walk, "Cell_GatherObjectsSubtree"),
    (0x0034_0b18, a_removed_walk, "Cell_GatherType2Subtree"),
    (0x0034_0c20, a_removed_walk, "Cell_GatherObjInstSubtree"),
    (0x0034_0dc0, a_removed_walk, "Cell_GatherAllSubtree"),
    (0x0034_0fa0, a_removed_walk, "Cell_CollideVolumeSubtree"),
    (0x0034_10c0, a_removed_walk, "Cell_CollideObjectsSubtree"),
    (0x0034_11b8, a_removed_walk, "Cell_FindRailSubtree"),
];
