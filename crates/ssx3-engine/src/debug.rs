//! Status lines and machine dumps.

use ssx3_ps2::Cpu;

/// One-line status summary.
pub fn status(c: &Cpu) -> String {
    format!(
        "frame {} cycles {}M jobs {} prims {}",
        ssx3_ps2::mr!(c).sched.frames,
        c.now().cycles() / 1_000_000,
        ssx3_ps2::mr!(c).jobs.pending(),
        ssx3_ps2::mr!(c).hw.gs.prims_drawn(),
    )
}

/// Multi-line dump: the registers where the machine stopped and a heuristic backtrace (words
/// on the stack that are return addresses into translated code).
pub fn dump(c: &Cpu) -> String {
    let (pc, ra, sp) = (c.pc, c.g[31][0] as u32, c.g[29][0] as u32);
    let mut out = format!(
        "  job {} pc {pc:#x} ra {ra:#x} sp {sp:#x} pending jobs {}\n",
        ssx3_ps2::mr!(c).kernel.current,
        ssx3_ps2::mr!(c).jobs.pending()
    );
    let mut bt = Vec::new();
    for i in 0..512u32 {
        let v = c.bus.ram_u32(sp.wrapping_add(i * 4));
        if (0x0010_0000..0x0042_e590).contains(&v) && v & 3 == 0 && ssx3_ps2::machine::has_code(v) {
            let call = c.bus.ram_u32(v - 8);
            if call >> 26 == 3 || (call >> 26 == 0 && call & 63 == 9) {
                bt.push(format!("{v:x}"));
            }
        }
        if bt.len() >= 16 {
            break;
        }
    }
    out += &format!("    stack: {}\n", bt.join(" "));
    out
}
