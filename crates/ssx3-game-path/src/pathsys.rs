//! `src/path/pathsys.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-path-1`): the path system's loaders, lookups and its static constants.
//!
//! The path system (`cPathSys`, called `PathData` in the old names) stays in guest RAM where the
//! register-level code still reads it: the startpoint count and array (`+0x0`, `+0x4`), the AI
//! path count and array (`+0x8`, `+0xc`), the track path count and array (`+0x10`, `+0x14`) and
//! the checkpoint list (`+0x18`, 8 bytes each), all through named offsets. The startpoints are
//! 0x28-byte records that the loader points into the path file itself.
//!
//! Calls into code that is still register-level stay `gcall`s by address (the readers
//! `PathData_ReadInt` / `ReadFloat` / `ReadVec3`, `Path_Read`, `operator new`, the BE library),
//! and so does the call of `PathData_StaticInit` by the global constructor stub, so the call
//! logs match the old bodies'. Each int `PathData_ReadInt` fills for the loaders is lent guest
//! memory for that call (`scratch::lend`) and read back into a Rust value right after it.
//!
//! Floats: the nearest-marker distance goes through [`FpuF32`] in the old operation order
//! (`(dx*dx + dy*dy) + dz*dz`, `sqrt.s`, `c.lt.s`, which also latches the FCC bit as the old body
//! did). The static constants are stored as the bit patterns of the float literals (all of them
//! are in the game's literal pool).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames, the
//! spills of `PathData_DebugPrintfStub` and the scratch values the old bodies left in registers.
//! Corrupt counts (a negative track or AI path count) run the constructor loop 2^32 times, as
//! the old body does; no fixture reaches that.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{AiPath, GameModule, TrackPath};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `BELibrary_GetInstance()`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(be, kind)`.
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BEMissionInt_SessionTypeAtLeast(interface, id, location)` (`isSessionPoint`).
const IS_SESSION_POINT: u32 = 0x0015_4630;

// --- Guest data. -------------------------------------------------------------------------------

// The path system (`cPathSys`).
const PS_NUM_STARTPOINTS: u32 = 0x0;
const PS_STARTPOINTS: u32 = 0x4;
const PS_NUM_AI: u32 = 0x8;
const PS_AI: u32 = 0xc;
const PS_NUM_TRACK: u32 = 0x10;
const PS_TRACK: u32 = 0x14;
/// `{ int TimeBonusSec; float DistanceLeft; }[6]`.
const PS_CHECKPOINTS: u32 = 0x18;

// A startpoint (`tPathStartpoint`, 0x28 bytes).
const SP_SIZE: u32 = 0x28;
const SP_ARG: u32 = 0x0;
const SP_TYPE: u32 = 0x4;
const SP_POS: u32 = 0x8;
const SP_DIR: u32 = 0x14;
const SP_TRACK_PATH: u32 = 0x20;
const SP_AI_PATH: u32 = 0x24;

/// `kPATH_START_Session`.
const START_SESSION: u32 = 2;
/// The size of an AI path (`cAIPath`) and a track path (`cTrackPath`).
const AI_PATH_SIZE: u32 = 0x40;
const TRACK_PATH_SIZE: u32 = 0x3c;
/// The vtables the array constructors install.
const AI_VTABLE: u32 = 0x0048_1478;
const TRACK_VTABLE: u32 = 0x0048_1448;
/// The allocation tags `"AIPaths"` and `"TrackPaths"`.
const AI_TAG: u32 = 0x004a_3408;
const TRACK_TAG: u32 = 0x0048_1438;
/// `kPathStartToUID`: `{-1, 0, 1}`, the file's code for each startpoint type.
const START_TO_UID: u32 = 0x0044_5428;
/// The search starts at this distance (`gp - 0x4a3c`, 1e7).
const NEAREST_START: u32 = 0x0049_e6b4;
/// `SSXApp` (`gp - 0x848`): its `Game` (`+0x84`), the game's `SectionMan` (`+0x78`) and the
/// section manager's BE location id (`+0x1bc`).
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_SECTION_MAN: u32 = 0x78;
const SECTION_LOCATION: u32 = 0x1bc;
/// The BE interface kind of the mission interface.
const BE_MISSION: u32 = 10;
/// The static key `D_004A5158` (`gp + 0x2068`): both fields -1.
const STATIC_KEY: u32 = 0x004a_5158;
/// The priority `PathData_StaticInit` acts on.
const INIT_PRIORITY: u32 = 0xffff;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// `PathData_ReadInt(&value, at)` by address into a lent word, and the value it read.
fn read_int(c: &mut Cpu, at: u32) -> R<u32> {
    lend(c, 4, |c, buf| {
        ssx3_game_bx::bxstringctor::call_path_data_read_int(c, buf, at)?;
        Ok(rd32(c, buf))
    })
}

// --- Lookups. ----------------------------------------------------------------------------------

/// `bool cPathSys::isStartpoint(int type, int id)` (0x26b598, `PathData_HasMarker`): whether one
/// of the startpoints has type `ty` and argument `id`.
pub fn has_marker(c: &mut Cpu, this: u32, ty: u32, id: u32) -> bool {
    let count = rd32(c, this + PS_NUM_STARTPOINTS) as i32;
    if count <= 0 {
        return false;
    }
    let mut entry = rd32(c, this + PS_STARTPOINTS);
    for _ in 0..count {
        if rd32(c, entry + SP_TYPE) == ty && rd32(c, entry + SP_ARG) == id {
            return true;
        }
        entry = entry.wrapping_add(SP_SIZE);
    }
    false
}

/// `tPathStartpoint* cPathSys_getStartpoint(list, int type, int id)` (0x26b5e0,
/// `PathData_FindMarker`): the first startpoint of that type and id, else the first one, else null.
pub fn find_marker(c: &mut Cpu, this: u32, ty: u32, id: u32) -> u32 {
    let count = rd32(c, this + PS_NUM_STARTPOINTS) as i32;
    if count > 0 {
        let mut entry = rd32(c, this + PS_STARTPOINTS);
        for _ in 0..count {
            if rd32(c, entry + SP_TYPE) == ty && rd32(c, entry + SP_ARG) == id {
                return entry;
            }
            entry = entry.wrapping_add(SP_SIZE);
        }
    }
    if (rd32(c, this + PS_NUM_STARTPOINTS) as i32) > 0 {
        rd32(c, this + PS_STARTPOINTS)
    } else {
        0
    }
}

/// The index of `path` in an array of `count` records of `size` bytes at `array`, or -1.
fn index_of(c: &mut Cpu, this: u32, count_off: u32, array_off: u32, size: u32, path: u32) -> i32 {
    if path != 0 {
        let count = rd32(c, this + count_off) as i32;
        if count > 0 {
            let mut entry = rd32(c, this + array_off);
            for i in 0..count {
                if entry == path {
                    return i;
                }
                entry = entry.wrapping_add(size);
            }
        }
    }
    -1
}

/// `int cPathSys::getTrackPathIndex(cTrackPath*)` (0x26b508): the index of `path` among the track
/// paths, or -1 (also for null).
pub fn get_track_path_index(c: &mut Cpu, this: u32, path: u32) -> i32 {
    index_of(c, this, PS_NUM_TRACK, PS_TRACK, TRACK_PATH_SIZE, path)
}

/// `int cPathSys::getAIPathIndex(cAIPath*)` (0x26b550): the index of `path` among the AI paths,
/// or -1 (also for null).
pub fn get_ai_path_index(c: &mut Cpu, this: u32, path: u32) -> i32 {
    index_of(c, this, PS_NUM_AI, PS_AI, AI_PATH_SIZE, path)
}

/// `int cPathSys_getNearestSessionPoint(list, Vec3* pos)` (0x26b680, `PathData_FindNearestMarker`):
/// the argument of the nearest session startpoint (type 2, non-zero argument) that the mission
/// interface accepts in the current location, or -1. A strictly nearer one replaces the best;
/// the search starts at 1e7.
pub fn find_nearest_marker(c: &mut Cpu, this: u32, pos: u32) -> R<u32> {
    let mut best = rdf(c, NEAREST_START);
    let mut best_id = u32::MAX;
    if (rd32(c, this + PS_NUM_STARTPOINTS) as i32) <= 0 {
        return Ok(best_id);
    }
    let mut i: i32 = 0;
    let mut off: u32 = 0;
    loop {
        let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
        if rd32(c, entry + SP_TYPE) == START_SESSION && rd32(c, entry + SP_ARG) != 0 {
            let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
            let iface = gcall(c, BE_GET_INTERFACE, [be, BE_MISSION])?;
            let app = rd32(c, SSX_APP);
            let game = rd32(c, app + APP_GAME);
            let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
            let id = rd32(c, entry + SP_ARG);
            let section_man = c.read_object::<GameModule, _>(game, |g| g.section_man);
            let location = rd32(c, section_man + SECTION_LOCATION);
            if gcall(c, IS_SESSION_POINT, [iface, id, location])? != 0 {
                let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
                let px = rdf(c, pos);
                let py = rdf(c, pos + 4);
                let pz = rdf(c, pos + 8);
                let ex = rdf(c, entry + SP_POS);
                let ey = rdf(c, entry + SP_POS + 4);
                let ez = rdf(c, entry + SP_POS + 8);
                let (dx, dy, dz) = (ex - px, ey - py, ez - pz);
                let root = ((dx * dx + dy * dy) + dz * dz).sqrt();
                if crate::abi::c_lt_s(c, root, best) {
                    best = root;
                    best_id = rd32(c, entry + SP_ARG);
                }
            }
        }
        i += 1;
        off = off.wrapping_add(SP_SIZE);
        if i >= rd32(c, this + PS_NUM_STARTPOINTS) as i32 {
            break;
        }
    }
    Ok(best_id)
}

// --- Loaders. ----------------------------------------------------------------------------------

/// `int cPathSys::loadCheckpoints(char* cursor)` (0x26b7d8, `PathData_ReadFloatIntPairs`): the
/// count, then per checkpoint a float (the distance, `+4` of the 8-byte record) and an int (the
/// time bonus, `+0`). Returns the bytes consumed. The count is not limited to the list's six
/// slots (as in the game).
pub fn read_float_int_pairs(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    let count = read_int(c, data)?;
    let mut at = data.wrapping_add(4);
    if (count as i32) > 0 {
        let mut bonus = this + PS_CHECKPOINTS;
        let mut dist = this + PS_CHECKPOINTS + 4;
        let mut i: i32 = 0;
        loop {
            ssx3_game_bx::bxstringctor::call_path_data_read_float(c, dist, at)?;
            at = at.wrapping_add(4);
            ssx3_game_bx::bxstringctor::call_path_data_read_int(c, bonus, at)?;
            i += 1;
            at = at.wrapping_add(4);
            dist = dist.wrapping_add(8);
            bonus = bonus.wrapping_add(8);
            if i >= count as i32 {
                break;
            }
        }
    }
    Ok(at.wrapping_sub(data))
}

/// `int cPathSys::loadStartpoints(char* cursor)` (0x26b880, `PathData_ReadMarkers`): reads the
/// startpoint table in place: the count (`+0`), the array pointer (`+4`, into the file, right
/// after the count) and per record its argument, type code, position, direction and the AI and
/// track path indices. The type becomes the position of its code in `kPathStartToUID`
/// (default 0), the indices become pointers into the AI and track path arrays (`+0x24`, `+0x20`).
/// Returns the bytes consumed.
pub fn read_markers(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    let count = read_int(c, data)?;
    let mut at = data.wrapping_add(4);
    wr32(c, this + PS_STARTPOINTS, at);
    wr32(c, this + PS_NUM_STARTPOINTS, count);
    if (count as i32) > 0 {
        let mut i: i32 = 0;
        let mut off: u32 = 0;
        loop {
            let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
            ssx3_game_bx::bxstringctor::call_path_data_read_int(c, entry + SP_ARG, at)?;
            at = at.wrapping_add(4);
            let code = read_int(c, at)?;
            at = at.wrapping_add(4);
            let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
            ssx3_game_bx::bxstringctor::call_path_data_read_vec3(c, entry + SP_POS, at)?;
            at = at.wrapping_add(0xc);
            let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
            ssx3_game_bx::bxstringctor::call_path_data_read_vec3(c, entry + SP_DIR, at)?;
            at = at.wrapping_add(0xc);
            let ai_index = read_int(c, at)?;
            at = at.wrapping_add(4);
            let track_index = read_int(c, at)?;
            at = at.wrapping_add(4);
            // The type: the index of the file's code in the table, else 0.
            let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
            wr32(c, entry + SP_TYPE, 0);
            if rd32(c, START_TO_UID) != code {
                for j in 1..3u32 {
                    if rd32(c, START_TO_UID + 4 * j) == code {
                        let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
                        wr32(c, entry + SP_TYPE, j);
                        break;
                    }
                }
            }
            // The path pointers.
            let entry = rd32(c, this + PS_STARTPOINTS).wrapping_add(off);
            let ai = rd32(c, this + PS_AI).wrapping_add(ai_index << 6);
            wr32(c, entry + SP_AI_PATH, ai);
            let track =
                rd32(c, this + PS_TRACK).wrapping_add(track_index.wrapping_mul(TRACK_PATH_SIZE));
            wr32(c, entry + SP_TRACK_PATH, track);
            i += 1;
            off = off.wrapping_add(SP_SIZE);
            if i >= rd32(c, this + PS_NUM_STARTPOINTS) as i32 {
                break;
            }
        }
    }
    Ok(at.wrapping_sub(data))
}

/// The layout of a path table: where the count and the array pointer live in the path system,
/// the record size, the allocation tag and the vtable the constructors install.
struct PathTable {
    count_off: u32,
    array_off: u32,
    size: u32,
    tag: u32,
    vtable: u32,
    /// The inlined array constructor of one record: adopt it and store its vtable.
    construct: fn(&mut Cpu, u32, u32),
}

fn construct_track_path(c: &mut Cpu, record: u32, vtable: u32) {
    c.object::<TrackPath>(record).core.vtable = vtable;
}

fn construct_ai_path(c: &mut Cpu, record: u32, vtable: u32) {
    c.object::<AiPath>(record).core.vtable = vtable;
}

const TRACK_PATHS: PathTable = PathTable {
    count_off: PS_NUM_TRACK,
    array_off: PS_TRACK,
    size: TRACK_PATH_SIZE,
    tag: TRACK_TAG,
    vtable: TRACK_VTABLE,
    construct: construct_track_path,
};

const AI_PATHS: PathTable = PathTable {
    count_off: PS_NUM_AI,
    array_off: PS_AI,
    size: AI_PATH_SIZE,
    tag: AI_TAG,
    vtable: AI_VTABLE,
    construct: construct_ai_path,
};

/// Read a path table: the count (kept in the path system), a `count * size` byte array allocated
/// under the table's tag (pointer in the path system) whose records are adopted as typed paths
/// with their vtable, then each record read with `Path_Read`. Returns the bytes consumed.
fn read_path_table(c: &mut Cpu, this: u32, data: u32, t: &PathTable) -> R<u32> {
    let PathTable {
        count_off,
        array_off,
        size,
        tag,
        vtable,
        construct,
    } = *t;
    let count = read_int(c, data)?;
    let mut at = data.wrapping_add(4);
    wr32(c, this + count_off, count);
    let array =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, count.wrapping_mul(size), tag, 0, 0)?;
    // The constructors: every record becomes a typed path with its vtable.
    let mut record = array;
    for _ in 0..count {
        construct(c, record, vtable);
        record = record.wrapping_add(size);
    }
    wr32(c, this + array_off, array);
    if (rd32(c, this + count_off) as i32) > 0 {
        let mut i: i32 = 0;
        let mut off: u32 = 0;
        loop {
            let record = rd32(c, this + array_off).wrapping_add(off);
            i += 1;
            let used = ssx3_game_bx::bxstringctor_3::call_path_read(c, record, at)?;
            off = off.wrapping_add(size);
            at = at.wrapping_add(used);
            if i >= rd32(c, this + count_off) as i32 {
                break;
            }
        }
    }
    Ok(at.wrapping_sub(data))
}

/// `int cPathSys::loadTrackPaths(char* data)` (0x26b310, `PathData_ReadTrackPaths`): the track
/// path table (count at `+0x10`, array at `+0x14`, 0x3c bytes a record). Returns the bytes
/// consumed.
pub fn read_track_paths(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    read_path_table(c, this, data, &TRACK_PATHS)
}

/// `int cPathSys::loadAIPaths(char* data)` (0x26b410, `PathData_ReadAIPaths`): the AI path table
/// (count at `+0x8`, array at `+0xc`, 0x40 bytes a record). Returns the bytes consumed.
pub fn read_ai_paths(c: &mut Cpu, this: u32, data: u32) -> R<u32> {
    read_path_table(c, this, data, &AI_PATHS)
}

// --- Static constants. -------------------------------------------------------------------------

/// The 56 four-float constants: (address, bits of x, y, z, w).
const V4_TABLE: [(u32, [u32; 4]); 56] = [
    (0x004d2fb8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000]),
    (0x004d2fc8, [0x3effeeb3, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x004d2fd8, [0x3e04a01b, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x004d2fe8, [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf]),
    (0x004d2ff8, [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0x00000000]),
    (0x004d3008, [0x3e36323c, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x004d3018, [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c]),
    (0x004d3028, [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000]),
    (0x004d3038, [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0x00000000]),
    (0x004d3048, [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517]),
    (0x004d3058, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3068, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d3078, [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd]),
    (0x004d3088, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3098, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d30a8, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d30b8, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d30c8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d30d8, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x004d30e8, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x004d30f8, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x004d3108, [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376]),
    (0x004d3118, [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0x00000000]),
    (0x004d3128, [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0x00000000]),
    (0x004d3138, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3148, [0x3f800000, 0x3f800000, 0x3f4c3255, 0x00000000]),
    (0x004d3158, [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0x00000000]),
    (0x004d3168, [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666]),
    (0x004d3178, [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000]),
    (0x004d3188, [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b]),
    (0x004d3198, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d31a8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d31b8, [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0x00000000]),
    (0x004d31c8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d31d8, [0x3f800000, 0x3ea61cbd, 0x3f800000, 0x00000000]),
    (0x004d31e8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d31f8, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d3208, [0x3f336178, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d3218, [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b]),
    (0x004d3228, [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255]),
    (0x004d3238, [0x3f800000, 0x3f800000, 0x3f4c386d, 0x00000000]),
    (0x004d3248, [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1]),
    (0x004d3258, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3268, [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd]),
    (0x004d3278, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d3288, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d3298, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d32a8, [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309]),
    (0x004d32b8, [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77]),
    (0x004d32c8, [0x3f800000, 0x3f800000, 0x3f4cccab, 0x00000000]),
    (0x004d32d8, [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0x00000000]),
    (0x004d32e8, [0x3f800000, 0x3f6db329, 0x3eae1262, 0x00000000]),
    (0x004d32f8, [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd]),
    (0x004d3308, [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978]),
    (0x004d3318, [0x3f800000, 0x00000000, 0x3f800000, 0x00000000]),
    (0x004d3328, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
];
/// The four three-float vectors: (address, bits of x, y, z).
const V3_TABLE: [(u32, [u32; 3]); 4] = [
    (0x004d3338, [0x3f800000, 0x00000000, 0x3f000000]),
    (0x004d3348, [0x3f000000, 0x00000000, 0x00000000]),
    (0x004d3358, [0x00000000, 0x3f000000, 0x3f800000]),
    (0x004d3368, [0x00000000, 0x00000000, 0x3f000000]),
];
const NINE: [u32; 9] = [
    0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000, 0x3f000000, 0x3f000000, 0x3f4ccccd, 0x3e99999a,
    0x3f4ccccd,
];

/// `void PathData_StaticInit(int initialize, int priority)` (0x26bae8): the unit's g++ static
/// initialiser. Only for `initialize != 0` and priority 0xffff: builds the 56 four-float
/// colour constants (`0x4d2fb8..0x4d3328`), the four three-float vectors, the nine floats at
/// `0x4d3378` and the key `D_004A5158` (-1 in both fields; the second word is left alone).
pub fn static_init(c: &mut Cpu, initialize: u32, priority: u32) {
    if priority != INIT_PRIORITY || initialize == 0 {
        return;
    }
    for (at, v) in V4_TABLE {
        for (k, w) in v.into_iter().enumerate() {
            wr32(c, at + 4 * k as u32, w);
        }
    }
    for (at, v) in V3_TABLE {
        for (k, w) in v.into_iter().enumerate() {
            wr32(c, at + 4 * k as u32, w);
        }
    }
    for (k, w) in NINE.into_iter().enumerate() {
        wr32(c, 0x004d_3378 + 4 * k as u32, w);
    }
    wr32(c, STATIC_KEY, 0xffff_ffff);
}

/// `PathData_GlobalCtors` (0x26c438): the unit's constructor stub, `PathData_StaticInit(1, 0xffff)`.
/// Returns what the initialiser left in `v0`.
pub fn global_ctors(c: &mut Cpu) -> R<u32> {
    call_static_init(c, 1, INIT_PRIORITY)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_has_marker(c: &mut Cpu) {
    adapt(c, e_has_marker)
}

fn e_has_marker(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(has_marker(c, a.w(0), a.w(1), a.w(2)) as u32))
}

fn a_find_marker(c: &mut Cpu) {
    adapt(c, e_find_marker)
}

fn e_find_marker(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(find_marker(c, a.w(0), a.w(1), a.w(2))))
}

fn a_read_float_int_pairs(c: &mut Cpu) {
    adapt(c, e_read_float_int_pairs)
}

fn e_read_float_int_pairs(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_float_int_pairs(c, a.w(0), a.w(1))?))
}

fn a_get_track_path_index(c: &mut Cpu) {
    adapt(c, e_get_track_path_index)
}

fn e_get_track_path_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_track_path_index(c, a.w(0), a.w(1)) as u32))
}

fn a_get_ai_path_index(c: &mut Cpu) {
    adapt(c, e_get_ai_path_index)
}

fn e_get_ai_path_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_ai_path_index(c, a.w(0), a.w(1)) as u32))
}

fn a_read_markers(c: &mut Cpu) {
    adapt(c, e_read_markers)
}

fn e_read_markers(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_markers(c, a.w(0), a.w(1))?))
}

fn a_read_track_paths(c: &mut Cpu) {
    adapt(c, e_read_track_paths)
}

fn e_read_track_paths(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_track_paths(c, a.w(0), a.w(1))?))
}

fn a_read_ai_paths(c: &mut Cpu) {
    adapt(c, e_read_ai_paths)
}

fn e_read_ai_paths(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_ai_paths(c, a.w(0), a.w(1))?))
}

fn a_find_nearest_marker(c: &mut Cpu) {
    adapt(c, e_find_nearest_marker)
}

fn e_find_nearest_marker(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(find_nearest_marker(c, a.w(0), a.w(1))?))
}

/// `PathData_DebugPrintfStub` (0x26baa8): a variadic do-nothing that returns its first argument
/// (the old body only spilled the other argument registers to its own frame).
fn a_debug_printf_stub(c: &mut Cpu) {
    adapt(c, e_debug_printf_stub)
}

fn e_debug_printf_stub(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(arg(c, 0)))
}

fn a_static_init(c: &mut Cpu) {
    adapt(c, e_static_init)
}

fn e_static_init(c: &mut Cpu, a: &Args) -> Done {
    static_init(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_global_ctors(c: &mut Cpu) {
    adapt(c, e_global_ctors)
}

fn e_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(global_ctors(c)?))
}

/// `Path_InitFields` (0x26c410) and `Path_ReadField` (0x26c418): empty methods.
fn a_empty(c: &mut Cpu) {
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// PathData_GetTrackPathIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_track_path_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026b508;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_track_path_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = get_track_path_index(c, x0, x1);
        set_ret(c, r as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_GetAIPathIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_ai_path_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026b550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_ai_path_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = get_ai_path_index(c, x0, x1);
        set_ret(c, r as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_FindMarker called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_marker(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026b5e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_marker)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = find_marker(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026bae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_static_init)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        static_init(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_b598, a_has_marker, "PathData_HasMarker"),
    (0x0026_b5e0, a_find_marker, "PathData_FindMarker"),
    (
        0x0026_b7d8,
        a_read_float_int_pairs,
        "PathData_ReadFloatIntPairs",
    ),
    (
        0x0026_b508,
        a_get_track_path_index,
        "PathData_GetTrackPathIndex",
    ),
    (0x0026_b550, a_get_ai_path_index, "PathData_GetAIPathIndex"),
    (0x0026_b880, a_read_markers, "PathData_ReadMarkers"),
    (0x0026_b310, a_read_track_paths, "PathData_ReadTrackPaths"),
    (0x0026_b410, a_read_ai_paths, "PathData_ReadAIPaths"),
    (
        0x0026_b680,
        a_find_nearest_marker,
        "PathData_FindNearestMarker",
    ),
    (0x0026_baa8, a_debug_printf_stub, "PathData_DebugPrintfStub"),
    (0x0026_bae8, a_static_init, "PathData_StaticInit"),
    (0x0026_c438, a_global_ctors, "PathData_GlobalCtors"),
    (0x0026_c410, a_empty, "Path_InitFields"),
    (0x0026_c418, a_empty, "Path_ReadField"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, put_words};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// Gate, counters and scripts of the fake callees.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x5d00_0001;
    /// The address the faked `operator new` answers with.
    const NEW_ANSWER: u32 = DATA + 0x5004;
    /// `Path_Read`: call counter and the script of the sizes it answers.
    const PR_N: u32 = DATA + 0x5008;
    const PR_SCRIPT: u32 = DATA + 0x5020;
    /// The BE calls: the session check's counter and the bit script of its answers.
    const SS_N: u32 = DATA + 0x500c;
    const SS_BITS: u32 = DATA + 0x5010;
    /// The path system, the startpoints, the file, the AI and track path arrays, the memory the
    /// faked allocator hands out.
    const SELF: u32 = DATA + 0x100;
    const ENTRIES: u32 = DATA + 0x400;
    const FILE: u32 = DATA + 0x1000;
    const AIS: u32 = DATA + 0x2000;
    const TRACKS: u32 = DATA + 0x3000;
    const NEWMEM: u32 = DATA + 0x4000;
    /// The position, and the `SSXApp` chain (app, game, section manager).
    const POS: u32 = DATA + 0x200;
    const APP: u32 = DATA + 0x7000;
    const GAME: u32 = DATA + 0x7100;
    const SECMAN: u32 = DATA + 0x7200;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 10] = [
            0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 0.001, 100.0, -77.25, 127.0,
        ];
        if r.next_u32() % 7 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `operator new`: answers `NEW_ANSWER`.
    fn fake_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(NEW_ANSWER);
        answer(c, v);
    }

    /// `Path_Read`: the sizes of the script, by call index.
    fn fake_path_read(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PR_N);
        c.bus.write32(PR_N, n + 1);
        let v = c.bus.read32(PR_SCRIPT + 4 * (n % 8));
        answer(c, v);
    }

    fn fake_be_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, DATA + 0x7300);
    }

    fn fake_be_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, DATA + 0x7400);
    }

    /// `isSessionPoint`: the bits of the script, by call index.
    fn fake_session(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(SS_N);
        c.bus.write32(SS_N, n + 1);
        let v = (c.bus.read32(SS_BITS) >> (n % 32)) & 1;
        answer(c, v);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 5] = [
            (0x0031_7e30, fake_new),
            (0x0026_a180, fake_path_read),
            (0x0014_dc80, fake_be_instance),
            (0x0014_dd58, fake_be_interface),
            (0x0015_4630, fake_session),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// `count` startpoints at `ENTRIES` (types and ids from small sets, so that queries hit and
    /// miss), the path system pointing at them; `count` may be zero or negative.
    fn startpoints(c: &mut Cpu, r: &mut Rng, count: u32, ids: &[u32]) {
        put32(c, SELF + PS_NUM_STARTPOINTS, count);
        put32(c, SELF + PS_STARTPOINTS, ENTRIES);
        for i in 0..6 {
            let e = ENTRIES + i * SP_SIZE;
            put32(c, e + SP_ARG, pick(r, ids));
            put32(c, e + SP_TYPE, pick(r, &[0, 1, 2, 2]));
        }
    }

    const COUNTS: [u32; 7] = [0, 1, 2, 3, 6, 5, 0xffff_ffff];

    /// No, negative and positive counts; a hit at the first, a later and the last startpoint,
    /// the type or only the id matching, no hit.
    #[test]
    fn has_marker_boundary() {
        store_v0!(t, a_has_marker);
        run(t, 0x0026_b598, SEEDS, &|c, r, _| {
            {
                let n = pick(r, &COUNTS);
                startpoints(c, r, n, &[0, 1, 2, 5]);
            }
            let ty = pick(r, &[0, 1, 2, 3]);
            let id = pick(r, &[0, 1, 2, 5, 7]);
            args(c, &[SELF, ty, id]);
        });
    }

    /// As `has_marker`; the first startpoint comes back for a query that misses (count
    /// positive), null for none.
    #[test]
    fn find_marker_boundary() {
        store_v0!(t, a_find_marker);
        run(t, 0x0026_b5e0, SEEDS, &|c, r, _| {
            {
                let n = pick(r, &COUNTS);
                startpoints(c, r, n, &[0, 1, 2, 5]);
            }
            let ty = pick(r, &[0, 1, 2, 3]);
            let id = pick(r, &[0, 1, 2, 5, 7]);
            args(c, &[SELF, ty, id]);
        });
    }

    /// The path system with `count` records of `size` bytes at `array`; the query is null, a
    /// record (first, later, last), or an address that is none of them.
    fn path_index_fixture(c: &mut Cpu, r: &mut Rng, count_off: u32, array_off: u32, size: u32) {
        let count = pick(r, &COUNTS);
        let array = pick(r, &[AIS, TRACKS]);
        put32(c, SELF + count_off, count);
        put32(c, SELF + array_off, array);
        let k = r.next_u32() % 6;
        let path = match r.next_u32() % 5 {
            0 => 0,
            1 => array + k * size,
            2 => array + k * size + 4,
            3 => array,
            _ => array + 5 * size,
        };
        args(c, &[SELF, path]);
    }

    #[test]
    fn get_track_path_index_boundary() {
        store_v0!(t, a_get_track_path_index);
        run(t, 0x0026_b508, SEEDS, &|c, r, _| {
            path_index_fixture(c, r, PS_NUM_TRACK, PS_TRACK, TRACK_PATH_SIZE);
        });
    }

    #[test]
    fn get_ai_path_index_boundary() {
        store_v0!(t, a_get_ai_path_index);
        run(t, 0x0026_b550, SEEDS, &|c, r, _| {
            path_index_fixture(c, r, PS_NUM_AI, PS_AI, AI_PATH_SIZE);
        });
    }

    /// Counts 0, 1, 3, 6 and negative; the real readers copy the floats and ints; the result is
    /// the byte count.
    #[test]
    fn read_float_int_pairs_boundary() {
        store_v0!(t, a_read_float_int_pairs);
        run(t, 0x0026_b7d8, SEEDS, &|c, r, _| {
            elf_image(c);
            let count = pick(r, &[0, 1, 3, 6, 6, 0xffff_fffe]);
            put32(c, FILE, count);
            for i in 0..14 {
                let v = if i % 2 == 0 { rf(r) } else { r.next_u32() };
                put32(c, FILE + 4 + 4 * i, v);
            }
            args(c, &[SELF, FILE]);
        });
    }

    /// Counts 0, 1, 2, 3 and negative; every type code (the three table entries and an unknown
    /// one); small, large and wrapping path indices. The records overlay the file, as in the
    /// game, so the readers' in-place case is the usual one.
    #[test]
    fn read_markers_boundary() {
        store_v0!(t, a_read_markers);
        run(t, 0x0026_b880, SEEDS, &|c, r, _| {
            elf_image(c);
            put_words(c, START_TO_UID, &[0xffff_ffff, 0, 1]);
            put32(c, SELF + PS_AI, AIS);
            put32(c, SELF + PS_TRACK, TRACKS);
            let count = pick(r, &[0, 1, 2, 3, 3, 0xffff_ffff]);
            put32(c, FILE, count);
            for i in 0..3 {
                let e = FILE + 4 + i * SP_SIZE;
                put32(c, e, pick(r, &[0, 1, 2, 9]));
                put32(c, e + 4, pick(r, &[0xffff_ffff, 0, 1, 7, 1, 0]));
                for k in 0..6 {
                    let v = rf(r);
                    put32(c, e + 8 + 4 * k, v);
                }
                let idx = [0, 1, 2, 3, 0x0400_0000, 0xffff_ffff];
                put32(c, e + 0x20, pick(r, &idx));
                put32(c, e + 0x24, pick(r, &idx));
            }
            args(c, &[SELF, FILE]);
        });
    }

    /// The table fixture: the count word in the file, the allocation answer, the `Path_Read`
    /// sizes; counts 0..4 (a negative count would run the constructor loop 2^32 times).
    fn table_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, FILE, pick(r, &[0, 1, 2, 4, 3]));
        put32(c, NEW_ANSWER, NEWMEM);
        for i in 0..8 {
            put32(c, PR_SCRIPT + 4 * i, pick(r, &[4, 8, 0x10, 0x24, 0]));
        }
        args(c, &[SELF, FILE]);
    }

    /// Zero (no constructors, no reads), one and several paths; the vtable words and the sizes.
    #[test]
    fn read_track_paths_boundary() {
        store_v0!(t, a_read_track_paths);
        run(t, 0x0026_b310, SEEDS, &|c, r, _| table_fixture(c, r));
    }

    #[test]
    fn read_ai_paths_boundary() {
        store_v0!(t, a_read_ai_paths);
        run(t, 0x0026_b410, SEEDS, &|c, r, _| table_fixture(c, r));
    }

    /// Zero, negative and several startpoints; types 1 and 2, zero and non-zero ids; the session
    /// check answers by a bit script (all, none, mixed); positions with ordinary values and
    /// random bits (nearer, equal, farther than the best; the best starting at 1e7 or smaller).
    #[test]
    fn find_nearest_marker_boundary() {
        store_v0!(t, a_find_nearest_marker);
        run(t, 0x0026_b680, 600, &|c, r, _| {
            elf_image(c);
            arm(c);
            {
                let n = pick(r, &COUNTS);
                startpoints(c, r, n, &[0, 1, 2, 5, 7]);
            }
            for i in 0..6 {
                let e = ENTRIES + i * SP_SIZE;
                put32(c, e + SP_TYPE, pick(r, &[1, 2, 2, 2]));
                for k in 0..3 {
                    let v = rf(r);
                    put32(c, e + SP_POS + 4 * k, v);
                }
            }
            for k in 0..3 {
                let v = rf(r);
                put32(c, POS + 4 * k, v);
            }
            put32(
                c,
                NEAREST_START,
                pick(r, &[0x4b18_9680, 0x4b18_9680, 0x3f00_0000, 0x7fc0_0000]),
            );
            put32(c, SSX_APP, APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_SECTION_MAN, SECMAN);
            put32(c, SECMAN + SECTION_LOCATION, r.next_u32());
            put32(c, SS_BITS, {
                let x = r.next_u32();
                pick(r, &[0xffff_ffff, 0, x, 0x5555_5555])
            });
            args(c, &[SELF, POS]);
        });
    }

    #[test]
    fn debug_printf_stub_boundary() {
        store_v0!(t, a_debug_printf_stub);
        run(t, 0x0026_baa8, 40, &|c, r, _| {
            let v = r.next_u32();
            args(c, &[v, r.next_u32(), r.next_u32()]);
        });
    }

    /// Initialise with the priority, without initialising, and with another priority; the
    /// game's image is loaded, so the old body reads its literal pool.
    #[test]
    fn static_init_boundary() {
        run(a_static_init, 0x0026_bae8, 60, &|c, r, seed| {
            elf_image(c);
            c.bus.write32(0x0049_e7cc, NINE[7]);
            crate::difftest::colour_pool(c, 0x0049_e6b8, |k| V4_TABLE[k / 4].1[k % 4]);
            let (init, prio) = match seed % 4 {
                0 | 1 => (pick(r, &[1, 5, 0xffff_ffff]), INIT_PRIORITY),
                2 => (0, INIT_PRIORITY),
                _ => (1, pick(r, &[0, 1, 0xfffe, 0x1_0000, 0xffff_0000])),
            };
            args(c, &[init, prio]);
        });
    }

    /// The stub calls `PathData_StaticInit(1, 0xffff)` (the real body runs on both sides).
    #[test]
    fn global_ctors_boundary() {
        run(a_global_ctors, 0x0026_c438, 40, &|c, _, _| {
            elf_image(c);
        });
    }

    #[test]
    fn init_fields_boundary() {
        run(a_empty, 0x0026_c410, 20, &|_, _, _| {});
    }

    #[test]
    fn read_field_boundary() {
        run(a_empty, 0x0026_c418, 20, &|_, _, _| {});
    }
}
