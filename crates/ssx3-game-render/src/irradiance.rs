//! `irradiance` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-irradiance-1`): the irradiance database loader.
//!
//! `Irradiance_Load` (0x0038_acd0, `cIrradianceDataBase_Load`): load the irradiance file, read its
//! item count, allocate the `count * 8`-byte index table (`IrradianceNames`) and the
//! `count * 0xa0`-byte sample array (`IrradianceArray`), copy both out of the loaded image and
//! release the file buffer. The four database fields stay in guest RAM at the original object
//! layout (`+0` file, `+4` count, `+8` samples, `+0xc` index) and are read back at the old body's
//! points because the callees and aliasing stores can change them. The three file/tag globals stay
//! at their absolute addresses. Calls into code that is still register-level stay `gcall` calls by
//! address with their original arguments, so the call logs match the generated body's.
//!
//! The two sizes reproduce the compiled `n << 3` and the `mult` low word (`n * 0xa0`), including
//! wrapping and signed-low-word behaviour when the file count is unusual. Not reproduced on
//! purpose: cycle charges, the guest stack frame and its saved registers, the `mult` LO/HI
//! scratch words, stale argument lanes for callees that ignore them, and `f12`/`f13` leftovers
//! (untouched by both bodies). Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `FILE_load(name, 0x100)` (0x003e_18c8).
const FILE_LOAD: u32 = 0x003e_18c8;
/// `operator_new__FUi(size, tag, flags, 0)` (0x0031_7e30).
const OPERATOR_NEW: u32 = 0x0031_7e30;
/// `cMemMan_free(ptr)` (0x0031_7e98).
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `D_00492E68`: the irradiance data file path.
const IRRADIANCE_DATA_PATH: u32 = 0x0049_2e68;
/// `D_00492E80`: the index-table allocation tag (`IrradianceNames`).
const IRRADIANCE_NAMES_TAG: u32 = 0x0049_2e80;
/// `D_00492E90`: the sample-array allocation tag (`IrradianceArray`).
const IRRADIANCE_ARRAY_TAG: u32 = 0x0049_2e90;

/// File flags passed to `FILE_load`.
const FILE_LOAD_FLAGS: u32 = 0x100;
/// The sample allocation flags (`0x2000000`), zero for the index allocation.
const SAMPLE_ALLOC_FLAGS: u32 = 0x0200_0000;
/// Index entry size (`8`) and sample entry size (`0xa0`).
const INDEX_ENTRY_SIZE: u32 = 8;
const SAMPLE_ENTRY_SIZE: u32 = 0xa0;

/// `cIrradianceDataBase` fields.
const DB_FILE: u32 = 0x00;
const DB_COUNT: u32 = 0x04;
const DB_SAMPLES: u32 = 0x08;
const DB_INDEX: u32 = 0x0c;

// --- Irradiance_Load (0x0038acd0). -------------------------------------------------------------

/// `void cIrradianceDataBase_Load(cIrradianceDataBase* db)` (0x0038acd0): load the irradiance
/// image, allocate its index and sample blocks, copy both from `file + 4` and free the file
/// image when its pointer is non-null. Leaves the last callee's `v0` in place (void function).
pub fn irradiance_load(c: &mut Cpu, db: u32) -> R<()> {
    let file = gcall(c, FILE_LOAD, [IRRADIANCE_DATA_PATH, FILE_LOAD_FLAGS])?;
    c.sw(db.wrapping_add(DB_FILE), file as u64);

    let n = c.lw(file) as u32;
    let src = file.wrapping_add(4);
    let index_size = n.wrapping_mul(INDEX_ENTRY_SIZE);
    let sample_size = n.wrapping_mul(SAMPLE_ENTRY_SIZE);
    c.sw(db.wrapping_add(DB_COUNT), n as u64);

    let index = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        index_size,
        IRRADIANCE_NAMES_TAG,
        0,
        0,
    )?;
    let src2 = src.wrapping_add(index_size);
    c.sw(db.wrapping_add(DB_INDEX), index as u64);

    let samples = gcall(
        c,
        OPERATOR_NEW,
        [sample_size, IRRADIANCE_ARRAY_TAG, SAMPLE_ALLOC_FLAGS, 0],
    )?;
    // The old delay slot reloads the index pointer before storing the samples pointer.
    let index_ptr = c.lw(db.wrapping_add(DB_INDEX)) as u32;
    c.sw(db.wrapping_add(DB_SAMPLES), samples as u64);
    ssx3_game_lib::memory::call_memcpy_a(c, index_ptr, src, index_size)?;

    let samples_ptr = c.lw(db.wrapping_add(DB_SAMPLES)) as u32;
    ssx3_game_lib::memory::call_memcpy_a(c, samples_ptr, src2, sample_size)?;

    let file_ptr = c.lw(db.wrapping_add(DB_FILE)) as u32;
    if file_ptr != 0 {
        gcall(c, EA_MEM_FREE, [file_ptr])?;
    }
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_irradiance_load(c: &mut Cpu) {
    let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
    let r = irradiance_load(c, arg(c, 0));
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Irradiance_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_irradiance_load(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038acd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_irradiance_load)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = irradiance_load(c, x0);
        if r.is_ok() {
            c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0038_acd0, a_irradiance_load, "Irradiance_Load")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `irradiance`).
    const GATE: u32 = DATA + 0x3830;
    const MAGIC: u32 = 0x5e25_0014;

    const ENTRY: u32 = 0x0038_acd0;

    // This module's private fixture range: DATA + 0xbc0000 .. 0xc00000.
    const FIX: u32 = DATA + 0xbc_0000;
    const RESULT: u32 = FIX;
    const CALL_COUNT: u32 = FIX + 0x10;
    const ALLOC_COUNT: u32 = FIX + 0x14;
    const FILE_RESULT: u32 = FIX + 0x18;
    const UNWIND_AT: u32 = FIX + 0x1c;
    const ALLOC0: u32 = FIX + 0x20;
    const ALLOC1: u32 = FIX + 0x24;
    const DB: u32 = FIX + 0x100;
    const FILE_BUF: u32 = FIX + 0x1000;
    const INDEX_BUF: u32 = FIX + 0x4000;
    const SAMPLE_BUF: u32 = FIX + 0x8000;
    const UNWIND_PC: u32 = 0xdead_ff00;
    const COPY_LIMIT: u32 = 0x400;

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CALL_COUNT);
        c.bus.write32(CALL_COUNT, n + 1);
        n
    }

    fn finish_fake(c: &mut Cpu, index: u32, v0: u32) {
        c.g[V0][0] = sx(v0);
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// `FILE_load(path, flags)`: answers the configured file pointer (zero for the no-file path).
    fn fake_file_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_file_load));
        }
        let idx = next_call(c);
        let file = c.bus.read32(FILE_RESULT);
        finish_fake(c, idx, file);
    }

    /// `operator_new__FUi(size, tag, flags, d)`: answers the configured index/sample buffers.
    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_operator_new));
        }
        let idx = next_call(c);
        let which = c.bus.read32(ALLOC_COUNT);
        c.bus.write32(ALLOC_COUNT, which + 1);
        let ptr = if which == 0 {
            c.bus.read32(ALLOC0)
        } else {
            c.bus.read32(ALLOC1)
        };
        finish_fake(c, idx, ptr);
    }

    /// `func_0041605C(dst, src, n)`: copies `min(n, COPY_LIMIT)` bytes and answers `dst`.
    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_memcpy));
        }
        let idx = next_call(c);
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let len = (c.g[A2][0] as u32).min(COPY_LIMIT);
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        finish_fake(c, idx, dst);
    }

    /// `cMemMan_free(ptr)`: answers `ptr` (the old body leaves the last callee's `v0`).
    fn fake_ea_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_ea_mem_free));
        }
        let idx = next_call(c);
        let ptr = c.g[A0][0] as u32;
        finish_fake(c, idx, ptr);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x003e_18c8, fake_file_load, prev_cell(fake_file_load));
            hook(0x0031_7e30, fake_operator_new, prev_cell(fake_operator_new));
            hook(0x0041_605c, fake_memcpy, prev_cell(fake_memcpy));
            hook(0x0031_7e98, fake_ea_mem_free, prev_cell(fake_ea_mem_free));
        });
    }

    fn new_entry(c: &mut Cpu) {
        a_irradiance_load(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Branches reached over the 112 seeds (14 classes, 8 seeds each):
    /// - file pointer zero: the final reload skips `cMemMan_free` (class 0; `n` read from address 0
    ///   as the old body does);
    /// - file pointer non-zero: `cMemMan_free` is called (classes 1..13), including zero count and
    ///   sizes (class 1), counts 1..8 (classes 2, 3, 4, 8..13), index-size wrap `0x2000_0001`
    ///   (class 5), negative count and both size sign/wrap cases `0xffff_ffff` / `0x3fff_ffff`
    ///   (classes 6, 7);
    /// - unwinds after each of the six calls (classes 8..13 unwind at call index 0..5), so every
    ///   call-return guard and its early exit is reached;
    /// - the fake answers and copies also exercise both allocation pointers, both copy calls and
    ///   the non-null free call.
    #[test]
    fn irradiance_load_boundary() {
        install_fakes();
        fakes::boundary(new_entry, 112, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
            c.pc = ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.bus.write32(GATE, MAGIC);
            c.bus.write64(RESULT, 0);
            c.bus.write32(CALL_COUNT, 0);
            c.bus.write32(ALLOC_COUNT, 0);
            c.bus.write32(UNWIND_AT, u32::MAX);
            c.bus.write32(ALLOC0, INDEX_BUF);
            c.bus.write32(ALLOC1, SAMPLE_BUF);

            let cls = seed % 14;
            let within = seed / 14;

            fill(c, &mut r, DB - 8, 8);
            fill(c, &mut r, FILE_BUF - 0x10, 0x520 / 4);
            fill(c, &mut r, INDEX_BUF, COPY_LIMIT / 4);
            fill(c, &mut r, SAMPLE_BUF, COPY_LIMIT / 4);

            let (file, n) = match cls {
                0 => (0u32, 0u32),
                1 => (FILE_BUF, 0u32),
                2 => (FILE_BUF, 1 + within % 4),
                3 => (FILE_BUF, 1 + within % 8),
                4 => (FILE_BUF, 2),
                5 => (FILE_BUF, 0x2000_0001),
                6 => (FILE_BUF, 0xffff_ffff),
                7 => (FILE_BUF, 0x3fff_ffff),
                8..=13 => (FILE_BUF, 1 + within % 3),
                _ => unreachable!(),
            };
            c.bus.write32(FILE_RESULT, file);
            if file == 0 {
                c.bus.write32(0, 0);
            } else {
                c.bus.write32(FILE_BUF, n);
            }
            if (8..=13).contains(&cls) {
                c.bus.write32(UNWIND_AT, (cls - 8) as u32);
            }

            let high = match within % 3 {
                0 => 0u64,
                1 => 0xdead_beef_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = high | DB as u64;
        });
    }
}
