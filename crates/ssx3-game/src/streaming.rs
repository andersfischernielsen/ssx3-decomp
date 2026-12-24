//! Work package E6, file and stream I/O: native in
//! `ssx3_game_sys::{ea_stream_file, snd_lookup}` and `ssx3_game_sound::path_platform`.

use ssx3_ee_rt::funcs::GuestFn;

/// `EAFile_PlatformRead`, which `native_files` falls back to.
pub use ssx3_game_sys::ea_stream_file::platform_read_adapter as eafile_platform_read;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
mod tests {
    use crate::call::{JOB_RA, Unwound, gcall};
    use crate::difftest::{DATA, SP, fresh};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, RA, T0};
    use std::sync::Mutex;

    const PLATFORM_OPEN: u32 = 0x003e_3208;
    const PLATFORM_READ: u32 = 0x003e_3350;
    const COMPLETE_REQUEST: u32 = 0x003d_e420;
    const CD_READ: u32 = 0x003e_4648;
    const DEFAULT_DEVICE: u32 = 0x0045_0c44;

    /// `EAFile_PlatformRead`'s frame, and where it returns from the call it makes.
    const READ_FRAME: u32 = 0x10;
    const READ_RET: u32 = 0x003e_33a0;
    /// Where a call that switches guest threads ends up.
    const SWITCHED: u32 = 0xdead_0000;

    const PATH: u32 = DATA;
    const HANDLE: u32 = DATA + 0x40;
    const FIRST: u32 = DATA + 0x100;
    const SECOND: u32 = DATA + 0x200;

    /// A call the read made: the function, `a0`, `t0`, `ra` and `sp`, and the word at `sp`.
    #[derive(Debug, PartialEq)]
    struct Call {
        target: u32,
        a0: u32,
        t0: u32,
        ra: u32,
        sp: u32,
        saved: u32,
    }

    static CALLS: Mutex<Vec<Call>> = Mutex::new(Vec::new());

    const SP_REG: usize = ssx3_ee_rt::cpu::reg::SP;

    fn note(c: &mut Cpu, target: u32) {
        let [a0, t0, ra, sp] = [A0, T0, RA, SP_REG].map(|r| c.g[r][0] as u32);
        let saved = c.bus.read32(sp);
        CALLS.lock().unwrap().push(Call {
            target,
            a0,
            t0,
            ra,
            sp,
            saved,
        });
    }

    /// The completion: the first one starts another read, as a file callback can; the third
    /// switches threads.
    fn complete(c: &mut Cpu) {
        note(c, COMPLETE_REQUEST);
        let n = CALLS.lock().unwrap().len();
        let ra = c.g[RA][0];
        if n == 1 {
            let handle = c.bus.read32(HANDLE);
            assert_eq!(
                gcall(c, PLATFORM_READ, [handle, SECOND, 4, 4]).ok(),
                Some(1)
            );
            // Queued: it runs after this completion, not inside it.
            assert_eq!(CALLS.lock().unwrap().len(), 1);
            assert_eq!(c.bus.read32(SECOND), 0);
        }
        c.pc = if n == 3 { SWITCHED } else { ra as u32 };
    }

    fn cd_read(c: &mut Cpu) {
        note(c, CD_READ);
        c.pc = SWITCHED;
    }

    /// `EAFile_PlatformRead` as it is installed in the game, with the native file layer in front:
    /// a native file's read and one issued by its completion, then a completion that switches
    /// threads, then a CD handle, which the layer passes to [`super::eafile_platform_read`] and
    /// whose read switches threads. Both ways leave `sp` lowered by the original's frame.
    fn reads_in_the_installed_layer() {
        assert!(crate::install() > 0);
        assert!(crate::native_files::install());
        assert!(ssx3_ee::set_override(COMPLETE_REQUEST, complete));
        assert!(ssx3_ee::set_override(CD_READ, cd_read));

        let mut c = fresh();
        let c = &mut *c;
        c.bus.write32(DEFAULT_DEVICE, 1);
        for (i, b) in (0..).zip(*b"/data/test.bin\0") {
            c.bus.write8(PATH + i, b);
        }
        assert_eq!(gcall(c, PLATFORM_OPEN, [PATH, 1, HANDLE]).ok(), Some(1));
        let native = c.bus.read32(HANDLE);
        assert_eq!(native >> 24, crate::native_files::DEV_NATIVE);

        let completed = || Call {
            target: COMPLETE_REQUEST,
            a0: 1,
            t0: 0,
            ra: READ_RET,
            sp: SP - READ_FRAME,
            saved: JOB_RA,
        };
        c.g[T0][0] = 0;
        assert_eq!(gcall(c, PLATFORM_READ, [native, FIRST, 0, 4]).ok(), Some(1));
        assert_eq!(c.g[SP_REG][0] as u32, SP);
        assert_eq!(c.bus.read32(FIRST), u32::from_le_bytes(*b"0123"));
        assert_eq!(c.bus.read32(SECOND), u32::from_le_bytes(*b"4567"));
        assert_eq!(*CALLS.lock().unwrap(), [completed(), completed()]);

        let switched = gcall(c, PLATFORM_READ, [native, FIRST, 4, 4]);
        assert!(matches!(switched, Err(Unwound)));
        assert_eq!(c.pc, SWITCHED);
        assert_eq!(c.g[SP_REG][0] as u32, SP - READ_FRAME);
        assert_eq!(CALLS.lock().unwrap()[2..], [completed()]);

        c.g[SP_REG][0] = SP as u64;
        let switched = gcall(c, PLATFORM_READ, [1 << 24 | 5, FIRST, 0, 4]);
        assert!(matches!(switched, Err(Unwound)));
        assert_eq!(c.pc, SWITCHED);
        assert_eq!(c.g[SP_REG][0] as u32, SP - READ_FRAME);
        let calls = CALLS.lock().unwrap();
        let [_, _, _, cd] = &calls[..] else {
            panic!("{calls:?}");
        };
        assert_eq!(
            (cd.target, cd.a0, cd.t0, cd.sp),
            (CD_READ, 5, 1, SP - READ_FRAME)
        );
    }

    /// Installing changes the whole process, so the test runs itself again alone in a child.
    #[test]
    fn platform_read_in_the_installed_layer() {
        const CHILD: &str = "SSX3_TEST_INSTALLED_READ";
        if std::env::var_os(CHILD).is_some() {
            return reads_in_the_installed_layer();
        }
        let dir = std::env::temp_dir().join(format!("ssx3-installed-read-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("DATA")).unwrap();
        std::fs::write(dir.join("DATA/TEST.BIN"), b"01234567").unwrap();
        let name = "streaming::tests::platform_read_in_the_installed_layer";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
            .env("SSX3_DATA_DIR", &dir)
            .env_remove("SSX3_NATIVE_FILES")
            .env_remove("SSX3_DATA_OVERLAY_DIR")
            .env_remove("SSX3_FILE_LOG")
            .output()
            .unwrap();
        std::fs::remove_file(dir.join("DATA/TEST.BIN")).unwrap();
        std::fs::remove_dir(dir.join("DATA")).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
