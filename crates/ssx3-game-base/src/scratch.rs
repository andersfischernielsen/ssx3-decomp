//! Guest memory lent to a pointer-taking callee: the one place typed code still takes space on
//! the guest stack (#408).
//!
//! A typed function keeps its locals in Rust. Only a buffer whose address a callee needs (it
//! reads it, fills it, or passes it on) is guest memory, and it comes from [`lend`]: `bytes`
//! below the stack pointer, 16-byte aligned, for the time of `f`. These are boundary views:
//! they go when the callee takes Rust values (#412) and guest RAM itself goes (#403).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::SP, sx};

/// Run `f` with `bytes` of guest memory below the stack pointer (16-byte aligned) and its
/// address; the stack pointer is put back afterwards, whatever `f` returns.
#[inline]
pub fn lend<R>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R) -> R {
    let sp = c.g[SP][0];
    let at = (sp as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(at);
    let r = f(c, at);
    c.g[SP][0] = sp;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lend_aligns_below_sp_and_puts_it_back() {
        let mut c = Cpu::detached();
        c.g[SP][0] = sx(0x0100_0008);
        let at = lend(&mut *c, 0x18, |c, at| {
            assert_eq!(c.g[SP][0] as u32, at);
            at
        });
        assert_eq!(at, 0x00ff_fff0);
        assert_eq!(c.g[SP][0] as u32, 0x0100_0008);
        let nested = lend(&mut *c, 0x10, |c, outer| {
            lend(c, 0x20, |_, inner| (outer, inner))
        });
        assert_eq!(nested, (0x00ff_fff0, 0x00ff_ffd0));
        assert_eq!(lend(&mut *c, 0x10, |_, _| Err::<(), u8>(7)), Err(7));
        assert_eq!(c.g[SP][0] as u32, 0x0100_0008);
    }
}
