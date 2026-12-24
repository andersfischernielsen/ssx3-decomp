//! `src/dirtysock/buddyapi.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// The BuddyApi object (`BuddyApiT`, 0x50c bytes, `BuddyApi_Create`).

// Four-char codes, as the words the code compares and stores.

// Tag names (game strings).

// Debug formats (game strings).

// ---------------------------------------------------------------------------
// BuddyApi_LookupProduct (0x3efe20)

// ---------------------------------------------------------------------------
// BuddyApi_DebugPrintf (0x3efed0)

// ---------------------------------------------------------------------------
// BuddyApi_DebugPacket (0x3eff40)

// ---------------------------------------------------------------------------
// BuddyApi_SendPacket (0x3f00d8)

// ---------------------------------------------------------------------------
// BuddyApi_StripUserName (0x3f0150)

// ---------------------------------------------------------------------------
// BuddyApi_DispatchMessage (0x3f0198)

// ---------------------------------------------------------------------------
// BuddyApi_ParsePresence (0x3f02d0)

// ---------------------------------------------------------------------------
// BuddyApi_SendPresence (0x3f0568)

// ---------------------------------------------------------------------------
// BuddyApi_SetState (0x3f0610)

// ---------------------------------------------------------------------------
// BuddyApi_SetPendingOp (0x3f0658)

// ---------------------------------------------------------------------------
// BuddyApi_Create (0x3f0710)

// ---------------------------------------------------------------------------
// BuddyApi_Destroy (0x3f07a0)

// ---------------------------------------------------------------------------
// BuddyApi_Config (0x3f0818)

// ---------------------------------------------------------------------------
// BuddyApi_Connect (0x3f08e8)

// ---------------------------------------------------------------------------
// Roster, presence and message constants and helpers.

// Tag names and values in the game's data.

// ---------------------------------------------------------------------------
// Connection and roster.

// ---------------------------------------------------------------------------
// Adding and deleting buddies.

// ---------------------------------------------------------------------------
// Presence.

// ---------------------------------------------------------------------------
// Messages and callbacks.

// ---------------------------------------------------------------------------
// Buddy client: the per-tick driver.

// Packet kinds (the `kind` word of a received or sent packet).

// Tags of the messages handed to the callbacks.

// Strings in the game's data: tag names, formats.

// ---------------------------------------------------------------------------
// DirtyRpc: the EE side of DirtySDK's IOP RPC transport.
//
// All state lives in one 0x4e40-byte block (`lui 0x52; addiu -0xf40`) that
// `DirtyRpc_Startup` clears. Its first 0x4c00 bytes are four regions the IOP
// also sees (through their uncached `0x2000_0000` aliases): the client table
// (16-byte entries), the request ring and the reply ring (0x20-byte slots, one
// pair per ring index) and the EE data buffer. Behind them come the DMA ids
// (0x40 bytes), one 16-byte waiter record per ring index, and the control
// words below.

// ---------------------------------------------------------------------------
// ProtoAries: Aries sockets over DirtyRpc. The socket itself lives in the
// IOP's Aries server; the EE object holds its handle, an address block the
// IOP reads and writes, and a receive buffer the IOP fills with records.

// ---------------------------------------------------------------------------
// The keyboard wrapper's state.

// Fields of the state block.

// Pending requests.

// One keyboard's data (`sceUsbKbRead`'s buffer).

// LED bits.

// Modifier-key bits.

// The key codes the game asks about (they match Windows virtual-key codes).

// USB key usages.

// Game tables (pairs `{usage, key code}`, read at +1).

// ---------------------------------------------------------------------------
// Modules.

// ---------------------------------------------------------------------------
// Requests to the driver.

// ---------------------------------------------------------------------------
// Start-up and shut-down.

// ---------------------------------------------------------------------------
// Polling.

// ---------------------------------------------------------------------------
// Keys.

// ---------------------------------------------------------------------------
// The voice-chat IOP RPC client.
