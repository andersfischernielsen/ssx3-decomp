//! `worldview_4` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldview-4`): the DMA chain patchers, the chunk resolver's collision-model
//! record walk, the mesh DMA relocators, the section load/unload requests, the chunk resolver
//! constructor and the box-validity walk.
//!
//! The resolver, chunk, mesh, part, instance, section streamer and section/node/hull tables
//! stay in guest RAM at the original layouts, reached through the named offsets below. Calls
//! into code that is still register-level go through `call_full`/`gcall` by address; whole
//! 64-bit lanes the old bodies leave live are forwarded (`v19`'s base, the mesh relocators'
//! `this`/`mesh`, `AreBoxHullsResident`'s `this`/`box`, and the resolver constructor's
//! incoming `self`).
//! Floats: the only float values here are bit patterns copied verbatim (the section request's
//! priority word and the constructor's 1000.0 / 0.5 entry fields); they are stored as raw
//! words, so no PS2 float arithmetic is involved.
//!
//! Not reproduced on purpose: cycle charges, event back-edge delivery in loops, guest stack
//! frames and saved registers (except the one-word `ok` scratch `AreBoxHullsResident` lends to
//! `StreamerCheckNodeBox`), stale argument registers a callee does not read, and the jump
//! table reads of the section load/unload requests (the native bodies `match` the states).
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SPHERE_TREE_INIT: u32 = 0x0032_c540;
const RESOLVE_RECORDS: u32 = 0x0032_7da8;
const RELOCATE_MESH_DMA_PARTS: u32 = 0x003a_bf50;
const RELOCATE_MESH_DMA_PART: u32 = 0x003a_bfc0;
const PATCH_DMA_CHAIN: u32 = 0x003a_c048;
const IS_HULL_RESIDENT: u32 = 0x003a_8618;
const CHECK_NODE_BOX: u32 = 0x003a_9bb8;
const EA_MEM_SET: u32 = 0x003e_6448;

// --- DMA chain layouts and constants. ---------------------------------------------------------

const CHUNK_RELOC: u32 = 0x24;
const INSTANCE_RELOC: u32 = 0x98;
const OBJ_FLAGS: u32 = 0x00;
const OBJ_CHAIN_OFFSET: u32 = 0x04;
const DMA_TAG_STRIDE: u32 = 0x10;
const DMA_TAG_REF: u32 = 3;
const DMA_TAG_END: u32 = 6;
const DMA_ADDR_FLAG: u32 = 0x8000_0000;
const DMA_ADDR_MASK: u32 = 0x7fff_ffff;
const DMA_OBJ_SPLIT: u32 = 0x0006_0000;

/// VIF return/MSCAL words (`0x1400_0000 | addr >> 3`): first batch and later batches.
const DMA_MSCAL_FIRST: u32 = 0x1400_044e;
const DMA_MSCAL_LATER: u32 = 0x1400_0459;
/// CALL tags written into the chain (`0x005094xx << 32 | 0x30000001`).
const DMA_CALL_509400: u64 = 0x0050_9400_3000_0001;
const DMA_CALL_509410: u64 = 0x0050_9410_3000_0001;
const DMA_CALL_509420: u64 = 0x0050_9420_3000_0001;
const DMA_END_TAG: u64 = 0x6000_0000;

// --- Chunk / resolver layouts. -----------------------------------------------------------------

const CHUNK_KIND: u32 = 0x00;
const CHUNK_COUNT: u32 = 0x02;
const CHUNK_OFF4: u32 = 0x04;
const CHUNK_OFF8: u32 = 0x08;
const CHUNK_OFFC: u32 = 0x0c;
const CHUNK_MESH_RELOC: u32 = 0x24;
const CHUNK_MESH_PART_COUNT: u32 = 0x04;
const CHUNK_MESH_PART_TABLE: u32 = 0x08;
const CHUNK_PART_CHAIN_COUNT: u32 = 0x1c;
const CHUNK_PART_CHAIN_LIST: u32 = 0x20;
const CHUNK_RECORD_STRIDE: u32 = 0x140;
const RELOC_HEADER_BASE: u32 = 0x00;
const RELOC_HEADER_COUNT: u32 = 0x04;
const RELOC_RECORD_SIZE: u32 = 0x10;
const RELOC_RECORD_F4: u32 = 0x04;
const RELOC_RECORD_F8: u32 = 0x08;
const RELOC_RECORD_FC: u32 = 0x0c;
const RELOC_RECORD_F10: u32 = 0x10;

const RESOLVER_VTABLE: u32 = 0x08;
const RESOLVER_STATE: u32 = 0x04;
const RESOLVER_STATE_LAST: u32 = 0x08;
const RESOLVER_STATE_FC: u32 = 0x0c;
const RESOLVER_STATE_BASE: u32 = 0x0050_8f50;
const RESOLVER_STATE_SIZE: u32 = 0x130;
const RESOLVER_ENTRIES: u32 = 0x10;
const RESOLVER_ENTRY_STRIDE: u32 = 0x0c;
const RESOLVER_ENTRY_COUNT: u32 = 24;
const RESOLVER_VTABLE_CHUNK: u32 = 0x0049_5150;
const GP_RESOLVER_STATE_INIT: u32 = 0x2978;

// --- Section streamer / section tree layouts. --------------------------------------------------

const STREAMER_CACHE: u32 = 0x00;
const STREAMER_INFO: u32 = 0x04;
const STREAMER_SECTIONS: u32 = 0x08;
const STREAMER_HULLS: u32 = 0x10;
const STREAMER_ENTRIES: u32 = 0x14;
const INFO_SECTION_COUNT: u32 = 0x08;
const SECTION_ID: u32 = 0x18;
const SECTION_TREE: u32 = 0x1c;
const SECTION_STRIDE: u32 = 0x58;
const SECTION_STATE_STRIDE: u32 = 0x08;
const SECTION_ENTRY_STATE: u32 = 0x00;
const SECTION_ENTRY_PRIORITY: u32 = 0x04;
const HULL_STRIDE: u32 = 0x44;
const STATE_ACTIVE: u64 = 6;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The DMA tag id (bits 28..30 of the low word).
#[inline]
fn dma_tag_id(tag: u64) -> u32 {
    ((tag as u32) >> 28) & 7
}

/// Store the VIF return word in the last quadword of a referenced packet.
#[inline]
fn store_dma_ret(c: &mut Cpu, last: u32, first_block: bool) {
    let v = if first_block {
        DMA_MSCAL_FIRST
    } else {
        DMA_MSCAL_LATER
    };
    c.sw(last.wrapping_add(8), v as u64);
}

/// Relocate one REF-style tag at `*tag_ptr`: add the base word at `base_at` to its address,
/// advance `*tag_ptr` by `0x10`, and return the last quadword address of the referenced packet.
fn reloc_data(c: &mut Cpu, tag_ptr: &mut u32, base_at: u32) -> u32 {
    let tag_at = *tag_ptr;
    let addr = c.lw(tag_at.wrapping_add(4));
    let base = c.lw(base_at) as u32;
    let tag = c.ld(tag_at);
    let relocated = sx(base.wrapping_add(addr as u32)) as u32;
    c.sw(tag_at.wrapping_add(4), relocated as u64);
    let count = (tag as u32) & 0xffff;
    *tag_ptr = sx(tag_at.wrapping_add(DMA_TAG_STRIDE)) as u32;
    let read_back = c.lw(tag_at.wrapping_add(4)) as u32;
    sx(read_back.wrapping_add(count.wrapping_sub(1).wrapping_shl(4))) as u32
}

/// The flagged continuation of `PatchInstanceDmaChain`: either rewrite the next pair as a
/// CNT/REF/END sequence or relocate the three following chunk/instance/chunk references.
fn patch_instance_flagged(
    c: &mut Cpu,
    ptr: u32,
    chunk_base: u32,
    inst_base: u32,
    first_block: bool,
) -> u32 {
    let next = c.ld(ptr.wrapping_add(0x10));
    let next_id = dma_tag_id(next);
    let inner_ptr = sx(ptr.wrapping_add(0x10)) as u32;
    if next_id == DMA_TAG_END {
        let tag = c.ld(ptr);
        let count = (tag as u32) & 0xffff;
        let base = c.lw(chunk_base) as u32;
        let addr = c.lw(ptr.wrapping_add(4)) as u32;
        let relocated = sx(base.wrapping_add(addr)) as u32;
        let last = sx(relocated.wrapping_add(count.wrapping_sub(1).wrapping_shl(4))) as u32;
        store_dma_ret(c, last, first_block);
        let ref_tag = ((relocated as u64) << 32) | 0x3000_0000 | count as u64;
        c.sd(ptr.wrapping_add(0x20), DMA_END_TAG);
        c.sd(ptr.wrapping_add(0x10), ref_tag);
        c.sd(ptr, DMA_CALL_509400);
        c.sd(ptr.wrapping_add(0x8), 0);
        c.sd(ptr.wrapping_add(0x18), 0);
        c.sd(ptr.wrapping_add(0x28), 0);
        return sx(ptr.wrapping_add(0x20)) as u32;
    }
    let addr_word = c.lw(ptr.wrapping_add(4));
    let marked = addr_word & (DMA_ADDR_FLAG as u64) != 0;
    let cleared = addr_word & (DMA_ADDR_MASK as u64);
    let mut word = addr_word;
    if marked {
        c.sw(ptr.wrapping_add(4), cleared);
        word = c.lw(ptr.wrapping_add(4));
    }
    let base = c.lw(chunk_base) as u32;
    c.sw(
        ptr.wrapping_add(4),
        sx(base.wrapping_add(word as u32)) as u64,
    );
    let mut p = inner_ptr;
    let last1 = reloc_data(c, &mut p, inst_base);
    c.sw(last1.wrapping_add(8), DMA_MSCAL_LATER as u64);
    let last2 = reloc_data(c, &mut p, chunk_base);
    let ret2 = if first_block {
        DMA_MSCAL_FIRST
    } else {
        DMA_MSCAL_LATER
    };
    c.sw(last2.wrapping_add(8), ret2 as u64);
    let last3 = reloc_data(c, &mut p, chunk_base);
    c.sw(last3.wrapping_add(8), DMA_MSCAL_LATER as u64);
    p
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return and
/// left lowered when `f` unwinds.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- 1. cPS2ChunkResolve_PatchDmaChain (0x3ac048). ---------------------------------------------

/// `int cPS2ChunkResolve::PatchDmaChain(obj, mesh)` (0x3ac048): walk a loaded model's DMA
/// chain (`lw(obj+4) + lw(mesh+0x24)`), relocate each REF/data pair by `mesh+0x24`, chain the
/// last data quadword to the microprogram call, and once the chain is split (object flags
/// `0x60000` or a REF address with bit 31) insert the extra call/end tags. Stops at an end tag
/// (id 6); returns 1.
pub fn cps2_chunk_resolve_patch_dma_chain(c: &mut Cpu, obj: u32, mesh: u32) -> u32 {
    let flags = c.lw(obj.wrapping_add(OBJ_FLAGS)) as u32;
    let mut split = flags & DMA_OBJ_SPLIT != 0;
    let mut first_batch = true;
    let mesh_reloc = mesh.wrapping_add(CHUNK_MESH_RELOC);
    let offset = c.lw(obj.wrapping_add(OBJ_CHAIN_OFFSET)) as u32;
    let base = c.lw(mesh_reloc) as u32;
    let mut chain = sx(offset.wrapping_add(base)) as u32;
    let mut tag = c.ld(chain);
    let mut done = false;
    while !done {
        let id = dma_tag_id(tag);
        if id == DMA_TAG_REF {
            let addr = c.lw(chain.wrapping_add(4));
            if addr & (DMA_ADDR_FLAG as u64) != 0 {
                split = true;
                c.sw(chain.wrapping_add(4), addr & (DMA_ADDR_MASK as u64));
            }
            let addr = c.lw(chain.wrapping_add(4)) as u32;
            let base = c.lw(mesh_reloc) as u32;
            c.sw(chain.wrapping_add(4), sx(base.wrapping_add(addr)) as u64);
            chain = sx(chain.wrapping_add(DMA_TAG_STRIDE)) as u32;
            let last = reloc_data(c, &mut chain, mesh_reloc);
            if first_batch {
                c.sw(last.wrapping_add(8), DMA_MSCAL_FIRST as u64);
            } else {
                c.sw(last.wrapping_add(8), DMA_MSCAL_LATER as u64);
            }
            if !split {
                first_batch = false;
            } else {
                let next_tag = c.ld(chain.wrapping_add(0x10));
                let next_id = dma_tag_id(next_tag);
                let next_ptr = sx(chain.wrapping_add(0x10)) as u32;
                if next_id == DMA_TAG_END {
                    let call_b = if first_batch {
                        DMA_CALL_509410
                    } else {
                        DMA_CALL_509420
                    };
                    c.sd(chain, DMA_CALL_509400);
                    c.sd(chain.wrapping_add(0x8), 0);
                    c.sd(chain.wrapping_add(0x10), call_b);
                    c.sd(chain.wrapping_add(0x18), 0);
                    c.sd(chain.wrapping_add(0x20), DMA_END_TAG);
                    c.sd(chain.wrapping_add(0x28), 0);
                } else {
                    let addr2 = c.lw(chain.wrapping_add(4));
                    let marked2 = addr2 & (DMA_ADDR_FLAG as u64) != 0;
                    let mut word2 = addr2;
                    if marked2 {
                        split = true;
                        c.sw(chain.wrapping_add(4), addr2 & (DMA_ADDR_MASK as u64));
                        word2 = c.lw(chain.wrapping_add(4));
                    }
                    let base2 = c.lw(mesh_reloc) as u32;
                    c.sw(
                        chain.wrapping_add(4),
                        sx(base2.wrapping_add(word2 as u32)) as u64,
                    );
                    chain = next_ptr;
                    let last2 = reloc_data(c, &mut chain, mesh_reloc);
                    c.sw(last2.wrapping_add(8), DMA_MSCAL_LATER as u64);
                    let call_first = if first_batch {
                        DMA_CALL_509410
                    } else {
                        DMA_CALL_509420
                    };
                    c.sd(chain, call_first);
                    c.sd(chain.wrapping_add(8), 0);
                    c.sd(chain.wrapping_add(0x10), DMA_CALL_509420);
                    c.sd(chain.wrapping_add(0x18), 0);
                }
                chain = sx(chain.wrapping_add(0x20)) as u32;
                first_batch = false;
            }
        } else if id == DMA_TAG_END {
            chain = sx(chain.wrapping_add(DMA_TAG_STRIDE)) as u32;
            done = true;
        }
        if done {
            break;
        }
        tag = c.ld(chain);
    }
    1
}

// --- 2. cPS2ChunkResolve_PatchInstanceDmaChain (0x3ac508). -------------------------------------

/// `void* cPS2ChunkResolve::PatchInstanceDmaChain(instance, chunk, tag)` (0x3ac508): walk a
/// DMA chain up to its END tag, relocating each REF/data pair (the REF address by `chunk+0x24`,
/// the data address by `instance+0x98`), marking the last quadword of each packet with a VIF
/// return word, and rewriting flagged pairs before an END or as three further references.
pub fn c_ps2_chunk_resolve_patch_instance_dma_chain(
    c: &mut Cpu,
    instance: u32,
    chunk: u32,
    mut tag_ptr: u32,
) -> u32 {
    let chunk_base = chunk.wrapping_add(CHUNK_RELOC);
    let inst_base = instance.wrapping_add(INSTANCE_RELOC);
    let mut tag = c.ld(tag_ptr);
    let mut first_block = true;
    loop {
        let id = dma_tag_id(tag);
        if id == DMA_TAG_REF {
            let mut flagged = false;
            let addr = c.lw(tag_ptr.wrapping_add(4));
            if addr & (DMA_ADDR_FLAG as u64) != 0 {
                c.sw(tag_ptr.wrapping_add(4), addr & (DMA_ADDR_MASK as u64));
                flagged = true;
            }
            let addr = c.lw(tag_ptr.wrapping_add(4)) as u32;
            let base = c.lw(chunk_base) as u32;
            c.sw(tag_ptr.wrapping_add(4), sx(base.wrapping_add(addr)) as u64);
            tag_ptr = sx(tag_ptr.wrapping_add(DMA_TAG_STRIDE)) as u32;
            let last = reloc_data(c, &mut tag_ptr, inst_base);
            store_dma_ret(c, last, first_block);
            if flagged {
                tag_ptr = patch_instance_flagged(c, tag_ptr, chunk_base, inst_base, first_block);
            }
            first_block = false;
        } else if id == DMA_TAG_END {
            tag_ptr = sx(tag_ptr.wrapping_add(DMA_TAG_STRIDE)) as u32;
            break;
        }
        tag = c.ld(tag_ptr);
    }
    tag_ptr
}

// --- 3. cPS2ChunkResolve_v19 (0x3aaa08). -------------------------------------------------------

/// `int cPS2ChunkResolve_v19(base, chunk)` (0x3aaa08): resolve a chunk's internal offsets into
/// pointers (`+4/+8/+0xc`, sentinel -1 cleared), then walk chunk type 3 (a table of 0x140-byte
/// records at `+8`, count `+2`: initialise each record through `0x32c540`, then resolve the
/// data at `+4` through `0x327da8`) or type 1 (variable-size records with four rebased
/// offsets); returns 1.
pub fn c_ps2_chunk_resolve_v19(c: &mut Cpu, base: u64, chunk: u32) -> R<u32> {
    let v = c.lw(chunk.wrapping_add(CHUNK_OFF4));
    if v != u64::MAX {
        let abs = sx(chunk.wrapping_add(v as u32)) as u32;
        c.sw(chunk.wrapping_add(CHUNK_OFF4), abs as u64);
    } else {
        c.sw(chunk.wrapping_add(CHUNK_OFF4), 0);
    }
    for off in [CHUNK_OFF8, CHUNK_OFFC] {
        let v = c.lw(chunk.wrapping_add(off));
        let fixed = v != u64::MAX;
        let abs = sx(chunk.wrapping_add(v as u32)) as u32;
        if fixed {
            c.sw(chunk.wrapping_add(off), abs as u64);
        } else {
            c.sw(chunk.wrapping_add(off), 0);
        }
    }
    let kind = c.lhu(chunk.wrapping_add(CHUNK_KIND)) as u32;
    if kind == 3 {
        let hdr = c.lw(chunk.wrapping_add(CHUNK_OFF8)) as u32;
        c.sw(hdr.wrapping_add(RELOC_HEADER_COUNT), 0);
        c.sw(hdr.wrapping_add(RELOC_HEADER_BASE), 0);
        let count = c.lhu(chunk.wrapping_add(CHUNK_COUNT));
        c.sw(hdr.wrapping_add(RELOC_HEADER_COUNT), count);
        let b = c.lw(chunk.wrapping_add(CHUNK_OFFC)) as u32;
        c.sw(hdr.wrapping_add(RELOC_HEADER_BASE), b as u64);
        if count != 0 {
            let mut index: u64 = 0;
            let mut off: u32 = 0;
            loop {
                let a0 = sx((c.lw(hdr) as u32).wrapping_add(off));
                index = sx((index as u32).wrapping_add(1)) as u64;
                let _ = gcall(c, SPHERE_TREE_INIT, [a0 as u32])?;
                let cnt = c.lw(hdr.wrapping_add(RELOC_HEADER_COUNT)) as i64;
                let again = (index as i64) < cnt;
                off = sx(off.wrapping_add(CHUNK_RECORD_STRIDE)) as u32;
                if !again {
                    break;
                }
            }
        }
        let cnt = c.lw(hdr.wrapping_add(RELOC_HEADER_COUNT)) as i64;
        let mut data = c.lw(chunk.wrapping_add(CHUNK_OFF4)) as u32;
        if cnt > 0 {
            let mut index: u64 = 0;
            let mut off: u32 = 0;
            loop {
                let a0 = sx((c.lw(hdr) as u32).wrapping_add(off));
                let a1 = sx(data) as u64;
                index = sx((index as u32).wrapping_add(1)) as u64;
                let v0 = call_full(c, RESOLVE_RECORDS, [a0, a1, base, 0, 0, 0, 0, 0])?;
                off = sx(off.wrapping_add(CHUNK_RECORD_STRIDE)) as u32;
                let cnt = c.lw(hdr.wrapping_add(RELOC_HEADER_COUNT)) as i64;
                let again = (index as i64) < cnt;
                data = sx(data.wrapping_add(v0 as u32)) as u32;
                if !again {
                    break;
                }
            }
        }
    } else if kind == 1 {
        let hdr = c.lw(chunk.wrapping_add(CHUNK_OFF8)) as u32;
        let mut index: u64 = 0;
        c.sw(hdr.wrapping_add(RELOC_HEADER_COUNT), 0);
        c.sw(hdr.wrapping_add(RELOC_HEADER_BASE), 0);
        let count = c.lhu(chunk.wrapping_add(CHUNK_COUNT));
        c.sw(hdr.wrapping_add(RELOC_HEADER_COUNT), count);
        let b = c.lw(chunk.wrapping_add(CHUNK_OFFC)) as u32;
        c.sw(hdr.wrapping_add(RELOC_HEADER_BASE), b as u64);
        let data = c.lw(chunk.wrapping_add(CHUNK_OFF4)) as u32;
        if count != 0 {
            let mut rec = data;
            loop {
                let base_word = c.lw(hdr.wrapping_add(RELOC_HEADER_BASE)) as u32;
                let off_words = (index as u32).wrapping_shl(2);
                index = sx((index as u32).wrapping_add(1)) as u64;
                let slot = sx(base_word.wrapping_add(off_words)) as u32;
                c.sw(slot, rec as u64);
                let f4 = c.lw(rec.wrapping_add(RELOC_RECORD_F4)) as u32;
                let f8 = c.lw(rec.wrapping_add(RELOC_RECORD_F8)) as u32;
                let fc = c.lw(rec.wrapping_add(RELOC_RECORD_FC)) as u32;
                let new4 = sx(rec.wrapping_add(f4)) as u32;
                let f10 = c.lw(rec.wrapping_add(RELOC_RECORD_F10)) as u32;
                let new8 = sx(rec.wrapping_add(f8)) as u32;
                let newc = sx(rec.wrapping_add(fc)) as u32;
                c.sw(rec.wrapping_add(RELOC_RECORD_F8), new8 as u64);
                let new10 = sx(rec.wrapping_add(f10)) as u32;
                c.sw(rec.wrapping_add(RELOC_RECORD_F4), new4 as u64);
                c.sw(rec.wrapping_add(RELOC_RECORD_FC), newc as u64);
                c.sw(rec.wrapping_add(RELOC_RECORD_F10), new10 as u64);
                let rec_kind = c.lhu(rec) as u32;
                let cnt_now = c.lw(hdr.wrapping_add(RELOC_HEADER_COUNT)) as i64;
                let next_off = sx(rec_kind.wrapping_shl(4)) as u32;
                let again = (index as i64) < cnt_now;
                rec = sx(new10.wrapping_add(next_off)) as u32;
                if !again {
                    break;
                }
            }
        }
    }
    Ok(1)
}

// --- 4. cPS2ChunkResolve_RelocateMeshDma (0x3abf20). -------------------------------------------

/// `int cPS2ChunkResolve::RelocateMeshDma(this, mesh)` (0x3abf20): make the mesh's `+0x24`
/// relocation field absolute (add the mesh address), relocate its parts and return 1.
pub fn c_ps2_chunk_resolve_relocate_mesh_dma(c: &mut Cpu, this: u64, mesh: u64) -> R<u32> {
    let m = mesh as u32;
    let reloc = c.lw(m.wrapping_add(CHUNK_MESH_RELOC)) as u32;
    let new = sx(reloc.wrapping_add(m)) as u32;
    c.sw(m.wrapping_add(CHUNK_MESH_RELOC), new as u64);
    let _ = call_full(c, RELOCATE_MESH_DMA_PARTS, [this, mesh, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

// --- 5. cPS2ChunkResolve_RelocateMeshDmaParts (0x3abf50). --------------------------------------

/// `int cPS2ChunkResolve::RelocateMeshDmaParts(this, mesh)` (0x3abf50): for each part entry
/// with a non-null part pointer (`+4`), relocate it; returns 1.
pub fn c_ps2_chunk_resolve_relocate_mesh_dma_parts(c: &mut Cpu, this: u64, mesh: u64) -> R<u32> {
    let m = mesh as u32;
    let count = c.lw(m.wrapping_add(CHUNK_MESH_PART_COUNT)) as i64;
    let mut table = c.lw(m.wrapping_add(CHUNK_MESH_PART_TABLE)) as u32;
    if count > 0 {
        let mut left = count as u32;
        loop {
            let part = c.lw(table.wrapping_add(4)) as u32;
            if part != 0 {
                let _ = call_full(
                    c,
                    RELOCATE_MESH_DMA_PART,
                    [this, sx(part) as u64, mesh, 0, 0, 0, 0, 0],
                )?;
            }
            left = sx(left.wrapping_sub(1)) as u32;
            table = sx(table.wrapping_add(RELOC_RECORD_SIZE)) as u32;
            if left == 0 {
                break;
            }
        }
    }
    Ok(1)
}

// --- 6. cPS2ChunkResolve_RelocateMeshDmaPart (0x3abfc0). ---------------------------------------

/// `int cPS2ChunkResolve::RelocateMeshDmaPart(this, part, mesh)` (0x3abfc0): patch each of the
/// part's DMA chains (`PatchDmaChain(this, chain, mesh, index)`); returns 1.
pub fn c_ps2_chunk_resolve_relocate_mesh_dma_part(
    c: &mut Cpu,
    this: u64,
    part: u64,
    mesh: u64,
) -> R<u32> {
    let p = part as u32;
    let count = c.lw(p.wrapping_add(CHUNK_PART_CHAIN_COUNT)) as i64;
    let mut list = c.lw(p.wrapping_add(CHUNK_PART_CHAIN_LIST)) as u32;
    if count > 0 {
        let mut index: u32 = 0;
        loop {
            let chain = c.lw(list) as u32;
            let _ = call_full(
                c,
                PATCH_DMA_CHAIN,
                [this, sx(chain) as u64, mesh, 0, 0, 0, 0, 0],
            )?;
            index = sx(index.wrapping_add(1)) as u32;
            let count_now = c.lw(p.wrapping_add(CHUNK_PART_CHAIN_COUNT)) as i64;
            let more = (sx(index) as i64) < count_now;
            list = sx(list.wrapping_add(4)) as u32;
            if !more {
                break;
            }
        }
    }
    Ok(1)
}

// --- 7. cWorldCache_StreamerRequestSection (0x3a98c8). -----------------------------------------

/// `bool cWorldCache::StreamerRequestSection(self, index, value)` (0x3a98c8): record `value`
/// for section `index` in the entry table at `self+0x14` when the index is in range (`self+4`,
/// count `+8`), then advance the state through the request table: 0 -> 1, 3 -> 5, 4 refused
/// (returns 0), other states unchanged; returns 1 otherwise. `value` is the raw f12 bit
/// pattern. The old body's jump table at `0x494f10` is a `match` here.
pub fn world_cache_streamer_request_section(c: &mut Cpu, this: u32, index: u64, value: u32) -> u32 {
    let list = c.lw(this.wrapping_add(STREAMER_INFO));
    if list == 0 {
        return 1;
    }
    let count = c.lw((list as u32).wrapping_add(INFO_SECTION_COUNT));
    if !(index < count) {
        return 1;
    }
    let offset = sx((index as u32) << 3) as u32;
    let entry = this.wrapping_add(STREAMER_ENTRIES).wrapping_add(offset);
    c.sw(entry.wrapping_add(SECTION_ENTRY_PRIORITY), value as u64);
    let state = c.lw(entry.wrapping_add(SECTION_ENTRY_STATE));
    if !(state < 7) {
        return 1;
    }
    match state as u32 {
        0 => {
            c.sw(entry.wrapping_add(SECTION_ENTRY_STATE), 1);
            1
        }
        3 => {
            c.sw(entry.wrapping_add(SECTION_ENTRY_STATE), 5);
            1
        }
        4 => 0,
        _ => 1,
    }
}

// --- 8. cPS2ChunkResolve_ctor (0x3aa2f0). -------------------------------------------------------

/// `cPS2ChunkResolve* cPS2ChunkResolve_ctor(self)` (0x3aa2f0): set the v-table and the shared
/// static state table (cleared once, 24 entries of {1000.0, 0.5, 0, -1}), update its flags word
/// and return the whole incoming `self`.
pub fn c_ps2_chunk_resolve_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let guard = c.lw(gp.wrapping_add(GP_RESOLVER_STATE_INIT));
    c.sw(
        this.wrapping_add(RESOLVER_VTABLE),
        RESOLVER_VTABLE_CHUNK as u64,
    );
    c.sw(this, 0);
    if guard == 0 {
        c.sw(
            RESOLVER_STATE_BASE.wrapping_add(RESOLVER_STATE_LAST),
            u32::MAX as u64,
        );
        c.sw(gp.wrapping_add(GP_RESOLVER_STATE_INIT), 1);
    }
    let state = RESOLVER_STATE_BASE;
    c.sw(this.wrapping_add(RESOLVER_STATE), state as u64);
    let _ = gcall(c, EA_MEM_SET, [state, 0, RESOLVER_STATE_SIZE])?;
    c.sw(state.wrapping_add(RESOLVER_STATE_LAST), u32::MAX as u64);
    c.sw(state.wrapping_add(RESOLVER_STATE_FC), u32::MAX as u64);
    c.sw(state, 0);
    let entries = state.wrapping_add(RESOLVER_ENTRIES);
    for i in 0..RESOLVER_ENTRY_COUNT {
        let e = entries.wrapping_add(i.wrapping_mul(RESOLVER_ENTRY_STRIDE));
        c.sw(e, 0x447a_0000);
        c.sw(e.wrapping_add(4), 0x3f00_0000);
        c.sh(e.wrapping_add(8), 0);
        c.sh(e.wrapping_add(0x0a), 0xffff);
    }
    let flags = (c.lw(state.wrapping_add(4)) as u32 | 1) & !4 | 2;
    c.sw(state.wrapping_add(4), sx(flags << 16) as u64);
    Ok(this_full)
}

// --- 9. cWorldCache_StreamerReleaseSection (0x3a9958). -----------------------------------------

/// `int cWorldCache::StreamerReleaseSection(self, index)` (0x3a9958): look up the section's
/// state word in the entry table at `self+0x14`; a state below 7 selects the release action:
/// state 1 stores 0, states 5 and 6 store 3, state 2 returns 0, states 0/3/4 return 1 without
/// writing. The old jump table at `0x494f30` is a `match` here.
pub fn cworld_cache_streamer_release_section(c: &mut Cpu, this: u32, index: u64) -> u32 {
    let list = c.lw(this.wrapping_add(STREAMER_INFO));
    if list == 0 {
        return 1;
    }
    let count = c.lw((list as u32).wrapping_add(INFO_SECTION_COUNT));
    if !(index < count) {
        return 1;
    }
    let offset = sx((index as u32) << 3) as u32;
    let entry = this.wrapping_add(STREAMER_ENTRIES).wrapping_add(offset);
    let state = c.lw(entry.wrapping_add(SECTION_ENTRY_STATE));
    if !(state < 7) {
        return 1;
    }
    match state as u32 {
        1 => {
            c.sw(entry.wrapping_add(SECTION_ENTRY_STATE), 0);
            1
        }
        2 => 0,
        5 | 6 => {
            c.sw(entry.wrapping_add(SECTION_ENTRY_STATE), 3);
            1
        }
        _ => 1,
    }
}

// --- 10. cWorldCache_StreamerAreBoxHullsResident (0x3a9ac0). -----------------------------------

/// `bool cWorldView_isBoxValid(this, box)` (0x3a9ac0): the box is valid when the global hull
/// of the current section is resident, and every section in state 6 passes the recursive
/// node-box test. Returns the `ok` flag (0 if the global hull is not resident or a node test
/// clears it).
pub fn cworld_cache_streamer_are_box_hulls_resident(
    c: &mut Cpu,
    this_full: u64,
    box_full: u64,
) -> R<u32> {
    let this = this_full as u32;
    let sections = c.lw(this.wrapping_add(STREAMER_SECTIONS)) as u32;
    let hulls = c.lw(this.wrapping_add(STREAMER_HULLS)) as u32;
    let hull_index = c.lw(sections.wrapping_add(SECTION_ID)) as u32;
    let hull_addr = hulls.wrapping_add(hull_index.wrapping_mul(HULL_STRIDE));
    let has_hull = c.lhu(hull_addr) != 0;
    let info = if !has_hull {
        c.lw(this.wrapping_add(STREAMER_INFO)) as u32
    } else {
        let cache = c.lw(this.wrapping_add(STREAMER_CACHE)) as u32;
        let id = c.lw(sections.wrapping_add(SECTION_ID)) as u32;
        if gcall(c, IS_HULL_RESIDENT, [cache, id])? == 0 {
            return Ok(0);
        }
        c.lw(this.wrapping_add(STREAMER_INFO)) as u32
    };
    let count = c.lw(info.wrapping_add(INFO_SECTION_COUNT));
    if count == 0 {
        return with_frame(c, 0x80, |c, frame| {
            c.sw(frame, 1);
            Ok(c.lw(frame) as u32)
        });
    }
    with_frame(c, 0x80, |c, frame| {
        c.sw(frame, 1);
        let mut index: u64 = 0;
        let mut off: u32 = 0;
        let mut entry = this.wrapping_add(STREAMER_ENTRIES);
        loop {
            let state = c.lw(entry);
            let next_info;
            if state == STATE_ACTIVE {
                let secs = c.lw(this.wrapping_add(STREAMER_SECTIONS)) as u32;
                let node = c.lw(secs.wrapping_add(off).wrapping_add(SECTION_TREE)) as u32;
                let _ = call_full(
                    c,
                    CHECK_NODE_BOX,
                    [
                        this_full,
                        sx(node) as u64,
                        box_full,
                        sx(frame) as u64,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                next_info = c.lw(this.wrapping_add(STREAMER_INFO)) as u32;
            } else {
                next_info = c.lw(this.wrapping_add(STREAMER_INFO)) as u32;
            }
            index = sx((index as u32).wrapping_add(1)) as u64;
            off = sx(off.wrapping_add(SECTION_STRIDE)) as u32;
            let more = index < c.lw(next_info.wrapping_add(INFO_SECTION_COUNT));
            entry = sx(entry.wrapping_add(SECTION_STATE_STRIDE)) as u32;
            if !more {
                break;
            }
        }
        Ok(c.lw(frame) as u32)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_cps2_chunk_resolve_patch_dma_chain(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = cps2_chunk_resolve_patch_dma_chain(c, arg(c, 1), arg(c, 2));
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_ps2_chunk_resolve_patch_instance_dma_chain(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ps2_chunk_resolve_patch_instance_dma_chain(c, arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_ps2_chunk_resolve_v19(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_v19(c, arg64(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_c_ps2_chunk_resolve_relocate_mesh_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_relocate_mesh_dma(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_c_ps2_chunk_resolve_relocate_mesh_dma_parts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_relocate_mesh_dma_parts(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_c_ps2_chunk_resolve_relocate_mesh_dma_part(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_relocate_mesh_dma_part(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_world_cache_streamer_request_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = c.f[12];
    let v = world_cache_streamer_request_section(c, arg(c, 0), arg64(c, 1), value);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_c_ps2_chunk_resolve_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_chunk_resolve_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cworld_cache_streamer_release_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = cworld_cache_streamer_release_section(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_cworld_cache_streamer_are_box_hulls_resident(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cworld_cache_streamer_are_box_hulls_resident(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_c048,
        a_cps2_chunk_resolve_patch_dma_chain,
        "cPS2ChunkResolve_PatchDmaChain",
    ),
    (
        0x003a_c508,
        a_c_ps2_chunk_resolve_patch_instance_dma_chain,
        "cPS2ChunkResolve_PatchInstanceDmaChain",
    ),
    (
        0x003a_aa08,
        a_c_ps2_chunk_resolve_v19,
        "cPS2ChunkResolve_v19",
    ),
    (
        0x003a_bf20,
        a_c_ps2_chunk_resolve_relocate_mesh_dma,
        "cPS2ChunkResolve_RelocateMeshDma",
    ),
    (
        0x003a_bf50,
        a_c_ps2_chunk_resolve_relocate_mesh_dma_parts,
        "cPS2ChunkResolve_RelocateMeshDmaParts",
    ),
    (
        0x003a_bfc0,
        a_c_ps2_chunk_resolve_relocate_mesh_dma_part,
        "cPS2ChunkResolve_RelocateMeshDmaPart",
    ),
    (
        0x003a_98c8,
        a_world_cache_streamer_request_section,
        "cWorldCache_StreamerRequestSection",
    ),
    (
        0x003a_a2f0,
        a_c_ps2_chunk_resolve_ctor,
        "cPS2ChunkResolve_ctor",
    ),
    (
        0x003a_9958,
        a_cworld_cache_streamer_release_section,
        "cWorldCache_StreamerReleaseSection",
    ),
    (
        0x003a_9ac0,
        a_cworld_cache_streamer_are_box_hulls_resident,
        "cWorldCache_StreamerAreBoxHullsResident",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x4340;
    const MAGIC: u32 = 0x5e30_0009;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_RET: u32 = 0x00;
    const CFG_RESIDENT: u32 = 0x04;
    const CFG_CLEAR_OK: u32 = 0x08;
    const CFG_PROC_RET: u32 = 0x0c;

    /// Jump tables in `.rodata` read by the old section requests (`0x494f10` / `0x494f30`).
    const SECTION_REQUEST_TABLE: u32 = 0x0049_4f10;
    const SECTION_RELEASE_TABLE: u32 = 0x0049_4f30;

    const OBJ: u32 = F + 0x1000;
    const INST: u32 = F + 0x1400;
    const MESH: u32 = F + 0x1800;
    const CHUNK: u32 = F + 0x1c00;
    const PART: u32 = F + 0x2000;
    const THIS: u32 = F + 0x2400;
    const LIST: u32 = F + 0x3000;
    const TABLE: u32 = F + 0x3400;
    const HDR: u32 = F + 0x4000;
    const RECS: u32 = F + 0x5000;
    const CHAIN: u32 = F + 0x10000;
    const SECTIONS: u32 = F + 0x12000;
    const HULLS: u32 = F + 0x14000;
    const INFO: u32 = F + 0x15000;
    const DATA_PKT: u32 = F + 0x20000;
    const BOX: u32 = F + 0x28000;
    const NODES: u32 = F + 0x29000;
    const CACHE: u32 = F + 0x2a000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn put_tag(c: &mut Cpu, at: u32, addr_word: u32, id: u32, count: u32) {
        let tag = ((addr_word as u64) << 32) | ((id as u64) << 28) | (count as u64 & 0xffff);
        put64(c, at, tag);
        put64(c, at + 8, 0);
    }

    fn put_end(c: &mut Cpu, at: u32) {
        put_tag(c, at, 0, 6, 0);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_32c540(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_32c540),
                ssx3_ee::s10::f_0032c540__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_327da8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_327da8),
                ssx3_ee::s10::f_00327da8__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_PROC_RET);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! fake_simple {
        ($name:ident, $cfg:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let v = c.bus.read32(CFG + $cfg);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_simple!(
        fake_relocate_parts,
        CFG_RET,
        ssx3_ee::s13::f_003abf50__generated
    );
    fake_simple!(
        fake_relocate_part,
        CFG_RET,
        ssx3_ee::s13::f_003abfc0__generated
    );
    fake_simple!(
        fake_patch_chain,
        CFG_RET,
        ssx3_ee::s13::f_003ac048__generated
    );
    fake_simple!(
        fake_is_hull_resident,
        CFG_RESIDENT,
        ssx3_ee::s13::f_003a8618__generated
    );

    fn fake_check_node_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_check_node_box),
                ssx3_ee::s13::f_003a9bb8__generated,
            );
        }
        if c.bus.read32(CFG + CFG_CLEAR_OK) != 0 {
            let p = c.g[A3][0] as u32;
            c.sw(p, 0);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0032C540),
                fake_32c540,
                prev_cell(fake_32c540),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00327DA8),
                fake_327da8,
                prev_cell(fake_327da8),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ABF50),
                fake_relocate_parts,
                prev_cell(fake_relocate_parts),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003ABFC0),
                fake_relocate_part,
                prev_cell(fake_relocate_part),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AC048),
                fake_patch_chain,
                prev_cell(fake_patch_chain),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8618),
                fake_is_hull_resident,
                prev_cell(fake_is_hull_resident),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9BB8),
                fake_check_node_box,
                prev_cell(fake_check_node_box),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..32u32 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- 1. cPS2ChunkResolve_PatchDmaChain (leaf). ----------------------------------------------
    // Seven chain templates: non-split first pair; split from object flags with next END; split
    // from a marked REF address with next END; two non-split pairs; split with next not END;
    // second non-split pair marked with next not END and earlier batch; second pair marked with
    // next END (later-batch call tag). Marked inner REF variants cover the second address
    // flag/clear path. The tag id other than 3 or 6 is not reached: the old body loops on the
    // same tag forever.

    pair_u64!(
        old_patch_chain,
        new_patch_chain,
        ssx3_ee::s13::f_003ac048__generated,
        a_cps2_chunk_resolve_patch_dma_chain
    );

    #[test]
    fn cps2_chunk_resolve_patch_dma_chain_boundary() {
        fakes::boundary_mapped(
            old_patch_chain,
            new_patch_chain,
            28,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c048);
                let base = 0x1000u32;
                put32(c, MESH + CHUNK_MESH_RELOC, base);
                put32(c, OBJ + OBJ_CHAIN_OFFSET, CHAIN.wrapping_sub(base));
                let pkt = |k: u32| DATA_PKT + 0x100 * k;
                let rel = |k: u32| pkt(k).wrapping_sub(base);
                let cnt = 1 + (seed / 7) % 3;
                let variant = (seed / 7) % 2 == 1;
                match seed % 7 {
                    0 => {
                        put32(c, OBJ, 0);
                        put_tag(c, CHAIN, rel(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        put_end(c, CHAIN + 0x20);
                    }
                    1 => {
                        put32(c, OBJ, DMA_OBJ_SPLIT);
                        put_tag(c, CHAIN, rel(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        put_end(c, CHAIN + 0x30);
                    }
                    2 => {
                        put32(c, OBJ, 0);
                        put_tag(c, CHAIN, rel(0) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        put_end(c, CHAIN + 0x30);
                    }
                    3 => {
                        put32(c, OBJ, 0);
                        put_tag(c, CHAIN, rel(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, rel(2), 3, cnt);
                        put_tag(c, CHAIN + 0x30, rel(3), 3, cnt);
                        put_end(c, CHAIN + 0x40);
                    }
                    4 => {
                        put32(c, OBJ, DMA_OBJ_SPLIT);
                        put_tag(c, CHAIN, rel(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        let a2 = if variant {
                            rel(2) | DMA_ADDR_FLAG
                        } else {
                            rel(2)
                        };
                        put_tag(c, CHAIN + 0x20, a2, 3, cnt);
                        put_tag(c, CHAIN + 0x30, rel(3), 3, cnt);
                        put_end(c, CHAIN + 0x60);
                    }
                    5 => {
                        put32(c, OBJ, 0);
                        put_tag(c, CHAIN, rel(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, rel(2) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x30, rel(3), 3, cnt);
                        let a4 = if variant {
                            rel(4) | DMA_ADDR_FLAG
                        } else {
                            rel(4)
                        };
                        put_tag(c, CHAIN + 0x40, a4, 3, cnt);
                        put_tag(c, CHAIN + 0x50, rel(5), 3, cnt);
                        put_end(c, CHAIN + 0x80);
                    }
                    _ => {
                        put32(c, OBJ, 0);
                        put_tag(c, CHAIN, rel(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, rel(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, rel(2) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x30, rel(3), 3, cnt);
                        put_end(c, CHAIN + 0x50);
                    }
                }
                c.g[A1][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 1) | MESH as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 2. cPS2ChunkResolve_PatchInstanceDmaChain (leaf). --------------------------------------
    // Six chain templates: unmarked pair; marked pair with next END (rewrite); two unmarked
    // pairs; marked later pair with next END; marked pair with next not END (three references);
    // later marked pair with next not END and later-batch return words; p+4 marked variants
    // cover the inner address flag/clear path. Tag ids other than 3 or 6 are not reached (the
    // old body loops on the same tag forever).

    pair_u64!(
        old_patch_instance,
        new_patch_instance,
        ssx3_ee::s13::f_003ac508__generated,
        a_c_ps2_chunk_resolve_patch_instance_dma_chain
    );

    #[test]
    fn c_ps2_chunk_resolve_patch_instance_dma_chain_boundary() {
        fakes::boundary_mapped(
            old_patch_instance,
            new_patch_instance,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_c508);
                let base_chunk = 0x2000u32;
                let base_inst = 0x3000u32;
                put32(c, CHUNK + CHUNK_RELOC, base_chunk);
                put32(c, INST + INSTANCE_RELOC, base_inst);
                let pkt = |k: u32| DATA_PKT + 0x100 * k;
                let relc = |k: u32| pkt(k).wrapping_sub(base_chunk);
                let reli = |k: u32| pkt(k).wrapping_sub(base_inst);
                let cnt = 1 + (seed / 6) % 3;
                let variant = (seed / 6) % 2 == 1;
                match seed % 6 {
                    0 => {
                        put_tag(c, CHAIN, relc(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, reli(1), 3, cnt);
                        put_end(c, CHAIN + 0x20);
                    }
                    1 => {
                        put_tag(c, CHAIN, relc(0) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x10, reli(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, relc(2), 3, 2);
                        put_end(c, CHAIN + 0x30);
                    }
                    2 => {
                        put_tag(c, CHAIN, relc(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, reli(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, relc(2), 3, cnt);
                        put_tag(c, CHAIN + 0x30, reli(3), 3, cnt);
                        put_end(c, CHAIN + 0x40);
                    }
                    3 => {
                        put_tag(c, CHAIN, relc(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, reli(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, relc(2) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x30, reli(3), 3, cnt);
                        put_tag(c, CHAIN + 0x40, relc(4), 3, 1);
                        put_end(c, CHAIN + 0x50);
                    }
                    4 => {
                        put_tag(c, CHAIN, relc(0) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x10, reli(1), 3, cnt);
                        put_tag(
                            c,
                            CHAIN + 0x20,
                            if variant {
                                relc(2) | DMA_ADDR_FLAG
                            } else {
                                relc(2)
                            },
                            3,
                            1,
                        );
                        put_tag(c, CHAIN + 0x30, reli(3), 3, 2);
                        put_tag(c, CHAIN + 0x40, relc(4), 3, 1);
                        put_tag(c, CHAIN + 0x50, relc(5), 3, 1);
                        put_end(c, CHAIN + 0x60);
                    }
                    _ => {
                        put_tag(c, CHAIN, relc(0), 3, cnt);
                        put_tag(c, CHAIN + 0x10, reli(1), 3, cnt);
                        put_tag(c, CHAIN + 0x20, relc(2) | DMA_ADDR_FLAG, 3, cnt);
                        put_tag(c, CHAIN + 0x30, reli(3), 3, cnt);
                        put_tag(
                            c,
                            CHAIN + 0x40,
                            if variant {
                                relc(4) | DMA_ADDR_FLAG
                            } else {
                                relc(4)
                            },
                            3,
                            1,
                        );
                        put_tag(c, CHAIN + 0x50, reli(5), 3, 2);
                        put_tag(c, CHAIN + 0x60, relc(6), 3, 1);
                        put_tag(c, CHAIN + 0x70, relc(7), 3, 1);
                        put_end(c, CHAIN + 0x80);
                    }
                }
                c.g[A1][0] = high_bits(&mut r, seed) | INST as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 1) | CHUNK as u64;
                c.g[A3][0] = high_bits(&mut r, seed + 2) | CHAIN as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 3. cPS2ChunkResolve_v19. -----------------------------------------------------------------
    // Chunk fields: normal rebase, -1 sentinels on +4, +8, +0xc; kinds 3 (counts 0, 1, 2,
    // including a -1 data pointer), 1 (empty and two variable records) and 2/7 (early return).
    // Both calibrated calls are reached; no path is left out.

    pair_u64!(
        old_v19,
        new_v19,
        ssx3_ee::s13::f_003aaa08__generated,
        a_c_ps2_chunk_resolve_v19
    );

    #[test]
    fn c_ps2_chunk_resolve_v19_boundary() {
        fakes::boundary(old_v19, new_v19, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_aa08);
            put32(c, CFG + CFG_PROC_RET, 0x20 + (seed % 3) * 0x10);
            let hdr = HDR;
            let table = TABLE;
            let recs = RECS;
            let chunk = CHUNK;
            let template = seed % 8;
            let kind: u16;
            let mut count = 0u16;
            let off4 = recs.wrapping_sub(chunk);
            let mut off8 = hdr.wrapping_sub(chunk);
            let mut offc = table.wrapping_sub(chunk);
            match template {
                0 => {
                    kind = 3;
                    count = 1;
                }
                1 => {
                    kind = 3;
                    count = 2;
                }
                2 => {
                    kind = 3;
                    count = 0;
                }
                3 => {
                    kind = 3;
                    count = 2;
                    put32(c, chunk + CHUNK_OFF4, 0xffff_ffff);
                }
                4 => {
                    kind = 1;
                    count = 2;
                }
                5 => {
                    kind = 1;
                    count = 0;
                }
                6 => {
                    kind = 2;
                    off8 = 0xffff_ffff;
                    offc = 0xffff_ffff;
                }
                _ => {
                    kind = 7;
                }
            }
            put16(c, chunk + CHUNK_KIND, kind);
            put16(c, chunk + CHUNK_COUNT, count);
            if template != 3 {
                put32(c, chunk + CHUNK_OFF4, off4);
            }
            put32(c, chunk + CHUNK_OFF8, off8);
            put32(c, chunk + CHUNK_OFFC, offc);
            for k in 0..2u32 {
                let rec = recs + 0x20 * k;
                put16(c, rec, k as u16);
                put32(c, rec + 0x04, 0x10);
                put32(c, rec + 0x08, 0x20);
                put32(c, rec + 0x0c, 0x30);
                put32(c, rec + 0x10, if k == 0 { 0x20 } else { 0 });
            }
            let base = high_bits(&mut r, seed) | 0x1234_5678u64;
            c.g[A1][0] = base;
            c.g[A2][0] = high_bits(&mut r, seed + 1) | chunk as u64;
        });
    }

    // --- 4. cPS2ChunkResolve_RelocateMeshDma. ----------------------------------------------------
    // Straight-line branches: none; the mesh relocation word is zero, negative, high-bit and
    // random; whole incoming lanes are forwarded. Every path reached.

    pair_u64!(
        old_mesh_dma,
        new_mesh_dma,
        ssx3_ee::s13::f_003abf20__generated,
        a_c_ps2_chunk_resolve_relocate_mesh_dma
    );

    #[test]
    fn c_ps2_chunk_resolve_relocate_mesh_dma_boundary() {
        fakes::boundary(old_mesh_dma, new_mesh_dma, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_bf20);
            put32(c, CFG + CFG_RET, seed as u32);
            let reloc = match seed % 4 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, MESH + CHUNK_MESH_RELOC, reloc);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | MESH as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 5. cPS2ChunkResolve_RelocateMeshDmaParts. -----------------------------------------------
    // Count 0, negative, 1..3; each table entry either has a null part pointer (skipped) or a
    // non-null one (callee called with whole this/mesh and sign-extended part); every branch
    // reached.

    pair_u64!(
        old_mesh_parts,
        new_mesh_parts,
        ssx3_ee::s13::f_003abf50__generated,
        a_c_ps2_chunk_resolve_relocate_mesh_dma_parts
    );

    #[test]
    fn c_ps2_chunk_resolve_relocate_mesh_dma_parts_boundary() {
        fakes::boundary(old_mesh_parts, new_mesh_parts, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_bf50);
            put32(c, CFG + CFG_RET, seed as u32);
            let count = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => 0xffff_ffff,
            };
            put32(c, MESH + CHUNK_MESH_PART_COUNT, count);
            put32(c, MESH + CHUNK_MESH_PART_TABLE, TABLE);
            for i in 0..3u32 {
                let part = if (seed + i) % 3 == 0 {
                    0
                } else {
                    PART + 0x40 * i
                };
                put32(c, TABLE + 0x10 * i + 4, part);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | MESH as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 6. cPS2ChunkResolve_RelocateMeshDmaPart. -------------------------------------------------
    // Count 0, negative, 1..3; chain pointers non-null and repeated calls with incrementing
    // index; all branches reached.

    pair_u64!(
        old_mesh_part,
        new_mesh_part,
        ssx3_ee::s13::f_003abfc0__generated,
        a_c_ps2_chunk_resolve_relocate_mesh_dma_part
    );

    #[test]
    fn c_ps2_chunk_resolve_relocate_mesh_dma_part_boundary() {
        fakes::boundary(old_mesh_part, new_mesh_part, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_bfc0);
            put32(c, CFG + CFG_RET, seed as u32);
            let count = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => 0xffff_ffff,
            };
            put32(c, PART + CHUNK_PART_CHAIN_COUNT, count);
            put32(c, PART + CHUNK_PART_CHAIN_LIST, LIST);
            for i in 0..3u32 {
                put32(c, LIST + 4 * i, CHAIN + 0x20 * i);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | PART as u64;
            c.g[A2][0] = high_bits(&mut r, seed + 2) | MESH as u64;
            c.g[A3][0] = 0;
        });
    }

    // --- 7. cWorldCache_StreamerRequestSection (leaf). --------------------------------------------
    // List null/absent, count 0/1/4/8/negative, in-range index 0..7 (every state 0..6 and state
    // 7), out-of-range index, and noncanonical high index bits with accepted and refused whole
    // comparisons; every branch reached (the jump-table entries come from the ELF table).

    pair_u64!(
        old_request_section,
        new_request_section,
        ssx3_ee::s13::f_003a98c8__generated,
        a_world_cache_streamer_request_section
    );

    #[test]
    fn world_cache_streamer_request_section_boundary() {
        fakes::boundary_mapped(
            old_request_section,
            new_request_section,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_98c8);
                // Jump table at 0x494f10 (0..6), from orig/SLUS_207.72.
                let table = [
                    0x003a_9928u32,
                    0x003a_9950,
                    0x003a_9950,
                    0x003a_9938,
                    0x003a_9948,
                    0x003a_9950,
                    0x003a_9950,
                ];
                for (i, w) in table.iter().enumerate() {
                    put32(c, SECTION_REQUEST_TABLE + 4 * i as u32, *w);
                }
                put32(c, THIS + STREAMER_INFO, LIST);
                let mut count = 8u32;
                let mut index = ((seed / 4) % 8) as u64;
                match seed % 4 {
                    0 => {}
                    1 => match (seed / 4) % 4 {
                        0 => {
                            count = 0;
                            index = 0;
                        }
                        1 => {
                            count = 1;
                            index = 1;
                        }
                        2 => {
                            count = 4;
                            index = 0xffff_ffff_ffff_ffffu64;
                        }
                        _ => {
                            count = 8;
                            index = 0xdead_beef_0000_0001u64;
                        }
                    },
                    2 => {
                        count = if (seed / 4) % 2 == 0 {
                            0xffff_ffff
                        } else {
                            0x8000_0000
                        };
                    }
                    _ => {
                        if (seed / 4) % 2 == 0 {
                            put32(c, THIS + STREAMER_INFO, 0);
                        } else {
                            count = 8;
                            index = 8;
                        }
                    }
                }
                put32(c, LIST + INFO_SECTION_COUNT, count);
                for i in 0..8u32 {
                    let e = THIS + STREAMER_ENTRIES + 8 * i;
                    let state = if i < 7 { i } else { 7 };
                    put32(c, e, state);
                    put32(c, e + 4, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = index | (high_bits(&mut r, seed + 1) & 0xffff_ffff_0000_0000);
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 8. cPS2ChunkResolve_ctor. -----------------------------------------------------------------
    // Guard word clear and set; several seeded state flags words exercising the bit
    // clear/set/shift; all 24 entry stores; whole incoming self with high bits returned; the
    // `EA_MemSet(state, 0, 0x130)` call is logged and faked (no-op) so both sides see the same
    // state bytes. Every branch reached.

    pair_u64!(
        old_ctor,
        new_ctor,
        ssx3_ee::s13::f_003aa2f0__generated,
        a_c_ps2_chunk_resolve_ctor
    );

    #[test]
    fn c_ps2_chunk_resolve_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_a2f0);
            c.g[GP][0] = GAME_GP as u64;
            put32(c, GAME_GP + GP_RESOLVER_STATE_INIT, (seed % 2) as u32);
            let flags = match seed % 4 {
                0 => 0u32,
                1 => 0xffff_ffff,
                2 => 0x0000_0004,
                _ => r.next_u32(),
            };
            put32(c, RESOLVER_STATE_BASE + 4, flags);
            put32(c, RESOLVER_STATE_BASE, 0x1234_5678);
            put32(c, RESOLVER_STATE_BASE + 8, 0x9abc_def0);
            put32(c, RESOLVER_STATE_BASE + 0x0c, 0x1357_9bdf);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[AT][0] = r.next_u32() as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | 0x1111u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            let _ = r.next_u32();
        });
    }

    // --- 9. cWorldCache_StreamerReleaseSection (leaf). ---------------------------------------------
    // List null/absent, count 0/1/4/8/negative, in-range index 0..7 (every state 0..6 and state
    // 7), out-of-range index and noncanonical high index bits with accepted and refused whole
    // comparisons; every branch reached (the jump-table entries come from the ELF table).

    pair_u64!(
        old_release_section,
        new_release_section,
        ssx3_ee::s13::f_003a9958__generated,
        a_cworld_cache_streamer_release_section
    );

    #[test]
    fn cworld_cache_streamer_release_section_boundary() {
        fakes::boundary_mapped(
            old_release_section,
            new_release_section,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003a_9958);
                // Jump table at 0x494f30 (0..6), from orig/SLUS_207.72.
                let table = [
                    0x003a_99ccu32,
                    0x003a_99c4,
                    0x003a_99ac,
                    0x003a_99cc,
                    0x003a_99cc,
                    0x003a_99b4,
                    0x003a_99b4,
                ];
                for (i, w) in table.iter().enumerate() {
                    put32(c, SECTION_RELEASE_TABLE + 4 * i as u32, *w);
                }
                put32(c, THIS + STREAMER_INFO, LIST);
                let mut count = 8u32;
                let mut index = ((seed / 4) % 8) as u64;
                match seed % 4 {
                    0 => {}
                    1 => match (seed / 4) % 4 {
                        0 => {
                            count = 0;
                            index = 0;
                        }
                        1 => {
                            count = 1;
                            index = 1;
                        }
                        2 => {
                            count = 4;
                            index = 0xffff_ffff_ffff_ffffu64;
                        }
                        _ => {
                            count = 8;
                            index = 0xdead_beef_0000_0001u64;
                        }
                    },
                    2 => {
                        count = if (seed / 4) % 2 == 0 {
                            0xffff_ffff
                        } else {
                            0x8000_0000
                        };
                    }
                    _ => {
                        if (seed / 4) % 2 == 0 {
                            put32(c, THIS + STREAMER_INFO, 0);
                        } else {
                            count = 8;
                            index = 8;
                        }
                    }
                }
                put32(c, LIST + INFO_SECTION_COUNT, count);
                for i in 0..8u32 {
                    let e = THIS + STREAMER_ENTRIES + 8 * i;
                    let state = if i < 7 { i } else { 7 };
                    put32(c, e, state);
                    put32(c, e + 4, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = index | (high_bits(&mut r, seed + 1) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 10. cWorldCache_StreamerAreBoxHullsResident. ---------------------------------------------
    // Has-hull true/false, residency true/false (early 0), section count 0 and 1..3, section
    // states 6 and non-6, node box check leaving `ok` set and clearing it; whole incoming
    // this/box lanes forwarded. Every branch reached.

    pair_u64!(
        old_box_hulls,
        new_box_hulls,
        ssx3_ee::s13::f_003a9ac0__generated,
        a_cworld_cache_streamer_are_box_hulls_resident
    );

    #[test]
    fn cworld_cache_streamer_are_box_hulls_resident_boundary() {
        fakes::boundary(old_box_hulls, new_box_hulls, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_9ac0);
            let count = (seed % 4) as u32;
            put32(c, THIS + STREAMER_CACHE, CACHE);
            put32(c, THIS + STREAMER_INFO, INFO);
            put32(c, THIS + STREAMER_SECTIONS, SECTIONS);
            put32(c, THIS + STREAMER_HULLS, HULLS);
            put32(c, INFO + INFO_SECTION_COUNT, count);
            for i in 0..4u32 {
                let state = if ((seed >> i) & 1) != 0 {
                    6
                } else {
                    1 + (i % 5)
                };
                put32(c, THIS + STREAMER_ENTRIES + SECTION_STATE_STRIDE * i, state);
                put32(
                    c,
                    SECTIONS + SECTION_STRIDE * i + SECTION_TREE,
                    NODES + 0x100 * i,
                );
            }
            let hull_index = (seed % 4) as u32;
            put32(c, SECTIONS + SECTION_ID, hull_index);
            let has_hull = seed % 3 != 0;
            put16(c, HULLS + HULL_STRIDE * hull_index, has_hull as u16);
            put32(c, CFG + CFG_RESIDENT, (seed % 5 != 0) as u32);
            put32(c, CFG + CFG_CLEAR_OK, (seed % 2) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | BOX as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}
