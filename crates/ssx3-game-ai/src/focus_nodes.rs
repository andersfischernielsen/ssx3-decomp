//! `FocusMan_CollectNodeObjects` and `FocusMan_CollectOctreeNode`, native and iterative
//! (`docs/plans/single-loop.md`, cluster n10): the two walks of the focus octree, as typed Rust
//! over typed state with an explicit stack where the original recursed.
//!
//! `FocusMan_CollectNodeObjects(list, node, recurse)` walks the objects of an octree node (the
//! chain at `node + 0x20`, linked through `object + 0`) and asks `WScriptMan_IsScriptedInstance`
//! (script manager read from `gp + 0xce8`, the object) about each; an object it answers with a
//! nonzero `v0` is appended to `list` (count at `+0`, entries from `+4`). With `recurse` (the
//! whole 64-bit `a2`, not its low word) it then visits the eight children (`node + 0 .. 0x1c`)
//! the same way, in slot order, each with `recurse` set. Shared subtrees are visited every time
//! they are reached.
//!
//! `FocusMan_CollectOctreeNode(scan, node, key)` finds the first box of the scan (`+4` the array
//! of 32-byte boxes, `+8` their count) that overlaps the octree cell `key` (`level, x, y, z`
//! words; edge `2^level` as the float with exponent `level + 127`, the cell grown by `0.2` of
//! an edge, the growth a `.lit4` word at `gp - 0x6e1c`), hands the node to the collector above
//! with `recurse = level < 14` and the list at `scan + 0`, and below level 14 stops. From
//! level 14 up it visits the eight children with the doubled key one level down, in the order
//! of child slots 0, 4, 6, 2, 3, 7, 5, 1.
//!
//! What the callbacks can change stays observable, as in the original: the child slots of a node
//! are read when their turn comes (after the previous child's subtree), the next object after
//! the query on the current one, the script manager after every query, the list count when an
//! object is appended, and the caller's key words, the box count, the box array and the list
//! pointer of the scan after the collector of the node returned. The children's keys are plain
//! Rust values, not memory (nothing outside the walk can see them).
//!
//! Both walks are loops over an explicit stack: how deep a structure nests no longer costs
//! host stack, and no depth is a limit. What is not data halts with a message instead: a node
//! reached again below itself (the walks keep the set of the nodes on the active path, so the
//! first repeat is found before it collects anything a second time; the message names the
//! list, the root, the node and the first and last nodes of the path), and an object chain that
//! comes back to an object (found by cycle detection, a few objects after the loop starts).
//! Shared subtrees are not repeats: a node leaves the active path when its frame ends.
//!
//! The cores take the two globals they read as typed addresses (`script_man`, the word at
//! `gp + 0xce8`; `grow`, the word at `gp - 0x6e1c`), computed by the register adapters (or by
//! `script_man_slot` / `grow_slot`), the only places that read `gp`, `a0..a2` and `ra`. The one
//! register the walks depend on is the query's `v0`, read whole (64 bits) in `is_scripted`.
//!
//! Native callers (`FocusMan_Update`) have the same two walks over their own values:
//! `collect_node_objects_native` appends to a `Vec<u32>`, and `collect_octree_node_native` takes
//! the boxes as `NativeFocusBox` (raw float bits), the cell as `NativeFocusKey` and the output
//! `Vec<u32>`. They share the loops, the overlap test and the cycle halts of the guest-list
//! ones; what differs is deliberate: the box array, its count, the output list and the key are
//! the caller's values, so a callback cannot rewrite them (the guest scan and key words are
//! still read again, as in the original, by `focus_man_collect_octree_node`).
//!
//! Not reproduced on purpose: cycle charges, the stack frames and register saves, the
//! temporaries and argument registers the callees never read (`a2`/`a3` of the query), and the
//! event delivery inside the loops. Kernel services: none.

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

type R<T> = Result<T, Unwound>;

/// A hasher for guest addresses (the active-path sets are on the hot path of a frame).
#[derive(Default)]
struct AddrHasher(u64);

impl Hasher for AddrHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }

    fn write_u32(&mut self, v: u32) {
        let x = (v as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = x ^ (x >> 32);
    }
}

/// The nodes on the active path of a walk.
type Active = HashSet<u32, BuildHasherDefault<AddrHasher>>;

const COLLECT_NODE_OBJECTS: u32 = 0x0010_1a28;
const COLLECT_OCTREE_NODE: u32 = 0x0014_4368;
/// `bool WScriptMan_IsScriptedInstance(WScriptMan* man, void* object)`.
const IS_SCRIPTED_INSTANCE: u32 = 0x0030_a310;

/// The script manager pointer, `gp + 0xce8`.
const SCRIPT_MAN_AT: u32 = 0xce8;
/// The 0.2 of a cell the boxes are grown by: a `.lit4` word at `gp - 0x6e1c`.
const GROW_AT: u32 = 0x6e1c;

/// An octree node: eight child pointers, then the head of its object chain.
const NODE_ITEMS: u32 = 0x20;
/// An object: the next one in the chain.
const OBJ_NEXT: u32 = 0x0;
/// The output list: the count, then the entries.
const LIST_COUNT: u32 = 0x0;
const LIST_ITEMS: u32 = 0x4;

/// The scan: the output list, the box array and the box count.
const SCAN_F0: u32 = 0x0;
const SCAN_BOXES: u32 = 0x4;
const SCAN_COUNT: u32 = 0x8;
/// A box: min xyz and max xyz as floats.
const BOX_SIZE: u32 = 0x20;
const BOX_MIN: [u32; 3] = [0x0, 0x4, 0x8];
const BOX_MAX: [u32; 3] = [0x10, 0x14, 0x18];
/// The key: level and the cell's xyz.
const KEY_LEVEL: u32 = 0x0;
const KEY_XYZ: [u32; 3] = [0x4, 0x8, 0xc];
/// Cells below this level are leaves (the node collector takes the whole subtree); from it up
/// the children are visited.
const LEAF_LEVEL: i32 = 14;
/// A cell at this level (read back after its collector ran) is not descended.
const STOP_LEVEL: i32 = 11;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Stop the machine with a diagnostic at `at`; the caller returns the unwind.
fn halt(c: &mut Cpu, at: u32, msg: &str) -> Unwound {
    (c.hooks.fatal)(c, at, msg);
    Unwound
}

/// `WScriptMan_IsScriptedInstance(man, object)`: the guest call, and its `v0` as the whole
/// 64-bit register (a nonzero high word counts).
fn is_scripted(c: &mut Cpu, man: u32, obj: u32) -> R<bool> {
    gcall(c, IS_SCRIPTED_INSTANCE, [man, obj])?;
    Ok(c.g[V0][0] != 0)
}

/// Where the scripted objects go: a guest list (count at `+0`, entries from `+4`, both read
/// and written as the callbacks leave them) or a native vector.
enum Out<'a> {
    Guest(u32),
    Native(&'a mut Vec<u32>),
}

impl Out<'_> {
    fn push(&mut self, c: &mut Cpu, obj: u32) {
        match self {
            Out::Guest(list) => {
                let n = rd32(c, list.wrapping_add(LIST_COUNT));
                let at = list.wrapping_add(LIST_ITEMS).wrapping_add(n << 2);
                c.sw(at, obj as u64);
                c.sw(list.wrapping_add(LIST_COUNT), n.wrapping_add(1) as u64);
            }
            Out::Native(v) => v.push(obj),
        }
    }

    /// For a diagnostic: which list and how many entries it holds.
    fn describe(&self, c: &mut Cpu) -> String {
        match self {
            Out::Guest(list) => format!(
                "list {list:#x} holds {}",
                rd32(c, list.wrapping_add(LIST_COUNT))
            ),
            Out::Native(v) => format!("native list holds {}", v.len()),
        }
    }
}

/// The first and last few addresses of a path, for a diagnostic.
fn path_ends(path: &[u32]) -> String {
    const ENDS: usize = 4;
    let show = |s: &[u32]| {
        s.iter()
            .map(|a| format!("{a:#x}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if path.len() <= 2 * ENDS {
        format!("[{}]", show(path))
    } else {
        let (first, last) = (&path[..ENDS], &path[path.len() - ENDS..]);
        let between = path.len() - 2 * ENDS;
        format!("[{}, .. {between} more .., {}]", show(first), show(last))
    }
}

/// Where a node that is reached again lies on the active path.
fn repeat_at(path: &[u32], node: u32) -> String {
    let first = path
        .iter()
        .position(|&n| n == node)
        .expect("a repeated node is on the active path");
    format!(
        "{node:#x} is already on the active path at depth {first} and is reached again \
         at depth {}",
        path.len()
    )
}

/// The objects of one node: each is asked about (the manager read from `script_man` before the
/// first and after every query), a scripted one is appended to `out`. A chain that comes back
/// to an object halts (cycle detection: `mark` is the object at the last power-of-two step), a
/// few objects after the loop starts rather than after it has filled the list.
fn collect_objects(c: &mut Cpu, script_man: u32, out: &mut Out, node: u32) -> R<()> {
    let head = rd32(c, node.wrapping_add(NODE_ITEMS));
    if head == 0 {
        return Ok(());
    }
    let mut obj = head;
    let mut man = rd32(c, script_man);
    let (mut mark, mut since, mut span) = (head, 0u64, 1u64);
    loop {
        if is_scripted(c, man, obj)? {
            out.push(c, obj);
        }
        obj = rd32(c, obj.wrapping_add(OBJ_NEXT));
        man = rd32(c, script_man);
        if obj == 0 {
            return Ok(());
        }
        if obj == mark {
            let msg = format!(
                "FocusMan_CollectNodeObjects: the object chain of node {node:#x} (head \
                 {head:#x}) comes back to object {obj:#x}; {}",
                out.describe(c)
            );
            return Err(halt(c, COLLECT_NODE_OBJECTS, &msg));
        }
        since += 1;
        if since == span {
            (mark, since, span) = (obj, 0, span << 1);
        }
    }
}

/// A node of a node walk that is reached again below itself.
fn node_cycle(c: &mut Cpu, out: &Out, root: u32, open: &[(u32, u32)], node: u32) -> Unwound {
    let path: Vec<u32> = open.iter().map(|f| f.0).collect();
    let msg = format!(
        "FocusMan_CollectNodeObjects: node {}; {}, root {root:#x}, active path of {} nodes {}",
        repeat_at(&path, node),
        out.describe(c),
        path.len(),
        path_ends(&path)
    );
    halt(c, COLLECT_NODE_OBJECTS, &msg)
}

/// `void FocusMan_CollectNodeObjects(List* list, OctreeNode* node, long recurse)`, with
/// `script_man` the address of the script manager pointer.
pub fn focus_man_collect_node_objects(
    c: &mut Cpu,
    script_man: u32,
    list: u32,
    node: u32,
    recurse: bool,
) -> R<()> {
    walk_nodes(c, script_man, &mut Out::Guest(list), node, recurse)
}

/// The same walk into a native vector (what the guest list holds, in the same order): `out`
/// is appended to. The nodes, their objects and the manager slot stay live guest memory.
pub fn collect_node_objects_native(
    c: &mut Cpu,
    script_man: u32,
    out: &mut Vec<u32>,
    node: u32,
    recurse: bool,
) -> R<()> {
    walk_nodes(c, script_man, &mut Out::Native(out), node, recurse)
}

fn walk_nodes(c: &mut Cpu, script_man: u32, out: &mut Out, node: u32, recurse: bool) -> R<()> {
    // The nodes whose children are being visited (the active path), and the next child slot of
    // each; the same nodes as a set, to find one that is reached again below itself.
    let mut open: Vec<(u32, u32)> = Vec::new();
    let mut active = Active::default();
    let (mut at, mut descend) = (node, recurse);
    loop {
        if active.contains(&at) {
            return Err(node_cycle(c, out, node, &open, at));
        }
        collect_objects(c, script_man, out, at)?;
        if descend {
            active.insert(at);
            open.push((at, 0));
        }
        // The next child to visit: the first non-null slot of the innermost open node, read
        // now (the subtrees before it may have rewritten it).
        loop {
            let Some(top) = open.last_mut() else {
                return Ok(());
            };
            if top.1 == 8 {
                active.remove(&top.0);
                open.pop();
                continue;
            }
            let kid = rd32(c, top.0.wrapping_add(4 * top.1));
            top.1 += 1;
            if kid != 0 {
                (at, descend) = (kid, true);
                break;
            }
        }
    }
}

/// An octree cell (the original's `CellKey`: level, then the cell's xyz): what a native scan
/// starts from, and what the walk steps for its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeFocusKey {
    pub level: i32,
    pub xyz: [i32; 3],
}

/// A scan box (the original's 32-byte box: min xyz, a spare word, max xyz, a spare word) as the
/// raw bits of its floats; the spare words are not read by the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeFocusBox {
    pub min: [u32; 4],
    pub max: [u32; 4],
}

type CellKey = NativeFocusKey;

/// Where a visit's key comes from: the caller's words in guest memory (the callbacks can
/// rewrite them), or the walk's own value for a child.
#[derive(Clone, Copy)]
enum Key {
    Guest(u32),
    Own(CellKey),
}

impl Key {
    fn level(self, c: &mut Cpu) -> i32 {
        match self {
            Key::Guest(at) => rd32(c, at.wrapping_add(KEY_LEVEL)) as i32,
            Key::Own(k) => k.level,
        }
    }

    fn xyz(self, c: &mut Cpu) -> [i32; 3] {
        match self {
            Key::Guest(at) => KEY_XYZ.map(|o| rd32(c, at.wrapping_add(o)) as i32),
            Key::Own(k) => k.xyz,
        }
    }

    /// For a diagnostic: the key's address (a guest key) and its cell now.
    fn describe(self, c: &mut Cpu) -> String {
        let cell = (self.level(c), self.xyz(c));
        match self {
            Key::Guest(at) => format!("{at:#x} = {cell:?}"),
            Key::Own(_) => format!("(native) {cell:?}"),
        }
    }
}

/// An inner cell whose children are being visited: its node, the key stepped to the child
/// visited last, and the next visit.
struct Inner {
    node: u32,
    key: CellKey,
    next: usize,
}

/// The children in the original's order: (offset in the node, key word stepped first, step).
const VISITS: [(u32, Option<usize>, i32); 8] = [
    (0x00, None, 0),
    (0x10, Some(0), 1),
    (0x18, Some(1), 1),
    (0x08, Some(0), -1),
    (0x0c, Some(2), 1),
    (0x1c, Some(0), 1),
    (0x14, Some(1), -1),
    (0x04, Some(0), -1),
];

/// Does a box overlap the cell? Per axis: the cell's low edge `(k - 0.2) * s` is at most the box
/// max, and the box min at most the high edge `(k + 1 + 0.2) * s` (`s` the float with exponent
/// `level + 127`); the three max tests come first. `word(max, axis)` is the raw float of the
/// box, read when it is needed.
fn overlaps(cell: CellKey, grow: FpuF32, mut word: impl FnMut(bool, usize) -> u32) -> bool {
    let s = FpuF32((cell.level as u32).wrapping_add(0x7f) << 23);
    for axis in 0..3 {
        let max = FpuF32(word(true, axis));
        if !((FpuF32::from_i32(cell.xyz[axis]) - grow) * s).le(max) {
            return false;
        }
    }
    for axis in 0..3 {
        let min = FpuF32(word(false, axis));
        if !min.le((FpuF32::from_i32(cell.xyz[axis].wrapping_add(1)) + grow) * s) {
            return false;
        }
    }
    true
}

/// The scan of a walk: the original's (output list at `+0`, box array at `+4`, count at `+8`,
/// all read again for every cell), or a native one (the boxes and the output are the walk's).
enum Scan<'a> {
    Guest(u32),
    Native {
        boxes: &'a [NativeFocusBox],
        out: &'a mut Vec<u32>,
    },
}

impl Scan<'_> {
    fn count(&self, c: &mut Cpu) -> u32 {
        match self {
            Scan::Guest(scan) => rd32(c, scan.wrapping_add(SCAN_COUNT)),
            Scan::Native { boxes, .. } => boxes.len() as u32,
        }
    }

    /// Does box `i` overlap the cell?
    fn overlaps(&self, c: &mut Cpu, i: u32, cell: CellKey, grow: FpuF32) -> bool {
        match self {
            Scan::Guest(scan) => {
                let boxes = rd32(c, scan.wrapping_add(SCAN_BOXES));
                let b = boxes.wrapping_add(i.wrapping_mul(BOX_SIZE));
                overlaps(cell, grow, |max, axis| {
                    let at = if max { BOX_MAX[axis] } else { BOX_MIN[axis] };
                    rd32(c, b.wrapping_add(at))
                })
            }
            Scan::Native { boxes, .. } => {
                let b = &boxes[i as usize];
                overlaps(
                    cell,
                    grow,
                    |max, axis| {
                        if max {
                            b.max[axis]
                        } else {
                            b.min[axis]
                        }
                    },
                )
            }
        }
    }

    /// The node collector over a node, into the scan's list (read now for a guest scan).
    fn collect(&mut self, c: &mut Cpu, script_man: u32, node: u32, recurse: bool) -> R<()> {
        match self {
            Scan::Guest(scan) => {
                let list = rd32(c, scan.wrapping_add(SCAN_F0));
                walk_nodes(c, script_man, &mut Out::Guest(list), node, recurse)
            }
            Scan::Native { out, .. } => {
                walk_nodes(c, script_man, &mut Out::Native(&mut **out), node, recurse)
            }
        }
    }

    /// For a diagnostic.
    fn describe(&self, c: &mut Cpu) -> String {
        match self {
            Scan::Guest(scan) => format!(
                "scan {scan:#x} (list {:#x}, boxes {:#x}, count {})",
                rd32(c, scan.wrapping_add(SCAN_F0)),
                rd32(c, scan.wrapping_add(SCAN_BOXES)),
                rd32(c, scan.wrapping_add(SCAN_COUNT))
            ),
            Scan::Native { boxes, out } => format!(
                "native scan ({} boxes, list holds {})",
                boxes.len(),
                out.len()
            ),
        }
    }
}

/// One cell: hand its node to the collector when a box overlaps it, and return the inner cell
/// to descend into (None for a leaf, a cell no box overlaps, or a stop).
fn visit(
    c: &mut Cpu,
    script_man: u32,
    grow_at: u32,
    scan: &mut Scan,
    node: u32,
    key: Key,
) -> R<Option<Inner>> {
    let count = scan.count(c);
    if count == 0 {
        return Ok(None);
    }
    let cell = CellKey {
        level: key.level(c),
        xyz: key.xyz(c),
    };
    let grow = FpuF32(rd32(c, grow_at));
    let mut hit = false;
    for i in 0..count {
        if scan.overlaps(c, i, cell, grow) {
            hit = true;
            break;
        }
    }
    if !hit {
        return Ok(None);
    }
    let leaf = cell.level < LEAF_LEVEL;
    scan.collect(c, script_man, node, leaf)?;
    if leaf {
        return Ok(None);
    }
    // The children's key comes from what the key holds now: one level down, the cell doubled.
    let level = key.level(c);
    if level == STOP_LEVEL {
        return Ok(None);
    }
    Ok(Some(Inner {
        node,
        key: CellKey {
            level: level.wrapping_sub(1),
            xyz: key.xyz(c).map(|v| v << 1),
        },
        next: 0,
    }))
}

/// A node of an octree walk that is reached again below itself: the scan, the root and its key
/// as the callbacks left it, the cell being visited, and the active path.
fn octree_cycle(
    c: &mut Cpu,
    scan: &Scan,
    (root, root_key): (u32, Key),
    open: &[Inner],
    node: u32,
    key: Key,
) -> Unwound {
    let path: Vec<u32> = open.iter().map(|f| f.node).collect();
    let cell = (key.level(c), key.xyz(c));
    let msg = format!(
        "FocusMan_CollectOctreeNode: node {}; {}, root {root:#x} with key {}, cell {cell:?}, \
         active path of {} nodes {}",
        repeat_at(&path, node),
        scan.describe(c),
        root_key.describe(c),
        path.len(),
        path_ends(&path)
    );
    halt(c, COLLECT_OCTREE_NODE, &msg)
}

/// `void FocusMan_CollectOctreeNode(FocusMan* scan, OctreeNode* node, CellKey* key)`, with
/// `script_man` the address of the script manager pointer and `grow_at` that of the growth
/// constant.
pub fn focus_man_collect_octree_node(
    c: &mut Cpu,
    script_man: u32,
    grow_at: u32,
    scan: u32,
    node: u32,
    key: u32,
) -> R<()> {
    walk_octree(
        c,
        script_man,
        grow_at,
        &mut Scan::Guest(scan),
        node,
        Key::Guest(key),
    )
}

/// The same walk over a native scan: `boxes` are tested in order (the first one that overlaps a
/// cell hands its node to the collector), the scripted objects are appended to `out`, and the
/// key is the walk's own value. The nodes, their objects, the manager slot and the growth
/// constant stay live guest memory.
pub fn collect_octree_node_native(
    c: &mut Cpu,
    script_man: u32,
    grow_at: u32,
    boxes: &[NativeFocusBox],
    out: &mut Vec<u32>,
    node: u32,
    key: NativeFocusKey,
) -> R<()> {
    walk_octree(
        c,
        script_man,
        grow_at,
        &mut Scan::Native { boxes, out },
        node,
        Key::Own(key),
    )
}

fn walk_octree(
    c: &mut Cpu,
    script_man: u32,
    grow_at: u32,
    scan: &mut Scan,
    node: u32,
    key: Key,
) -> R<()> {
    // The cells whose children are being visited (the active path) and the same nodes as a
    // set, to find one that is reached again below itself.
    let mut open: Vec<Inner> = Vec::new();
    let mut active = Active::default();
    let root = (node, key);
    let (mut node, mut key) = (node, key);
    loop {
        if active.contains(&node) {
            return Err(octree_cycle(c, scan, root, &open, node, key));
        }
        if let Some(inner) = visit(c, script_man, grow_at, scan, node, key)? {
            active.insert(node);
            open.push(inner);
        }
        // The next child to visit: the key steps even for a null child, and the slot is read
        // now (the subtrees before it may have rewritten it).
        loop {
            let Some(top) = open.last_mut() else {
                return Ok(());
            };
            if top.next == VISITS.len() {
                active.remove(&top.node);
                open.pop();
                continue;
            }
            let (off, word, step) = VISITS[top.next];
            top.next += 1;
            if let Some(w) = word {
                top.key.xyz[w] = top.key.xyz[w].wrapping_add(step);
            }
            let kid = rd32(c, top.node.wrapping_add(off));
            if kid != 0 {
                (node, key) = (kid, Key::Own(top.key));
                break;
            }
        }
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The script manager pointer slot for a `gp` (`gp + 0xce8`): the `script_man` of the walks.
pub fn script_man_slot(gp: u32) -> u32 {
    gp.wrapping_add(SCRIPT_MAN_AT)
}

/// The growth constant word for a `gp` (`gp - 0x6e1c`): the `grow_at` of the octree walks.
pub fn grow_slot(gp: u32) -> u32 {
    gp.wrapping_sub(GROW_AT)
}

fn a_collect_node_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let script_man = script_man_slot(c.g[GP][0] as u32);
    let (list, node, recurse) = (arg(c, 0), arg(c, 1), c.g[A2][0] != 0);
    let r = focus_man_collect_node_objects(c, script_man, list, node, recurse);
    done(c, ra, r);
}

fn a_collect_octree_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let gp = c.g[GP][0] as u32;
    let (script_man, grow_at) = (script_man_slot(gp), grow_slot(gp));
    let (scan, node, key) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = focus_man_collect_octree_node(c, script_man, grow_at, scan, node, key);
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        COLLECT_NODE_OBJECTS,
        a_collect_node_objects,
        "FocusMan_CollectNodeObjects",
    ),
    (
        COLLECT_OCTREE_NODE,
        a_collect_octree_node,
        "FocusMan_CollectOctreeNode",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use ssx3_ee_rt::cpu::sx;
    use std::cell::RefCell;
    /// This module's gate word and magic: the query fake runs only on machines that set them.
    const GATE_WORD: u32 = DATA + 0x63a0;
    const MAGIC: u32 = 0x5e07_0a50;
    /// Where the test's `fatal` hook records the address it was called with.
    const HALTED: u32 = DATA + 0x63a8;
    /// The query log: the count, then 16 bytes per query (manager, object).
    const QLOGN: u32 = DATA + 0x63b0;
    const QLOG: u32 = DATA + 0x3_0000;

    /// The fixture's objects: the real `next` at +0, then the answer (`v0` = hi:lo) and one write
    /// the query performs (the callbacks of the real thing can change anything).
    const O_ANS_LO: u32 = 0x8;
    const O_ANS_HI: u32 = 0xc;
    const O_MUT_AT: u32 = 0x10;
    const O_MUT_VAL: u32 = 0x14;

    const LIST: u32 = DATA + 0x2_0000;
    const LIST2: u32 = DATA + 0x2_1000;
    const SCAN: u32 = DATA + 0x2_2000;
    const BOXES: u32 = DATA + 0x2_2100;
    const BOXES2: u32 = DATA + 0x2_2300;
    const KEY: u32 = DATA + 0x2_2400;
    /// The random fixtures: nodes at 0x40 bytes, the objects of a node in its own 0x100 bytes.
    const NODES: u32 = DATA + 0x2_3000;
    const OBJS: u32 = DATA + 0x2_4000;
    /// A second `gp` (the old body reads whatever `gp` holds).
    const ALT_GP: u32 = DATA + 0x18_7000;

    const SEEDS: u32 = 500;

    fn node_addr(i: u32) -> u32 {
        NODES + 0x40 * i
    }

    fn obj_addr(node: u32, j: u32) -> u32 {
        OBJS + 0x100 * node + 0x20 * j
    }

    /// The query: logs `(man, obj)`, performs the object's write, answers its `v0`.
    fn fake_query(c: &mut Cpu) {
        if c.bus.read32(GATE_WORD) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s10::f_0030a310__generated,
            );
        }
        let (man, obj) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let n = c.bus.read32(QLOGN);
        c.bus.write32(QLOGN, n.wrapping_add(1));
        let at = QLOG + 0x10 * (n % 0x400);
        c.bus.write32(at, man);
        c.bus.write32(at + 4, obj);
        let lo = c.bus.read32(obj + O_ANS_LO);
        let hi = c.bus.read32(obj + O_ANS_HI);
        let target = c.bus.read32(obj + O_MUT_AT);
        if target != 0 {
            let v = c.bus.read32(obj + O_MUT_VAL);
            c.bus.write32(target, v);
        }
        c.g[V0][0] = (hi as u64) << 32 | lo as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A310),
            fake_query,
            prev_cell(fake_query),
        );
        c.bus.write32(GATE_WORD, MAGIC);
    }

    thread_local! {
        /// The message of the last `fatal` call of this test.
        static HALT_MSG: RefCell<String> = const { RefCell::new(String::new()) };
    }

    fn test_fatal(c: &mut Cpu, pc: u32, msg: &str) {
        c.bus.write32(HALTED, pc);
        HALT_MSG.with(|m| *m.borrow_mut() = msg.to_string());
    }

    fn repeat_msg(node: u32, first: u32, again: u32) -> String {
        format!(
            "{node:#x} is already on the active path at depth {first} and is reached again \
             at depth {again}"
        )
    }

    fn halt_msg() -> String {
        HALT_MSG.with(|m| m.borrow().clone())
    }

    /// The old body's recursion runs for real (its nested entries are not compared: the typed
    /// side has none); the queries, which both make, are.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            COLLECT_NODE_OBJECTS | COLLECT_OCTREE_NODE => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Scrambled registers (another `gp` on some seeds), the query fake, the manager slot, the
    /// growth constant, the query log and the halt record cleared.
    fn begin(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> (Rng, u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ salt, 0);
        arm(c);
        c.pc = pc;
        c.hooks.fatal = test_fatal;
        let gp = if seed % 5 == 4 { ALT_GP } else { GAME_GP };
        c.g[GP][0] = sx(gp);
        let man = r.next_u32() | 0x100;
        c.bus.write32(gp + SCRIPT_MAN_AT, man);
        c.bus.write32(gp.wrapping_sub(GROW_AT), 0x3e4c_cccd);
        c.bus.write32(QLOGN, 0);
        c.bus.write32(HALTED, 0);
        HALT_MSG.with(|m| m.borrow_mut().clear());
        (r, gp)
    }

    /// An answer: not scripted (zero), or scripted through the low word, the high word only,
    /// or all bits.
    fn answer(r: &mut Rng) -> (u32, u32) {
        match r.next_u32() % 8 {
            0..=2 => (0, 0),
            3 | 4 => (1, 0),
            5 => (0, 1),
            6 => (u32::MAX, u32::MAX),
            _ => (0x8000_0000, 0),
        }
    }

    /// A forward-only DAG of `n` nodes (node 0 the root, at address 0 when `at0`), at most two
    /// children each: shared subtrees, bounded paths. Every node has `min_objs..=3` objects
    /// with mixed answers. The chain length of every node.
    fn forest(c: &mut Cpu, r: &mut Rng, n: u32, at0: bool, min_objs: u32) -> Vec<u32> {
        let addr = |i: u32| if i == 0 && at0 { 0 } else { node_addr(i) };
        let mut lens = Vec::new();
        for i in 0..n {
            let mut kids = [0u32; 8];
            let mut left = 2;
            for kid in kids.iter_mut() {
                if left > 0 && i + 1 < n && r.next_u32() % 4 == 0 {
                    *kid = addr(i + 1 + r.next_u32() % (n - i - 1));
                    left -= 1;
                }
            }
            let len = min_objs + r.next_u32() % (4 - min_objs);
            lens.push(len);
            for (s, kid) in kids.iter().enumerate() {
                c.bus.write32(addr(i) + 4 * s as u32, *kid);
            }
            let head = if len == 0 { 0 } else { obj_addr(i, 0) };
            c.bus.write32(addr(i) + NODE_ITEMS, head);
            c.bus.write32(addr(i) + 0x24, r.next_u32());
            for j in 0..len {
                let o = obj_addr(i, j);
                let next = if j + 1 < len { obj_addr(i, j + 1) } else { 0 };
                c.bus.write32(o + OBJ_NEXT, next);
                let (lo, hi) = answer(r);
                c.bus.write32(o + O_ANS_LO, lo);
                c.bus.write32(o + O_ANS_HI, hi);
                c.bus.write32(o + O_MUT_AT, 0);
                c.bus.write32(o + O_MUT_VAL, 0);
            }
        }
        lens
    }

    /// About a quarter of the objects get a write their query performs: a child slot of some
    /// node (always to a later node or null: the structure stays a DAG), the `next` of an
    /// object (a later one of its node or null), the manager slot, the head of a node's chain,
    /// the output count, or one of `extra`.
    fn mutate(c: &mut Cpu, r: &mut Rng, lens: &[u32], at0: bool, gp: u32, extra: &[(u32, u32)]) {
        let n = lens.len() as u32;
        let addr = |i: u32| if i == 0 && at0 { 0 } else { node_addr(i) };
        for i in 0..n {
            for j in 0..lens[i as usize] {
                if r.next_u32() % 4 != 0 {
                    continue;
                }
                let t = r.next_u32() % n;
                let coin = r.next_u32() % 3 != 0;
                let (at, val) = match r.next_u32() % 6 {
                    0 => {
                        let v = if t + 1 < n && coin {
                            addr(t + 1 + r.next_u32() % (n - t - 1))
                        } else {
                            0
                        };
                        (addr(t) + 4 * (r.next_u32() % 8), v)
                    }
                    1 => {
                        let len = lens[t as usize];
                        if len == 0 {
                            continue;
                        }
                        let k = r.next_u32() % len;
                        let v = if k + 1 < len && coin {
                            obj_addr(t, k + 1 + r.next_u32() % (len - k - 1))
                        } else {
                            0
                        };
                        (obj_addr(t, k) + OBJ_NEXT, v)
                    }
                    2 => (gp + SCRIPT_MAN_AT, r.next_u32() | 0x100),
                    3 => {
                        let len = lens[t as usize];
                        let v = if len > 0 && coin {
                            obj_addr(t, r.next_u32() % len)
                        } else {
                            0
                        };
                        (addr(t) + NODE_ITEMS, v)
                    }
                    4 => (LIST + LIST_COUNT, r.next_u32() % 6),
                    _ if !extra.is_empty() => extra[r.next_u32() as usize % extra.len()],
                    _ => continue,
                };
                let o = obj_addr(i, j);
                c.bus.write32(o + O_MUT_AT, at);
                c.bus.write32(o + O_MUT_VAL, val);
            }
        }
    }

    /// The node collector's fixture: a DAG with mixed answers and rewrites, an output list that
    /// already holds entries, a root at address 0 on some seeds, `recurse` with and without
    /// bits in the high word.
    fn collect_setup(c: &mut Cpu, seed: u32) {
        let (mut r, gp) = begin(c, seed, 0x101a28, COLLECT_NODE_OBJECTS);
        let n = 2 + r.next_u32() % 6;
        let at0 = seed % 13 == 0;
        let lens = forest(c, &mut r, n, at0, 0);
        let have = r.next_u32() % 4;
        c.bus.write32(LIST, have);
        for i in 0..8 {
            let w = r.next_u32();
            c.bus.write32(LIST + 4 + 4 * i, w);
        }
        mutate(c, &mut r, &lens, at0, gp, &[]);
        const RECURSE: [u64; 9] = [
            1,
            1,
            1,
            0x1_0000_0000,
            0x1_0000_0001,
            0xffff_ffff_0000_0000,
            0xffff_ffff,
            0,
            0x8000_0000_0000_0000,
        ];
        c.g[A0][0] = sx(LIST);
        c.g[A1][0] = sx(if at0 { 0 } else { NODES });
        c.g[A2][0] = RECURSE[(r.next_u32() % 9) as usize];
    }

    /// The cell's edge as the generated body builds it: the float with exponent `level + 127`.
    fn edge(level: i32) -> FpuF32 {
        FpuF32((level as u32).wrapping_add(0x7f) << 23)
    }

    /// The (min, max) of one box axis for the cell coordinate `k`: `mode` 0 contains the cell
    /// with room, 1 touches it exactly at the compared edges, 2 misses by one ulp (either
    /// edge), 3 random bits.
    fn box_axis(r: &mut Rng, mode: u32, k: i32, s: FpuF32, grow: FpuF32) -> (u32, u32) {
        let kf = FpuF32::from_i32(k);
        let k1 = FpuF32::from_i32(k.wrapping_add(1));
        let half = FpuF32(0x3f00_0000);
        match mode {
            0 => (((kf - half) * s).0, ((k1 + half) * s).0),
            1 => (((k1 + grow) * s).0, ((kf - grow) * s).0),
            2 => {
                let lo = ((k1 + grow) * s).0;
                let hi = ((kf - grow) * s).0;
                if r.next_u32() % 2 == 0 {
                    (lo.wrapping_add(1), hi)
                } else {
                    (lo, hi.wrapping_sub(1))
                }
            }
            _ => (r.next_u32(), r.next_u32()),
        }
    }

    type Bx = ([u32; 3], [u32; 3]);
    /// A box that contains every cell, one that is far from every cell.
    const HUGE: Bx = ([0xff7f_ffff; 3], [0x7f7f_ffff; 3]);
    const FAR: Bx = ([0x7e00_0000; 3], [0x7e00_0000; 3]);

    fn put_box(c: &mut Cpu, at: u32, b: Bx) {
        for a in 0..3 {
            c.bus.write32(at + BOX_MIN[a], b.0[a]);
            c.bus.write32(at + BOX_MAX[a], b.1[a]);
        }
    }

    /// (visit order) the child slot offset and the cumulative step of the cell coordinates.
    const CHILD: [(u32, [i32; 3]); 8] = [
        (0x00, [0, 0, 0]),
        (0x10, [1, 0, 0]),
        (0x18, [1, 1, 0]),
        (0x08, [0, 1, 0]),
        (0x0c, [0, 1, 1]),
        (0x1c, [1, 1, 1]),
        (0x14, [1, 0, 1]),
        (0x04, [0, 0, 1]),
    ];

    /// The centre of a random cell at level 13 below the cell (`level`, `k`) (the cell itself
    /// when it is not above 13): a box of that one point overlaps the cells on its way down and
    /// not their neighbours.
    fn path_center(r: &mut Rng, level: i32, k: [i32; 3]) -> Bx {
        let (mut l, mut k) = (level, k);
        while l > 13 {
            let d = CHILD[(r.next_u32() % 8) as usize].1;
            k = [0, 1, 2].map(|a| k[a].wrapping_mul(2).wrapping_add(d[a]));
            l -= 1;
        }
        let s = edge(l);
        let p = k.map(|v| ((FpuF32::from_i32(v) + FpuF32(0x3f00_0000)) * s).0);
        (p, p)
    }

    /// The octree's fixture: a DAG whose nodes all have objects, a key at levels around the
    /// leaf boundary (and some that overflow the exponent), small and huge cell numbers, boxes
    /// that contain the cells, hit single paths of the tree, touch the grown edges, miss by an
    /// ulp, are far away or random bits; a random growth constant now and then; and rewrites
    /// that include the key words and the scan (list pointer, box count, box array and boxes).
    fn octree_setup(c: &mut Cpu, seed: u32) {
        let (mut r, gp) = begin(c, seed, 0x144368, COLLECT_OCTREE_NODE);
        let n = 2 + r.next_u32() % 6;
        let at0 = seed % 13 == 0;
        let lens = forest(c, &mut r, n, at0, 1);
        c.bus.write32(LIST, 0);
        c.bus.write32(LIST2, 0);
        const LEVELS: [i32; 16] = [
            -3, 8, 11, 13, 14, 14, 15, 15, 16, 16, 17, 18, 14, 15, 30, 0x80,
        ];
        let level = LEVELS[(r.next_u32() % 16) as usize];
        let small = |r: &mut Rng| (r.next_u32() % 9) as i32 - 3;
        let k = if seed % 9 == 0 {
            [
                0x7fff_ff00u32 as i32 + (r.next_u32() % 0x100) as i32,
                r.next_u32() as i32,
                -(r.next_u32() as i32 & 0x00ff_ffff),
            ]
        } else {
            [small(&mut r), small(&mut r), small(&mut r)]
        };
        let grow = if seed % 7 == 0 {
            FpuF32(r.next_u32())
        } else {
            FpuF32(0x3e4c_cccd)
        };
        c.bus.write32(gp.wrapping_sub(GROW_AT), grow.0);
        c.bus.write32(KEY + KEY_LEVEL, level as u32);
        for a in 0..3 {
            c.bus.write32(KEY + KEY_XYZ[a], k[a] as u32);
        }
        let count = match seed % 11 {
            0 => 0,
            m => 1 + m % 4,
        };
        c.bus.write32(SCAN + SCAN_F0, LIST);
        c.bus.write32(SCAN + SCAN_BOXES, BOXES);
        c.bus.write32(SCAN + SCAN_COUNT, count);
        let s = edge(level);
        for i in 0..count {
            let b: Bx = match r.next_u32() % 12 {
                0 | 1 => HUGE,
                2..=5 => path_center(&mut r, level, k),
                6..=9 => {
                    let mut b = ([0; 3], [0; 3]);
                    let good = r.next_u32() % 2 == 0;
                    for a in 0..3 {
                        let mode = if good {
                            r.next_u32() % 2
                        } else {
                            r.next_u32() % 4
                        };
                        (b.0[a], b.1[a]) = box_axis(&mut r, mode, k[a], s, grow);
                    }
                    b
                }
                10 => FAR,
                _ => (
                    [r.next_u32(), r.next_u32(), r.next_u32()],
                    [r.next_u32(), r.next_u32(), r.next_u32()],
                ),
            };
            let at = BOXES + BOX_SIZE * i;
            put_box(c, at, b);
            c.bus.write32(at + 0xc, r.next_u32());
            c.bus.write32(at + 0x1c, r.next_u32());
        }
        put_box(c, BOXES2, HUGE);
        put_box(c, BOXES2 + BOX_SIZE, FAR);
        let axis = (r.next_u32() % 3) as usize;
        let extra = [
            (
                KEY + KEY_LEVEL,
                [11u32, 12, 13, 14, 15, 16][(r.next_u32() % 6) as usize],
            ),
            (KEY + KEY_XYZ[axis], small(&mut r) as u32),
            (SCAN + SCAN_COUNT, r.next_u32() % 4),
            (SCAN + SCAN_F0, LIST2),
            (SCAN + SCAN_BOXES, BOXES2),
            (BOXES + BOX_MAX[axis], r.next_u32()),
        ];
        mutate(c, &mut r, &lens, at0, gp, &extra);
        c.g[A0][0] = sx(SCAN);
        c.g[A1][0] = sx(if at0 { 0 } else { NODES });
        c.g[A2][0] = sx(KEY);
    }

    /// Every query and rewrite, the output list, the recursion and the re-reads: against the old
    /// bodies' real recursion.
    #[test]
    fn focus_man_collect_node_objects_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s00::f_00101a28__generated,
            a_collect_node_objects,
            SEEDS,
            &collect_setup,
            map,
            &[],
        );
    }

    #[test]
    fn focus_man_collect_octree_node_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00144368__generated,
            a_collect_octree_node,
            SEEDS,
            &octree_setup,
            map,
            &[],
        );
    }

    fn queries(c: &mut Cpu) -> Vec<(u32, u32)> {
        let n = c.bus.read32(QLOGN);
        (0..n)
            .map(|i| {
                let at = QLOG + 0x10 * i;
                (c.bus.read32(at), c.bus.read32(at + 4))
            })
            .collect()
    }

    // --- Directed fixtures. ------------------------------------------------------------------

    const DN: u32 = DATA + 0x5_0000;
    const DO: u32 = DATA + 0x5_4000;

    fn dn(i: u32) -> u32 {
        DN + 0x40 * i
    }

    fn dob(i: u32) -> u32 {
        DO + 0x20 * i
    }

    fn put_node(c: &mut Cpu, at: u32, kids: &[(u32, u32)], items: u32) {
        for s in 0..8 {
            c.bus.write32(at + 4 * s, 0);
        }
        for &(slot, k) in kids {
            c.bus.write32(at + 4 * slot, k);
        }
        c.bus.write32(at + NODE_ITEMS, items);
    }

    fn put_obj(c: &mut Cpu, at: u32, next: u32, ans: u64, mutation: (u32, u32)) {
        c.bus.write32(at + OBJ_NEXT, next);
        c.bus.write32(at + O_ANS_LO, ans as u32);
        c.bus.write32(at + O_ANS_HI, (ans >> 32) as u32);
        c.bus.write32(at + O_MUT_AT, mutation.0);
        c.bus.write32(at + O_MUT_VAL, mutation.1);
    }

    fn read_list(c: &mut Cpu, list: u32) -> Vec<u32> {
        let n = c.bus.read32(list + LIST_COUNT);
        (0..n)
            .map(|i| c.bus.read32(list + LIST_ITEMS + 4 * i))
            .collect()
    }

    /// A directed node-collector fixture: `setup` builds it. Against the old body first (the
    /// same calls, RAM and results), then the typed body alone for the asserts.
    fn run_nodes(setup: &dyn Fn(&mut Cpu, u32)) -> Box<Cpu> {
        fakes::boundary_mapped(
            ssx3_ee::s00::f_00101a28__generated,
            a_collect_node_objects,
            1,
            setup,
            map,
            &[],
        );
        let mut c = crate::difftest::fresh();
        setup(&mut *c, 0);
        a_collect_node_objects(&mut *c);
        c
    }

    fn run_octree(setup: &dyn Fn(&mut Cpu, u32)) -> Box<Cpu> {
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00144368__generated,
            a_collect_octree_node,
            1,
            setup,
            map,
            &[],
        );
        let mut c = crate::difftest::fresh();
        setup(&mut *c, 0);
        a_collect_octree_node(&mut *c);
        c
    }

    /// The node collector's call: the list, the root, `recurse`.
    fn call_nodes(c: &mut Cpu, root: u32, recurse: u64) {
        c.bus.write32(LIST, 0);
        c.g[A0][0] = sx(LIST);
        c.g[A1][0] = sx(root);
        c.g[A2][0] = recurse;
    }

    /// A child slot's address is only read when its turn comes: the first subtree's query
    /// rewrites a later slot of the root (D becomes E).
    #[test]
    fn collect_node_objects_reads_kids_lazily() {
        let mut c = run_nodes(&|c, seed| {
            begin(c, seed, 0x101a28, COLLECT_NODE_OBJECTS);
            put_node(c, dn(0), &[(0, dn(1)), (1, dn(2)), (2, dn(3))], 0);
            put_node(c, dn(1), &[], dob(0));
            put_obj(c, dob(0), 0, 1, (dn(0) + 8, dn(4)));
            put_node(c, dn(2), &[], 0);
            put_node(c, dn(3), &[], dob(1));
            put_obj(c, dob(1), 0, 1, (0, 0));
            put_node(c, dn(4), &[], dob(2));
            put_obj(c, dob(2), 0, 1, (0, 0));
            call_nodes(c, dn(0), 1);
        });
        assert_eq!(read_list(&mut c, LIST), [dob(0), dob(2)]);
    }

    /// The next object is read after the query on the current one (which cuts one out), the
    /// script manager after every query (new for the next object and the next node), and the
    /// list count when an object is appended.
    #[test]
    fn collect_node_objects_rereads_next_and_manager() {
        let mut c = run_nodes(&|c, seed| {
            let (_, gp) = begin(c, seed, 0x101a28, COLLECT_NODE_OBJECTS);
            c.bus.write32(gp + SCRIPT_MAN_AT, 0x1111_0000);
            put_node(c, dn(0), &[(3, dn(1))], dob(0));
            put_obj(c, dob(0), dob(1), 1, (dob(0) + OBJ_NEXT, dob(2)));
            put_obj(c, dob(1), 0, 1, (0, 0));
            put_obj(c, dob(2), 0, 1, (gp + SCRIPT_MAN_AT, 0x2222_0000));
            put_node(c, dn(1), &[], dob(3));
            put_obj(c, dob(3), dob(4), 0, (LIST + LIST_COUNT, 7));
            put_obj(c, dob(4), 0, 1, (0, 0));
            call_nodes(c, dn(0), 1);
        });
        assert_eq!(
            queries(&mut c),
            [
                (0x1111_0000, dob(0)),
                (0x1111_0000, dob(2)),
                (0x2222_0000, dob(3)),
                (0x2222_0000, dob(4)),
            ]
        );
        // dob(0), dob(2) at 0 and 1; the count rewritten to 7 by dob(3), then dob(4) at 7.
        let list = read_list(&mut c, LIST);
        assert_eq!(
            (list.len(), list[0], list[1], list[7]),
            (8, dob(0), dob(2), dob(4))
        );
    }

    /// `recurse` is the whole 64-bit register: a word of zeros with bits above counts.
    #[test]
    fn collect_node_objects_recurse_is_64_bit() {
        for (recurse, kids) in [
            (0u64, false),
            (1, true),
            (0x1_0000_0000, true),
            (0xffff_ffff_0000_0000, true),
            (0xffff_ffff, true),
        ] {
            let mut c = run_nodes(&|c, seed| {
                begin(c, seed, 0x101a28, COLLECT_NODE_OBJECTS);
                put_node(c, dn(0), &[(5, dn(1))], dob(0));
                put_obj(c, dob(0), 0, 1, (0, 0));
                put_node(c, dn(1), &[], dob(1));
                put_obj(c, dob(1), 0, 1, (0, 0));
                call_nodes(c, dn(0), recurse);
            });
            let want = if kids {
                vec![dob(0), dob(1)]
            } else {
                vec![dob(0)]
            };
            assert_eq!(read_list(&mut c, LIST), want, "{recurse:#x}");
        }
    }

    /// Shared subtrees are visited every time they are reached; children go in slot order;
    /// objects that are not scripted are asked about and left out; a list that already holds
    /// entries is appended to.
    #[test]
    fn collect_node_objects_shared_subtrees_and_unscripted() {
        let mut c = run_nodes(&|c, seed| {
            begin(c, seed, 0x101a28, COLLECT_NODE_OBJECTS);
            put_node(c, dn(0), &[(0, dn(1)), (3, dn(1)), (6, dn(2))], dob(0));
            put_obj(c, dob(0), dob(1), 1, (0, 0));
            put_obj(c, dob(1), 0, 0, (0, 0));
            put_node(c, dn(1), &[(5, dn(2))], dob(2));
            put_obj(c, dob(2), 0, 1, (0, 0));
            put_node(c, dn(2), &[], dob(3));
            put_obj(c, dob(3), 0, 0x8000_0000, (0, 0));
            call_nodes(c, dn(0), 1);
            c.bus.write32(LIST, 2);
            c.bus.write32(LIST + 4, 0xaaaa);
            c.bus.write32(LIST + 8, 0xbbbb);
        });
        assert_eq!(
            read_list(&mut c, LIST),
            [
                0xaaaa,
                0xbbbb,
                dob(0),
                dob(2),
                dob(3),
                dob(2),
                dob(3),
                dob(3)
            ]
        );
        assert_eq!(queries(&mut c).len(), 7);
    }

    /// A root at address 0 is a node like any other (no early return on null).
    #[test]
    fn collect_node_objects_root_at_zero() {
        let mut c = run_nodes(&|c, seed| {
            begin(c, seed, 0x101a28, COLLECT_NODE_OBJECTS);
            put_node(c, 0, &[(1, dn(1))], dob(0));
            put_obj(c, dob(0), 0, 1, (0, 0));
            put_node(c, dn(1), &[], dob(1));
            put_obj(c, dob(1), 0, 1, (0, 0));
            call_nodes(c, 0, 1);
        });
        assert_eq!(read_list(&mut c, LIST), [dob(0), dob(1)]);
    }

    /// A tree far deeper than the host stack could recurse, and a long chain.
    const DEEP: u32 = 0x00c0_0000;
    const DEEP_OBJS: u32 = 0x0140_0000;
    const DEEP_LIST: u32 = 0x0180_0000;
    const DEEP_N: u32 = 100_000;

    fn deep_chain(c: &mut Cpu, nodes: u32) {
        for i in 0..nodes {
            let n = DEEP + 0x40 * i;
            if i + 1 < nodes {
                c.bus.write32(n, n + 0x40);
            }
            c.bus.write32(n + NODE_ITEMS, DEEP_OBJS + 0x20 * i);
            c.bus.write32(DEEP_OBJS + 0x20 * i + O_ANS_LO, 1);
        }
        c.bus.write32(DEEP_LIST, 0);
    }

    fn deep_list(c: &mut Cpu, count: u32) {
        assert_eq!(c.bus.read32(DEEP_LIST), count);
        for i in 0..count {
            assert_eq!(c.bus.read32(DEEP_LIST + 4 + 4 * i), DEEP_OBJS + 0x20 * i);
        }
    }

    #[test]
    fn collect_node_objects_deep_tree() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        deep_chain(&mut c, DEEP_N);
        focus_man_collect_node_objects(&mut c, gp + SCRIPT_MAN_AT, DEEP_LIST, DEEP, true).unwrap();
        deep_list(&mut c, DEEP_N);
    }

    /// A node that is its own child does not end: it halts before collecting itself a second
    /// time (one query, one entry), naming the node, the list and the root.
    #[test]
    fn collect_node_objects_cycle_halts() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        put_node(&mut c, dn(0), &[(0, dn(0))], dob(0));
        put_obj(&mut c, dob(0), 0, 1, (0, 0));
        let r = focus_man_collect_node_objects(&mut c, gp + SCRIPT_MAN_AT, LIST, dn(0), true);
        assert!(r.is_err());
        assert_eq!(c.bus.read32(HALTED), COLLECT_NODE_OBJECTS);
        assert_eq!(queries(&mut c).len(), 1);
        assert_eq!(read_list(&mut c, LIST), [dob(0)]);
        let msg = halt_msg();
        let n = dn(0);
        for want in [
            repeat_msg(n, 0, 1),
            format!("list {LIST:#x} holds 1, root {n:#x}"),
            format!("active path of 1 nodes [{n:#x}]"),
        ] {
            assert!(msg.contains(&want), "{want} not in {msg}");
        }
    }

    /// A cycle below the root (A, B, C, then B again) halts at the repeat: every node was
    /// collected once, the message gives where the node was first met.
    #[test]
    fn collect_node_objects_cycle_below_the_root_halts() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        for i in 0..3 {
            let kid = if i == 2 { dn(1) } else { dn(i + 1) };
            put_node(&mut c, dn(i), &[(0, kid)], dob(i));
            put_obj(&mut c, dob(i), 0, 1, (0, 0));
        }
        let r = focus_man_collect_node_objects(&mut c, gp + SCRIPT_MAN_AT, LIST, dn(0), true);
        assert!(r.is_err());
        assert_eq!(queries(&mut c).len(), 3);
        assert_eq!(read_list(&mut c, LIST), [dob(0), dob(1), dob(2)]);
        let msg = halt_msg();
        let (a, b, cc) = (dn(0), dn(1), dn(2));
        for want in [
            repeat_msg(b, 1, 3),
            format!("active path of 3 nodes [{a:#x}, {b:#x}, {cc:#x}]"),
        ] {
            assert!(msg.contains(&want), "{want} not in {msg}");
        }
    }

    /// A long path is shown by its first and last four nodes.
    #[test]
    fn collect_node_objects_cycle_message_shows_the_path_ends() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        for i in 0..12 {
            let kid = if i == 11 { dn(3) } else { dn(i + 1) };
            put_node(&mut c, dn(i), &[(0, kid)], 0);
        }
        let r = focus_man_collect_node_objects(&mut c, gp + SCRIPT_MAN_AT, LIST, dn(0), true);
        assert!(r.is_err());
        let msg = halt_msg();
        let ends = [0, 1, 2, 3, 8, 9, 10, 11].map(dn);
        let want = format!(
            "[{:#x}, {:#x}, {:#x}, {:#x}, .. 4 more .., {:#x}, {:#x}, {:#x}, {:#x}]",
            ends[0], ends[1], ends[2], ends[3], ends[4], ends[5], ends[6], ends[7]
        );
        assert!(msg.contains(&want), "{want} not in {msg}");
        assert!(
            msg.contains("at depth 3 and is reached again at depth 12"),
            "{msg}"
        );
    }

    /// An object that is its own successor does not end either: it halts at the first
    /// repeat, with the one entry the first query appended.
    #[test]
    fn collect_node_objects_object_loop_halts() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        put_node(&mut c, dn(0), &[], dob(0));
        put_obj(&mut c, dob(0), dob(0), 1, (0, 0));
        let r = focus_man_collect_node_objects(&mut c, gp + SCRIPT_MAN_AT, LIST, dn(0), false);
        assert!(r.is_err());
        assert_eq!(c.bus.read32(HALTED), COLLECT_NODE_OBJECTS);
        assert_eq!(queries(&mut c).len(), 1);
        let msg = halt_msg();
        let want = format!(
            "the object chain of node {:#x} (head {:#x}) comes back to object {:#x}; list \
             {LIST:#x} holds 1",
            dn(0),
            dob(0),
            dob(0)
        );
        assert!(msg.contains(&want), "{want} not in {msg}");
    }

    /// A chain that comes back to an object that is not its head (A, B, C, then B) halts when
    /// the cycle detection sees it: a few queries, not a list full of repeats.
    #[test]
    fn collect_node_objects_object_loop_below_the_head_halts() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        put_node(&mut c, dn(0), &[], dob(0));
        put_obj(&mut c, dob(0), dob(1), 1, (0, 0));
        put_obj(&mut c, dob(1), dob(2), 1, (0, 0));
        put_obj(&mut c, dob(2), dob(1), 1, (0, 0));
        let r = focus_man_collect_node_objects(&mut c, gp + SCRIPT_MAN_AT, LIST, dn(0), false);
        assert!(r.is_err());
        assert_eq!(queries(&mut c).len(), 3);
        let want = format!("comes back to object {:#x}; list {LIST:#x} holds 3", dob(1));
        let msg = halt_msg();
        assert!(msg.contains(&want), "{want} not in {msg}");
    }

    /// The octree call: the scan with `boxes`, the key, the root `dn(0)`; the `gp` the machine
    /// runs with.
    fn oct_begin(c: &mut Cpu, seed: u32, level: i32, k: [i32; 3], boxes: &[Bx]) -> u32 {
        let (_, gp) = begin(c, seed, 0x144368, COLLECT_OCTREE_NODE);
        c.bus.write32(LIST, 0);
        c.bus.write32(LIST2, 0);
        c.bus.write32(KEY + KEY_LEVEL, level as u32);
        for a in 0..3 {
            c.bus.write32(KEY + KEY_XYZ[a], k[a] as u32);
        }
        c.bus.write32(SCAN + SCAN_F0, LIST);
        c.bus.write32(SCAN + SCAN_BOXES, BOXES);
        c.bus.write32(SCAN + SCAN_COUNT, boxes.len() as u32);
        for (i, b) in boxes.iter().enumerate() {
            put_box(c, BOXES + BOX_SIZE * i as u32, *b);
        }
        put_box(c, BOXES2, FAR);
        c.g[A0][0] = sx(SCAN);
        c.g[A1][0] = sx(dn(0));
        c.g[A2][0] = sx(KEY);
        gp
    }

    /// A root with one scripted object (`dob(0)`, which writes `rewrite` when asked) and a
    /// child node `dn(1 + slot)` with the object `dob(1 + slot)` in each of its eight slots.
    fn oct_tree(c: &mut Cpu, rewrite: (u32, u32)) {
        let kids: Vec<(u32, u32)> = (0..8).map(|s| (s, dn(1 + s))).collect();
        put_node(c, dn(0), &kids, dob(0));
        put_obj(c, dob(0), 0, 1, rewrite);
        for s in 0..8 {
            put_node(c, dn(1 + s), &[], dob(1 + s));
            put_obj(c, dob(1 + s), 0, 1, (0, 0));
        }
    }

    /// The objects of the children in visiting order (child slots 0, 4, 6, 2, 3, 7, 5, 1).
    fn in_visit_order(slots: &[usize]) -> Vec<u32> {
        let mut v = vec![dob(0)];
        for &(off, _) in CHILD.iter() {
            if slots.contains(&(off as usize / 4)) {
                v.push(dob(1 + off / 4));
            }
        }
        v
    }

    /// Level 14 with a box that holds everything: the root, then its eight children in the
    /// original's order (each at level 13: a leaf).
    #[test]
    fn collect_octree_node_child_order() {
        let mut c = run_octree(&|c, seed| {
            oct_begin(c, seed, 14, [0, 0, 0], &[FAR, HUGE, FAR]);
            oct_tree(c, (0, 0));
        });
        assert_eq!(
            read_list(&mut c, LIST),
            in_visit_order(&[0, 1, 2, 3, 4, 5, 6, 7])
        );
        // The second box found, the others skipped: every node asked about once.
        assert_eq!(queries(&mut c).len(), 9);
    }

    /// A box of one point at a child's cell centre selects that child (the cumulative key steps
    /// of the original's order), and only it.
    #[test]
    fn collect_octree_node_child_cells() {
        let key = [1, -2, 3];
        for (v, &(off, d)) in CHILD.iter().enumerate() {
            let k = [0, 1, 2].map(|a| 2 * key[a] + d[a]);
            let s = edge(13);
            let p = k.map(|n| ((FpuF32::from_i32(n) + FpuF32(0x3f00_0000)) * s).0);
            let mut c = run_octree(&|c, seed| {
                oct_begin(c, seed, 14, key, &[(p, p)]);
                oct_tree(c, (0, 0));
            });
            assert_eq!(
                read_list(&mut c, LIST),
                [dob(0), dob(1 + off / 4)],
                "visit {v}"
            );
        }
    }

    /// Nothing overlaps (or there are no boxes): nothing is asked.
    #[test]
    fn collect_octree_node_pruned() {
        for boxes in [vec![FAR, FAR], vec![]] {
            let mut c = run_octree(&|c, seed| {
                oct_begin(c, seed, 16, [0, 0, 0], &boxes);
                oct_tree(c, (0, 0));
            });
            assert!(read_list(&mut c, LIST).is_empty());
            assert!(queries(&mut c).is_empty());
        }
    }

    /// Below level 14 the cell is a leaf: the node's whole subtree goes to the node collector,
    /// in slot order (not the visiting order of the octree).
    #[test]
    fn collect_octree_node_leaf_takes_the_subtree() {
        let mut c = run_octree(&|c, seed| {
            oct_begin(c, seed, 13, [0, 0, 0], &[HUGE]);
            put_node(c, dn(0), &[(2, dn(1)), (5, dn(3))], dob(0));
            put_obj(c, dob(0), 0, 1, (0, 0));
            put_node(c, dn(1), &[(0, dn(2))], dob(1));
            put_obj(c, dob(1), 0, 1, (0, 0));
            put_node(c, dn(2), &[], dob(2));
            put_obj(c, dob(2), 0, 1, (0, 0));
            put_node(c, dn(3), &[], dob(3));
            put_obj(c, dob(3), 0, 1, (0, 0));
        });
        assert_eq!(read_list(&mut c, LIST), [dob(0), dob(1), dob(2), dob(3)]);
    }

    /// The children's key comes from the caller's key words as the root's collector left them:
    /// the root's query moves the key to x = 1, and the boxes only the cells of that key hit.
    #[test]
    fn collect_octree_node_rereads_the_key() {
        let f = |v: f32| FpuF32::from_f32(v).0;
        let b: Bx = ([f(19000.0), 0, 0], [f(19500.0), f(16384.0), f(16384.0)]);
        let mut c = run_octree(&|c, seed| {
            oct_begin(c, seed, 14, [0, 0, 0], &[b]);
            oct_tree(c, (KEY + KEY_XYZ[0], 1));
        });
        // The children with x' = 2 (no x step): visits 0, 3, 4, 7.
        assert_eq!(read_list(&mut c, LIST), in_visit_order(&[0, 2, 3, 1]));
        // The root's query moves the level to 11: no descent.
        let mut c = run_octree(&|c, seed| {
            oct_begin(c, seed, 16, [0, 0, 0], &[HUGE]);
            oct_tree(c, (KEY + KEY_LEVEL, 11));
        });
        assert_eq!(read_list(&mut c, LIST), [dob(0)]);
    }

    /// The scan is read again for every cell: the list pointer, the box count, the box array.
    #[test]
    fn collect_octree_node_rereads_the_scan() {
        let mut c = run_octree(&|c, seed| {
            oct_begin(c, seed, 14, [0, 0, 0], &[HUGE]);
            oct_tree(c, (SCAN + SCAN_F0, LIST2));
        });
        assert_eq!(read_list(&mut c, LIST), [dob(0)]);
        assert_eq!(
            read_list(&mut c, LIST2),
            in_visit_order(&[0, 1, 2, 3, 4, 5, 6, 7])[1..].to_vec()
        );
        for rewrite in [(SCAN + SCAN_COUNT, 0), (SCAN + SCAN_BOXES, BOXES2)] {
            let mut c = run_octree(&|c, seed| {
                oct_begin(c, seed, 14, [0, 0, 0], &[HUGE]);
                oct_tree(c, rewrite);
            });
            assert_eq!(read_list(&mut c, LIST), [dob(0)], "{rewrite:x?}");
        }
    }

    /// One node under two children is visited under both keys.
    #[test]
    fn collect_octree_node_shared_node() {
        let mut c = run_octree(&|c, seed| {
            oct_begin(c, seed, 14, [0, 0, 0], &[HUGE]);
            put_node(c, dn(0), &[(0, dn(1)), (1, dn(1))], dob(0));
            put_obj(c, dob(0), 0, 1, (0, 0));
            put_node(c, dn(1), &[], dob(1));
            put_obj(c, dob(1), 0, 1, (0, 0));
        });
        assert_eq!(read_list(&mut c, LIST), [dob(0), dob(1), dob(1)]);
    }

    /// An octree 100000 cells deep (every level a chain node, then a leaf), far more than the
    /// host stack could recurse: every node is collected once, in order.
    #[test]
    fn collect_octree_node_deep_tree() {
        let mut c = crate::difftest::fresh();
        let nodes = DEEP_N + 2;
        let gp = oct_begin(&mut c, 0, 14 + DEEP_N as i32, [0, 0, 0], &[HUGE]);
        deep_chain(&mut c, nodes);
        c.bus.write32(SCAN + SCAN_F0, DEEP_LIST);
        let (man, grow) = (gp + SCRIPT_MAN_AT, gp - GROW_AT);
        focus_man_collect_octree_node(&mut c, man, grow, SCAN, DEEP, KEY).unwrap();
        deep_list(&mut c, nodes);
    }

    /// A cell that is its own child halts before the repeat is visited (one query, one entry),
    /// at any level: a cell that never reaches the leaves, and one that would soon.
    #[test]
    fn collect_octree_node_cycle_halts() {
        for level in [i32::MAX, 20] {
            let mut c = crate::difftest::fresh();
            let gp = oct_begin(&mut c, 0, level, [0, 0, 0], &[HUGE]);
            put_node(&mut c, dn(0), &[(0, dn(0))], dob(0));
            put_obj(&mut c, dob(0), 0, 1, (0, 0));
            let (man, grow) = (gp + SCRIPT_MAN_AT, gp - GROW_AT);
            let r = focus_man_collect_octree_node(&mut c, man, grow, SCAN, dn(0), KEY);
            assert!(r.is_err());
            assert_eq!(c.bus.read32(HALTED), COLLECT_OCTREE_NODE);
            assert_eq!(queries(&mut c).len(), 1, "{level}");
            assert_eq!(read_list(&mut c, LIST), [dob(0)], "{level}");
            let msg = halt_msg();
            let n = dn(0);
            for want in [
                repeat_msg(n, 0, 1),
                format!("scan {SCAN:#x} (list {LIST:#x}, boxes {BOXES:#x}, count 1)"),
                format!("root {n:#x} with key {KEY:#x} = ({level}, [0, 0, 0])"),
                format!("cell ({}, [0, 0, 0])", level - 1),
                format!("active path of 1 nodes [{n:#x}]"),
            ] {
                assert!(msg.contains(&want), "{want} not in {msg}");
            }
        }
    }

    // --- The native API: the same walks over the caller's own list, boxes and key. -----------

    fn nbox(b: Bx) -> NativeFocusBox {
        NativeFocusBox {
            min: [b.0[0], b.0[1], b.0[2], 0],
            max: [b.1[0], b.1[1], b.1[2], 0],
        }
    }

    /// Shared subtrees, an unscripted object, an answer through the high word only, and a query
    /// that rewrites a later child slot of the root (slot 6: `dn(2)` becomes `dn(3)`).
    fn mutating_nodes(c: &mut Cpu) -> u32 {
        let (_, gp) = begin(c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        put_node(c, dn(0), &[(0, dn(1)), (3, dn(1)), (6, dn(2))], dob(0));
        put_obj(c, dob(0), dob(1), 1, (0, 0));
        put_obj(c, dob(1), 0, 0, (0, 0));
        put_node(c, dn(1), &[(5, dn(2))], dob(2));
        put_obj(c, dob(2), 0, 1 << 32, (dn(0) + 4 * 6, dn(3)));
        put_node(c, dn(2), &[], dob(3));
        put_obj(c, dob(3), 0, 0x8000_0000, (0, 0));
        put_node(c, dn(3), &[], dob(4));
        put_obj(c, dob(4), 0, 1, (0, 0));
        gp
    }

    /// The node walk into the guest list and into a native vector (that already holds one
    /// entry): the same entries and the same queries.
    fn nodes_native_vs_list(recurse: bool) -> Vec<u32> {
        let mut g = crate::difftest::fresh();
        let gp = mutating_nodes(&mut g);
        g.bus.write32(LIST, 0);
        focus_man_collect_node_objects(&mut g, script_man_slot(gp), LIST, dn(0), recurse).unwrap();
        let mut n = crate::difftest::fresh();
        let gp = mutating_nodes(&mut n);
        let mut out = vec![0xaaaa];
        collect_node_objects_native(&mut n, script_man_slot(gp), &mut out, dn(0), recurse).unwrap();
        assert_eq!(out.remove(0), 0xaaaa);
        assert_eq!(out, read_list(&mut g, LIST));
        assert_eq!(queries(&mut n), queries(&mut g));
        out
    }

    #[test]
    fn collect_node_objects_native_matches_the_list() {
        let all = nodes_native_vs_list(true);
        assert_eq!(all, [dob(0), dob(2), dob(3), dob(2), dob(3), dob(4)]);
        assert_eq!(nodes_native_vs_list(false), [dob(0)]);
    }

    #[test]
    fn collect_node_objects_native_deep_tree() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        deep_chain(&mut c, DEEP_N);
        let mut out = Vec::new();
        collect_node_objects_native(&mut c, script_man_slot(gp), &mut out, DEEP, true).unwrap();
        let want: Vec<u32> = (0..DEEP_N).map(|i| DEEP_OBJS + 0x20 * i).collect();
        assert_eq!(out, want);
    }

    #[test]
    fn collect_node_objects_native_cycle_halts() {
        let mut c = crate::difftest::fresh();
        let (_, gp) = begin(&mut c, 0, 0x101a28, COLLECT_NODE_OBJECTS);
        put_node(&mut c, dn(0), &[(0, dn(0))], dob(0));
        put_obj(&mut c, dob(0), 0, 1, (0, 0));
        let mut out = Vec::new();
        let r = collect_node_objects_native(&mut c, script_man_slot(gp), &mut out, dn(0), true);
        assert!(r.is_err());
        assert_eq!(out, [dob(0)]);
        let msg = halt_msg();
        for want in [repeat_msg(dn(0), 0, 1), "native list holds 1".to_string()] {
            assert!(msg.contains(&want), "{want} not in {msg}");
        }
    }

    /// The octree walk over the guest scan and key words and over native boxes, key and list:
    /// the same entries and the same queries.
    fn octree_native_vs_list(
        level: i32,
        key: [i32; 3],
        boxes: &[Bx],
        tree: &dyn Fn(&mut Cpu),
    ) -> Vec<u32> {
        let mut g = crate::difftest::fresh();
        oct_begin(&mut g, 0, level, key, boxes);
        tree(&mut g);
        a_collect_octree_node(&mut g);
        let mut n = crate::difftest::fresh();
        let gp = oct_begin(&mut n, 0, level, key, boxes);
        tree(&mut n);
        let boxes: Vec<NativeFocusBox> = boxes.iter().map(|&b| nbox(b)).collect();
        let key = NativeFocusKey { level, xyz: key };
        let mut out = Vec::new();
        let (man, grow) = (script_man_slot(gp), grow_slot(gp));
        collect_octree_node_native(&mut n, man, grow, &boxes, &mut out, dn(0), key).unwrap();
        assert_eq!(out, read_list(&mut g, LIST));
        assert_eq!(queries(&mut n), queries(&mut g));
        out
    }

    #[test]
    fn collect_octree_node_native_matches_the_list() {
        // Child order, the second box found and the others skipped.
        let tree = |c: &mut Cpu| oct_tree(c, (0, 0));
        let all = octree_native_vs_list(14, [0, 0, 0], &[FAR, HUGE, FAR], &tree);
        assert_eq!(all, in_visit_order(&[0, 1, 2, 3, 4, 5, 6, 7]));
        // A box of one point at each child's cell centre selects that child (the key steps).
        let key = [1, -2, 3];
        for (v, &(off, d)) in CHILD.iter().enumerate() {
            let k = [0, 1, 2].map(|a| 2 * key[a] + d[a]);
            let p = k.map(|n| ((FpuF32::from_i32(n) + FpuF32(0x3f00_0000)) * edge(13)).0);
            let one = octree_native_vs_list(14, key, &[(p, p)], &tree);
            assert_eq!(one, [dob(0), dob(1 + off / 4)], "visit {v}");
        }
        // Nothing overlaps, or there are no boxes.
        for boxes in [vec![FAR, FAR], vec![]] {
            assert!(octree_native_vs_list(16, [0, 0, 0], &boxes, &tree).is_empty());
        }
        // A leaf takes the node's whole subtree in slot order (a shared one twice); a query
        // that rewrites a node's child slot is seen by the native walk as well, it is live RAM.
        let leaf = |c: &mut Cpu| {
            put_node(c, dn(0), &[(2, dn(1)), (5, dn(3)), (6, dn(1))], dob(0));
            put_obj(c, dob(0), 0, 1, (0, 0));
            put_node(c, dn(1), &[(0, dn(2))], dob(1));
            put_obj(c, dob(1), 0, 1, (0, 0));
            put_node(c, dn(2), &[], dob(2));
            put_obj(c, dob(2), 0, 1, (0, 0));
            put_node(c, dn(3), &[], dob(3));
            put_obj(c, dob(3), 0, 1, (0, 0));
        };
        let l = octree_native_vs_list(13, [0, 0, 0], &[HUGE], &leaf);
        assert_eq!(l, [dob(0), dob(1), dob(2), dob(3), dob(1), dob(2)]);
        let lazy = |c: &mut Cpu| oct_tree(c, (dn(0) + 4 * 7, 0));
        let o = octree_native_vs_list(14, [0, 0, 0], &[HUGE], &lazy);
        assert_eq!(o, in_visit_order(&[0, 1, 2, 3, 4, 5, 6]));
    }

    /// What differs on purpose: the scan, its list and the key are the caller's values, so a
    /// query that rewrites the guest key level or the guest scan count does not touch them.
    #[test]
    fn collect_octree_node_native_ignores_guest_scan_and_key_words() {
        let every = in_visit_order(&[0, 1, 2, 3, 4, 5, 6, 7]);
        for (rewrite, level, guest) in [
            ((KEY + KEY_LEVEL, 11), 16, vec![dob(0)]),
            ((SCAN + SCAN_COUNT, 0), 14, vec![dob(0)]),
        ] {
            let tree = |c: &mut Cpu| oct_tree(c, rewrite);
            let mut g = crate::difftest::fresh();
            oct_begin(&mut g, 0, level, [0, 0, 0], &[HUGE]);
            tree(&mut g);
            a_collect_octree_node(&mut g);
            assert_eq!(read_list(&mut g, LIST), guest, "{rewrite:x?}");
            let mut n = crate::difftest::fresh();
            let gp = oct_begin(&mut n, 0, level, [0, 0, 0], &[HUGE]);
            tree(&mut n);
            let key = NativeFocusKey {
                level,
                xyz: [0, 0, 0],
            };
            let mut out = Vec::new();
            let (man, grow) = (script_man_slot(gp), grow_slot(gp));
            collect_octree_node_native(&mut n, man, grow, &[nbox(HUGE)], &mut out, dn(0), key)
                .unwrap();
            assert_eq!(out, every, "{rewrite:x?}");
        }
    }

    #[test]
    fn collect_octree_node_native_cycle_halts() {
        let mut c = crate::difftest::fresh();
        let gp = oct_begin(&mut c, 0, 20, [0, 0, 0], &[HUGE]);
        put_node(&mut c, dn(0), &[(0, dn(0))], dob(0));
        put_obj(&mut c, dob(0), 0, 1, (0, 0));
        let key = NativeFocusKey {
            level: 20,
            xyz: [0, 0, 0],
        };
        let mut out = Vec::new();
        let (man, grow) = (script_man_slot(gp), grow_slot(gp));
        let r = collect_octree_node_native(&mut c, man, grow, &[nbox(HUGE)], &mut out, dn(0), key);
        assert!(r.is_err());
        assert_eq!(out, [dob(0)]);
        let msg = halt_msg();
        for want in [
            repeat_msg(dn(0), 0, 1),
            "native scan (1 boxes, list holds 1)".to_string(),
            "key (native) (20, [0, 0, 0])".to_string(),
        ] {
            assert!(msg.contains(&want), "{want} not in {msg}");
        }
    }
}
