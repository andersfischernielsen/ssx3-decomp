//! `railmodifier_16` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-16`): the deferred frame draw-packet builder.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back / passed on by the caller; the old register-level body stays in `ssx3-game`):
//!
//! - `PS2GraphicsMan_RenderFrame` (0x00363490, really `cPS2DeferManager_buildDmaChains`): its
//!   `0x110`-byte frame holds the outgoing DMA-chain cursor `pkt` at `frame+0x20` (the old body
//!   initialises it as `*pktAddr | 0x30000000`, writes tags through it and advances it). That
//!   word's address is passed as the `ulong** pp` argument to legacy
//!   `DeferMan_EmitDefaultState` (0x00364360, in `a1` at returns 0x00363540/0x00363950/0x00363ac0),
//!   `DeferMan_EmitStateChange` (0x00363c20, in `a3` at return 0x003637f8),
//!   `TexMan_BindTextures` (0x00368660, in `t0` at return 0x00363830),
//!   `PS2GraphicsMan_RenderDepthFog` (0x0036ac00, in `a2` at return 0x003638e8),
//!   `PS2GraphicsMan_RenderBloom` (0x0036c790, in `a2` at return 0x00363a20) and
//!   `PS2GraphicsMan_RenderColorFilter` (0x003904a0, in `a2` at return 0x00363a58). Each callee
//!   writes the updated cursor back through that pointer; the old body then reloads
//!   `frame+0x20`, updates it between calls, writes the packet/tail tags through it and hands it
//!   to the next callee in that chain. Frontier: the `ulong**` cursor word at `frame+0x20`
//!   (`pkt`), written by legacy callees and consumed across calls.
//!
//! Not reproduced on purpose: nothing is installed; the old register-level body remains in
//! `ssx3-game`. Kernel services: none called directly (the old body's `sync`/cache ordering is
//! part of the held register-level body).

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
