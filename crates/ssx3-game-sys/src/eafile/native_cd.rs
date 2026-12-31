//! `EAFile_CdInit` (0x3e4040) for the native file layer.

use super::*;

/// The start of the disc without a drive. Native opens go by name and never ask the CD table, so
/// it stays empty. What is left is the time the directory walk took, in which due events run, the
/// remount task, and the answer: any count but 0 makes the disc the file system in use.
pub fn native_cd_init(c: &mut Cpu) {
    guest_ret(c, |c| {
        // The walk read twenty sectors on the retail disc and waited 480 scanlines after each.
        for _ in 0..20 {
            delay(c, 480)?;
        }
        crate::ealib::call_adapt_timer_add_callback(c, EA_FILE_CD_REMOUNT, 0, 0)?;
        Ok(Some(1))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_delivers_twenty_separate_waits() {
        use crate::waits::testing::{LINE, watch};
        let mut c = crate::difftest::fresh();
        let w = watch(&mut c, 480 * LINE, |_, _| {}, native_cd_init);
        assert!(w.halts.is_empty());
        assert_eq!(w.events.len(), 20);
        for (i, &(time, pc)) in w.events.iter().enumerate() {
            assert_eq!((time, pc), ((i as u64 + 1) * 8_979_360, 0x003e_35b0));
        }
        assert_eq!(c.g[ssx3_ee_rt::cpu::reg::V0][0], 1);
    }
}
