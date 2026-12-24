//! `src/dirtysock/buddyapi.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const PROTO_ARIES_SEND: Callee = Callee {
        addr: 0x003f_5910,
        f: ee::s14::ProtoAriesSend,
    };

    pub const LOBBY_MEM_FREE: Callee = Callee {
        addr: 0x0025_9210,
        f: ee::s06::Lobby_MemFree,
    };

    pub const LOBBY_LIST_CREATE: Callee = Callee {
        addr: 0x003e_e1e8,
        f: ee::s14::Lobby_ListCreate,
    };

    pub const LOBBY_LIST_DESTROY: Callee = Callee {
        addr: 0x003e_e260,
        f: ee::s14::Lobby_ListDestroy,
    };

    pub const LOBBY_LIST_REMOVE: Callee = Callee {
        addr: 0x003e_e480,
        f: ee::s14::Lobby_ListRemove,
    };

    pub const LOBBY_HASH_CREATE: Callee = Callee {
        addr: 0x003e_e778,
        f: ee::s14::Lobby_HashCreate,
    };

    pub const LOBBY_HASH_DESTROY: Callee = Callee {
        addr: 0x003e_e820,
        f: ee::s14::Lobby_HashDestroy,
    };

    pub const LOBBY_HASH_POP_ANY: Callee = Callee {
        addr: 0x003e_e9a0,
        f: ee::s14::Lobby_HashPopAny,
    };

    pub const DIRTY_RPC_CALL: Callee = Callee {
        addr: 0x003f_4c68,
        f: ee::s14::DirtyRpc_Call,
    };

    pub const DIRTY_RPC_INIT_REQUEST: Callee = Callee {
        addr: 0x003f_4c98,
        f: ee::s14::DirtyRpc_InitRequest,
    };
}
