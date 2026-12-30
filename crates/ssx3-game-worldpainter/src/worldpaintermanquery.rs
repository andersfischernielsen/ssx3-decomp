//! `worldpaintermanquery` (world painter), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpaintermanquery-1`): the query destructor and creator, the
//! unit static initialiser and its global constructor, the quad-tree node/free-list helpers,
//! the sun pitch/yaw getters and the null-reference base getters.
//!
//! The objects these functions touch stay in guest RAM at their real layouts and are reached
//! through the named offsets below: `tWorldPainterQuery`/`cWorldPainterQuery` (`+0x4` vtable),
//! `tQuadTreeNode` (8-byte leaf/sub/free union), `cQuadTree` (`+0xc` used count, `+0x20` nodes,
//! `+0x24` free nodes), the 56 static `sColor`s at `0x4d4638` and the gp-relative region-type
//! table at `gp+0x22e0..0x2351`. Calls into code that is still register-level (`operator delete`,
//! `EA_MemAllocNamed`, `WorldPainterQuery_ctor`, `WorldPainterQuery_StaticInitDestroy`) stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included).
//!
//! The static initialiser's 64-bit argument compares (`priority != 0xffff`, `initialize == 0`)
//! are kept whole, and its colour/region stores follow the generated body's read and write order;
//! the pool constants are read from guest memory at run time. `QuadTree_FreeChildren` keeps the
//! generated body's write order for duplicate node ids and its reload of `m_freeNodes` between
//! the old-head store and the new-head store.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU
//! register leftovers and scratch GPR leftovers (the static initialiser's `t*`/`a*`/`v*` words,
//! the quad-tree helpers' temporary registers), and stale argument lanes for callees that ignore
//! them. Kernel services: none.

use crate::abi::set_ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete` (`__builtin_delete`, 0x00317e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `EA_MemAllocNamed(size, tag, flags, d)` (0x00317d70).
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `WorldPainterQuery_ctor(self, kind)` (0x002c0408).
const WORLD_PAINTER_QUERY_CTOR: u32 = 0x002c_0408;
/// `WorldPainterQuery_StaticInitDestroy(initialize, priority)` (0x002c0b70).
const WORLD_PAINTER_QUERY_STATIC_INIT_DESTROY: u32 = 0x002c_0b70;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `tWorldPainterQuery` fields: `m_data` at `+0x0`, the vptr at `+0x4`.
const QUERY_VTABLE: u32 = 0x04;
/// `tWorldPainterQuery_vtbl` stored by the deleting destructor.
const QUERY_BASE_VTABLE: u32 = 0x0048_5d30;

/// Allocation size and tag string of `cWorldPainterMan::getQuery`.
const QUERY_SIZE: u32 = 0x18;
const QUERY_TAG: u32 = 0x0048_3de8;

/// `tQuadTreeNode` leaf fields.
const NODE_LEAF_DATA: u32 = 0x00;
const NODE_LEAF_KEY: u32 = 0x04;
/// `tQuadTreeNode` sub-node `m_children[0..4]` (`unsigned short`).
const NODE_CHILD_0: u32 = 0x00;
const NODE_CHILD_1: u32 = 0x02;
const NODE_CHILD_2: u32 = 0x04;
const NODE_CHILD_3: u32 = 0x06;
/// `tQuadTreeNode` size (and index stride).
const NODE_STRIDE: u32 = 0x08;

/// `cQuadTree` fields.
const TREE_NUM_USED_NODES: u32 = 0x0c;
const TREE_NODES: u32 = 0x20;
const TREE_FREE_NODES: u32 = 0x24;
/// The embedded node array starts right after the `0x28`-byte tree.
const TREE_EMBEDDED_NODES: u32 = 0x28;

/// `tWPInGameData_Sun` float fields returned by the two getters.
const SUN_PITCH_OFFSET: u32 = 0x08;
const SUN_YAW_OFFSET: u32 = 0x10;

/// The first static `sColor` of the world-painter query unit.
const STATIC_COLOR_BASE: u32 = 0x004d_4638;
const STATIC_COLOR_COUNT: usize = 56;

/// One float component of a static colour: a constant, or a word of the gp constant pool
/// (`gp - n`, the `.lit4` values the compiler hoisted).
#[derive(Clone, Copy)]
enum ColorComp {
    Bits(u32),
    Pool(i32),
}

/// The 56 static world-painter colours, 4 floats each, in address order.
static STATIC_COLORS: [[ColorComp; 4]; STATIC_COLOR_COUNT] = [
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d4638
    [
        ColorComp::Pool(-0x427c),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4648
    [
        ColorComp::Pool(-0x4278),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4658
    [
        ColorComp::Pool(-0x4274),
        ColorComp::Pool(-0x4254),
        ColorComp::Pool(-0x4250),
        ColorComp::Pool(-0x4270),
    ], // 0x4d4668
    [
        ColorComp::Pool(-0x426c),
        ColorComp::Pool(-0x424c),
        ColorComp::Pool(-0x4248),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4678
    [
        ColorComp::Pool(-0x4268),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4688
    [
        ColorComp::Pool(-0x4264),
        ColorComp::Pool(-0x4244),
        ColorComp::Pool(-0x4240),
        ColorComp::Pool(-0x4260),
    ], // 0x4d4698
    [
        ColorComp::Pool(-0x425c),
        ColorComp::Pool(-0x423c),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d46a8
    [
        ColorComp::Pool(-0x4258),
        ColorComp::Pool(-0x4238),
        ColorComp::Pool(-0x4228),
        ColorComp::Bits(0x00000000),
    ], // 0x4d46b8
    [
        ColorComp::Pool(-0x4234),
        ColorComp::Pool(-0x4224),
        ColorComp::Pool(-0x4220),
        ColorComp::Pool(-0x4230),
    ], // 0x4d46c8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d46d8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d46e8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x422c),
        ColorComp::Pool(-0x421c),
        ColorComp::Pool(-0x422c),
    ], // 0x4d46f8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4708
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4718
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4728
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4738
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4748
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d4758
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d4768
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d4778
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4210),
        ColorComp::Pool(-0x420c),
        ColorComp::Pool(-0x4218),
    ], // 0x4d4788
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4208),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4798
    [
        ColorComp::Pool(-0x4214),
        ColorComp::Pool(-0x4204),
        ColorComp::Pool(-0x4200),
        ColorComp::Bits(0x00000000),
    ], // 0x4d47a8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d47b8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41e8),
        ColorComp::Bits(0x00000000),
    ], // 0x4d47c8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41e4),
        ColorComp::Pool(-0x41e0),
        ColorComp::Bits(0x00000000),
    ], // 0x4d47d8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41dc),
        ColorComp::Pool(-0x41d8),
        ColorComp::Pool(-0x41fc),
    ], // 0x4d47e8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41d0),
        ColorComp::Pool(-0x41d4),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d47f8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41f4),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41f8),
    ], // 0x4d4808
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4818
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4828
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41f0),
        ColorComp::Pool(-0x41ec),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4838
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4848
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41bc),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4858
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4868
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4878
    [
        ColorComp::Pool(-0x41cc),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4888
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41b8),
        ColorComp::Pool(-0x41b4),
        ColorComp::Pool(-0x41c8),
    ], // 0x4d4898
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41b0),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41c4),
    ], // 0x4d48a8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41ac),
        ColorComp::Bits(0x00000000),
    ], // 0x4d48b8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41a8),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41c0),
    ], // 0x4d48c8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d48d8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41d0),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41d0),
    ], // 0x4d48e8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d48f8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4908
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4918
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x419c),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x41a4),
    ], // 0x4d4928
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4198),
        ColorComp::Pool(-0x41a0),
    ], // 0x4d4938
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4194),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4948
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4190),
        ColorComp::Pool(-0x418c),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4958
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4180),
        ColorComp::Pool(-0x417c),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4968
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4178),
        ColorComp::Pool(-0x4174),
        ColorComp::Pool(-0x4188),
    ], // 0x4d4978
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(-0x4170),
        ColorComp::Pool(-0x416c),
        ColorComp::Pool(-0x4184),
    ], // 0x4d4988
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4998
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d49a8
];

/// The gp-relative stores that follow (`is_byte`, gp offset, value): the region-type table (the
/// id as a byte, then replicated in a word), in the order of the generated body.
static STATIC_GP_STORES: &[(bool, u32, u32)] = &[
    (true, 0x2300, 0x3),
    (true, 0x22e8, 0x0),
    (true, 0x22f0, 0x1),
    (true, 0x22f8, 0x2),
    (false, 0x22e8, 0x0),
    (false, 0x22f0, 0x101),
    (false, 0x22f8, 0x202),
    (false, 0x22e4, 0x0),
    (false, 0x22e0, 0x0),
    (false, 0x2300, 0x303),
    (true, 0x2308, 0x4),
    (true, 0x2310, 0x5),
    (true, 0x2340, 0xb),
    (true, 0x2350, 0xd),
    (true, 0x2318, 0x6),
    (true, 0x2320, 0x7),
    (true, 0x2328, 0x8),
    (true, 0x2330, 0x9),
    (true, 0x2338, 0xa),
    (true, 0x2348, 0xc),
    (false, 0x2308, 0x404),
    (false, 0x2310, 0x505),
    (false, 0x2318, 0x606),
    (false, 0x2320, 0x707),
    (false, 0x2328, 0x808),
    (false, 0x2330, 0x909),
    (false, 0x2338, 0xa0a),
    (false, 0x2340, 0xb0b),
    (false, 0x2348, 0xc0c),
    (false, 0x2350, 0xd0d),
];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- WorldPainterQuery_BaseDtor (0x2c1460). ---------------------------------------------------

/// `void tWorldPainterQuery::~tWorldPainterQuery(tWorldPainterQuery* this)` (0x2c1460): store the
/// base vtable at `this+0x4` (the vptr stays a guest word of the typed `WorldPainterQuery`), and
/// when bit 0 of the destructor flags `flags` is set call `operator delete(this)` with the flags
/// masked to that bit (its `MEM_FreeInternal` writes a typed query in the block back and drops
/// it, `Cpu::free_block`).
pub fn world_painter_query_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this_lo = this as u32;
    c.sw(this_lo.wrapping_add(QUERY_VTABLE), QUERY_BASE_VTABLE as u64);
    let deleting = flags & 1;
    if deleting != 0 {
        let _ = call_full(c, OPERATOR_DELETE, [this, deleting, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- QuadTreeNode_SetLeaf (0x2c16a8). ---------------------------------------------------------

/// `void tQuadTreeNode_setLeafNode(tQuadTreeNode* node, int key, int data)` (0x2c16a8): store
/// `data` in `m_leaf.m_data` (`+0x0`) and `key` in `m_leaf.m_key` (`+0x4`), in that order.
pub fn quad_tree_node_set_leaf(c: &mut Cpu, node: u32, key: u32, data: u32) {
    c.sw(node.wrapping_add(NODE_LEAF_DATA), data as u64);
    c.sw(node.wrapping_add(NODE_LEAF_KEY), key as u64);
}

// --- QuadTreeNode_SetChildren (0x2c16b8). -----------------------------------------------------

/// `void tQuadTreeNode_setSubNodes(tQuadTreeNode* node, u16 subA, u16 subB, u16 subC, u16 subD)`
/// (0x2c16b8): store `(sub << 1)` in each of the four child halfwords; the first gets bit 0 set,
/// the others keep their old bit 0. The old body leaves the old bit 0 of child 3 in `v0`.
pub fn quad_tree_node_set_children(
    c: &mut Cpu,
    node: u32,
    sub_a: u16,
    sub_b: u16,
    sub_c: u16,
    sub_d: u16,
) -> u32 {
    let old1 = c.lhu(node.wrapping_add(NODE_CHILD_1)) as u32;
    let old2 = c.lhu(node.wrapping_add(NODE_CHILD_2)) as u32;
    let old3 = c.lhu(node.wrapping_add(NODE_CHILD_3)) as u32;
    let child0 = ((sub_a as u32) << 1) | 1;
    let child1 = ((sub_b as u32) << 1) | (old1 & 1);
    let child2 = ((sub_c as u32) << 1) | (old2 & 1);
    let child3 = ((sub_d as u32) << 1) | (old3 & 1);
    c.sh(node.wrapping_add(NODE_CHILD_3), child3 as u64);
    c.sh(node.wrapping_add(NODE_CHILD_0), child0 as u64);
    c.sh(node.wrapping_add(NODE_CHILD_1), child1 as u64);
    c.sh(node.wrapping_add(NODE_CHILD_2), child2 as u64);
    old3 & 1
}

// --- QuadTree_InitFreeList (0x2c17c0). --------------------------------------------------------

/// `void cQuadTree::resolve()` (0x2c17c0): point `m_nodes` and `m_freeNodes` at the embedded
/// node array at `this+0x28`; the old body leaves that address in `v0`.
pub fn quad_tree_init_free_list(c: &mut Cpu, tree: u32) -> u32 {
    let nodes = tree.wrapping_add(TREE_EMBEDDED_NODES);
    c.sw(tree.wrapping_add(TREE_FREE_NODES), nodes as u64);
    c.sw(tree.wrapping_add(TREE_NODES), nodes as u64);
    nodes
}

// --- QuadTree_FreeChildren (0x2c18e8). --------------------------------------------------------

/// `void cQuadTree::setFreeNodes(u16 i0, u16 i1, u16 i2, u16 i3)` (0x2c18e8): chain the four
/// sibling node indices in front of the old free-list head in `m_nodes`, make `i0` the new head
/// at `m_freeNodes`, and subtract 4 from `m_numUsedNodes`; the old body leaves the new count in
/// `v0`.
pub fn quad_tree_free_children(c: &mut Cpu, tree: u32, i0: u16, i1: u16, i2: u16, i3: u16) -> u32 {
    let nodes = c.lw(tree.wrapping_add(TREE_NODES)) as u32;
    c.sh(
        nodes.wrapping_add((i0 as u32).wrapping_mul(NODE_STRIDE)),
        i1 as u64,
    );
    c.sh(
        nodes.wrapping_add((i1 as u32).wrapping_mul(NODE_STRIDE)),
        i2 as u64,
    );
    c.sh(
        nodes.wrapping_add((i2 as u32).wrapping_mul(NODE_STRIDE)),
        i3 as u64,
    );
    let free0 = c.lw(tree.wrapping_add(TREE_FREE_NODES)) as u32;
    let old_head = c.lhu(free0);
    c.sh(
        nodes.wrapping_add((i3 as u32).wrapping_mul(NODE_STRIDE)),
        old_head,
    );
    let free1 = c.lw(tree.wrapping_add(TREE_FREE_NODES)) as u32;
    c.sh(free1, i0 as u64);
    let used = c.lw(tree.wrapping_add(TREE_NUM_USED_NODES)) as u32;
    let new_used = used.wrapping_sub(4);
    c.sw(tree.wrapping_add(TREE_NUM_USED_NODES), new_used as u64);
    new_used
}

// --- tWPIGD_Sun getters (0x2c1560, 0x2c1568). ------------------------------------------------

/// `float* tWPInGameData_Sun::SunPitchOffset()` (0x2c1560): `&this->m_SunPitchOffset` (`+0x8`).
pub fn twpigd_sun_get_elevation(this: u32) -> u32 {
    this.wrapping_add(SUN_PITCH_OFFSET)
}

/// `float* tWPInGameData_Sun::SunYawOffset()` (0x2c1568): `&this->m_SunYawOffset` (`+0x10`).
pub fn twpigd_sun_get_azimuth(this: u32) -> u32 {
    this.wrapping_add(SUN_YAW_OFFSET)
}

// --- WorldPainterQuery_Create (0x2c0a58). -----------------------------------------------------

/// `tWorldPainterQuery* cWorldPainterMan::getQuery(void* self, const tWorldPainterRegionType*
/// arg)` (0x2c0a58): allocate `0x18` bytes tagged `"WorldPainterQuery"`, read the region type word
/// from `*arg` with `lw` (sign-extended; the region-type table, not the query) and construct a
/// query with it (`WorldPainterQuery_ctor` adopts the typed query); returns the constructor's
/// whole 64-bit result.
pub fn world_painter_query_create(c: &mut Cpu, arg: u32) -> R<u64> {
    let mem = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [QUERY_SIZE as u64, QUERY_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let kind = c.lw(arg);
    let query = call_full(c, WORLD_PAINTER_QUERY_CTOR, [mem, kind, 0, 0, 0, 0, 0, 0])?;
    Ok(query)
}

// --- WorldPainterQuery_StaticInitDestroy (0x2c0b70). ------------------------------------------

/// `void WorldPainterQuery_StaticInitDestroy(int initialize, int priority)` (0x2c0b70): only for
/// `priority == 0xffff` and `initialize != 0` (both whole 64-bit comparisons), construct the 56
/// static `sColor`s from the gp constant pool, build the 14 `tWorldPainterRegionType` entries
/// (byte and replicated-word writes at `gp+0x22e0..0x2351`); every other call does nothing.
pub fn world_painter_query_static_init_destroy(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != 0xffff || initialize == 0 {
        return;
    }
    let gp = c.g[ssx3_ee_rt::cpu::reg::GP][0] as u32;
    for (i, color) in STATIC_COLORS.iter().enumerate() {
        for (j, comp) in color.iter().enumerate() {
            let v = match *comp {
                ColorComp::Bits(b) => b,
                ColorComp::Pool(off) => c.bus.read32(gp.wrapping_add(off as u32)),
            };
            c.bus
                .write32(STATIC_COLOR_BASE + 16 * i as u32 + 4 * j as u32, v);
        }
    }
    for &(is_byte, off, v) in STATIC_GP_STORES {
        let at = gp.wrapping_add(off);
        if is_byte {
            c.sb(at, v as u64);
        } else {
            c.sw(at, v as u64);
        }
    }
}

// --- WorldPainterQuery_GlobalCtors (0x2c1688). ------------------------------------------------

/// `void WorldPainterQuery_GlobalCtors(void* self)` (0x2c1688): static constructor calling
/// `WorldPainterQuery_StaticInitDestroy(1, 0xffff)`.
pub fn world_painter_query_global_ctors(c: &mut Cpu) -> R<()> {
    let _ = call_full(
        c,
        WORLD_PAINTER_QUERY_STATIC_INIT_DESTROY,
        [1, 0xffff, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- tWPIGD_Base null-reference getters (0x2bc500..0x2bc648). ---------------------------------

/// `tWPIGD_Base_GetMusicTrigger08` (0x002bc500): base getter, null reference.
pub fn t_wpigd_base_get_music_trigger08_002bc500() -> u32 {
    0
}

/// `tWPIGD_Base_GetMusicTrigger10` (0x002bc508): base getter, null reference.
pub fn t_wpigd_base_get_music_trigger10_002bc508() -> u32 {
    0
}

/// `tWPIGD_Base_GetMix08` (0x002bc510): base getter, null reference.
pub fn t_wpigd_base_get_mix08_002bc510() -> u32 {
    0
}

/// `tWPIGD_Base_GetAmbience08` (0x002bc518): base getter, null reference.
pub fn t_wpigd_base_get_ambience08_002bc518() -> u32 {
    0
}

/// `tWPIGD_Base_GetSpeech08` (0x002bc520): base getter, null reference.
pub fn t_wpigd_base_get_speech08_002bc520() -> u32 {
    0
}

/// `tWPIGD_Base_GetCamera08` (0x002bc528): base getter, null reference.
pub fn t_wpigd_base_get_camera08_002bc528() -> u32 {
    0
}

/// `tWPIGD_Base_GetFog08` (0x002bc530): base getter, null reference.
pub fn t_wpigd_base_get_fog08_002bc530() -> u32 {
    0
}

/// `tWPIGD_Base_GetFog10` (0x002bc538): base getter, null reference.
pub fn t_wpigd_base_get_fog10_002bc538() -> u32 {
    0
}

/// `tWPIGD_Base_GetFog18` (0x002bc540): base getter, null reference.
pub fn t_wpigd_base_get_fog18_002bc540() -> u32 {
    0
}

/// `tWPIGD_Base_GetFog20` (0x002bc548): base getter, null reference.
pub fn t_wpigd_base_get_fog20_002bc548() -> u32 {
    0
}

/// `tWPIGD_Base_GetFog28` (0x002bc550): base getter, null reference.
pub fn t_wpigd_base_get_fog28_002bc550() -> u32 {
    0
}

/// `tWPIGD_Base_GetFog30` (0x002bc558): base getter, null reference.
pub fn t_wpigd_base_get_fog30_002bc558() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow08` (0x002bc560): base getter, null reference.
pub fn t_wpigd_base_get_light_glow08_002bc560() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow10` (0x002bc568): base getter, null reference.
pub fn t_wpigd_base_get_light_glow10_002bc568() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow18` (0x002bc570): base getter, null reference.
pub fn t_wpigd_base_get_light_glow18_002bc570() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow20` (0x002bc578): base getter, null reference.
pub fn t_wpigd_base_get_light_glow20_002bc578() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow28` (0x002bc580): base getter, null reference.
pub fn t_wpigd_base_get_light_glow28_002bc580() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow30` (0x002bc588): base getter, null reference.
pub fn t_wpigd_base_get_light_glow30_002bc588() -> u32 {
    0
}

/// `tWPIGD_Base_GetLightGlow38` (0x002bc590): base getter, null reference.
pub fn t_wpigd_base_get_light_glow38_002bc590() -> u32 {
    0
}

/// `tWPIGD_Base_GetScreenTintRed` (0x002bc598): base getter, null reference.
pub fn t_wpigd_base_get_screen_tint_red_002bc598() -> u32 {
    0
}

/// `tWPIGD_Base_GetScreenTintGreen` (0x002bc5a0): base getter, null reference.
pub fn t_wpigd_base_get_screen_tint_green_002bc5a0() -> u32 {
    0
}

/// `tWPIGD_Base_GetScreenTintBlue` (0x002bc5a8): base getter, null reference.
pub fn t_wpigd_base_get_screen_tint_blue_002bc5a8() -> u32 {
    0
}

/// `tWPIGD_Base_GetScreenFillRed` (0x002bc5b0): base getter, null reference.
pub fn t_wpigd_base_get_screen_fill_red_002bc5b0() -> u32 {
    0
}

/// `tWPIGD_Base_GetScreenFillGreen` (0x002bc5b8): base getter, null reference.
pub fn t_wpigd_base_get_screen_fill_green_002bc5b8() -> u32 {
    0
}

/// `tWPIGD_Base_GetScreenFillBlue` (0x002bc5c0): base getter, null reference.
pub fn t_wpigd_base_get_screen_fill_blue_002bc5c0() -> u32 {
    0
}

/// `tWPIGD_Base_GetSkyBox08` (0x002bc5c8): base getter, null reference.
pub fn t_wpigd_base_get_sky_box08_002bc5c8() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunElevation` (0x002bc5d0): base getter, null reference.
pub fn t_wpigd_base_get_sun_elevation_002bc5d0() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunAzimuth` (0x002bc5d8): base getter, null reference.
pub fn t_wpigd_base_get_sun_azimuth_002bc5d8() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunRed` (0x002bc5e0): base getter, null reference.
pub fn t_wpigd_base_get_sun_red_002bc5e0() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunGreen` (0x002bc5e8): base getter, null reference.
pub fn t_wpigd_base_get_sun_green_002bc5e8() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunBlue` (0x002bc5f0): base getter, null reference.
pub fn t_wpigd_base_get_sun_blue_002bc5f0() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunIntensity` (0x002bc5f8): base getter, null reference.
pub fn t_wpigd_base_get_sun_intensity_002bc5f8() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunTexture` (0x002bc600): base getter, null reference.
pub fn t_wpigd_base_get_sun_texture_002bc600() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunFlareIntensity` (0x002bc608): base getter, null reference.
pub fn t_wpigd_base_get_sun_flare_intensity_002bc608() -> u32 {
    0
}

/// `tWPIGD_Base_GetSunSize` (0x002bc610): base getter, null reference.
pub fn t_wpigd_base_get_sun_size_002bc610() -> u32 {
    0
}

/// `tWPIGD_Base_GetSurface08` (0x002bc618): base getter, null reference.
pub fn t_wpigd_base_get_surface08_002bc618() -> u32 {
    0
}

/// `tWPIGD_Base_GetIrradianceName0` (0x002bc620): base getter, null reference.
pub fn t_wpigd_base_get_irradiance_name0_002bc620() -> u32 {
    0
}

/// `tWPIGD_Base_GetIrradianceName1` (0x002bc628): base getter, null reference.
pub fn t_wpigd_base_get_irradiance_name1_002bc628() -> u32 {
    0
}

/// `tWPIGD_Base_GetIrradianceName2` (0x002bc630): base getter, null reference.
pub fn t_wpigd_base_get_irradiance_name2_002bc630() -> u32 {
    0
}

/// `tWPIGD_Base_GetIrradianceName3` (0x002bc638): base getter, null reference.
pub fn t_wpigd_base_get_irradiance_name3_002bc638() -> u32 {
    0
}

/// `tWPIGD_Base_GetLighting48` (0x002bc640): base getter, null reference.
pub fn t_wpigd_base_get_lighting48_002bc640() -> u32 {
    0
}

/// `tWPIGD_Base_GetLighting50` (0x002bc648): base getter, null reference.
pub fn t_wpigd_base_get_lighting50_002bc648() -> u32 {
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_painter_query_base_dtor(c: &mut Cpu) {
    adapt(c, e_world_painter_query_base_dtor)
}

fn e_world_painter_query_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    world_painter_query_base_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_quad_tree_node_set_leaf(c: &mut Cpu) {
    adapt(c, e_quad_tree_node_set_leaf)
}

fn e_quad_tree_node_set_leaf(c: &mut Cpu, a: &Args) -> Done {
    quad_tree_node_set_leaf(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_quad_tree_node_set_children(c: &mut Cpu) {
    adapt(c, e_quad_tree_node_set_children)
}

fn e_quad_tree_node_set_children(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(quad_tree_node_set_children(
        c,
        a.w(0),
        a.w(1) as u16,
        a.w(2) as u16,
        a.w(3) as u16,
        a.w(4) as u16,
    )))
}

fn a_quad_tree_init_free_list(c: &mut Cpu) {
    adapt(c, e_quad_tree_init_free_list)
}

fn e_quad_tree_init_free_list(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(quad_tree_init_free_list(c, a.w(0))))
}

fn a_quad_tree_free_children(c: &mut Cpu) {
    adapt(c, e_quad_tree_free_children)
}

fn e_quad_tree_free_children(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(quad_tree_free_children(
        c,
        a.w(0),
        a.w(1) as u16,
        a.w(2) as u16,
        a.w(3) as u16,
        a.w(4) as u16,
    )))
}

fn a_twpigd_sun_get_elevation(c: &mut Cpu) {
    adapt(c, e_twpigd_sun_get_elevation)
}

fn e_twpigd_sun_get_elevation(c: &mut Cpu, a: &Args) -> Done {
    let v = twpigd_sun_get_elevation(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_twpigd_sun_get_azimuth(c: &mut Cpu) {
    adapt(c, e_twpigd_sun_get_azimuth)
}

fn e_twpigd_sun_get_azimuth(c: &mut Cpu, a: &Args) -> Done {
    let v = twpigd_sun_get_azimuth(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_world_painter_query_create(c: &mut Cpu) {
    adapt(c, e_world_painter_query_create)
}

fn e_world_painter_query_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_painter_query_create(c, a.w(1))?))
}

fn a_world_painter_query_static_init_destroy(c: &mut Cpu) {
    adapt(c, e_world_painter_query_static_init_destroy)
}

fn e_world_painter_query_static_init_destroy(c: &mut Cpu, a: &Args) -> Done {
    world_painter_query_static_init_destroy(c, a.d(0), a.d(1));
    Ok(Out::VOID)
}

fn a_world_painter_query_global_ctors(c: &mut Cpu) {
    adapt(c, e_world_painter_query_global_ctors)
}

fn e_world_painter_query_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    world_painter_query_global_ctors(c)?;
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_music_trigger08_002bc500(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_music_trigger08_002bc500)
}

fn e_t_wpigd_base_get_music_trigger08_002bc500(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_music_trigger08_002bc500());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_music_trigger10_002bc508(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_music_trigger10_002bc508)
}

fn e_t_wpigd_base_get_music_trigger10_002bc508(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_music_trigger10_002bc508());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_mix08_002bc510(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_mix08_002bc510)
}

fn e_t_wpigd_base_get_mix08_002bc510(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_mix08_002bc510());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_ambience08_002bc518(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_ambience08_002bc518)
}

fn e_t_wpigd_base_get_ambience08_002bc518(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_ambience08_002bc518());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_speech08_002bc520(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_speech08_002bc520)
}

fn e_t_wpigd_base_get_speech08_002bc520(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_speech08_002bc520());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_camera08_002bc528(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_camera08_002bc528)
}

fn e_t_wpigd_base_get_camera08_002bc528(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_camera08_002bc528());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_fog08_002bc530(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_fog08_002bc530)
}

fn e_t_wpigd_base_get_fog08_002bc530(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_fog08_002bc530());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_fog10_002bc538(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_fog10_002bc538)
}

fn e_t_wpigd_base_get_fog10_002bc538(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_fog10_002bc538());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_fog18_002bc540(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_fog18_002bc540)
}

fn e_t_wpigd_base_get_fog18_002bc540(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_fog18_002bc540());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_fog20_002bc548(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_fog20_002bc548)
}

fn e_t_wpigd_base_get_fog20_002bc548(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_fog20_002bc548());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_fog28_002bc550(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_fog28_002bc550)
}

fn e_t_wpigd_base_get_fog28_002bc550(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_fog28_002bc550());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_fog30_002bc558(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_fog30_002bc558)
}

fn e_t_wpigd_base_get_fog30_002bc558(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_fog30_002bc558());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow08_002bc560(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow08_002bc560)
}

fn e_t_wpigd_base_get_light_glow08_002bc560(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow08_002bc560());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow10_002bc568(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow10_002bc568)
}

fn e_t_wpigd_base_get_light_glow10_002bc568(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow10_002bc568());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow18_002bc570(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow18_002bc570)
}

fn e_t_wpigd_base_get_light_glow18_002bc570(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow18_002bc570());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow20_002bc578(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow20_002bc578)
}

fn e_t_wpigd_base_get_light_glow20_002bc578(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow20_002bc578());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow28_002bc580(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow28_002bc580)
}

fn e_t_wpigd_base_get_light_glow28_002bc580(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow28_002bc580());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow30_002bc588(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow30_002bc588)
}

fn e_t_wpigd_base_get_light_glow30_002bc588(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow30_002bc588());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_light_glow38_002bc590(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_light_glow38_002bc590)
}

fn e_t_wpigd_base_get_light_glow38_002bc590(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_light_glow38_002bc590());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_screen_tint_red_002bc598(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_screen_tint_red_002bc598)
}

fn e_t_wpigd_base_get_screen_tint_red_002bc598(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_screen_tint_red_002bc598());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_screen_tint_green_002bc5a0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_screen_tint_green_002bc5a0)
}

fn e_t_wpigd_base_get_screen_tint_green_002bc5a0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_screen_tint_green_002bc5a0());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_screen_tint_blue_002bc5a8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_screen_tint_blue_002bc5a8)
}

fn e_t_wpigd_base_get_screen_tint_blue_002bc5a8(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_screen_tint_blue_002bc5a8());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_screen_fill_red_002bc5b0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_screen_fill_red_002bc5b0)
}

fn e_t_wpigd_base_get_screen_fill_red_002bc5b0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_screen_fill_red_002bc5b0());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_screen_fill_green_002bc5b8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_screen_fill_green_002bc5b8)
}

fn e_t_wpigd_base_get_screen_fill_green_002bc5b8(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_screen_fill_green_002bc5b8());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_screen_fill_blue_002bc5c0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_screen_fill_blue_002bc5c0)
}

fn e_t_wpigd_base_get_screen_fill_blue_002bc5c0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_screen_fill_blue_002bc5c0());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sky_box08_002bc5c8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sky_box08_002bc5c8)
}

fn e_t_wpigd_base_get_sky_box08_002bc5c8(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sky_box08_002bc5c8());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_elevation_002bc5d0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_elevation_002bc5d0)
}

fn e_t_wpigd_base_get_sun_elevation_002bc5d0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_elevation_002bc5d0());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_azimuth_002bc5d8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_azimuth_002bc5d8)
}

fn e_t_wpigd_base_get_sun_azimuth_002bc5d8(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_azimuth_002bc5d8());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_red_002bc5e0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_red_002bc5e0)
}

fn e_t_wpigd_base_get_sun_red_002bc5e0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_red_002bc5e0());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_green_002bc5e8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_green_002bc5e8)
}

fn e_t_wpigd_base_get_sun_green_002bc5e8(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_green_002bc5e8());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_blue_002bc5f0(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_blue_002bc5f0)
}

fn e_t_wpigd_base_get_sun_blue_002bc5f0(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_blue_002bc5f0());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_intensity_002bc5f8(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_intensity_002bc5f8)
}

fn e_t_wpigd_base_get_sun_intensity_002bc5f8(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_intensity_002bc5f8());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_texture_002bc600(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_texture_002bc600)
}

fn e_t_wpigd_base_get_sun_texture_002bc600(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_texture_002bc600());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_flare_intensity_002bc608(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_flare_intensity_002bc608)
}

fn e_t_wpigd_base_get_sun_flare_intensity_002bc608(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_flare_intensity_002bc608());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_sun_size_002bc610(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_sun_size_002bc610)
}

fn e_t_wpigd_base_get_sun_size_002bc610(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_sun_size_002bc610());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_surface08_002bc618(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_surface08_002bc618)
}

fn e_t_wpigd_base_get_surface08_002bc618(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_surface08_002bc618());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_irradiance_name0_002bc620(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_irradiance_name0_002bc620)
}

fn e_t_wpigd_base_get_irradiance_name0_002bc620(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_irradiance_name0_002bc620());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_irradiance_name1_002bc628(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_irradiance_name1_002bc628)
}

fn e_t_wpigd_base_get_irradiance_name1_002bc628(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_irradiance_name1_002bc628());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_irradiance_name2_002bc630(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_irradiance_name2_002bc630)
}

fn e_t_wpigd_base_get_irradiance_name2_002bc630(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_irradiance_name2_002bc630());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_irradiance_name3_002bc638(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_irradiance_name3_002bc638)
}

fn e_t_wpigd_base_get_irradiance_name3_002bc638(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_irradiance_name3_002bc638());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_lighting48_002bc640(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_lighting48_002bc640)
}

fn e_t_wpigd_base_get_lighting48_002bc640(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_lighting48_002bc640());
    Ok(Out::VOID)
}

fn a_t_wpigd_base_get_lighting50_002bc648(c: &mut Cpu) {
    adapt(c, e_t_wpigd_base_get_lighting50_002bc648)
}

fn e_t_wpigd_base_get_lighting50_002bc648(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, t_wpigd_base_get_lighting50_002bc648());
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// WorldPainterQuery_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_query_create(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c0a58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_query_create)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_painter_query_create(c, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_1460,
        a_world_painter_query_base_dtor,
        "WorldPainterQuery_BaseDtor",
    ),
    (
        0x002c_16a8,
        a_quad_tree_node_set_leaf,
        "QuadTreeNode_SetLeaf",
    ),
    (
        0x002c_16b8,
        a_quad_tree_node_set_children,
        "QuadTreeNode_SetChildren",
    ),
    (
        0x002c_17c0,
        a_quad_tree_init_free_list,
        "QuadTree_InitFreeList",
    ),
    (
        0x002c_18e8,
        a_quad_tree_free_children,
        "QuadTree_FreeChildren",
    ),
    (
        0x002c_1560,
        a_twpigd_sun_get_elevation,
        "tWPIGD_Sun_GetElevation",
    ),
    (
        0x002c_1568,
        a_twpigd_sun_get_azimuth,
        "tWPIGD_Sun_GetAzimuth",
    ),
    (
        0x002c_0a58,
        a_world_painter_query_create,
        "WorldPainterQuery_Create",
    ),
    (
        0x002c_0b70,
        a_world_painter_query_static_init_destroy,
        "WorldPainterQuery_StaticInitDestroy",
    ),
    (
        0x002c_1688,
        a_world_painter_query_global_ctors,
        "WorldPainterQuery_GlobalCtors",
    ),
    (
        0x002b_c500,
        a_t_wpigd_base_get_music_trigger08_002bc500,
        "tWPIGD_Base_GetMusicTrigger08",
    ),
    (
        0x002b_c508,
        a_t_wpigd_base_get_music_trigger10_002bc508,
        "tWPIGD_Base_GetMusicTrigger10",
    ),
    (
        0x002b_c510,
        a_t_wpigd_base_get_mix08_002bc510,
        "tWPIGD_Base_GetMix08",
    ),
    (
        0x002b_c518,
        a_t_wpigd_base_get_ambience08_002bc518,
        "tWPIGD_Base_GetAmbience08",
    ),
    (
        0x002b_c520,
        a_t_wpigd_base_get_speech08_002bc520,
        "tWPIGD_Base_GetSpeech08",
    ),
    (
        0x002b_c528,
        a_t_wpigd_base_get_camera08_002bc528,
        "tWPIGD_Base_GetCamera08",
    ),
    (
        0x002b_c530,
        a_t_wpigd_base_get_fog08_002bc530,
        "tWPIGD_Base_GetFog08",
    ),
    (
        0x002b_c538,
        a_t_wpigd_base_get_fog10_002bc538,
        "tWPIGD_Base_GetFog10",
    ),
    (
        0x002b_c540,
        a_t_wpigd_base_get_fog18_002bc540,
        "tWPIGD_Base_GetFog18",
    ),
    (
        0x002b_c548,
        a_t_wpigd_base_get_fog20_002bc548,
        "tWPIGD_Base_GetFog20",
    ),
    (
        0x002b_c550,
        a_t_wpigd_base_get_fog28_002bc550,
        "tWPIGD_Base_GetFog28",
    ),
    (
        0x002b_c558,
        a_t_wpigd_base_get_fog30_002bc558,
        "tWPIGD_Base_GetFog30",
    ),
    (
        0x002b_c560,
        a_t_wpigd_base_get_light_glow08_002bc560,
        "tWPIGD_Base_GetLightGlow08",
    ),
    (
        0x002b_c568,
        a_t_wpigd_base_get_light_glow10_002bc568,
        "tWPIGD_Base_GetLightGlow10",
    ),
    (
        0x002b_c570,
        a_t_wpigd_base_get_light_glow18_002bc570,
        "tWPIGD_Base_GetLightGlow18",
    ),
    (
        0x002b_c578,
        a_t_wpigd_base_get_light_glow20_002bc578,
        "tWPIGD_Base_GetLightGlow20",
    ),
    (
        0x002b_c580,
        a_t_wpigd_base_get_light_glow28_002bc580,
        "tWPIGD_Base_GetLightGlow28",
    ),
    (
        0x002b_c588,
        a_t_wpigd_base_get_light_glow30_002bc588,
        "tWPIGD_Base_GetLightGlow30",
    ),
    (
        0x002b_c590,
        a_t_wpigd_base_get_light_glow38_002bc590,
        "tWPIGD_Base_GetLightGlow38",
    ),
    (
        0x002b_c598,
        a_t_wpigd_base_get_screen_tint_red_002bc598,
        "tWPIGD_Base_GetScreenTintRed",
    ),
    (
        0x002b_c5a0,
        a_t_wpigd_base_get_screen_tint_green_002bc5a0,
        "tWPIGD_Base_GetScreenTintGreen",
    ),
    (
        0x002b_c5a8,
        a_t_wpigd_base_get_screen_tint_blue_002bc5a8,
        "tWPIGD_Base_GetScreenTintBlue",
    ),
    (
        0x002b_c5b0,
        a_t_wpigd_base_get_screen_fill_red_002bc5b0,
        "tWPIGD_Base_GetScreenFillRed",
    ),
    (
        0x002b_c5b8,
        a_t_wpigd_base_get_screen_fill_green_002bc5b8,
        "tWPIGD_Base_GetScreenFillGreen",
    ),
    (
        0x002b_c5c0,
        a_t_wpigd_base_get_screen_fill_blue_002bc5c0,
        "tWPIGD_Base_GetScreenFillBlue",
    ),
    (
        0x002b_c5c8,
        a_t_wpigd_base_get_sky_box08_002bc5c8,
        "tWPIGD_Base_GetSkyBox08",
    ),
    (
        0x002b_c5d0,
        a_t_wpigd_base_get_sun_elevation_002bc5d0,
        "tWPIGD_Base_GetSunElevation",
    ),
    (
        0x002b_c5d8,
        a_t_wpigd_base_get_sun_azimuth_002bc5d8,
        "tWPIGD_Base_GetSunAzimuth",
    ),
    (
        0x002b_c5e0,
        a_t_wpigd_base_get_sun_red_002bc5e0,
        "tWPIGD_Base_GetSunRed",
    ),
    (
        0x002b_c5e8,
        a_t_wpigd_base_get_sun_green_002bc5e8,
        "tWPIGD_Base_GetSunGreen",
    ),
    (
        0x002b_c5f0,
        a_t_wpigd_base_get_sun_blue_002bc5f0,
        "tWPIGD_Base_GetSunBlue",
    ),
    (
        0x002b_c5f8,
        a_t_wpigd_base_get_sun_intensity_002bc5f8,
        "tWPIGD_Base_GetSunIntensity",
    ),
    (
        0x002b_c600,
        a_t_wpigd_base_get_sun_texture_002bc600,
        "tWPIGD_Base_GetSunTexture",
    ),
    (
        0x002b_c608,
        a_t_wpigd_base_get_sun_flare_intensity_002bc608,
        "tWPIGD_Base_GetSunFlareIntensity",
    ),
    (
        0x002b_c610,
        a_t_wpigd_base_get_sun_size_002bc610,
        "tWPIGD_Base_GetSunSize",
    ),
    (
        0x002b_c618,
        a_t_wpigd_base_get_surface08_002bc618,
        "tWPIGD_Base_GetSurface08",
    ),
    (
        0x002b_c620,
        a_t_wpigd_base_get_irradiance_name0_002bc620,
        "tWPIGD_Base_GetIrradianceName0",
    ),
    (
        0x002b_c628,
        a_t_wpigd_base_get_irradiance_name1_002bc628,
        "tWPIGD_Base_GetIrradianceName1",
    ),
    (
        0x002b_c630,
        a_t_wpigd_base_get_irradiance_name2_002bc630,
        "tWPIGD_Base_GetIrradianceName2",
    ),
    (
        0x002b_c638,
        a_t_wpigd_base_get_irradiance_name3_002bc638,
        "tWPIGD_Base_GetIrradianceName3",
    ),
    (
        0x002b_c640,
        a_t_wpigd_base_get_lighting48_002bc640,
        "tWPIGD_Base_GetLighting48",
    ),
    (
        0x002b_c648,
        a_t_wpigd_base_get_lighting50_002bc648,
        "tWPIGD_Base_GetLighting50",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpaintermanquery`).
    const GATE: u32 = DATA + 0x3bf0;
    const MAGIC: u32 = 0x5e26_000d;

    /// This module's private fixture range: `0x01c4_0000 .. 0x01c8_0000`.
    const F: u32 = 0x01c4_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x100;
    const CTRL_UNWIND_ALLOC: u32 = CTRL;
    const CTRL_UNWIND_CTOR: u32 = CTRL + 4;
    const CTRL_UNWIND_STATIC_INIT: u32 = CTRL + 8;
    const OBJECT: u32 = F + 0x1000;
    const NODE: u32 = F + 0x2000;
    const TREE: u32 = F + 0x3000;
    const NODES: u32 = F + 0x4000;
    const FREE: u32 = F + 0x5000;
    const SUN: u32 = F + 0x6000;
    const ARG: u32 = F + 0x7000;
    const UNWIND_PC: u32 = 0xdead_ff00;

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(17) ^ 0x51);
        c.g[V0][0] = 0xdead_beef_0000_0000u64 | (0x0010_0000 + (h & 0x0000_3fff0));
        if c.bus.read32(CTRL_UNWIND_ALLOC) != 0 {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(23) ^ 0x7b);
        c.g[V0][0] = 0xface_b00c_0000_0000u64 | (0x0008_0000 + (h & 0x0000_3fff0));
        if c.bus.read32(CTRL_UNWIND_CTOR) != 0 {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(19) ^ 0x33);
        c.g[V0][0] = h;
        if c.bus.read32(CTRL_UNWIND_STATIC_INIT) != 0 {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7e50, fake_delete);
        hook(0x0031_7d70, fake_alloc);
        hook(0x002c_0408, fake_ctor);
        hook(0x002c_0b70, fake_static_init);
        c.bus.write32(GATE, MAGIC);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // --- WorldPainterQuery_BaseDtor. ----------------------------------------------------------

    fn new_base_dtor(c: &mut Cpu) {
        a_world_painter_query_base_dtor(c);
    }

    /// Branches: destructor flags bit 0 clear (vtable store only, no call) and set (vtable store
    /// then `operator delete(this, flags & 1)`), with high bits in `this` and in the flags, and
    /// random stale `a2`/`a3`. The delete callee is a gated fake.
    #[test]
    fn world_painter_query_base_dtor_boundary() {
        fakes::boundary(new_base_dtor, 40, &|c, seed| {
            let mut r = base(c, seed, 0x002c_1460);
            let obj = OBJECT + 0x10 * (seed % 8);
            fill(c, &mut r, obj, 0x40 / 4);
            let hi = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = hi | obj as u64;
            let flags = if seed % 2 == 0 {
                full64(&mut r) & !1
            } else {
                full64(&mut r) | 1
            };
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- QuadTreeNode_SetLeaf. -----------------------------------------------------------------

    fn new_set_leaf(c: &mut Cpu) {
        a_quad_tree_node_set_leaf(c);
    }

    /// Straight-line leaf: low words of `a2` and `a1` stored at node `+0` and `+4`, high bits of
    /// the node pointer and values ignored; surrounding node bytes stay untouched.
    #[test]
    fn quad_tree_node_set_leaf_boundary() {
        fakes::boundary_mapped(
            new_set_leaf,
            24,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_16a8);
                let node = NODE + 0x10 * (seed % 8);
                fill(c, &mut r, node, 0x40 / 4);
                let hi = if seed % 2 == 0 {
                    0
                } else {
                    full64(&mut r) & !0xffff_ffff
                };
                c.g[A0][0] = hi | node as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- QuadTreeNode_SetChildren. -------------------------------------------------------------

    fn new_set_children(c: &mut Cpu) {
        store_v0(c, a_quad_tree_node_set_children);
    }

    /// Branches: old bit 0 of children 1/2/3 all values via random fixture words; all four child
    /// arguments' low halfwords (including the fifth `t0` argument), high bits ignored; the old
    /// `v0` (old bit 0 of child 3) stored in the fixture.
    #[test]
    fn quad_tree_node_set_children_boundary() {
        fakes::boundary_mapped(
            new_set_children,
            24,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_16b8);
                let node = NODE + 0x10 * (seed % 8);
                fill(c, &mut r, node, 0x40 / 4);
                c.g[A0][0] = full64(&mut r) & !0xffff_ffff | node as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- QuadTree_InitFreeList. ----------------------------------------------------------------

    fn new_init_free_list(c: &mut Cpu) {
        store_v0(c, a_quad_tree_init_free_list);
    }

    /// Straight-line leaf: `m_freeNodes` (`+0x24`) and `m_nodes` (`+0x20`) both set to `this+0x28`
    /// in that order; old `v0` (`this+0x28` sign-extended) stored in the fixture.
    #[test]
    fn quad_tree_init_free_list_boundary() {
        fakes::boundary_mapped(
            new_init_free_list,
            20,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_17c0);
                let tree = TREE + 0x10 * (seed % 8);
                fill(c, &mut r, tree, 0x40 / 4);
                c.g[A0][0] = full64(&mut r) & !0xffff_ffff | tree as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- QuadTree_FreeChildren. ----------------------------------------------------------------

    fn new_free_children(c: &mut Cpu) {
        store_v0(c, a_quad_tree_free_children);
    }

    /// Branches: random low-16 indices (including high garbage in the argument registers), all
    /// indices equal, two duplicates, all zero, and `m_freeNodes` pointing into `m_nodes` versus
    /// a separate free node; the chain writes, old-head copy and final head store are exercised
    /// on shared node words; old `v0` (new `m_numUsedNodes`) stored in the fixture.
    #[test]
    fn quad_tree_free_children_boundary() {
        fakes::boundary_mapped(
            new_free_children,
            40,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_18e8);
                let tree = TREE + 0x10 * (seed % 8);
                fill(c, &mut r, tree, 0x40 / 4);
                fill(c, &mut r, NODES, 0x100 / 4);
                fill(c, &mut r, FREE, 0x80 / 4);
                let nodes = NODES;
                let free = if seed % 3 == 0 {
                    NODES + NODE_STRIDE * (r.next_u32() % 32)
                } else {
                    FREE + NODE_STRIDE * (r.next_u32() % 8)
                };
                c.bus.write32(tree + TREE_NODES, nodes);
                c.bus.write32(tree + TREE_FREE_NODES, free);
                let hi16 = |r: &mut Rng| -> u64 {
                    ((r.next_u32() as u64) << 16) | ((r.next_u32() as u64) << 48)
                };
                let low = |r: &mut Rng| -> u16 { (r.next_u32() % 32) as u16 };
                let k = low(&mut r);
                let (i0, i1, i2, i3) = match seed % 5 {
                    0 => (k, k, k, k),
                    1 => (k, k.wrapping_add(1), k, k.wrapping_add(1)),
                    2 => (0, 0, 0, 0),
                    _ => (low(&mut r), low(&mut r), low(&mut r), low(&mut r)),
                };
                c.g[A0][0] = full64(&mut r) & !0xffff_ffff | tree as u64;
                c.g[A1][0] = hi16(&mut r) | i0 as u64;
                c.g[A2][0] = hi16(&mut r) | i1 as u64;
                c.g[A3][0] = hi16(&mut r) | i2 as u64;
                c.g[T0][0] = hi16(&mut r) | i3 as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- tWPIGD_Sun_GetElevation / GetAzimuth. --------------------------------------------------

    fn new_sun_elevation(c: &mut Cpu) {
        store_v0(c, a_twpigd_sun_get_elevation);
    }

    fn new_sun_azimuth(c: &mut Cpu) {
        store_v0(c, a_twpigd_sun_get_azimuth);
    }

    /// Straight-line leaf: `this+0x8` (sign-extended low word, high bits of `a0` ignored),
    /// including near-32-bit wrap cases.
    #[test]
    fn twpigd_sun_get_elevation_boundary() {
        fakes::boundary_mapped(
            new_sun_elevation,
            20,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_1560);
                let this = match seed % 5 {
                    0 => 0xffff_fff8,
                    1 => 0x7fff_fff8,
                    _ => SUN + 0x10 * (seed % 8),
                };
                c.g[A0][0] = full64(&mut r) & !0xffff_ffff | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight-line leaf: `this+0x10` (sign-extended low word, high bits of `a0` ignored),
    /// including near-32-bit wrap cases.
    #[test]
    fn twpigd_sun_get_azimuth_boundary() {
        fakes::boundary_mapped(
            new_sun_azimuth,
            20,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_1568);
                let this = match seed % 5 {
                    0 => 0xffff_fff0,
                    1 => 0x7fff_fff0,
                    _ => SUN + 0x10 * (seed % 8),
                };
                c.g[A0][0] = full64(&mut r) & !0xffff_ffff | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainterQuery_Create. -------------------------------------------------------------

    fn new_create(c: &mut Cpu) {
        a_world_painter_query_create(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches by `seed % 6`: kind word 0, -1, high-bit set, positive, random; allocation unwind
    /// (class 4: first call only) and constructor unwind (class 5: both calls then early return);
    /// the allocation's high 64-bit answer is forwarded whole to the constructor, and the
    /// constructor's whole 64-bit answer is returned. `a1` is the region-type pointer (with high
    /// garbage on some seeds) and the kind word is read with `lw` (sign-extended).
    #[test]
    fn world_painter_query_create_boundary() {
        fakes::boundary(new_create, 60, &|c, seed| {
            let mut r = base(c, seed, 0x002c_0a58);
            for off in (0..12u32).step_by(4) {
                c.bus.write32(CTRL + off, 0);
            }
            let class = seed % 6;
            c.bus.write32(CTRL_UNWIND_ALLOC, (class == 4) as u32);
            c.bus.write32(CTRL_UNWIND_CTOR, (class == 5) as u32);
            let arg = ARG + 0x10 * (seed % 4);
            let word = match class {
                0 => 0x0000_0000,
                1 => 0xffff_ffff,
                2 => r.next_u32() | 0x8000_0000,
                3 => r.next_u32() & 0x7fff_ffff,
                _ => r.next_u32(),
            };
            c.bus.write32(arg, word);
            let hi = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            };
            c.g[A1][0] = hi | arg as u64;
        });
    }

    // --- WorldPainterQuery_StaticInitDestroy. -------------------------------------------------

    fn new_static_init(c: &mut Cpu) {
        a_world_painter_query_static_init_destroy(c);
    }

    /// Branches by `seed % 6`: 0 priority other (low word not `0xffff`, high zero); 1 low word
    /// `0xffff` but high bits nonzero (whole 64-bit compare must reject); 2 exact `0xffff` with
    /// `initialize == 0`; 3 exact `0xffff` with only high bits nonzero in `initialize` (full
    /// init); 4 and 5 exact `0xffff` with nonzero `initialize` (full init). The 56 static colours
    /// and the gp region-type table are pre-filled with random words before the run and the gp
    /// constant pool is seeded with random words, so both the no-write and full-init paths are
    /// compared byte for byte.
    #[test]
    fn world_painter_query_static_init_destroy_boundary() {
        fakes::boundary_mapped(
            new_static_init,
            72,
            &|c, seed| {
                let mut r = base(c, seed, 0x002c_0b70);
                c.g[GP][0] = GAME_GP as u64;
                for off in (0x4160u32..=0x4280).step_by(4) {
                    let v = r.next_u32();
                    c.bus.write32(GAME_GP.wrapping_sub(off), v);
                }
                fill(c, &mut r, STATIC_COLOR_BASE, 0x380 / 4);
                fill(c, &mut r, GAME_GP + 0x22e0, 0x80 / 4);
                match seed % 6 {
                    0 => {
                        let mut p = r.next_u32() as u64;
                        if p == 0xffff {
                            p = 0xfffe;
                        }
                        c.g[A1][0] = p;
                        c.g[A0][0] = full64(&mut r);
                    }
                    1 => {
                        let hi = 1 + (r.next_u32() as u64 & 0x7fff_ffff);
                        c.g[A1][0] = (hi << 32) | 0xffff;
                        c.g[A0][0] = 1;
                    }
                    2 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 0;
                    }
                    3 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 0x1_0000_0000;
                    }
                    4 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 1;
                    }
                    _ => {
                        c.g[A1][0] = 0xffff;
                        let mut a0 = full64(&mut r);
                        if a0 == 0 {
                            a0 = 0x8000_0000_0000_0000;
                        }
                        c.g[A0][0] = a0;
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainterQuery_GlobalCtors. --------------------------------------------------------

    fn new_global_ctors(c: &mut Cpu) {
        a_world_painter_query_global_ctors(c);
    }

    /// Branches: the static initialiser returns normally (call logged with `a0 = 1`,
    /// `a1 = 0xffff`, callee's `v0` left in place) and unwinds at the call (`seed % 5 == 4`, early
    /// return with no restore); the callee is a gated fake.
    #[test]
    fn world_painter_query_global_ctors_boundary() {
        fakes::boundary(new_global_ctors, 40, &|c, seed| {
            let _ = base(c, seed, 0x002c_1688);
            c.bus
                .write32(CTRL_UNWIND_STATIC_INIT, (seed % 5 == 4) as u32);
        });
    }

    // --- tWPIGD_Base null-reference getters. ---------------------------------------------------

    macro_rules! zero_leaf_tests {
        ($($test:ident $adapter:ident $gen:ident $entry:literal;)*) => {
            $(
                #[test]
                fn $test() {
                    fn typed(c: &mut Cpu) {
                        store_v0(c, $adapter);
                    }
                    fakes::boundary_mapped(
                        typed,
                        8,
                        &|c, seed| {
                            let _ = base(c, seed, $entry);
                        },
                        fakes::kernel_map,
                        &[],
                    );
                }
            )*
        };
    }

    zero_leaf_tests! {
        t_wpigd_base_get_music_trigger08_002bc500_boundary a_t_wpigd_base_get_music_trigger08_002bc500 f_002bc500__generated 0x002b_c500;
        t_wpigd_base_get_music_trigger10_002bc508_boundary a_t_wpigd_base_get_music_trigger10_002bc508 f_002bc508__generated 0x002b_c508;
        t_wpigd_base_get_mix08_002bc510_boundary a_t_wpigd_base_get_mix08_002bc510 f_002bc510__generated 0x002b_c510;
        t_wpigd_base_get_ambience08_002bc518_boundary a_t_wpigd_base_get_ambience08_002bc518 f_002bc518__generated 0x002b_c518;
        t_wpigd_base_get_speech08_002bc520_boundary a_t_wpigd_base_get_speech08_002bc520 f_002bc520__generated 0x002b_c520;
        t_wpigd_base_get_camera08_002bc528_boundary a_t_wpigd_base_get_camera08_002bc528 f_002bc528__generated 0x002b_c528;
        t_wpigd_base_get_fog08_002bc530_boundary a_t_wpigd_base_get_fog08_002bc530 f_002bc530__generated 0x002b_c530;
        t_wpigd_base_get_fog10_002bc538_boundary a_t_wpigd_base_get_fog10_002bc538 f_002bc538__generated 0x002b_c538;
        t_wpigd_base_get_fog18_002bc540_boundary a_t_wpigd_base_get_fog18_002bc540 f_002bc540__generated 0x002b_c540;
        t_wpigd_base_get_fog20_002bc548_boundary a_t_wpigd_base_get_fog20_002bc548 f_002bc548__generated 0x002b_c548;
        t_wpigd_base_get_fog28_002bc550_boundary a_t_wpigd_base_get_fog28_002bc550 f_002bc550__generated 0x002b_c550;
        t_wpigd_base_get_fog30_002bc558_boundary a_t_wpigd_base_get_fog30_002bc558 f_002bc558__generated 0x002b_c558;
        t_wpigd_base_get_light_glow08_002bc560_boundary a_t_wpigd_base_get_light_glow08_002bc560 f_002bc560__generated 0x002b_c560;
        t_wpigd_base_get_light_glow10_002bc568_boundary a_t_wpigd_base_get_light_glow10_002bc568 f_002bc568__generated 0x002b_c568;
        t_wpigd_base_get_light_glow18_002bc570_boundary a_t_wpigd_base_get_light_glow18_002bc570 f_002bc570__generated 0x002b_c570;
        t_wpigd_base_get_light_glow20_002bc578_boundary a_t_wpigd_base_get_light_glow20_002bc578 f_002bc578__generated 0x002b_c578;
        t_wpigd_base_get_light_glow28_002bc580_boundary a_t_wpigd_base_get_light_glow28_002bc580 f_002bc580__generated 0x002b_c580;
        t_wpigd_base_get_light_glow30_002bc588_boundary a_t_wpigd_base_get_light_glow30_002bc588 f_002bc588__generated 0x002b_c588;
        t_wpigd_base_get_light_glow38_002bc590_boundary a_t_wpigd_base_get_light_glow38_002bc590 f_002bc590__generated 0x002b_c590;
        t_wpigd_base_get_screen_tint_red_002bc598_boundary a_t_wpigd_base_get_screen_tint_red_002bc598 f_002bc598__generated 0x002b_c598;
        t_wpigd_base_get_screen_tint_green_002bc5a0_boundary a_t_wpigd_base_get_screen_tint_green_002bc5a0 f_002bc5a0__generated 0x002b_c5a0;
        t_wpigd_base_get_screen_tint_blue_002bc5a8_boundary a_t_wpigd_base_get_screen_tint_blue_002bc5a8 f_002bc5a8__generated 0x002b_c5a8;
        t_wpigd_base_get_screen_fill_red_002bc5b0_boundary a_t_wpigd_base_get_screen_fill_red_002bc5b0 f_002bc5b0__generated 0x002b_c5b0;
        t_wpigd_base_get_screen_fill_green_002bc5b8_boundary a_t_wpigd_base_get_screen_fill_green_002bc5b8 f_002bc5b8__generated 0x002b_c5b8;
        t_wpigd_base_get_screen_fill_blue_002bc5c0_boundary a_t_wpigd_base_get_screen_fill_blue_002bc5c0 f_002bc5c0__generated 0x002b_c5c0;
        t_wpigd_base_get_sky_box08_002bc5c8_boundary a_t_wpigd_base_get_sky_box08_002bc5c8 f_002bc5c8__generated 0x002b_c5c8;
        t_wpigd_base_get_sun_elevation_002bc5d0_boundary a_t_wpigd_base_get_sun_elevation_002bc5d0 f_002bc5d0__generated 0x002b_c5d0;
        t_wpigd_base_get_sun_azimuth_002bc5d8_boundary a_t_wpigd_base_get_sun_azimuth_002bc5d8 f_002bc5d8__generated 0x002b_c5d8;
        t_wpigd_base_get_sun_red_002bc5e0_boundary a_t_wpigd_base_get_sun_red_002bc5e0 f_002bc5e0__generated 0x002b_c5e0;
        t_wpigd_base_get_sun_green_002bc5e8_boundary a_t_wpigd_base_get_sun_green_002bc5e8 f_002bc5e8__generated 0x002b_c5e8;
        t_wpigd_base_get_sun_blue_002bc5f0_boundary a_t_wpigd_base_get_sun_blue_002bc5f0 f_002bc5f0__generated 0x002b_c5f0;
        t_wpigd_base_get_sun_intensity_002bc5f8_boundary a_t_wpigd_base_get_sun_intensity_002bc5f8 f_002bc5f8__generated 0x002b_c5f8;
        t_wpigd_base_get_sun_texture_002bc600_boundary a_t_wpigd_base_get_sun_texture_002bc600 f_002bc600__generated 0x002b_c600;
        t_wpigd_base_get_sun_flare_intensity_002bc608_boundary a_t_wpigd_base_get_sun_flare_intensity_002bc608 f_002bc608__generated 0x002b_c608;
        t_wpigd_base_get_sun_size_002bc610_boundary a_t_wpigd_base_get_sun_size_002bc610 f_002bc610__generated 0x002b_c610;
        t_wpigd_base_get_surface08_002bc618_boundary a_t_wpigd_base_get_surface08_002bc618 f_002bc618__generated 0x002b_c618;
        t_wpigd_base_get_irradiance_name0_002bc620_boundary a_t_wpigd_base_get_irradiance_name0_002bc620 f_002bc620__generated 0x002b_c620;
        t_wpigd_base_get_irradiance_name1_002bc628_boundary a_t_wpigd_base_get_irradiance_name1_002bc628 f_002bc628__generated 0x002b_c628;
        t_wpigd_base_get_irradiance_name2_002bc630_boundary a_t_wpigd_base_get_irradiance_name2_002bc630 f_002bc630__generated 0x002b_c630;
        t_wpigd_base_get_irradiance_name3_002bc638_boundary a_t_wpigd_base_get_irradiance_name3_002bc638 f_002bc638__generated 0x002b_c638;
        t_wpigd_base_get_lighting48_002bc640_boundary a_t_wpigd_base_get_lighting48_002bc640 f_002bc640__generated 0x002b_c640;
        t_wpigd_base_get_lighting50_002bc648_boundary a_t_wpigd_base_get_lighting50_002bc648 f_002bc648__generated 0x002b_c648;
    }
}
