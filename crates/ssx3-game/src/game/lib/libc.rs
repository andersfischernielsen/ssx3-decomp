//! `src/lib/libc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::addu;
use crate::abi::r32;
use crate::abi::ret;
use crate::abi::sll;
use crate::abi::slt;
use crate::abi::sltu;
use crate::abi::sra;
use crate::abi::subu;
use crate::call;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Unwound;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::fe::splashmanager::at;
pub(crate) use crate::game::lib::gcc::frame_ld;
pub(crate) use crate::game::lib::gcc::frame_sd;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0041_6fc0, cleanup_r, "_cleanup_r"),
    (0x0041_8958, mbtowc_r, "_mbtowc_r"),
    (0x0041_ca70, vfiprintf_r, "_vfiprintf_r"),
    (0x0041_fb98, close_r, "_close_r"),
    (0x0041_fc50, lseek_r, "_lseek_r"),
    (0x0041_fcb0, open_r, "_open_r"),
    (0x0041_fd10, read_r, "_read_r"),
    (0x0041_fdd0, write_r, "_write_r"),
    (0x0042_4558, fstat, "_fstat"),
    (0x0041_1cd8, fpadd_parts_d, "_fpadd_parts_d"),
    (0x0041_30f8, fpadd_parts_f, "_fpadd_parts_f"),
    (0x0041_77b0, sprintf_r, "_sprintf_r"),
    (0x0041_a840, strtoul_r, "_strtoul_r"),
    (0x0041_ae70, vfprintf_str_reverse, "vfprintf_StrReverse"),
    (0x0041_aee8, vfprintf_int_to_str, "vfprintf_IntToStr"),
    (0x0041_b528, vfprintf_flush_file, "vfprintf_FlushFile"),
    (
        0x0041_b550,
        vfprintf_buffered_write,
        "vfprintf_BufferedWrite",
    ),
    (
        0x0041_c788,
        vfprintf_insert_thousands_sep,
        "vfprintf_InsertThousandsSep",
    ),
    (0x0041_e7a8, strtol_r, "_strtol_r"),
    (0x0041_ea38, setlocale_r, "_setlocale_r"),
    (0x0042_1b98, _gcvt, "_gcvt"),
    (0x0041_7008, fseek, "fseek"),
    (0x0041_74b0, smakebuf, "__smakebuf"),
    (0x0041_75c8, printf, "printf"),
    (0x0041_7628, lflush, "lflush"),
    (0x0041_7648, srefill, "__srefill"),
    (0x0041_78b0, sscanf, "sscanf"),
    (0x0041_85d0, sccl, "__sccl"),
    (0x0041_86c8, vsprintf, "vsprintf"),
    (0x0041_8720, vsnprintf, "vsnprintf"),
    (0x0041_8d48, fcvt, "fcvt"),
    (0x0041_8db8, gcvtf, "gcvtf"),
    (0x0041_8df8, ecvt, "ecvt"),
    (0x0041_8e18, ecvtf, "ecvtf"),
    (0x0041_8e68, gcvt, "gcvt"),
    (0x0041_a7e8, strtod, "strtod"),
    (0x0041_a818, strtof, "strtof"),
    (
        0x0041_c938,
        vfiprintf_buffered_write,
        "vfiprintf_BufferedWrite",
    ),
    (0x0041_ca40, vfiprintf, "vfiprintf"),
    (0x0041_fe30, fflush, "fflush"),
    (0x0041_ff40, std, "std"),
    (0x0041_ff98, sfmoreglue, "__sfmoreglue"),
    (0x0042_0010, sfp, "__sfp"),
    (0x0042_00f0, sinit, "__sinit"),
    (0x0042_0228, fread_bcopy, "fread_bcopy"),
    (0x0042_0260, fread, "fread"),
    (0x0042_0378, ungetc, "ungetc"),
    (0x0042_0978, i2b, "__i2b"),
    (0x0042_1530, print_f, "print_f"),
    (0x0042_16e8, print_e, "print_e"),
    (0x0042_18d8, fcvtbuf, "fcvtbuf"),
    (0x0042_1a50, ecvtbuf, "ecvtbuf"),
    (0x0042_2560, quorem, "quorem"),
    (0x0042_4368, write, "_write"),
    (0x0042_43e8, read, "_read"),
    (0x0042_4460, open, "_open"),
    (0x0042_4488, close, "_close"),
    (0x0042_4498, lseek, "_lseek"),
    (0x0041_af88, vfprintf_float_to_str, "vfprintf_FloatToStr"),
    (0x0041_b728, vfprintf_r, "_vfprintf_r"),
    (0x0042_0510, balloc, "_Balloc"),
    (0x0042_05f0, multadd, "__multadd"),
    (0x0042_09b0, multiply, "__multiply"),
    (0x0042_10e8, b2d, "__b2d"),
    (0x0042_2780, dtoa_r, "_dtoa_r"),
    (
        0x0042_1eb0,
        print_then_tail_421eb0,
        "print_then_tail_421eb0",
    ),
];

// ---------------------------------------------------------------------------
// Callees (address, readable alias in the generated shard).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::ai::computer::callee::VFIPRINTF_R;

    /// `size_t strlen(const char*)` (`a0` in, `v0` out).
    pub const STRLEN: Callee = Callee {
        addr: 0x0041_6810,
        f: ee::s15::strlen,
    };

    /// `int strcmp(const char*, const char*)` (`a0`, `a1` in, `v0` out).
    pub const STRCMP: Callee = Callee {
        addr: 0x0041_65a8,
        f: ee::s15::strcmp,
    };

    /// Converts one multibyte character of the format (`wc`, `mbstate`).
    pub const MBTOWC_R: Callee = Callee {
        addr: 0x0041_8958,
        f: ee::s15::_mbtowc_r,
    };

    /// Copies a literal run / a padding chunk into the output buffer.
    pub const MEMCPY: Callee = Callee {
        addr: 0x0041_605c,
        f: ee::s15::memcpy,
    };

    /// Bounded `strlen` for `%s` with a precision.
    pub const MEMCHR: Callee = Callee {
        addr: 0x0041_ec70,
        f: ee::s15::memchr,
    };

    /// Pushes bytes into the (unbuffered) file's log buffer.
    pub const BUFFERED_WRITE: Callee = Callee {
        addr: 0x0041_c938,
        f: ee::s15::vfiprintf_BufferedWrite,
    };

    /// Inserts the thousands separators for the `'\''` flag.
    pub const INSERT_THOUSANDS_SEP: Callee = Callee {
        addr: 0x0041_c788,
        f: ee::s15::vfprintf_InsertThousandsSep,
    };

    /// 64-bit unsigned division / modulo for `%d`, `%u` and friends.
    pub const UMODDI3: Callee = Callee {
        addr: 0x0042_dad8,
        f: ee::s15::__umoddi3,
    };

    pub const UDIVDI3: Callee = Callee {
        addr: 0x0041_1538,
        f: ee::s15::__udivdi3,
    };
    pub(crate) use crate::game::lib::gcc::ADDDF3;
    pub(crate) use crate::game::lib::gcc::FLOATDIDF;
    pub(crate) use crate::game::lib::gcc::FLOATSIDF;
    pub(crate) use crate::game::lib::gcc::IEEE_LOG_DIVDF3 as DIVDF3;
    pub(crate) use crate::game::lib::gcc::MULDF3;
    pub(crate) use crate::game::misc::callee::BALLOC;
    pub(crate) use crate::game::misc::callee::BUFFERED_WRITE as VFPRINTF_BUFFERED_WRITE;
    pub(crate) use crate::game::misc::callee::CMPDF2;
    pub(crate) use crate::game::misc::callee::DTOA_R;
    pub(crate) use crate::game::misc::callee::ECVT;
    pub(crate) use crate::game::misc::callee::ECVTBUF;
    pub(crate) use crate::game::misc::callee::EXTENDSFDF2;
    pub(crate) use crate::game::misc::callee::FCVTBUF;
    pub(crate) use crate::game::misc::callee::FFLUSH;
    pub(crate) use crate::game::misc::callee::FREAD_BCOPY;
    pub(crate) use crate::game::misc::callee::FSTAT_R;
    pub(crate) use crate::game::misc::callee::FWALK;
    pub(crate) use crate::game::misc::callee::GCVT;
    pub(crate) use crate::game::misc::callee::GCVT_DISPATCH;
    pub(crate) use crate::game::misc::callee::MALLOC_R;
    pub(crate) use crate::game::misc::callee::MCMP;
    pub(crate) use crate::game::misc::callee::MEMSET;
    pub(crate) use crate::game::misc::callee::MPREC_LOG10;
    pub(crate) use crate::game::misc::callee::MULDI3;
    pub(crate) use crate::game::misc::callee::PRINT_E;
    pub(crate) use crate::game::misc::callee::REALLOC_R;
    pub(crate) use crate::game::misc::callee::SFMOREGLUE;
    pub(crate) use crate::game::misc::callee::SINIT;
    pub(crate) use crate::game::misc::callee::SMAKEBUF;
    pub(crate) use crate::game::misc::callee::SREFILL;
    pub(crate) use crate::game::misc::callee::STD;
    pub(crate) use crate::game::misc::callee::STRCPY;
    pub(crate) use crate::game::misc::callee::STRTOD;
    pub(crate) use crate::game::misc::callee::STRTOD_R;
    pub(crate) use crate::game::misc::callee::STR_REVERSE;
    pub(crate) use crate::game::misc::callee::SUBDF3;
    pub(crate) use crate::game::misc::callee::SVFSCANF;
    pub(crate) use crate::game::misc::callee::TRUNCDFSF2;
    pub(crate) use crate::game::misc::callee::VFPRINTF_DISPATCH;
    pub(crate) use crate::game::misc::callee::WRITE;
    pub(crate) use crate::game::misc::libm_wrap::GETREENT;

    /// `void libkernl_TtyInit(void)` (0x425260): opens the tty channel.
    pub const TTY_INIT: Callee = Callee {
        addr: 0x0042_5260,
        f: ee::s15::libkernl_TtyInit,
    };

    /// `int libkernl_TtyWrite(int fd, const void *buf)` (0x425040).
    pub const TTY_WRITE: Callee = Callee {
        addr: 0x0042_5040,
        f: ee::s15::libkernl_TtyWrite,
    };

    /// `int libkernl_TtyRead(int fd, void *buf)` (0x425190).
    pub const TTY_READ: Callee = Callee {
        addr: 0x0042_5190,
        f: ee::s15::libkernl_TtyRead,
    };
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_FIXDFSI as FIXDFSI;

    /// `void _Bfree(reent*, Bigint*)`: back onto the reent's free list.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_BFREE as BFREE;

    /// `Bigint* __multadd(reent*, Bigint* b, int m, int a)`: `b * m + a`.
    pub const MULTADD: Callee = Callee {
        addr: 0x0042_05f0,
        f: ee::s15::__multadd,
    };

    /// `int __hi0bits(ULong)`: leading zero bits.
    pub const HI0BITS: Callee = Callee {
        addr: 0x0042_0830,
        f: ee::s15::__hi0bits,
    };

    /// `Bigint* __i2b(reent*, int)`: a one-word Bigint.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_I2B as I2B;

    /// `Bigint* __multiply(reent*, Bigint*, Bigint*)`.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_MULTIPLY as MULTIPLY;

    /// `Bigint* __pow5mult(reent*, Bigint* b, int k)`: `b * 5^k`.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_POW5MULT as POW5MULT;

    /// `Bigint* __lshift(reent*, Bigint* b, int k)`: `b << k`.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_LSHIFT as LSHIFT;

    /// `Bigint* __mdiff(reent*, Bigint* a, Bigint* b)`: `|a - b|`, sign set.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_MDIFF as MDIFF;

    /// `Bigint* __d2b(reent*, double, int* e, int* bits)`.
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_D2B as D2B;

    /// `int quorem(Bigint* b, Bigint* S)`: the next decimal digit of `b / S`.
    pub const QUOREM: Callee = Callee {
        addr: 0x0042_2560,
        f: ee::s15::quorem,
    };

    /// `struct lconv *localeconv(void)` (hand port).
    pub const LOCALECONV: Callee = Callee {
        addr: 0x0041_ec48,
        f: ee::s15::localeconv,
    };

    /// `char *vfprintf_FloatToStr(double x, int prec, char style, int trim, char *sign)`:
    /// the digits of a float conversion.
    pub const VFPRINTF_FLOAT_TO_STR: Callee = Callee {
        addr: 0x0041_af88,
        f: ee::s15::vfprintf_FloatToStr,
    };

    /// `double __ieee754_log10(double)`.
    pub const IEEE754_LOG10: Callee = Callee {
        addr: 0x0041_f9d8,
        f: ee::s15::__ieee754_log10,
    };

    /// `double floor(double)` (fdlibm, generated).
    pub const FLOOR: Callee = Callee {
        addr: 0x0041_ed60,
        f: ee::s15::floor,
    };

    /// `double __ieee754_fmod(double, double)` (fdlibm, generated).
    pub const IEEE754_FMOD: Callee = Callee {
        addr: 0x0041_ef50,
        f: ee::s15::__ieee754_fmod,
    };

    /// `int vfprintf_RoundDigits(char *digits, int len)` (hand port).
    pub const VFPRINTF_ROUND_DIGITS: Callee = Callee {
        addr: 0x0041_ae00,
        f: ee::s15::vfprintf_RoundDigits,
    };

    /// `char *vfprintf_IntToStr(int value, char *buf, int base)` (hand port).
    pub const VFPRINTF_INT_TO_STR: Callee = Callee {
        addr: 0x0041_aee8,
        f: ee::s15::vfprintf_IntToStr,
    };

    /// `void *_calloc_r(struct _reent *r, size_t n, size_t size)`.
    pub(crate) const CALLOC_R: Callee = Callee {
        addr: 0x0042_24a0,
        f: ee::s15::_calloc_r,
    };
}

// ---------------------------------------------------------------------------
// Block labels. The generated body dispatches on `pc`, so these are the
// names the arms answer to (the original jumps between them with a computed
// jump, and the event checks resume at `MINUS1` and `JIS_NEXT_BYTE`).

pub(crate) mod l {

    pub const ENTRY: u32 = 0x0041_8958;

    /// `n == 0`: -1.
    pub const N_ZERO: u32 = 0x0041_8990;

    /// Fetch the locale name; a null name is a single-byte locale.
    pub const LOCALE: u32 = 0x0041_8998;

    /// `strlen(name) < 2` is a single-byte locale.
    pub const LOCALE_LEN: u32 = 0x0041_89a4;

    /// `strcmp(name, "C-SJIS")`.
    pub const CMP_SJIS: u32 = 0x0041_89b8;

    /// `C-SJIS`: *s is not NUL; return 0 for a null string.
    pub const SJIS_HEAD: u32 = 0x0041_89cc;

    /// Lead byte 0x81..0x9f?
    pub const SJIS_LEAD_HI: u32 = 0x0041_89d8;

    /// Lead byte 0xe0..0xef?
    pub const SJIS_LEAD_LO: u32 = 0x0041_89e8;

    /// Load the trail byte, reject an incomplete sequence.
    pub const SJIS_TRAIL: u32 = 0x0041_89f8;

    /// Return -1 (invalid or incomplete).
    pub const MINUS1: u32 = 0x0041_8a00;

    /// Trail byte 0x40..0x7e?
    pub const SJIS_TRAIL1: u32 = 0x0041_8a08;

    /// Trail byte 0x80..0xfc?
    pub const SJIS_TRAIL2: u32 = 0x0041_8a18;

    /// Return -1 (invalid trail).
    pub const MINUS1_TRAIL: u32 = 0x0041_8a28;

    /// `strcmp(name, "C-EUCJP")`.
    pub const CMP_EUCJP: u32 = 0x0041_8a30;

    /// `C-EUCJP`: *s is not NUL; return 0 for a null string.
    pub const EUC_HEAD: u32 = 0x0041_8a44;

    /// Lead byte 0xa1..0xfe? (else single byte.)
    pub const EUC_LEAD: u32 = 0x0041_8a4c;

    /// Reject an incomplete sequence, else classify the trail byte.
    pub const EUC_TRAIL: u32 = 0x0041_8a5c;

    /// Trail byte 0xa1..0xfe?
    pub const EUC_TRAIL_CLASS: u32 = 0x0041_8a64;

    /// Load the lead byte for the two-byte pack.
    pub const EUC_LEAD_BYTE: u32 = 0x0041_8a74;

    /// `*pwc = lead << 8 | trail`, return 2.
    pub const TWO_BYTES: u32 = 0x0041_8a78;

    /// `strcmp(name, "C-JIS")`.
    pub const CMP_JIS: u32 = 0x0041_8a90;

    /// `C-JIS`: a null string resets the state and returns 1.
    pub const JIS_STATE: u32 = 0x0041_8aa4;

    /// Reset the mbstate, return 1.
    pub const JIS_RESET: u32 = 0x0041_8aac;

    /// Start scanning at offset 0; `t1` selects the state row.
    pub const JIS_SETUP: u32 = 0x0041_8ab8;

    /// `a3 = s + offset`.
    pub const JIS_NEXT_BYTE: u32 = 0x0041_8acc;

    /// Classify the current input byte.
    pub const JIS_CLASSIFY: u32 = 0x0041_8ad0;

    /// `c < ')'`?
    pub const JIS_LT_41: u32 = 0x0041_8ae0;

    /// ESC?
    pub const JIS_ESC: u32 = 0x0041_8aec;

    /// `c < 0x1c`?
    pub const JIS_LT_28: u32 = 0x0041_8af4;

    /// NUL?
    pub const JIS_NUL: u32 = 0x0041_8afc;

    /// Class 7 or 8 depending on `0x5d < c - 0x21`.
    pub const JIS_CLASS_5D_A: u32 = 0x0041_8b04;

    /// `$`?
    pub const JIS_DOLLAR: u32 = 0x0041_8b0c;

    /// Class 7 or 8 (second copy).
    pub const JIS_CLASS_5D_B: u32 = 0x0041_8b14;

    /// `c < 'C'`, `B`?
    pub const JIS_GE_41: u32 = 0x0041_8b1c;

    /// `@`?
    pub const JIS_GE_43: u32 = 0x0041_8b28;

    /// `@` class 3 or 7/8.
    pub const JIS_AT: u32 = 0x0041_8b30;

    /// Class 7 or 8 (third copy).
    pub const JIS_CLASS_5D_C: u32 = 0x0041_8b38;

    /// `J`?
    pub const JIS_GE_67: u32 = 0x0041_8b40;

    /// Class 7 or 8 (fourth copy).
    pub const JIS_CLASS_5D_D: u32 = 0x0041_8b4c;

    /// Class 0 (ESC).
    pub const CLASS_ESC: u32 = 0x0041_8b54;

    /// Class 1 (`$`).
    pub const CLASS_DOLLAR: u32 = 0x0041_8b5c;

    /// Class 3 (`@`).
    pub const CLASS_AT: u32 = 0x0041_8b64;

    /// Class 2 (`(`).
    pub const CLASS_LPAREN: u32 = 0x0041_8b6c;

    /// Class 4 (`B`).
    pub const CLASS_B: u32 = 0x0041_8b74;

    /// Class 5 (`J`).
    pub const CLASS_J: u32 = 0x0041_8b7c;

    /// Class 6 (anything else).
    pub const CLASS_OTHER: u32 = 0x0041_8b84;

    /// Class 7 or 8 (shared tail).
    pub const CLASS_5D: u32 = 0x0041_8b8c;

    /// Look the class up in the two `C-JIS` tables.
    pub const JIS_TABLE: u32 = 0x0041_8b9c;

    /// Jump through the handler table.
    pub const JIS_DISPATCH: u32 = 0x0041_8bd4;

    /// Reset the state, `*pwc = 0`, return the scan offset.
    pub const JIS_RESET_ZERO: u32 = 0x0041_8bf0;

    /// Reset the state, return one byte.
    pub const JIS_ONE_BYTE: u32 = 0x0041_8c00;

    /// Reset the state, store two bytes, return `offset + 1`.
    pub const JIS_TWO_BYTES: u32 = 0x0041_8c14;

    /// Reset the state to 1, store two bytes, return 2.
    pub const JIS_TWO_BYTES_STATE1: u32 = 0x0041_8c20;

    /// `*pwc = b0 << 8 | b1`, return `v0`.
    pub const STORE_TWO: u32 = 0x0041_8c30;

    /// Advance to the next input byte.
    pub const JIS_ADVANCE: u32 = 0x0041_8c48;

    /// Loop tail: more input bytes?
    pub const JIS_LOOP: u32 = 0x0041_8c4c;

    /// Return -1 (no handler accepted the sequence).
    pub const MINUS1_SCAN: u32 = 0x0041_8c5c;

    /// Single-byte locale: a null string returns 0.
    pub const SINGLE_BYTE: u32 = 0x0041_8c64;

    /// `*pwc = *s; return (0 < *s)`.
    pub const SINGLE_BYTE_COPY: u32 = 0x0041_8c6c;

    /// Return 0.
    pub const RETURN_ZERO: u32 = 0x0041_8c80;

    /// Restore the frame and return.
    pub const EPILOGUE: u32 = 0x0041_8c84;
}

// ---------------------------------------------------------------------------
// Date / time.

pub(crate) const FWALK: Callee = Callee {
    addr: 0x0041_7418,
    f: ssx3_ee::s15::_fwalk,
};

/// `void _cleanup_r(struct _reent *ptr)` (0x416fc0): `_fwalk(ptr,
/// _cleanup_r)`-style flush of all open streams; here it walks with the
/// helper at `0x420000 - 0x1d0`.
pub fn cleanup_r(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x10);
        c.g[A1][0] = 0x420000;
        frame_sd(c, frame, 0, c.g[RA][0]);
        c.g[A1][0] = sx(0x0042_0000u32.wrapping_sub(0x1d0));
        FWALK.call(c, 0x0041_6fd4)?;
        c.g[RA][0] = frame_ld(c, frame, 0);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Leaves.

/// `int _fstat(int fd, struct stat *st)` (0x424558): the stub used when the
/// kernel's `fstat` isn't wired up: zero the size field and mark `st` as a
/// character device (0x2000), return 0.
pub fn fstat(c: &mut Cpu) {
    c.cycles += 5;
    let st = Addr(abi::arg(c, 1));
    st.off(0x48).sd(c, 0);
    st.off(0x4).sw(c, 0x2000);
    c.g[V0][0] = 0;
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Reentrant (newlib `_r`) I/O wrappers. Each shifts the arguments (dropping
// the leading `struct _reent *`), clears the reent errno at 0x4a5bb8, calls
// the underlying syscall stub and, when that returns -1, copies the errno
// into `*reent`.

/// The reentrant struct's `_errno` word (at `0x4a0000 + 0x5bb8`).
pub(crate) const REENT_ERRNO: u32 = 0x004a_0000 + 0x5bb8;

/// The newlib syscall stubs the wrappers call.
pub(crate) const CLOSE: Callee = Callee {
    addr: 0x0042_4488,
    f: ssx3_ee::s15::f_00424488,
};

pub(crate) const OPEN: Callee = Callee {
    addr: 0x0042_4460,
    f: ssx3_ee::s15::f_00424460,
};

pub(crate) const READ: Callee = Callee {
    addr: 0x0042_43e8,
    f: ssx3_ee::s15::f_004243e8,
};

pub(crate) const WRITE: Callee = Callee {
    addr: 0x0042_4368,
    f: ssx3_ee::s15::f_00424368,
};

pub(crate) const LSEEK: Callee = Callee {
    addr: 0x0042_4498,
    f: ssx3_ee::s15::f_00424498,
};

/// The shared body: open a 0x30 frame (s0 = reent, s1 = 0x4a0000, ra),
/// shift `shift` arguments off the front, clear the errno, call `target`.
/// `-1` results read the errno back into `v0` and store it through `reent`.
pub(crate) fn reentrant_io(
    c: &mut Cpu,
    target: Callee,
    shift: usize,
    ret: u32,
    first: u64,
) -> call::Flow {
    c.cycles += first;
    let frame = Frame::open(c, 0x30);
    frame.save(c, S0, 0x20);
    frame.save(c, S1, 0x10);
    c.g[S0][0] = c.g[A0][0];
    c.g[S1][0] = 0x004a_0000;
    frame.save_ra(c, 0);
    c.g[A0][0] = c.g[A1][0];
    if shift >= 2 {
        c.g[A1][0] = c.g[A2][0];
    }
    if shift >= 3 {
        c.g[A2][0] = c.g[A3][0];
    }
    Addr(REENT_ERRNO).sw(c, 0);
    target.call(c, ret)?;
    c.g[V1][0] = c.g[V0][0];
    c.g[V0][0] = u64::MAX;
    if c.g[V1][0] == u64::MAX {
        c.cycles += 3;
        let errno = Addr(REENT_ERRNO).lw(c);
        c.g[V0][0] = errno;
        if errno != 0 {
            Addr(c.g[S0][0] as u32).sw(c, errno);
        }
        c.cycles += 1;
    }
    frame.restore(c, S0, 0x20);
    c.cycles += 5;
    c.g[V0][0] = c.g[V1][0];
    frame.restore(c, S1, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// `int _close_r(struct _reent *r, int fd)` (0x41fb98).
pub fn close_r(c: &mut Cpu) {
    call::guest(c, |c| reentrant_io(c, CLOSE, 1, 0x0041_fbbc, 13))
}

/// `int _lseek_r(struct _reent *r, int fd, int off, int whence)` (0x41fc50).
pub fn lseek_r(c: &mut Cpu) {
    call::guest(c, |c| reentrant_io(c, LSEEK, 3, 0x0041_fc7c, 15))
}

/// `int _open_r(struct _reent *r, const char *path, int flags, int mode)`
/// (0x41fcb0).
pub fn open_r(c: &mut Cpu) {
    call::guest(c, |c| reentrant_io(c, OPEN, 3, 0x0041_fcdc, 15))
}

/// `int _read_r(struct _reent *r, int fd, void *buf, int n)` (0x41fd10).
pub fn read_r(c: &mut Cpu) {
    call::guest(c, |c| reentrant_io(c, READ, 3, 0x0041_fd3c, 15))
}

/// `int _write_r(struct _reent *r, int fd, const void *buf, int n)`
/// (0x41fdd0).
pub fn write_r(c: &mut Cpu) {
    call::guest(c, |c| reentrant_io(c, WRITE, 3, 0x0041_fdfc, 15))
}

// ---------------------------------------------------------------------------
// vfprintf_dispatch (0x0041b658)

// 'E'

// ---------------------------------------------------------------------------
// The game image's locale names and C-JIS tables.

/// `"C-SJIS"`.
pub const LOCALE_SJIS: u32 = 0x0049_a200;

/// `"C-EUCJP"`.
pub const LOCALE_EUCJP: u32 = 0x0049_a208;

/// `"C-JIS"`.
pub const LOCALE_JIS: u32 = 0x0049_a210;

/// The `strcmp` second argument the original materialises for `C-SJIS`
/// (`0x4a0000 - 0x5e00`); the other two are derived from it.
pub(crate) const STR_BASE: u32 = 0x004a_0000;

/// `[state][class]` action index table (`0x450000 + 0x4af8`, indexed at
/// `+0x24` by the class and by `state * 9 * 4`).
pub const JIS_ACTIONS: u32 = 0x0045_4af8;

/// `[state][class]` next-state table (`0x450000 + 0x4948`, same indexing).
pub const JIS_STATES: u32 = 0x0045_4948;

/// The original's entry and end (for the out-of-range `pc` hook).
pub(crate) const START: u32 = l::ENTRY;

pub(crate) const END: u32 = 0x0041_8ca4;

#[inline(always)]
pub(crate) fn a(c: &Cpu, r: usize) -> u32 {
    c.g[r][0] as u32
}

/// `int _mbtowc_r(_reent* r, wchar_t* pwc, const char* s, size_t n,
///                mbstate_t* state)` (0x418958): decode the next character of
/// `s` under the reent's Japanese locale, write it to `pwc` and return its
/// number of bytes (-1 invalid, 0 for a null string or a reset).
pub fn mbtowc_r(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc;
        loop {
            match pc {
                l::ENTRY => {
                    c.cycles += 14;
                    c.g[SP][0] = sx(a(c, SP).wrapping_sub(0x70));
                    c.sq(19, a(c, SP).wrapping_add(0x30)); // save s3
                    c.sq(16, a(c, SP).wrapping_add(0x60)); // save s0
                    c.g[S3][0] = c.g[SP][0]; // the wide-character sink (pwc)
                    c.sq(17, a(c, SP).wrapping_add(0x50)); // save s1
                    c.g[S0][0] = c.g[A2][0]; // s0 = s
                    c.sq(18, a(c, SP).wrapping_add(0x40)); // save s2
                    c.g[S1][0] = c.g[A0][0]; // s1 = reent
                    c.sq(20, a(c, SP).wrapping_add(0x20)); // save s4
                    c.g[S2][0] = c.g[T0][0]; // s2 = state
                    c.sd(a(c, SP).wrapping_add(0x10), c.g[RA][0]);
                    c.g[S4][0] = c.g[A3][0]; // s4 = n
                    let null_string = c.g[S0][0] == 0;
                    if c.g[A1][0] != 0 {
                        c.g[S3][0] = c.g[A1][0];
                    }
                    pc = if null_string { l::LOCALE } else { l::N_ZERO };
                }

                l::N_ZERO => {
                    c.cycles += 2;
                    let none = c.g[S4][0] == 0;
                    c.g[V0][0] = sx(0xffff_ffff);
                    pc = if none { l::EPILOGUE } else { l::LOCALE };
                }

                l::LOCALE => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw(a(c, S1).wrapping_add(0x34));
                    let null_name = c.g[A0][0] == 0;
                    pc = if null_name {
                        l::SINGLE_BYTE
                    } else {
                        l::LOCALE_LEN
                    };
                }

                l::LOCALE_LEN => {
                    c.cycles += 5;
                    callee::STRLEN.call(c, 0x0041_89ac)?;
                    c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
                    let short = c.g[V0][0] != 0;
                    c.g[A1][0] = sx(STR_BASE);
                    pc = if short { l::SINGLE_BYTE } else { l::CMP_SJIS };
                }

                l::CMP_SJIS => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw(a(c, S1).wrapping_add(0x34));
                    c.g[A1][0] = sx(a(c, A1).wrapping_sub(0x5e00));
                    callee::STRCMP.call(c, 0x0041_89c4)?;
                    if c.g[V0][0] != 0 {
                        c.g[A1][0] = sx(STR_BASE);
                        pc = l::CMP_EUCJP;
                    } else {
                        pc = l::SJIS_HEAD;
                    }
                }

                l::SJIS_HEAD => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lbu(a(c, S0));
                    let null_string = c.g[S0][0] == 0;
                    c.g[V0][0] = 0;
                    pc = if null_string {
                        l::EPILOGUE
                    } else {
                        l::SJIS_LEAD_HI
                    };
                }

                l::SJIS_LEAD_HI => {
                    c.cycles += 4;
                    c.g[V0][0] = sx(a(c, V1).wrapping_sub(0x81));
                    c.g[V0][0] = (c.g[V0][0] < 0x1fu64) as u64;
                    let lead = c.g[V0][0] != 0;
                    c.g[V0][0] = (c.g[S4][0] < 0x2u64) as u64;
                    pc = if lead { l::SJIS_TRAIL } else { l::SJIS_LEAD_LO };
                }

                l::SJIS_LEAD_LO => {
                    c.cycles += 4;
                    c.g[V0][0] = sx(a(c, V1).wrapping_sub(0xe0));
                    c.g[V0][0] = (c.g[V0][0] < 0x10u64) as u64;
                    let single = c.g[V0][0] == 0;
                    c.g[V0][0] = (c.g[S4][0] < 0x2u64) as u64;
                    pc = if single {
                        l::SINGLE_BYTE
                    } else {
                        l::SJIS_TRAIL
                    };
                }

                l::SJIS_TRAIL => {
                    c.cycles += 2;
                    // `v0` is `n < 2`: with a trail byte available the second
                    // byte is classified, otherwise the sequence is incomplete.
                    let have_trail = c.g[V0][0] == 0;
                    c.g[V1][0] = c.lbu(a(c, S0).wrapping_add(0x1));
                    pc = if have_trail {
                        l::SJIS_TRAIL1
                    } else {
                        l::MINUS1
                    };
                }

                l::MINUS1 => {
                    c.cycles += 2;
                    c.g[V0][0] = sx(0xffff_ffff);
                    pc = l::EPILOGUE;
                }

                l::SJIS_TRAIL1 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx(a(c, V1).wrapping_sub(0x40));
                    c.g[V0][0] = (c.g[V0][0] < 0x3fu64) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[A0][0] = c.lbu(a(c, S0));
                        pc = l::TWO_BYTES;
                    } else {
                        pc = l::SJIS_TRAIL2;
                    }
                }

                l::SJIS_TRAIL2 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx(a(c, V1).wrapping_sub(0x80));
                    c.g[V0][0] = (c.g[V0][0] < 0x7du64) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[A0][0] = c.lbu(a(c, S0));
                        pc = l::TWO_BYTES;
                    } else {
                        pc = l::MINUS1_TRAIL;
                    }
                }

                l::MINUS1_TRAIL => {
                    c.cycles += 2;
                    c.g[V0][0] = sx(0xffff_ffff);
                    pc = l::EPILOGUE;
                }

                l::CMP_EUCJP => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw(a(c, S1).wrapping_add(0x34));
                    c.g[A1][0] = sx(a(c, A1).wrapping_sub(0x5df8));
                    callee::STRCMP.call(c, 0x0041_8a3c)?;
                    if c.g[V0][0] != 0 {
                        c.g[A1][0] = sx(STR_BASE);
                        pc = l::CMP_JIS;
                    } else {
                        pc = l::EUC_HEAD;
                    }
                }

                l::EUC_HEAD => {
                    c.cycles += 2;
                    let null_string = c.g[S0][0] == 0;
                    c.g[V0][0] = c.lbu(a(c, S0));
                    pc = if null_string {
                        l::RETURN_ZERO
                    } else {
                        l::EUC_LEAD
                    };
                }

                l::EUC_LEAD => {
                    c.cycles += 4;
                    c.g[V0][0] = sx(a(c, V0).wrapping_sub(0xa1));
                    c.g[V0][0] = (c.g[V0][0] < 0x5eu64) as u64;
                    let single = c.g[V0][0] == 0;
                    c.g[V0][0] = (c.g[S4][0] < 0x2u64) as u64;
                    pc = if single { l::SINGLE_BYTE } else { l::EUC_TRAIL };
                }

                l::EUC_TRAIL => {
                    c.cycles += 2;
                    let incomplete = c.g[V0][0] != 0;
                    c.g[V1][0] = c.lbu(a(c, S0).wrapping_add(0x1));
                    if incomplete {
                        // A single check before the forward jump to `MINUS1`.
                        if c.cycles >= c.next_event {
                            c.pc = l::MINUS1;
                            if c.event() {
                                return Ok(());
                            }
                        }
                        pc = l::MINUS1;
                    } else {
                        pc = l::EUC_TRAIL_CLASS;
                    }
                }

                l::EUC_TRAIL_CLASS => {
                    c.cycles += 4;
                    c.g[V0][0] = sx(a(c, V1).wrapping_sub(0xa1));
                    c.g[V0][0] = (c.g[V0][0] < 0x5eu64) as u64;
                    let invalid = c.g[V0][0] == 0;
                    c.g[V0][0] = sx(0xffff_ffff);
                    pc = if invalid {
                        l::EPILOGUE
                    } else {
                        l::EUC_LEAD_BYTE
                    };
                }

                l::EUC_LEAD_BYTE => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lbu(a(c, S0));
                    pc = l::TWO_BYTES;
                }

                l::TWO_BYTES => {
                    c.cycles += 6;
                    c.g[V0][0] = 2;
                    c.g[V1][0] = c.lbu(a(c, S0).wrapping_add(0x1));
                    c.g[A0][0] = sx(a(c, A0) << 8);
                    c.g[V1][0] = sx(a(c, V1).wrapping_add(a(c, A0)));
                    c.sh(a(c, S3), c.g[V1][0]);
                    pc = l::EPILOGUE;
                }

                l::CMP_JIS => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw(a(c, S1).wrapping_add(0x34));
                    c.g[A1][0] = sx(a(c, A1).wrapping_sub(0x5df0));
                    callee::STRCMP.call(c, 0x0041_8a9c)?;
                    let other = c.g[V0][0] != 0;
                    pc = if other { l::SINGLE_BYTE } else { l::JIS_STATE };
                }

                l::JIS_STATE => {
                    c.cycles += 2;
                    if c.g[S0][0] != 0 {
                        c.g[V0][0] = c.lw(a(c, S2));
                        pc = l::JIS_SETUP;
                    } else {
                        pc = l::JIS_RESET;
                    }
                }

                l::JIS_RESET => {
                    c.cycles += 3;
                    c.sw(a(c, S2), 0);
                    c.g[V0][0] = 1;
                    pc = l::EPILOGUE;
                }

                l::JIS_SETUP => {
                    c.cycles += 5;
                    c.g[T1][0] = 3; // table row: 3 for a state in progress
                    c.g[A3][0] = c.g[S0][0];
                    c.g[A2][0] = 0;
                    let none = c.g[S4][0] == 0;
                    if c.g[V0][0] == 0 {
                        c.g[T1][0] = 0; // row 0 for the initial state
                    }
                    if none {
                        // A single check before the forward jump to `MINUS1`.
                        if c.cycles >= c.next_event {
                            c.pc = l::MINUS1;
                            if c.event() {
                                return Ok(());
                            }
                        }
                        pc = l::MINUS1;
                    } else {
                        pc = l::JIS_NEXT_BYTE;
                    }
                }

                l::JIS_NEXT_BYTE => {
                    c.cycles += 1;
                    c.g[V0][0] = sx(a(c, S0).wrapping_add(a(c, A2)));
                    pc = l::JIS_CLASSIFY;
                }

                l::JIS_CLASSIFY => {
                    c.cycles += 4;
                    c.g[V1][0] = 0x28; // '('
                    c.g[A0][0] = c.lbu(a(c, V0));
                    let lparen = c.g[A0][0] == c.g[V1][0];
                    c.g[T0][0] = c.g[V0][0];
                    pc = if lparen {
                        l::CLASS_LPAREN
                    } else {
                        l::JIS_LT_41
                    };
                }

                l::JIS_LT_41 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 41i64) as u64;
                    let ge = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x1b; // ESC
                    pc = if ge { l::JIS_GE_41 } else { l::JIS_ESC };
                }

                l::JIS_ESC => {
                    c.cycles += 2;
                    let esc = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 28i64) as u64;
                    pc = if esc { l::CLASS_ESC } else { l::JIS_LT_28 };
                }

                l::JIS_LT_28 => {
                    c.cycles += 2;
                    let lt = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x24; // '$'
                    pc = if lt { l::JIS_DOLLAR } else { l::JIS_NUL };
                }

                l::JIS_NUL => {
                    c.cycles += 2;
                    let nul = c.g[A0][0] == 0;
                    c.g[V0][0] = sx(a(c, A0).wrapping_sub(0x21));
                    pc = if nul {
                        l::CLASS_OTHER
                    } else {
                        l::JIS_CLASS_5D_A
                    };
                }

                l::JIS_CLASS_5D_A => {
                    c.cycles += 2;
                    c.g[V1][0] = 0x5d; // ']'
                    pc = l::CLASS_5D;
                }

                l::JIS_DOLLAR => {
                    c.cycles += 2;
                    let dollar = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = sx(a(c, A0).wrapping_sub(0x21));
                    pc = if dollar {
                        l::CLASS_DOLLAR
                    } else {
                        l::JIS_CLASS_5D_B
                    };
                }

                l::JIS_CLASS_5D_B => {
                    c.cycles += 2;
                    c.g[V1][0] = 0x5d; // ']'
                    pc = l::CLASS_5D;
                }

                l::JIS_GE_41 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x42; // 'B'
                    let is_b = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 67i64) as u64;
                    pc = if is_b { l::CLASS_B } else { l::JIS_GE_43 };
                }

                l::JIS_GE_43 => {
                    c.cycles += 2;
                    let lt = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x40; // '@'
                    pc = if lt { l::JIS_GE_67 } else { l::JIS_AT };
                }

                l::JIS_AT => {
                    c.cycles += 2;
                    let at = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = sx(a(c, A0).wrapping_sub(0x21));
                    pc = if at { l::CLASS_AT } else { l::JIS_CLASS_5D_C };
                }

                l::JIS_CLASS_5D_C => {
                    c.cycles += 2;
                    c.g[V1][0] = 0x5d; // ']'
                    pc = l::CLASS_5D;
                }

                l::JIS_GE_67 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x4a; // 'J'
                    let is_j = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = sx(a(c, A0).wrapping_sub(0x21));
                    pc = if is_j { l::CLASS_J } else { l::JIS_CLASS_5D_D };
                }

                l::JIS_CLASS_5D_D => {
                    c.cycles += 2;
                    c.g[V1][0] = 0x5d; // ']'
                    pc = l::CLASS_5D;
                }

                l::CLASS_ESC => {
                    c.cycles += 2;
                    c.g[A0][0] = 0;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_DOLLAR => {
                    c.cycles += 2;
                    c.g[A0][0] = 1;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_AT => {
                    c.cycles += 2;
                    c.g[A0][0] = 3;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_LPAREN => {
                    c.cycles += 2;
                    c.g[A0][0] = 2;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_B => {
                    c.cycles += 2;
                    c.g[A0][0] = 4;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_J => {
                    c.cycles += 2;
                    c.g[A0][0] = 5;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_OTHER => {
                    c.cycles += 2;
                    c.g[A0][0] = 6;
                    pc = l::JIS_TABLE;
                }

                l::CLASS_5D => {
                    c.cycles += 4;
                    c.g[V1][0] = (c.g[V1][0] < c.g[V0][0]) as u64;
                    c.g[A0][0] = 8;
                    c.g[V0][0] = 7;
                    if c.g[V1][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    pc = l::JIS_TABLE;
                }

                l::JIS_TABLE => {
                    c.cycles += 14;
                    c.g[A1][0] = 0x24; // one table row: 9 classes * 4 bytes
                    c.g[A0][0] = sx(a(c, A0) << 2);
                    // `mult a1, t1, a1`: the row offset (0 or 3 rows).
                    c.mult(0, A1, T1, A1);
                    c.g[V1][0] = sx(JIS_ACTIONS);
                    c.g[V0][0] = sx(JIS_STATES);
                    c.g[A0][0] = sx(a(c, A0).wrapping_add(a(c, A1)));
                    c.g[V1][0] = sx(a(c, A0).wrapping_add(a(c, V1)));
                    c.g[V1][0] = c.lw(a(c, V1)); // the action index
                    c.g[A0][0] = sx(a(c, A0).wrapping_add(a(c, V0)));
                    c.g[V0][0] = (c.g[V1][0] < 0x8u64) as u64;
                    let none = c.g[V0][0] == 0;
                    c.g[T1][0] = c.lw(a(c, A0)); // the next state
                    if none {
                        // A single check before the forward jump to `MINUS1`.
                        if c.cycles >= c.next_event {
                            c.pc = l::MINUS1;
                            if c.event() {
                                return Ok(());
                            }
                        }
                        pc = l::MINUS1;
                    } else {
                        pc = l::JIS_DISPATCH;
                    }
                }

                l::JIS_DISPATCH => {
                    c.cycles += 7;
                    c.g[V0][0] = sx(STR_BASE);
                    c.g[V1][0] = sx(a(c, V1) << 2);
                    c.g[V0][0] = sx(a(c, V0).wrapping_sub(0x5de0));
                    c.g[V1][0] = sx(a(c, V1).wrapping_add(a(c, V0)));
                    c.g[A0][0] = c.lw(a(c, V1));
                    pc = a(c, A0);
                }

                l::JIS_RESET_ZERO => {
                    c.cycles += 4;
                    c.sw(a(c, S2), 0);
                    c.g[V0][0] = c.g[A2][0];
                    c.sh(a(c, S3), 0);
                    pc = l::EPILOGUE;
                }

                l::JIS_ONE_BYTE => {
                    c.cycles += 5;
                    c.sw(a(c, S2), 0);
                    c.g[V0][0] = sx(a(c, A2).wrapping_add(0x1));
                    c.g[V1][0] = c.lbu(a(c, A3));
                    c.sh(a(c, S3), c.g[V1][0]);
                    pc = l::EPILOGUE;
                }

                l::JIS_TWO_BYTES => {
                    c.cycles += 3;
                    c.sw(a(c, S2), 0);
                    c.g[V0][0] = sx(a(c, A2).wrapping_add(0x1));
                    pc = l::STORE_TWO;
                }

                l::JIS_TWO_BYTES_STATE1 => {
                    c.cycles += 4;
                    c.g[V1][0] = 1;
                    c.g[V0][0] = sx(a(c, A3).wrapping_sub(a(c, S0)));
                    c.sw(a(c, S2), c.g[V1][0]);
                    c.g[V0][0] = sx(a(c, V0).wrapping_add(0x2));
                    pc = l::STORE_TWO;
                }

                l::STORE_TWO => {
                    c.cycles += 6;
                    c.g[V1][0] = c.lbu(a(c, A3));
                    c.g[A0][0] = c.lbu(a(c, A3).wrapping_add(0x1));
                    c.g[V1][0] = sx(a(c, V1) << 8);
                    c.g[A0][0] = sx(a(c, A0).wrapping_add(a(c, V1)));
                    c.sh(a(c, S3), c.g[A0][0]);
                    pc = l::EPILOGUE;
                }

                l::JIS_ADVANCE => {
                    c.cycles += 1;
                    c.g[A3][0] = sx(a(c, T0).wrapping_add(0x1));
                    pc = l::JIS_LOOP;
                }

                l::JIS_LOOP => {
                    c.cycles += 4;
                    c.g[A2][0] = sx(a(c, A2).wrapping_add(0x1));
                    c.g[V0][0] = (c.g[A2][0] < c.g[S4][0]) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[V0][0] = sx(a(c, S0).wrapping_add(a(c, A2)));
                    if more {
                        // The loop's back edge: an unwind resumes the function
                        // at the classification head.
                        if back_edge_unwinds(c, l::JIS_CLASSIFY) {
                            return Ok(());
                        }
                        pc = l::JIS_CLASSIFY;
                    } else {
                        pc = l::MINUS1_SCAN;
                    }
                }

                l::MINUS1_SCAN => {
                    c.cycles += 2;
                    c.g[V0][0] = sx(0xffff_ffff);
                    pc = l::EPILOGUE;
                }

                l::SINGLE_BYTE => {
                    c.cycles += 2;
                    if c.g[S0][0] == 0 {
                        c.g[V0][0] = 0;
                        pc = l::EPILOGUE;
                    } else {
                        pc = l::SINGLE_BYTE_COPY;
                    }
                }

                l::SINGLE_BYTE_COPY => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lbu(a(c, S0));
                    c.sh(a(c, S3), c.g[V0][0]);
                    c.g[V0][0] = c.lbu(a(c, S0));
                    c.g[V0][0] = (0u64 < c.g[V0][0]) as u64;
                    pc = l::EPILOGUE;
                }

                l::RETURN_ZERO => {
                    c.cycles += 1;
                    c.g[V0][0] = 0;
                    pc = l::EPILOGUE;
                }

                l::EPILOGUE => {
                    c.cycles += 8;
                    let sp = a(c, SP);
                    c.lq(16, sp.wrapping_add(0x60));
                    c.lq(17, sp.wrapping_add(0x50));
                    c.lq(18, sp.wrapping_add(0x40));
                    c.lq(19, sp.wrapping_add(0x30));
                    c.lq(20, sp.wrapping_add(0x20));
                    c.g[RA][0] = c.ld(sp.wrapping_add(0x10));
                    c.g[SP][0] = sx(sp.wrapping_add(0x70));
                    abi::ret(c);
                    return Ok(());
                }

                _ => {
                    c.jump_out(pc, START, END);
                    return Ok(());
                }
            }
        }
    })
}

// ---------------------------------------------------------------------------
// Format flags (the original keeps them in `s2`; the bit numbers are this
// build's, not upstream newlib's).

pub(crate) const ALT: u64 = 0x0001;
// '#'  alternate form (0x/0X/leading 0)
pub(crate) const HASHX: u64 = 0x0002;
// internal: the base prefix is to be emitted
pub(crate) const LEFT: u64 = 0x0004;
// '-'  left justify
pub(crate) const LONGINT: u64 = 0x0010;
// 'l'  long
pub(crate) const LONGLONG: u64 = 0x0020;
// 'll', 'q'  long long
pub(crate) const SHORTINT: u64 = 0x0040;
// 'h'  short
pub(crate) const ZEROPAD: u64 = 0x0080;
// '0'  pad with zeroes (dropped when a
//      precision is given)
pub(crate) const GROUP: u64 = 0x0200;
// '\'' insert thousands separators

/// The specifier jump table (`0x450000 - 0x59e0`, 89 entries, `' '`..`'x'`),
/// listing the arm each conversion character reaches:
///
/// ```text
/// ' '       0x41cc14   '+'       0x41cc5c   'p'       0x41ce68
/// '#'       0x41cc2c   '.'       0x41cc68   's'       0x41ce8c
/// '\''      0x41cc34   '0'       0x41ccdc   'U'       0x41ceec
/// '*'       0x41cc3c   '1'..'9'  0x41cce4   'u'       0x41cef0
/// '-'       0x41cc54   'h'       0x41cd18   'X'       0x41cf30
/// 'l'       0x41cd20   'q'       0x41cd34   'x'       0x41cf3c
/// 'c'       0x41cd3c   'D'       0x41cd68   anything  0x41d134
/// 'd', 'i'  0x41cd6c   'n'       0x41cdbc
/// 'O'       0x41ce24   'o'       0x41ce28
/// ```

// ---------------------------------------------------------------------------
// Frame slots of the original (offsets from `sp`, see the module docs).

pub(crate) const NUMBUF: u32 = 0x28;
// digits are built backwards from here
pub(crate) const PREFIXBUF: u32 = 0x30;
// "0x"/"0X"/"0" prefix (2 bytes)
pub(crate) const WC: u32 = 0x40;
// wchar_t converted from the format
pub(crate) const SIGN: u32 = 0x42;
// sign character: '-', '+', ' ' or 0
pub(crate) const MBSTATE: u32 = 0x44;
// mbstate_t for _mbtowc_r
pub(crate) const LEN: u32 = 0x48;
// length of the digits / string to write
pub(crate) const WRITTEN: u32 = 0x4c;
// characters written so far
pub(crate) const WIDTH: u32 = 0x50;
// field width (0 when absent)
pub(crate) const PREC: u32 = 0x54;
// precision (-1 when absent)
pub(crate) const PAD: u32 = 0x58;
// width of the whole field (digits + sign/prefix)
pub(crate) const BASE: u32 = 0x5c;
// digit table of a hex conversion
pub(crate) const PWC: u32 = 0x60;
// &WC
pub(crate) const PMBSTATE: u32 = 0x64;
// &MBSTATE
pub(crate) const GROUP_FLAG: u32 = 0x68;
// flags & LEFT, saved for the padding writer

/// `int _vfiprintf_r(struct _reent *r, FILE *fp, const char *fmt, va_list ap)`
/// (0x0041ca70): formats `fmt` with the varargs behind `ap` and writes the
/// result to `fp`, returning the number of characters produced.
///
/// Entered at `c.pc = 0x0041ca70`; the body resumes at any of the original's
/// 244 entry points (see the module docs).
#[rustfmt::skip]
pub fn vfiprintf_r(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc as u32;
        loop {
            let sp = c.g[SP][0] as u32;
            match pc {
                // Prologue: push the 0x110-byte frame, save ra, f30 and f16-f25;
                    // fp = a1, fmt = a2, ap = a3 (the reent in a0 is unused).
                0x0041_ca70 => {
                    c.cycles += 20;
                    let sp = sp.wrapping_sub(0x110); // 0x110-byte frame
                    c.g[SP][0] = sx(sp);
                    c.g[V0][0] = sx(sp + WC);
                    c.g[V1][0] = sx(sp + MBSTATE);
                    c.sq(17, sp + 0xf0);
                    c.sq(19, sp + 0xd0);
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(23, sp + 0x90);
                    c.g[S3][0] = c.g[A3][0];
                    c.sq(16, sp + 0x100);
                    c.g[S7][0] = c.g[A2][0];
                    c.sq(18, sp + 0xe0);
                    c.sq(20, sp + 0xc0);
                    c.sq(21, sp + 0xb0);
                    c.sq(22, sp + 0xa0);
                    c.sq(30, sp + 0x80);
                    c.sd(sp + 0x70, c.g[RA][0]);
                    c.sw(sp + MBSTATE, 0u64);
                    c.sw(sp + WRITTEN, 0u64);
                    c.sw(sp + PWC, c.g[V0][0]);
                    c.sw(sp + PMBSTATE, c.g[V1][0]);
                    pc = 0x0041_cac0; continue;
                }
                // Literal-run head: cp = fmt; the character looked for is '%'.
                0x0041_cac0 => {
                    c.cycles += 2;
                    c.g[S4][0] = c.g[S7][0];
                    c.g[S2][0] = 0x25;
                    pc = 0x0041_cac8; continue;
                }
                // Convert one multibyte character of the format (_mbtowc_r).
                0x0041_cac8 => {
                    c.cycles += 11;
                    c.g[A1][0] = 0x450000;
                    c.g[A2][0] = 0x450000;
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4944));
                    c.g[A3][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x5140));
                    c.g[A1][0] = c.lw(sp + PWC);
                    c.g[A2][0] = c.g[S7][0];
                    c.g[RA][0] = sx(0x0041cae8);
                    c.g[T0][0] = c.lw(sp + PMBSTATE);
                    callee::MBTOWC_R.call(c, 0x0041_cae8)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = c.lhu(sp + WC);
                    if t { pc = 0x0041_cb00; continue; }
                    pc = 0x0041_caf4; continue;
                }
                // Not a '%': step over the character (n bytes) and rescan.
                0x0041_caf4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != c.g[S2][0];
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    if t { if back_edge_unwinds(c, 0x0041_cac8) { return Ok(()); } pc = 0x0041_cac8; continue; }
                    pc = 0x0041_cafc; continue;
                }
                // A '%': step back so fmt points at it.
                0x0041_cafc => {
                    c.cycles += 1;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x1));
                    pc = 0x0041_cb00; continue;
                }
                // n = fmt - cp, the literal run before the conversion.
                0x0041_cb00 => {
                    c.cycles += 3;
                    c.g[S2][0] = sx((c.g[S7][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                    let t = c.g[S2][0] == 0u64;
                    if t { pc = 0x0041_cba8; continue; }
                    pc = 0x0041_cb0c; continue;
                }
                // Write the run through the inlined __sfvwrite fast path.
                0x0041_cb0c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_cb78; continue; }
                    pc = 0x0041_cb1c; continue;
                }
                0x0041_cb1c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t { pc = 0x0041_cb54; continue; }
                    pc = 0x0041_cb2c; continue;
                }
                0x0041_cb2c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041cb38);
                    c.g[A2][0] = c.g[S2][0];
                    callee::MEMCPY.call(c, 0x0041_cb38)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S2][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_cb9c; continue; }
                    pc = 0x0041_cb54; continue;
                }
                0x0041_cb54 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041cb60);
                    c.g[A1][0] = c.g[S4][0];
                    callee::MEMCPY.call(c, 0x0041_cb60)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_cb9c; continue; }
                    pc = 0x0041_cb78; continue;
                }
                // Not __SWR: hand the run to vfiprintf_BufferedWrite.
                0x0041_cb78 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_cb8c; continue; }
                    pc = 0x0041_cb80; continue;
                }
                0x0041_cb80 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_cb8c; continue;
                }
                0x0041_cb8c => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0041cb9c);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_cb9c)?;
                    pc = 0x0041_cb9c; continue;
                }
                // The run was written: written += n.
                0x0041_cb9c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(sp + WRITTEN);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.sw(sp + WRITTEN, c.g[V0][0]);
                    pc = 0x0041_cba8; continue;
                }
                // Scan hit the end of the format?
                0x0041_cba8 => {
                    c.cycles += 2;
                    if (c.g[S0][0] as i64) <= 0 { c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d93c; continue; }
                    pc = 0x0041_cbb0; continue;
                }
                0x0041_cbb0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if (c.g[V0][0] as i64) > 0 { c.sb(sp + SIGN, 0u64); pc = 0x0041_cbd0; continue; }
                    pc = 0x0041_cbbc; continue;
                }
                0x0041_cbbc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw(sp + WRITTEN);
                    if t { pc = 0x0041_d960; continue; }
                    pc = 0x0041_cbcc; continue;
                }
                0x0041_cbcc => {
                    c.cycles += 1;
                    c.sb(sp + SIGN, 0u64);
                    pc = 0x0041_cbd0; continue;
                }
                // Start a conversion: skip the '%', reset flags/width/prec.
                0x0041_cbd0 => {
                    c.cycles += 5;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    c.sw(sp + PREC, 0u64);
                    c.g[S2][0] = 0u64;
                    c.sw(sp + WIDTH, 0u64);
                    c.g[FP][0] = 0xffffffffffffffff;
                    pc = 0x0041_cbe4; continue;
                }
                // Read the conversion character.
                0x0041_cbe4 => {
                    c.cycles += 1;
                    c.g[S5][0] = c.lb(c.g[S7][0] as u32);
                    pc = 0x0041_cbe8; continue;
                }
                0x0041_cbe8 => {
                    c.cycles += 1;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    pc = 0x0041_cbec; continue;
                }
                // Look it up in the specifier table (' '..'x').
                0x0041_cbec => {
                    c.cycles += 4;
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x20));
                    c.g[V0][0] = (c.g[V1][0] < 0x59u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t { pc = 0x0041_d134; continue; }
                    pc = 0x0041_cbfc; continue;
                }
                // Jump through the table.
                0x0041_cbfc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x59e0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;
                    pc = t; continue;
                }
                // ' '  a positive value gets a space sign.
                0x0041_cc14 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lb(sp + SIGN);
                    if c.g[V0][0] != 0u64 { c.g[S5][0] = c.lb(c.g[S7][0] as u32); if back_edge_unwinds(c, 0x0041_cbe8) { return Ok(()); } pc = 0x0041_cbe8; continue; }
                    pc = 0x0041_cc20; continue;
                }
                0x0041_cc20 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x20;
                    let t = true;
                    c.sb(sp + SIGN, c.g[V0][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc2c; continue;
                }
                // '#'  alternate form.
                0x0041_cc2c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = c.g[S2][0] | ALT;
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc34; continue;
                }
                // '\''  group the digits (thousands separators).
                0x0041_cc34 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = c.g[S2][0] | GROUP;
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc3c; continue;
                }
                // '*'  field width from the next argument.
                0x0041_cc3c => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.sw(sp + WIDTH, c.g[V1][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc4c; continue;
                }
                // A negative width means left justification.
                0x0041_cc4c => {
                    c.cycles += 2;
                    c.g[V1][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
                    c.sw(sp + WIDTH, c.g[V1][0]);
                    pc = 0x0041_cc54; continue;
                }
                // '-'  left justify.
                0x0041_cc54 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = c.g[S2][0] | LEFT;
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc5c; continue;
                }
                // '+'  always show a sign.
                0x0041_cc5c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x2b;
                    let t = true;
                    c.sb(sp + SIGN, c.g[V0][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc68; continue;
                }
                // '.'  precision: '*' from the argument, or decimal digits.
                0x0041_cc68 => {
                    c.cycles += 4;
                    c.g[S5][0] = c.lb(c.g[S7][0] as u32);
                    c.g[V0][0] = 0x2a;
                    let t = c.g[S5][0] != c.g[V0][0];
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    if t { pc = 0x0041_cc94; continue; }
                    pc = 0x0041_cc78; continue;
                }
                0x0041_cc78 => {
                    c.cycles += 7;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0xfffffffffffffffe;
                    c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    c.g[FP][0] = 0xffffffffffffffff;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    let t = true;
                    if c.g[V0][0] != 0 { c.g[FP][0] = c.g[S0][0]; }
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cc94; continue;
                }
                // Precision digits.
                0x0041_cc94 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = 0u64;
                    if t { pc = 0x0041_ccc8; continue; }
                    pc = 0x0041_cca4; continue;
                }
                0x0041_cca4 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0xa;
                    pc = 0x0041_cca8; continue;
                }
                0x0041_cca8 => {
                    c.cycles += 8;
                    c.mult(0, 2, 16, 3);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x30));
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[S5][0] = c.lb(c.g[S7][0] as u32);
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    if t { if back_edge_unwinds(c, 0x0041_cca8) { return Ok(()); } pc = 0x0041_cca8; continue; }
                    pc = 0x0041_ccc8; continue;
                }
                0x0041_ccc8 => {
                    c.cycles += 5;
                    c.g[V0][0] = 0xfffffffffffffffe;
                    c.g[FP][0] = 0xffffffffffffffff;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    let t = true;
                    if c.g[V0][0] != 0 { c.g[FP][0] = c.g[S0][0]; }
                    if t { if back_edge_unwinds(c, 0x0041_cbec) { return Ok(()); } pc = 0x0041_cbec; continue; }
                    pc = 0x0041_ccdc; continue;
                }
                // '0'  zero pad.
                0x0041_ccdc => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = c.g[S2][0] | ZEROPAD;
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cce4; continue;
                }
                // '1'..'9'  field width digits.
                0x0041_cce4 => {
                    c.cycles += 3;
                    c.g[S0][0] = 0u64;
                    c.g[V1][0] = 0xa;
                    pc = 0x0041_ccf0; continue;
                }
                0x0041_ccf0 => {
                    c.cycles += 8;
                    c.mult(0, 2, 16, 3);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x30));
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[S5][0] = c.lb(c.g[S7][0] as u32);
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    if t { if back_edge_unwinds(c, 0x0041_ccf0) { return Ok(()); } pc = 0x0041_ccf0; continue; }
                    pc = 0x0041_cd10; continue;
                }
                0x0041_cd10 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw(sp + WIDTH, c.g[S0][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cbec) { return Ok(()); } pc = 0x0041_cbec; continue; }
                    pc = 0x0041_cd18; continue;
                }
                // 'h'  short.
                0x0041_cd18 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = c.g[S2][0] | SHORTINT;
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cd20; continue;
                }
                // 'l'  long, or 'll' for long long.
                0x0041_cd20 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lb(c.g[S7][0] as u32);
                    c.g[V0][0] = 0x6c;
                    if c.g[V1][0] != c.g[V0][0] { c.g[S2][0] = c.g[S2][0] | LONGINT; if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cd30; continue;
                }
                0x0041_cd30 => {
                    c.cycles += 1;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    pc = 0x0041_cd34; continue;
                }
                // 'q'  long long.
                0x0041_cd34 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = c.g[S2][0] | LONGLONG;
                    if t { if back_edge_unwinds(c, 0x0041_cbe4) { return Ok(()); } pc = 0x0041_cbe4; continue; }
                    pc = 0x0041_cd3c; continue;
                }
                // 'c'  one character (staged in the frame's first byte).
                0x0041_cd3c => {
                    c.cycles += 11;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0x1;
                    c.g[V1][0] = c.lbu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    c.g[A0][0] = c.g[S2][0] & LEFT;
                    c.g[S4][0] = c.g[SP][0];
                    c.sw(sp + LEN, c.g[V0][0]);
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    c.sb(sp, c.g[V1][0]);
                    c.sw(sp + GROUP_FLAG, c.g[A0][0]);
                    let t = true;
                    c.sb(sp + SIGN, 0u64);
                    if t { pc = 0x0041_d158; continue; }
                    pc = 0x0041_cd68; continue;
                }
                // 'D'  long signed decimal.
                0x0041_cd68 => {
                    c.cycles += 1;
                    c.g[S2][0] = c.g[S2][0] | LONGINT;
                    pc = 0x0041_cd6c; continue;
                }
                // 'd', 'i'  signed decimal.
                0x0041_cd6c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGLONG;
                    if c.g[V0][0] != 0u64 { c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8)); pc = 0x0041_cd88; continue; }
                    pc = 0x0041_cd78; continue;
                }
                0x0041_cd78 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGINT;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S2][0] & SHORTINT;
                    if t { pc = 0x0041_cd90; continue; }
                    pc = 0x0041_cd84; continue;
                }
                0x0041_cd84 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041_cd88; continue;
                }
                // Fetch the argument: ld for long/long long, lh for short, lwu for int.
                0x0041_cd88 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cda4; continue; }
                    pc = 0x0041_cd90; continue;
                }
                0x0041_cd90 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t { pc = 0x0041_cda0; continue; }
                    pc = 0x0041_cd98; continue;
                }
                0x0041_cd98 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lh((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cda4; continue; }
                    pc = 0x0041_cda0; continue;
                }
                0x0041_cda0 => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041_cda4; continue;
                }
                // A negative decimal value prints a '-' and is negated.
                0x0041_cda4 => {
                    c.cycles += 2;
                    let t = (c.g[S0][0] as i64) >= 0;
                    c.g[S6][0] = 0x1;
                    if t { pc = 0x0041_cf98; continue; }
                    pc = 0x0041_cdac; continue;
                }
                0x0041_cdac => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x2d;
                    c.g[S0][0] = 0u64.wrapping_sub(c.g[S0][0]);
                    let t = true;
                    c.sb(sp + SIGN, c.g[V0][0]);
                    if t { pc = 0x0041_cf98; continue; }
                    pc = 0x0041_cdbc; continue;
                }
                // 'n'  store written into the argument pointer.
                0x0041_cdbc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGLONG;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lw(sp + WRITTEN);
                    if t { pc = 0x0041_cdd8; continue; }
                    pc = 0x0041_cdc8; continue;
                }
                0x0041_cdc8 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sd(c.g[V0][0] as u32, c.g[A1][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cac0) { return Ok(()); } pc = 0x0041_cac0; continue; }
                    pc = 0x0041_cdd8; continue;
                }
                0x0041_cdd8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGINT;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw(sp + WRITTEN);
                    if t { pc = 0x0041_cdf4; continue; }
                    pc = 0x0041_cde4; continue;
                }
                0x0041_cde4 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sd(c.g[V0][0] as u32, c.g[A2][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cac0) { return Ok(()); } pc = 0x0041_cac0; continue; }
                    pc = 0x0041_cdf4; continue;
                }
                0x0041_cdf4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & SHORTINT;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lw(sp + WRITTEN);
                    if t { pc = 0x0041_ce10; continue; }
                    pc = 0x0041_ce00; continue;
                }
                0x0041_ce00 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sh(c.g[V0][0] as u32, c.g[V1][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cac0) { return Ok(()); } pc = 0x0041_cac0; continue; }
                    pc = 0x0041_ce10; continue;
                }
                0x0041_ce10 => {
                    c.cycles += 5;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lw(sp + WRITTEN);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sw(c.g[V0][0] as u32, c.g[A0][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cac0) { return Ok(()); } pc = 0x0041_cac0; continue; }
                    pc = 0x0041_ce24; continue;
                }
                // 'O'  long octal.
                0x0041_ce24 => {
                    c.cycles += 1;
                    c.g[S2][0] = c.g[S2][0] | LONGINT;
                    pc = 0x0041_ce28; continue;
                }
                // 'o'  octal.
                0x0041_ce28 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGLONG;
                    if c.g[V0][0] != 0u64 { c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8)); pc = 0x0041_ce44; continue; }
                    pc = 0x0041_ce34; continue;
                }
                0x0041_ce34 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGINT;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S2][0] & SHORTINT;
                    if t { pc = 0x0041_ce4c; continue; }
                    pc = 0x0041_ce40; continue;
                }
                0x0041_ce40 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041_ce44; continue;
                }
                0x0041_ce44 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_ce60; continue; }
                    pc = 0x0041_ce4c; continue;
                }
                0x0041_ce4c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t { pc = 0x0041_ce5c; continue; }
                    pc = 0x0041_ce54; continue;
                }
                0x0041_ce54 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lhu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_ce60; continue; }
                    pc = 0x0041_ce5c; continue;
                }
                0x0041_ce5c => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lwu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041_ce60; continue;
                }
                0x0041_ce60 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S6][0] = 0u64;
                    if t { pc = 0x0041_cf94; continue; }
                    pc = 0x0041_ce68; continue;
                }
                // 'p'  pointer: '#' + lowercase hex.
                0x0041_ce68 => {
                    c.cycles += 9;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5a40));
                    c.g[S6][0] = 0x2;
                    c.sw(sp + BASE, c.g[V0][0]);
                    c.g[S2][0] = c.g[S2][0] | HASHX;
                    c.g[S5][0] = 0x78;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cf94; continue; }
                    pc = 0x0041_ce8c; continue;
                }
                // 's'  string.
                0x0041_ce8c => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[S4][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = c.g[S4][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t { pc = 0x0041_cea0; continue; }
                    pc = 0x0041_ce9c; continue;
                }
                0x0041_ce9c => {
                    c.cycles += 1;
                    c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5a28));
                    pc = 0x0041_cea0; continue;
                }
                0x0041_cea0 => {
                    c.cycles += 2;
                    let t = (c.g[FP][0] as i64) < 0;
                    c.g[A0][0] = c.g[S4][0];
                    if t { pc = 0x0041_ced0; continue; }
                    pc = 0x0041_cea8; continue;
                }
                0x0041_cea8 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0041ceb4);
                    c.g[A2][0] = c.g[FP][0];
                    callee::MEMCHR.call(c, 0x0041_ceb4)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                    if t { pc = 0x0041_cec8; continue; }
                    pc = 0x0041_cebc; continue;
                }
                0x0041_cebc => {
                    c.cycles += 3;
                    c.g[V1][0] = ((c.g[FP][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.sw(sp + LEN, c.g[V0][0]);
                    if t { pc = 0x0041_cedc; continue; }
                    pc = 0x0041_cec8; continue;
                }
                0x0041_cec8 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw(sp + LEN, c.g[FP][0]);
                    if t { pc = 0x0041_cedc; continue; }
                    pc = 0x0041_ced0; continue;
                }
                0x0041_ced0 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0041ced8);
                    c.g[A0][0] = c.g[S4][0];
                    callee::STRLEN.call(c, 0x0041_ced8)?;
                    c.sw(sp + LEN, c.g[V0][0]);
                    pc = 0x0041_cedc; continue;
                }
                0x0041_cedc => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S2][0] & LEFT;
                    c.sb(sp + SIGN, 0u64);
                    let t = true;
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    if t { pc = 0x0041_d154; continue; }
                    pc = 0x0041_ceec; continue;
                }
                // 'U'  long unsigned decimal.
                0x0041_ceec => {
                    c.cycles += 1;
                    c.g[S2][0] = c.g[S2][0] | LONGINT;
                    pc = 0x0041_cef0; continue;
                }
                // 'u'  unsigned decimal.
                0x0041_cef0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGLONG;
                    if c.g[V0][0] != 0u64 { c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8)); pc = 0x0041_cf0c; continue; }
                    pc = 0x0041_cefc; continue;
                }
                0x0041_cefc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGINT;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S2][0] & SHORTINT;
                    if t { pc = 0x0041_cf14; continue; }
                    pc = 0x0041_cf08; continue;
                }
                0x0041_cf08 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041_cf0c; continue;
                }
                0x0041_cf0c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cf28; continue; }
                    pc = 0x0041_cf14; continue;
                }
                0x0041_cf14 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t { pc = 0x0041_cf24; continue; }
                    pc = 0x0041_cf1c; continue;
                }
                0x0041_cf1c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lhu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cf28; continue; }
                    pc = 0x0041_cf24; continue;
                }
                0x0041_cf24 => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lwu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041_cf28; continue;
                }
                0x0041_cf28 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S6][0] = 0x1;
                    if t { pc = 0x0041_cf94; continue; }
                    pc = 0x0041_cf30; continue;
                }
                // 'X'  uppercase hex.
                0x0041_cf30 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x4a0000;
                    let t = true;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5a20));
                    if t { pc = 0x0041_cf44; continue; }
                    pc = 0x0041_cf3c; continue;
                }
                // 'x'  lowercase hex.
                0x0041_cf3c => {
                    c.cycles += 2;
                    c.g[V0][0] = 0x4a0000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5a40));
                    pc = 0x0041_cf44; continue;
                }
                0x0041_cf44 => {
                    c.cycles += 4;
                    c.sw(sp + BASE, c.g[V0][0]);
                    c.g[V0][0] = c.g[S2][0] & LONGLONG;
                    if c.g[V0][0] != 0u64 { c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8)); pc = 0x0041_cf64; continue; }
                    pc = 0x0041_cf54; continue;
                }
                0x0041_cf54 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & LONGINT;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S2][0] & SHORTINT;
                    if t { pc = 0x0041_cf6c; continue; }
                    pc = 0x0041_cf60; continue;
                }
                0x0041_cf60 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041_cf64; continue;
                }
                0x0041_cf64 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cf80; continue; }
                    pc = 0x0041_cf6c; continue;
                }
                0x0041_cf6c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t { pc = 0x0041_cf7c; continue; }
                    pc = 0x0041_cf74; continue;
                }
                0x0041_cf74 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lhu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t { pc = 0x0041_cf80; continue; }
                    pc = 0x0041_cf7c; continue;
                }
                0x0041_cf7c => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lwu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041_cf80; continue;
                }
                // 'x'/'X': '#' adds the 0x/0X prefix unless the value is 0.
                0x0041_cf80 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.g[S2][0] & ALT;
                    let t = c.g[V1][0] == 0u64;
                    c.g[S6][0] = 0x2;
                    if t { pc = 0x0041_cf94; continue; }
                    pc = 0x0041_cf8c; continue;
                }
                0x0041_cf8c => {
                    c.cycles += 2;
                    c.g[V0][0] = c.g[S2][0] | HASHX;
                    if c.g[S0][0] != 0 { c.g[S2][0] = c.g[V0][0]; }
                    pc = 0x0041_cf94; continue;
                }
                // Number or string ready: no sign, resolve the precision.
                0x0041_cf94 => {
                    c.cycles += 1;
                    c.sb(sp + SIGN, 0u64);
                    pc = 0x0041_cf98; continue;
                }
                // prec = -1 when absent; a precision drops the zero padding.
                0x0041_cf98 => {
                    c.cycles += 3;
                    c.g[A2][0] = c.g[FP][0];
                    let t = (c.g[A2][0] as i64) < 0;
                    c.sw(sp + PREC, c.g[FP][0]);
                    if t { pc = 0x0041_cfac; continue; }
                    pc = 0x0041_cfa4; continue;
                }
                0x0041_cfa4 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0xffffffffffffff7f;
                    c.g[S2][0] = c.g[S2][0] & c.g[V0][0];
                    pc = 0x0041_cfac; continue;
                }
                // value == 0 prints one '0' (nothing when prec == 0).
                0x0041_cfac => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != 0u64;
                    c.g[S4][0] = sx(sp + NUMBUF);
                    if t { pc = 0x0041_cfc8; continue; }
                    pc = 0x0041_cfb4; continue;
                }
                0x0041_cfb4 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[S2][0] & LEFT;
                    c.g[V1][0] = c.lw(sp + PREC);
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    let t = c.g[V1][0] == 0u64;
                    c.sw(sp + GROUP_FLAG, c.g[V0][0]);
                    if t { pc = 0x0041_d0f4; continue; }
                    pc = 0x0041_cfc8; continue;
                }
                // Pick the digit loop from the base (s6): 0 octal, 1 decimal, 2 hex.
                0x0041_cfc8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[S6][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[S2][0] & LEFT;
                    if t { pc = 0x0041_d038; continue; }
                    pc = 0x0041_cfd4; continue;
                }
                0x0041_cfd4 => {
                    c.cycles += 2;
                    let t = c.g[S6][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t { pc = 0x0041_cfec; continue; }
                    pc = 0x0041_cfdc; continue;
                }
                0x0041_cfdc => {
                    c.cycles += 2;
                    let t = c.g[S6][0] == c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    if t { pc = 0x0041_d098; continue; }
                    pc = 0x0041_cfe4; continue;
                }
                0x0041_cfe4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0] & LEFT;
                    if t { pc = 0x0041_d0d8; continue; }
                    pc = 0x0041_cfec; continue;
                }
                0x0041_cfec => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0] & LEFT;
                    c.g[V1][0] = c.g[S2][0] & ALT;
                    c.sw(sp + GROUP_FLAG, c.g[A0][0]);
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    pc = 0x0041_d000; continue;
                }
                // Octal digits.
                0x0041_d000 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.g[S0][0] & 0x7;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0].wrapping_add(0x30);
                    c.g[S0][0] = c.g[S0][0] >> 3;
                    c.g[V0][0] = c.g[V0][0] & 0xff;
                    let t = c.g[S0][0] != 0u64;
                    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
                    if t { if back_edge_unwinds(c, 0x0041_d000) { return Ok(()); } pc = 0x0041_d000; continue; }
                    pc = 0x0041_d01c; continue;
                }
                0x0041_d01c => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V1][0] = 0x30;
                    if t { pc = 0x0041_d0f4; continue; }
                    pc = 0x0041_d024; continue;
                }
                0x0041_d024 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x1;
                    if t { pc = 0x0041_d0f8; continue; }
                    pc = 0x0041_d02c; continue;
                }
                0x0041_d02c => {
                    c.cycles += 3;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    let t = true;
                    c.sb(c.g[S4][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d0f8; continue; }
                    pc = 0x0041_d038; continue;
                }
                // Decimal digits (__umoddi3/__udivdi3).
                0x0041_d038 => {
                    c.cycles += 4;
                    c.g[V0][0] = (c.g[S0][0] < 0xau64) as u64;
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    let t = c.g[V0][0] != 0u64;
                    c.sw(sp + GROUP_FLAG, c.g[A1][0]);
                    if t { pc = 0x0041_d084; continue; }
                    pc = 0x0041_d048; continue;
                }
                0x0041_d048 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x0041_d050; continue;
                }
                0x0041_d050 => {
                    c.cycles += 13;
                    c.g[RA][0] = sx(0x0041d058);
                    c.g[A1][0] = 0xa;
                    callee::UMODDI3.call(c, 0x0041_d058)?;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0].wrapping_add(0x30);
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = c.g[V0][0] & 0xff;
                    c.g[A1][0] = 0xa;
                    c.g[RA][0] = sx(0x0041d074);
                    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
                    callee::UDIVDI3.call(c, 0x0041_d074)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = (c.g[S0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t { if back_edge_unwinds(c, 0x0041_d050) { return Ok(()); } pc = 0x0041_d050; continue; }
                    pc = 0x0041_d084; continue;
                }
                // Short decimal (value < 10).
                0x0041_d084 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[S0][0].wrapping_add(0x30);
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0] & 0xff;
                    let t = true;
                    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
                    if t { pc = 0x0041_d0f4; continue; }
                    pc = 0x0041_d098; continue;
                }
                0x0041_d098 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S2][0] & LEFT;
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    c.sw(sp + GROUP_FLAG, c.g[A2][0]);
                    pc = 0x0041_d0a8; continue;
                }
                // Hex digits from the table at BASE.
                0x0041_d0a8 => {
                    c.cycles += 10;
                    c.g[V1][0] = c.lw(sp + BASE);
                    c.g[V0][0] = c.g[S0][0] & 0xf;
                    c.g[V0][0] = c.g[V0][0] << 32;
                    c.g[V0][0] = ((c.g[V0][0] as i64) >> 32) as u64;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S0][0] = c.g[S0][0] >> 4;
                    c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                    let t = c.g[S0][0] != 0u64;
                    c.sb(c.g[S4][0] as u32, c.g[V1][0]);
                    if t { if back_edge_unwinds(c, 0x0041_d0a8) { return Ok(()); } pc = 0x0041_d0a8; continue; }
                    pc = 0x0041_d0d0; continue;
                }
                0x0041_d0d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t { pc = 0x0041_d0f8; continue; }
                    pc = 0x0041_d0d8; continue;
                }
                // Decimal digits with a positive value.
                0x0041_d0d8 => {
                    c.cycles += 7;
                    c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5a08));
                    c.sw(sp + GROUP_FLAG, c.g[A0][0]);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0041d0ec);
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    callee::STRLEN.call(c, 0x0041_d0ec)?;
                    let t = true;
                    c.sw(sp + LEN, c.g[V0][0]);
                    if t { pc = 0x0041_d158; continue; }
                    pc = 0x0041_d0f4; continue;
                }
                0x0041_d0f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0041_d0f8; continue;
                }
                0x0041_d0f8 => {
                    c.cycles += 2;
                    let t = c.g[S6][0] != c.g[V0][0];
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x28));
                    if t { pc = 0x0041_d128; continue; }
                    pc = 0x0041_d100; continue;
                }
                0x0041_d100 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & GROUP;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t { pc = 0x0041_d124; continue; }
                    pc = 0x0041_d10c; continue;
                }
                0x0041_d10c => {
                    c.cycles += 6;
                    c.g[A2][0] = sx(sp + NUMBUF);
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0041d11c);
                    c.g[A3][0] = sx(sp + LEN);
                    callee::INSERT_THOUSANDS_SEP.call(c, 0x0041_d11c)?;
                    let t = true;
                    c.g[S4][0] = c.g[V0][0];
                    if t { pc = 0x0041_d158; continue; }
                    pc = 0x0041_d124; continue;
                }
                // '\'' flag: insert the thousands separators.
                0x0041_d124 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x28));
                    pc = 0x0041_d128; continue;
                }
                0x0041_d128 => {
                    c.cycles += 3;
                    c.g[V1][0] = sx(sp.wrapping_sub(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(sp + LEN, c.g[V1][0]);
                    if t { pc = 0x0041_d158; continue; }
                    pc = 0x0041_d134; continue;
                }
                // Not in the table: print the character literally, or stop at '\0'.
                0x0041_d134 => {
                    c.cycles += 2;
                    let t = c.g[S5][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t { pc = 0x0041_d938; continue; }
                    pc = 0x0041_d13c; continue;
                }
                0x0041_d13c => {
                    c.cycles += 6;
                    c.g[A1][0] = c.g[S2][0] & LEFT;
                    c.sb(sp, c.g[S5][0]);
                    c.g[S4][0] = c.g[SP][0];
                    c.sw(sp + LEN, c.g[V0][0]);
                    c.g[FP][0] = c.g[S2][0] & (ZEROPAD | LEFT);
                    c.sb(sp + SIGN, 0u64);
                    pc = 0x0041_d154; continue;
                }
                0x0041_d154 => {
                    c.cycles += 1;
                    c.sw(sp + GROUP_FLAG, c.g[A1][0]);
                    pc = 0x0041_d158; continue;
                }
                // Field width: max(len, prec) plus one for the sign.
                0x0041_d158 => {
                    c.cycles += 7;
                    c.g[A2][0] = c.lw(sp + LEN);
                    c.g[A0][0] = c.lw(sp + PREC);
                    c.g[V1][0] = c.lb(sp + SIGN);
                    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    if c.g[V0][0] == 0 { c.g[A0][0] = c.g[A2][0]; }
                    let t = c.g[V1][0] == 0u64;
                    c.sw(sp + PAD, c.g[A0][0]);
                    if t { pc = 0x0041_d180; continue; }
                    pc = 0x0041_d174; continue;
                }
                0x0041_d174 => {
                    c.cycles += 3;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw(sp + PAD, c.g[A0][0]);
                    if t { pc = 0x0041_d190; continue; }
                    pc = 0x0041_d180; continue;
                }
                0x0041_d180 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.lw(sp + PAD);
                    c.g[V0][0] = c.g[S2][0] & HASHX;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.sw(sp + PAD, c.g[A1][0]);
                    pc = 0x0041_d190; continue;
                }
                // Padding and output.
                0x0041_d190 => {
                    c.cycles += 2;
                    let t = c.g[FP][0] != 0u64;
                    c.g[V0][0] = c.lb(sp + SIGN);
                    if t { pc = 0x0041_d300; continue; }
                    pc = 0x0041_d198; continue;
                }
                0x0041_d198 => {
                    c.cycles += 5;
                    c.g[A2][0] = c.lw(sp + WIDTH);
                    c.g[V0][0] = c.lw(sp + PAD);
                    c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t { pc = 0x0041_d2fc; continue; }
                    pc = 0x0041_d1ac; continue;
                }
                0x0041_d1ac => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S6][0] = 0x4a0000;
                    if t { pc = 0x0041_d26c; continue; }
                    pc = 0x0041_d1b4; continue;
                }
                0x0041_d1b4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041_d1b8; continue;
                }
                // Pad with spaces in 16-byte chunks (through vfiprintf_BufferedWrite).
                0x0041_d1b8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d238; continue; }
                    pc = 0x0041_d1c4; continue;
                }
                0x0041_d1c4 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lw(c.g[S1][0] as u32); pc = 0x0041_d218; continue; }
                    pc = 0x0041_d1d4; continue;
                }
                0x0041_d1d4 => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A2][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[V0][0] as u32);
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d25c; continue; }
                    pc = 0x0041_d218; continue;
                }
                // The buffer holds 16 padding bytes: flush them.
                0x0041_d218 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041d220);
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    callee::MEMCPY.call(c, 0x0041_d220)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d25c; continue; }
                    pc = 0x0041_d238; continue;
                }
                0x0041_d238 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d24c; continue; }
                    pc = 0x0041_d240; continue;
                }
                0x0041_d240 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d24c; continue;
                }
                0x0041_d24c => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041d25c);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d25c)?;
                    pc = 0x0041_d25c; continue;
                }
                0x0041_d25c => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc)); if back_edge_unwinds(c, 0x0041_d1b8) { return Ok(()); } pc = 0x0041_d1b8; continue; }
                    pc = 0x0041_d26c; continue;
                }
                0x0041_d26c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d2d8; continue; }
                    pc = 0x0041_d27c; continue;
                }
                0x0041_d27c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    if t { pc = 0x0041_d2b4; continue; }
                    pc = 0x0041_d28c; continue;
                }
                0x0041_d28c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d298);
                    c.g[A2][0] = c.g[S0][0];
                    callee::MEMCPY.call(c, 0x0041_d298)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d2fc; continue; }
                    pc = 0x0041_d2b4; continue;
                }
                0x0041_d2b4 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d2c0);
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    callee::MEMCPY.call(c, 0x0041_d2c0)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d2fc; continue; }
                    pc = 0x0041_d2d8; continue;
                }
                0x0041_d2d8 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d2ec; continue; }
                    pc = 0x0041_d2e0; continue;
                }
                0x0041_d2e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d2ec; continue;
                }
                0x0041_d2ec => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041d2fc);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d2fc)?;
                    pc = 0x0041_d2fc; continue;
                }
                0x0041_d2fc => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lb(sp + SIGN);
                    pc = 0x0041_d300; continue;
                }
                // Zero padding?
                0x0041_d300 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lbu(sp + SIGN);
                    if t { pc = 0x0041_d378; continue; }
                    pc = 0x0041_d308; continue;
                }
                0x0041_d308 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d34c; continue; }
                    pc = 0x0041_d318; continue;
                }
                0x0041_d318 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 2i64) as u64;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lw(c.g[S1][0] as u32); pc = 0x0041_d344; continue; }
                    pc = 0x0041_d328; continue;
                }
                0x0041_d328 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.sb(c.g[V0][0] as u32, c.g[V1][0]);
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    if t { pc = 0x0041_d3cc; continue; }
                    pc = 0x0041_d344; continue;
                }
                0x0041_d344 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = sx(sp + SIGN);
                    if t { pc = 0x0041_d3dc; continue; }
                    pc = 0x0041_d34c; continue;
                }
                0x0041_d34c => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d360; continue; }
                    pc = 0x0041_d354; continue;
                }
                0x0041_d354 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d360; continue;
                }
                0x0041_d360 => {
                    c.cycles += 6;
                    c.g[A1][0] = sx(sp + SIGN);
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x0041d370);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d370)?;
                    let t = true;
                    c.g[V0][0] = 0x80;
                    if t { pc = 0x0041_d428; continue; }
                    pc = 0x0041_d378; continue;
                }
                0x0041_d378 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S2][0] & HASHX;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x30;
                    if t { pc = 0x0041_d424; continue; }
                    pc = 0x0041_d384; continue;
                }
                0x0041_d384 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.sb(sp + PREFIXBUF, c.g[V0][0]);
                    c.g[V1][0] = c.g[V1][0] & 0x200;
                    let t = c.g[V1][0] == 0u64;
                    c.sb(sp + PREFIXBUF + 1, c.g[S5][0]);
                    if t { pc = 0x0041_d3fc; continue; }
                    pc = 0x0041_d398; continue;
                }
                0x0041_d398 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 3i64) as u64;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lw(c.g[S1][0] as u32); pc = 0x0041_d3d8; continue; }
                    pc = 0x0041_d3a8; continue;
                }
                0x0041_d3a8 => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V1][0] = c.lb(sp + PREFIXBUF);
                    c.g[A0][0] = c.lb(sp + PREFIXBUF + 1);
                    c.sb(c.g[V0][0] as u32, c.g[V1][0]);
                    c.sb((c.g[V0][0] as u32).wrapping_add(0x1), c.g[A0][0]);
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2));
                    pc = 0x0041_d3cc; continue;
                }
                0x0041_d3cc => {
                    c.cycles += 3;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d424; continue; }
                    pc = 0x0041_d3d8; continue;
                }
                0x0041_d3d8 => {
                    c.cycles += 1;
                    c.g[A1][0] = sx(sp + PREFIXBUF);
                    pc = 0x0041_d3dc; continue;
                }
                0x0041_d3dc => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041d3e4);
                    callee::MEMCPY.call(c, 0x0041_d3e4)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d424; continue; }
                    pc = 0x0041_d3fc; continue;
                }
                0x0041_d3fc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d414; continue; }
                    pc = 0x0041_d408; continue;
                }
                0x0041_d408 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d414; continue;
                }
                0x0041_d414 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx(sp + PREFIXBUF);
                    c.g[A2][0] = 0x2;
                    c.g[RA][0] = sx(0x0041d424);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d424)?;
                    pc = 0x0041_d424; continue;
                }
                0x0041_d424 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x80;
                    pc = 0x0041_d428; continue;
                }
                // The '0' prefix of an alternate octal.
                0x0041_d428 => {
                    c.cycles += 2;
                    let t = c.g[FP][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw(sp + LEN);
                    if t { pc = 0x0041_d598; continue; }
                    pc = 0x0041_d430; continue;
                }
                0x0041_d430 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(sp + WIDTH);
                    c.g[V1][0] = c.lw(sp + PAD);
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t { pc = 0x0041_d594; continue; }
                    pc = 0x0041_d444; continue;
                }
                0x0041_d444 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = 0x4a0000;
                    if t { pc = 0x0041_d504; continue; }
                    pc = 0x0041_d44c; continue;
                }
                0x0041_d44c => {
                    c.cycles += 3;
                    c.g[S5][0] = 0x1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041_d458; continue;
                }
                // Zero pad in 16-byte chunks.
                0x0041_d458 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d4d8; continue; }
                    pc = 0x0041_d464; continue;
                }
                0x0041_d464 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lw(c.g[S1][0] as u32); pc = 0x0041_d4b8; continue; }
                    pc = 0x0041_d474; continue;
                }
                0x0041_d474 => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    c.ldl(4, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(4, c.g[V1][0] as u32);
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(5, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(4, c.g[V0][0] as u32);
                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d4f4; continue; }
                    pc = 0x0041_d4b8; continue;
                }
                0x0041_d4b8 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041d4c0);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    callee::MEMCPY.call(c, 0x0041_d4c0)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d4f4; continue; }
                    pc = 0x0041_d4d8; continue;
                }
                0x0041_d4d8 => {
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 { c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[S5][0]); pc = 0x0041_d4e0; continue; }
                    pc = 0x0041_d4e0; continue;
                }
                0x0041_d4e0 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041d4f4);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d4f4)?;
                    pc = 0x0041_d4f4; continue;
                }
                0x0041_d4f4 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc)); if back_edge_unwinds(c, 0x0041_d458) { return Ok(()); } pc = 0x0041_d458; continue; }
                    pc = 0x0041_d504; continue;
                }
                // Chunked zero padding.
                0x0041_d504 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d570; continue; }
                    pc = 0x0041_d514; continue;
                }
                0x0041_d514 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    if t { pc = 0x0041_d54c; continue; }
                    pc = 0x0041_d524; continue;
                }
                0x0041_d524 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d530);
                    c.g[A2][0] = c.g[S0][0];
                    callee::MEMCPY.call(c, 0x0041_d530)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d594; continue; }
                    pc = 0x0041_d54c; continue;
                }
                0x0041_d54c => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d558);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    callee::MEMCPY.call(c, 0x0041_d558)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d594; continue; }
                    pc = 0x0041_d570; continue;
                }
                0x0041_d570 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d584; continue; }
                    pc = 0x0041_d578; continue;
                }
                0x0041_d578 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d584; continue;
                }
                0x0041_d584 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041d594);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d594)?;
                    pc = 0x0041_d594; continue;
                }
                0x0041_d594 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw(sp + LEN);
                    pc = 0x0041_d598; continue;
                }
                // Sign, prefix, digits.
                0x0041_d598 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw(sp + PREC);
                    c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t { pc = 0x0041_d6f4; continue; }
                    pc = 0x0041_d5a8; continue;
                }
                0x0041_d5a8 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = 0x4a0000;
                    if t { pc = 0x0041_d664; continue; }
                    pc = 0x0041_d5b0; continue;
                }
                0x0041_d5b0 => {
                    c.cycles += 2;
                    c.g[S5][0] = 0x1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041_d5b8; continue;
                }
                // Padding after a left-justified number.
                0x0041_d5b8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d638; continue; }
                    pc = 0x0041_d5c4; continue;
                }
                0x0041_d5c4 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lw(c.g[S1][0] as u32); pc = 0x0041_d618; continue; }
                    pc = 0x0041_d5d4; continue;
                }
                0x0041_d5d4 => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    c.ldl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[A0][0] as u32);
                    c.ldl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[V0][0] as u32);
                    c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d654; continue; }
                    pc = 0x0041_d618; continue;
                }
                0x0041_d618 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041d620);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    callee::MEMCPY.call(c, 0x0041_d620)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d654; continue; }
                    pc = 0x0041_d638; continue;
                }
                0x0041_d638 => {
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 { c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[S5][0]); pc = 0x0041_d640; continue; }
                    pc = 0x0041_d640; continue;
                }
                0x0041_d640 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041d654);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d654)?;
                    pc = 0x0041_d654; continue;
                }
                0x0041_d654 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc)); if back_edge_unwinds(c, 0x0041_d5b8) { return Ok(()); } pc = 0x0041_d5b8; continue; }
                    pc = 0x0041_d664; continue;
                }
                0x0041_d664 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d6d0; continue; }
                    pc = 0x0041_d674; continue;
                }
                0x0041_d674 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    if t { pc = 0x0041_d6ac; continue; }
                    pc = 0x0041_d684; continue;
                }
                0x0041_d684 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d690);
                    c.g[A2][0] = c.g[S0][0];
                    callee::MEMCPY.call(c, 0x0041_d690)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d6f4; continue; }
                    pc = 0x0041_d6ac; continue;
                }
                0x0041_d6ac => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d6b8);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    callee::MEMCPY.call(c, 0x0041_d6b8)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d6f4; continue; }
                    pc = 0x0041_d6d0; continue;
                }
                0x0041_d6d0 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d6e4; continue; }
                    pc = 0x0041_d6d8; continue;
                }
                0x0041_d6d8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d6e4; continue;
                }
                0x0041_d6e4 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5a50));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041d6f4);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d6f4)?;
                    pc = 0x0041_d6f4; continue;
                }
                0x0041_d6f4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw(sp + LEN);
                    if t { pc = 0x0041_d760; continue; }
                    pc = 0x0041_d704; continue;
                }
                0x0041_d704 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    if t { pc = 0x0041_d73c; continue; }
                    pc = 0x0041_d714; continue;
                }
                0x0041_d714 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x0041d71c);
                    c.g[A1][0] = c.g[S4][0];
                    callee::MEMCPY.call(c, 0x0041_d71c)?;
                    c.g[A0][0] = c.lw(sp + LEN);
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d788; continue; }
                    pc = 0x0041_d73c; continue;
                }
                0x0041_d73c => {
                    c.cycles += 9;
                    c.g[A2][0] = c.g[V1][0];
                    c.g[RA][0] = sx(0x0041d748);
                    c.g[A1][0] = c.g[S4][0];
                    callee::MEMCPY.call(c, 0x0041_d748)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d788; continue; }
                    pc = 0x0041_d760; continue;
                }
                0x0041_d760 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d778; continue; }
                    pc = 0x0041_d76c; continue;
                }
                0x0041_d76c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d778; continue;
                }
                0x0041_d778 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A2][0] = c.lw(sp + LEN);
                    c.g[RA][0] = sx(0x0041d788);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d788)?;
                    pc = 0x0041_d788; continue;
                }
                0x0041_d788 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw(sp + GROUP_FLAG);
                    let t = c.g[A1][0] == 0u64;
                    c.g[A2][0] = c.lw(sp + WIDTH);
                    if t { pc = 0x0041_d8f4; continue; }
                    pc = 0x0041_d794; continue;
                }
                0x0041_d794 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(sp + PAD);
                    c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t { pc = 0x0041_d8f4; continue; }
                    pc = 0x0041_d7a4; continue;
                }
                0x0041_d7a4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S6][0] = 0x4a0000;
                    if t { pc = 0x0041_d864; continue; }
                    pc = 0x0041_d7ac; continue;
                }
                0x0041_d7ac => {
                    c.cycles += 3;
                    c.g[S2][0] = 0x1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041_d7b8; continue;
                }
                // Padding after a left-adjusted string (spaces).
                0x0041_d7b8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d838; continue; }
                    pc = 0x0041_d7c4; continue;
                }
                0x0041_d7c4 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lw(c.g[S1][0] as u32); pc = 0x0041_d818; continue; }
                    pc = 0x0041_d7d4; continue;
                }
                0x0041_d7d4 => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A2][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[V0][0] as u32);
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d854; continue; }
                    pc = 0x0041_d818; continue;
                }
                0x0041_d818 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041d820);
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    callee::MEMCPY.call(c, 0x0041_d820)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d854; continue; }
                    pc = 0x0041_d838; continue;
                }
                0x0041_d838 => {
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 { c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[S2][0]); pc = 0x0041_d840; continue; }
                    pc = 0x0041_d840; continue;
                }
                0x0041_d840 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041d854);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d854)?;
                    pc = 0x0041_d854; continue;
                }
                0x0041_d854 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc)); if back_edge_unwinds(c, 0x0041_d7b8) { return Ok(()); } pc = 0x0041_d7b8; continue; }
                    pc = 0x0041_d864; continue;
                }
                0x0041_d864 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    if c.g[V0][0] == 0u64 { c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc)); pc = 0x0041_d8d0; continue; }
                    pc = 0x0041_d874; continue;
                }
                0x0041_d874 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    if t { pc = 0x0041_d8ac; continue; }
                    pc = 0x0041_d884; continue;
                }
                0x0041_d884 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d890);
                    c.g[A2][0] = c.g[S0][0];
                    callee::MEMCPY.call(c, 0x0041_d890)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t { pc = 0x0041_d8f4; continue; }
                    pc = 0x0041_d8ac; continue;
                }
                0x0041_d8ac => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041d8b8);
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    callee::MEMCPY.call(c, 0x0041_d8b8)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t { pc = 0x0041_d8f4; continue; }
                    pc = 0x0041_d8d0; continue;
                }
                0x0041_d8d0 => {
                    c.cycles += 2;
                    if c.g[V0][0] != 0u64 { c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe)); pc = 0x0041_d8e4; continue; }
                    pc = 0x0041_d8d8; continue;
                }
                0x0041_d8d8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041_d8e4; continue;
                }
                0x0041_d8e4 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x5a60));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041d8f4);
                    c.g[A3][0] = 0u64;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d8f4)?;
                    pc = 0x0041_d8f4; continue;
                }
                // Pad after a left-justified conversion, 16 bytes at a time.
                0x0041_d8f4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = (c.g[V0][0] as i64) > 0;
                    c.g[V1][0] = c.lw(sp + PAD);
                    if t { pc = 0x0041_d91c; continue; }
                    pc = 0x0041_d900; continue;
                }
                0x0041_d900 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw(sp + WIDTH);
                    if t { pc = 0x0041_d920; continue; }
                    pc = 0x0041_d910; continue;
                }
                0x0041_d910 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    let t = true;
                    c.sw(sp + WRITTEN, c.g[V0][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cac0) { return Ok(()); } pc = 0x0041_cac0; continue; }
                    pc = 0x0041_d91c; continue;
                }
                0x0041_d91c => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw(sp + WIDTH);
                    pc = 0x0041_d920; continue;
                }
                0x0041_d920 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw(sp + WRITTEN);
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    if c.g[V0][0] == 0 { c.g[A0][0] = c.g[V1][0]; }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    let t = true;
                    c.sw(sp + WRITTEN, c.g[A1][0]);
                    if t { if back_edge_unwinds(c, 0x0041_cac0) { return Ok(()); } pc = 0x0041_cac0; continue; }
                    pc = 0x0041_d938; continue;
                }
                0x0041_d938 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041_d93c; continue;
                }
                // A conversion follows.
                0x0041_d93c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw(sp + WRITTEN);
                    if t { pc = 0x0041_d960; continue; }
                    pc = 0x0041_d948; continue;
                }
                0x0041_d948 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0041d95c);
                    c.g[A3][0] = 0x1;
                    callee::BUFFERED_WRITE.call(c, 0x0041_d95c)?;
                    c.g[V0][0] = c.lw(sp + WRITTEN);
                    pc = 0x0041_d960; continue;
                }
                // Epilogue: restore f16-f25, f30 and ra; return written.
                0x0041_d960 => {
                    c.cycles += 12;
                    c.lq(16, sp + 0x100);
                    c.lq(17, sp + 0xf0);
                    c.lq(18, sp + 0xe0);
                    c.lq(19, sp + 0xd0);
                    c.lq(20, sp + 0xc0);
                    c.lq(21, sp + 0xb0);
                    c.lq(22, sp + 0xa0);
                    c.lq(23, sp + 0x90);
                    c.lq(30, sp + 0x80);
                    c.g[RA][0] = c.ld(sp + 0x70);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx(sp + 0x110);
                    c.pc = t; return Ok(());
                }
                other => {
                    c.jump_out(other, 0x0041_ca70, 0x0041_d990);
                    return Ok(());
                }
            }
        }

    })
}

// ------------------------------------------------------------ _fpadd_parts_d

/// `fp_number_type* _fpadd_parts_d(fp_number_type* a, fp_number_type* b,
/// fp_number_type* tmp)` (0x411cd8, libgcc soft-float): the core of
/// `__adddf3`/`__subdf3` on unpacked operands (class, sign, exponent,
/// fraction; see `__unpack_d`).
///
/// - A NaN operand is returned as is (`a` first); infinity + infinity of
///   opposite signs returns the static NaN (0x52adc0); an infinity or a zero
///   operand returns the other one; zero + zero writes `tmp` as a copy of
///   `a` with the signs and-ed.
/// - Otherwise the smaller exponent's fraction is shifted right to align
///   (keeping a sticky low bit), or dropped when the exponents are 64 or
///   more apart; the fractions are added or subtracted by sign into `tmp`
///   (negative differences flip the sign), normalised left until the
///   implicit one reaches bit 60 and shifted right once (sticky) when the
///   sum overflowed past it. `tmp` becomes class "number"; returns `tmp`.
///
/// Registers as the original: t0 = a (then a's sign), a1 = b (then b's
/// sign, then the fraction), a3 = the exponent, t2/t3 = b's/a's fraction.
pub fn fpadd_parts_d(c: &mut Cpu) {
    const CLASS: u32 = 0x0;
    const SIGN: u32 = 0x4;
    /// The static NaN result (`0x530000 - 0x5240`).
    const NAN: u64 = 0x0052_adc0;

    'ret_a: {
        c.cycles += 5;
        c.g[T0][0] = c.g[A0][0];
        c.g[A0][0] = c.lw(at(c, T0, CLASS));
        c.g[V0][0] = (c.g[A0][0] < 2) as u64;
        if c.g[V0][0] != 0 {
            break 'ret_a; // a is a NaN
        }
        c.g[V1][0] = c.lw(at(c, A1, CLASS));
        'ret_b: {
            c.cycles += 3;
            c.g[V0][0] = (c.g[V1][0] < 2) as u64;
            let b_nan = c.g[V0][0] != 0;
            c.g[V0][0] = c.g[A0][0] ^ 0x4;
            if b_nan {
                break 'ret_b;
            }
            c.cycles += 2;
            let a_inf = c.g[V0][0] == 0;
            c.g[V0][0] = c.g[V1][0] ^ 0x4;
            if a_inf {
                // inf + x: x finite, or the same infinity, gives a.
                c.cycles += 2;
                if c.g[V0][0] != 0 {
                    break 'ret_a;
                }
                c.cycles += 4;
                c.g[V1][0] = c.lw(at(c, A1, SIGN));
                c.g[V0][0] = c.lw(at(c, T0, SIGN));
                let same = c.g[V0][0] == c.g[V1][0];
                c.g[V0][0] = 0x0053_0000;
                if same {
                    break 'ret_a;
                }
                c.cycles += 2;
                c.g[V0][0] = NAN;
                ret(c);
                return;
            }
            c.cycles += 2;
            let b_inf = c.g[V0][0] == 0;
            c.g[V0][0] = c.g[V1][0] ^ 0x2;
            if b_inf {
                break 'ret_b;
            }
            c.cycles += 2;
            let b_zero = c.g[V0][0] == 0;
            c.g[V0][0] = c.g[A0][0] ^ 0x2;
            if b_zero {
                c.cycles += 2;
                let a_nonzero = c.g[V0][0] != 0;
                c.g[V0][0] = c.g[A2][0];
                if a_nonzero {
                    break 'ret_a;
                }
                // zero + zero: tmp = a with sign a.sign & b.sign.
                c.cycles += 11;
                c.g[A0][0] = c.ld(at(c, T0, 0));
                c.sd(at(c, A2, 0), c.g[A0][0]);
                c.g[V1][0] = c.ld(at(c, T0, 0x8));
                c.sd(at(c, A2, 0x8), c.g[V1][0]);
                c.g[A0][0] = c.ld(at(c, T0, 0x10));
                c.sd(at(c, A2, 0x10), c.g[A0][0]);
                c.g[V1][0] = c.lw(at(c, T0, SIGN));
                c.g[A0][0] = c.lw(at(c, A1, SIGN));
                c.g[V1][0] &= c.g[A0][0];
                c.sw(at(c, A2, SIGN), c.g[V1][0]);
                ret(c);
                return;
            }
            c.cycles += 2;
            let a_zero = c.g[V0][0] == 0;
            c.g[V0][0] = u64::MAX;
            if a_zero {
                break 'ret_b;
            }
            fpadd_numbers(c);
            return;
        }
        c.cycles += 2;
        c.g[V0][0] = c.g[A1][0];
        ret(c);
        return;
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[T0][0];
    ret(c);
}

/// `_fpadd_parts_d` on two numbers (from 0x411d74; v0 = -1, t0 = a, a1 = b,
/// a2 = tmp): align, add, normalise, return `tmp`.
pub(crate) fn fpadd_numbers(c: &mut Cpu) {
    const SIGN: u32 = 0x4;
    const EXP: u32 = 0x8;
    const FRAC: u32 = 0x10;
    /// The implicit one's bit (60) times two, minus one: fractions at or
    /// below it are normalised further.
    const NORMAL_LIMIT: u64 = (u64::MAX << 5) >> 4;
    /// Above this the sum carried past bit 60.
    const OVERFLOW_LIMIT: u64 = u64::MAX >> 3;

    // Align the exponents.
    'aligned: {
        'far_apart: {
            c.cycles += 10;
            c.g[A3][0] = c.lw(at(c, T0, EXP)); // a.exp
            c.g[T1][0] = c.lw(at(c, A1, EXP)); // b.exp
            c.g[T3][0] = c.ld(at(c, T0, FRAC)); // a.frac
            c.g[V1][0] = sx((c.g[A3][0] as u32).wrapping_sub(c.g[T1][0] as u32));
            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
            c.g[A0][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
            if c.g[V0][0] == 0 {
                c.g[V1][0] = c.g[A0][0];
            }
            c.g[V1][0] = ((c.g[V1][0] as i64) < 64) as u64;
            c.g[T2][0] = c.ld(at(c, A1, FRAC)); // b.frac
            if c.g[V1][0] == 0 {
                break 'far_apart;
            }
            // Shift b's fraction right while b.exp < a.exp (sticky bit 0).
            'shift_a: {
                'b_not_smaller: {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[T1][0] as i64) < (c.g[A3][0] as i64)) as u64;
                    let b_smaller = c.g[V0][0] != 0;
                    c.g[T0][0] = c.lw(at(c, T0, SIGN));
                    if !b_smaller {
                        break 'b_not_smaller;
                    }
                    c.cycles += 2;
                    c.g[A1][0] = c.lw(at(c, A1, SIGN));
                    loop {
                        c.cycles += 7;
                        c.g[V0][0] = c.g[T2][0] >> 1;
                        c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(1));
                        c.g[V1][0] = c.g[T2][0] & 0x1;
                        c.g[A0][0] = ((c.g[T1][0] as i64) < (c.g[A3][0] as i64)) as u64;
                        c.g[T2][0] = c.g[V1][0] | c.g[V0][0];
                        if c.g[A0][0] == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0041_1db8);
                        }
                    }
                    c.cycles += 2;
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[T1][0] as i64)) as u64;
                    break 'shift_a;
                }
                c.cycles += 2;
                c.g[A1][0] = c.lw(at(c, A1, SIGN));
                c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[T1][0] as i64)) as u64;
            }
            // Shift a's fraction right by b.exp - a.exp (sticky bit 0).
            c.cycles += 2;
            if c.g[V0][0] == 0 {
                break 'aligned;
            }
            c.cycles += 1;
            c.g[A3][0] = sx((c.g[T1][0] as u32).wrapping_sub(c.g[A3][0] as u32));
            loop {
                c.cycles += 7;
                c.g[V1][0] = c.g[T3][0] >> 1;
                c.g[V0][0] = c.g[T3][0] & 0x1;
                c.g[T3][0] = c.g[V0][0] | c.g[V1][0];
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(1));
                if c.g[A3][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0041_1df0);
                }
            }
            c.cycles += 2;
            c.g[A3][0] = c.g[T1][0];
            break 'aligned;
        }
        // 64 or more apart: the smaller operand's fraction drops out.
        c.cycles += 3;
        c.g[V0][0] = ((c.g[T1][0] as i64) < (c.g[A3][0] as i64)) as u64;
        let b_smaller = c.g[V0][0] != 0;
        c.g[T0][0] = c.lw(at(c, T0, SIGN));
        if b_smaller {
            c.cycles += 3;
            c.g[T2][0] = 0;
            c.g[A1][0] = c.lw(at(c, A1, SIGN));
            break 'aligned;
        }
        c.cycles += 3;
        c.g[A3][0] = c.g[T1][0];
        c.g[A1][0] = c.lw(at(c, A1, SIGN));
        c.g[T3][0] = 0;
    }

    // Add (same signs) or subtract (the negative one from the other).
    'normalised: {
        c.cycles += 2;
        let same_sign = c.g[T0][0] == c.g[A1][0];
        c.g[V0][0] = c.g[T3][0].wrapping_add(c.g[T2][0]);
        if same_sign {
            c.cycles += 4;
            c.sw(at(c, A2, SIGN), c.g[T0][0]);
            c.sw(at(c, A2, EXP), c.g[A3][0]);
            c.g[A1][0] = c.g[V0][0];
            c.sd(at(c, A2, FRAC), c.g[V0][0]);
            break 'normalised;
        }
        c.cycles += 2;
        let a_negative = c.g[T0][0] != 0;
        c.g[V0][0] = c.g[T2][0].wrapping_sub(c.g[T3][0]);
        if !a_negative {
            c.cycles += 1;
            c.g[V0][0] = c.g[T3][0].wrapping_sub(c.g[T2][0]);
        }
        c.cycles += 2;
        let negative = (c.g[V0][0] as i64) < 0;
        c.g[V1][0] = 0u64.wrapping_sub(c.g[V0][0]);
        c.cycles += 4;
        c.sw(at(c, A2, EXP), c.g[A3][0]);
        if negative {
            c.g[V0][0] = 0x1;
            c.sd(at(c, A2, FRAC), c.g[V1][0]);
            c.sw(at(c, A2, SIGN), c.g[V0][0]);
        } else {
            c.sd(at(c, A2, FRAC), c.g[V0][0]);
            c.sw(at(c, A2, SIGN), 0);
        }
        // Normalise: shift left until the implicit one reaches bit 60.
        c.cycles += 8;
        c.g[A1][0] = c.ld(at(c, A2, FRAC));
        c.g[V0][0] = NORMAL_LIMIT;
        c.g[V1][0] = c.g[A1][0].wrapping_sub(1);
        c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
        c.g[A3][0] = c.g[A1][0];
        if c.g[V0][0] != 0 {
            break 'normalised;
        }
        c.cycles += 3;
        c.g[A1][0] = NORMAL_LIMIT;
        loop {
            c.cycles += 9;
            c.g[V0][0] = c.lw(at(c, A2, EXP));
            c.g[A0][0] = c.g[A3][0] << 1;
            c.g[V1][0] = c.g[A0][0].wrapping_sub(1);
            c.sd(at(c, A2, FRAC), c.g[A0][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            c.g[V1][0] = (c.g[A1][0] < c.g[V1][0]) as u64;
            c.sw(at(c, A2, EXP), c.g[V0][0]);
            c.g[A3][0] = c.g[A0][0];
            if c.g[V1][0] != 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0041_1ea0);
            }
        }
        c.cycles += 2;
        c.g[A1][0] = c.g[A0][0];
    }

    // Class "number"; a carry past the implicit one shifts right once.
    c.cycles += 6;
    c.g[V1][0] = 0x3;
    c.g[V0][0] = ((OVERFLOW_LIMIT) < c.g[A1][0]) as u64;
    c.sw(at(c, A2, 0), c.g[V1][0]);
    if c.g[V0][0] != 0 {
        c.cycles += 7;
        c.g[V0][0] = c.lw(at(c, A2, EXP));
        c.g[A0][0] = c.g[A1][0] >> 1;
        c.g[V1][0] = c.g[A1][0] & 0x1;
        c.g[V1][0] |= c.g[A0][0];
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
        c.sd(at(c, A2, FRAC), c.g[V1][0]);
        c.sw(at(c, A2, EXP), c.g[V0][0]);
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[A2][0];
    ret(c);
}

// ---------------------------------------------------------------------------
// _fpadd_parts_f (0x004130f8)

/// `int _fpadd_parts_f(const fp_number_type *a, const fp_number_type *b,
/// fp_number_type *r)` (0x4130f8, libgcc soft-float core): add the
/// unpacked single-precision operands `a` and `b`, storing the sum in
/// `r`. Class/zero/sign cases short-circuit; otherwise the fractions are
/// aligned by the exponent difference and added or subtracted by sign.
/// Kept in the generated block shape.
pub fn fpadd_parts_f(c: &mut Cpu) {
    'b_41310c: {
        c.cycles += 5;
        c.g[T1][0] = c.g[A0][0];
        c.g[A0][0] = c.lw(c.g[T1][0] as u32);
        c.g[V0][0] = (c.g[A0][0] < 0x2u64) as u64;
        if c.g[V0][0] == 0u64 {
            c.g[V1][0] = c.lw(c.g[A1][0] as u32);
            'b_413120: {
                c.cycles += 3;
                c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = c.g[A0][0] ^ 0x4;
                if t {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.g[V1][0] ^ 0x4;
                    if t {
                        c.cycles += 2;
                        let t = c.g[V0][0] == 0u64;
                        c.g[V0][0] = c.g[V1][0] ^ 0x2;
                        if t {
                            break 'b_413120;
                        } else {
                            c.cycles += 2;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V0][0] = c.g[A0][0] ^ 0x2;
                            if t {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = 0xffffffffffffffff;
                                if t {
                                    break 'b_413120;
                                } else {
                                    'b_413260: {
                                        'b_41323c: {
                                            c.cycles += 10;
                                            c.g[A3][0] =
                                                c.lw((c.g[T1][0] as u32).wrapping_add(0x8));
                                            c.g[T0][0] =
                                                c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                                            c.g[T3][0] =
                                                c.lw((c.g[T1][0] as u32).wrapping_add(0xc));
                                            c.g[V1][0] =
                                                sx((c.g[A3][0] as u32)
                                                    .wrapping_sub(c.g[T0][0] as u32));
                                            c.g[V0][0] =
                                                ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                            c.g[A0][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
                                            if c.g[V0][0] == 0 {
                                                c.g[V1][0] = c.g[A0][0];
                                            }
                                            c.g[V1][0] = ((c.g[V1][0] as i64) < 32i64) as u64;
                                            let t = c.g[V1][0] == 0u64;
                                            c.g[T2][0] =
                                                c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                                            if t {
                                                break 'b_41323c;
                                            } else {
                                                'b_41320c: {
                                                    'b_413204: {
                                                        c.cycles += 3;
                                                        c.g[V0][0] = ((c.g[T0][0] as i64)
                                                            < (c.g[A3][0] as i64))
                                                            as u64;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[T1][0] = c
                                                            .lw((c.g[T1][0] as u32)
                                                                .wrapping_add(0x4));
                                                        if t {
                                                            break 'b_413204;
                                                        } else {
                                                            c.cycles += 1;
                                                            c.g[A1][0] = c.lw((c.g[A1][0] as u32)
                                                                .wrapping_add(0x4));
                                                            'l_4131e0: loop {
                                                                c.cycles += 7;
                                                                c.g[V0][0] =
                                                                    sx((c.g[T2][0] as u32) >> 1);
                                                                c.g[T0][0] = sx((c.g[T0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x1));
                                                                c.g[V1][0] = c.g[T2][0] & 0x1;
                                                                c.g[A0][0] = ((c.g[T0][0] as i64)
                                                                    < (c.g[A3][0] as i64))
                                                                    as u64;
                                                                c.g[T2][0] =
                                                                    c.g[V1][0] | c.g[V0][0];
                                                                let t = c.g[A0][0] != 0u64;
                                                                if t {
                                                                    if event_due(c) {
                                                                        deliver_event_here(
                                                                            c,
                                                                            0x0041_31e0,
                                                                        );
                                                                    }
                                                                    continue 'l_4131e0;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    let t = true;
                                                                    c.g[V0][0] = ((c.g[A3][0]
                                                                        as i64)
                                                                        < (c.g[T0][0] as i64))
                                                                        as u64;
                                                                    if t {
                                                                        break 'b_41320c;
                                                                    } else {
                                                                        break 'b_413204;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 2;
                                                    c.g[A1][0] =
                                                        c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                                    c.g[V0][0] = ((c.g[A3][0] as i64)
                                                        < (c.g[T0][0] as i64))
                                                        as u64;
                                                    break 'b_41320c;
                                                }
                                                c.cycles += 2;
                                                let t = c.g[V0][0] == 0u64;
                                                if t {
                                                    break 'b_413260;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[A3][0] = sx((c.g[T0][0] as u32)
                                                        .wrapping_sub(c.g[A3][0] as u32));
                                                    'l_413218: loop {
                                                        c.cycles += 7;
                                                        c.g[V1][0] = sx((c.g[T3][0] as u32) >> 1);
                                                        c.g[V0][0] = c.g[T3][0] & 0x1;
                                                        c.g[T3][0] = c.g[V0][0] | c.g[V1][0];
                                                        c.g[A3][0] =
                                                            sx((c.g[A3][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        let t = c.g[A3][0] != 0u64;
                                                        if t {
                                                            if event_due(c) {
                                                                deliver_event_here(c, 0x0041_3218);
                                                            }
                                                            continue 'l_413218;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[A3][0] = c.g[T0][0];
                                                            if t {
                                                                break 'b_413260;
                                                            } else {
                                                                break 'b_41323c;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        'b_413254: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                ((c.g[T0][0] as i64) < (c.g[A3][0] as i64)) as u64;
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[T1][0] =
                                                c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                                            if t {
                                                break 'b_413254;
                                            } else {
                                                c.cycles += 3;
                                                c.g[T2][0] = 0u64;
                                                let t = true;
                                                c.g[A1][0] =
                                                    c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    break 'b_413260;
                                                } else {
                                                    break 'b_413254;
                                                }
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[A3][0] = c.g[T0][0];
                                        c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                        c.g[T3][0] = 0u64;
                                        break 'b_413260;
                                    }
                                    'b_4132fc: {
                                        'b_4132ec: {
                                            c.cycles += 2;
                                            let t = c.g[T1][0] == c.g[A1][0];
                                            c.g[V0][0] =
                                                sx((c.g[T3][0] as u32)
                                                    .wrapping_add(c.g[T2][0] as u32));
                                            if t {
                                                break 'b_4132ec;
                                            } else {
                                                'b_413274: {
                                                    c.cycles += 2;
                                                    let t = c.g[T1][0] != 0u64;
                                                    c.g[V0][0] = sx((c.g[T2][0] as u32)
                                                        .wrapping_sub(c.g[T3][0] as u32));
                                                    if t {
                                                        break 'b_413274;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.g[V0][0] = sx((c.g[T3][0] as u32)
                                                            .wrapping_sub(c.g[T2][0] as u32));
                                                        break 'b_413274;
                                                    }
                                                }
                                                'b_41329c: {
                                                    'b_41328c: {
                                                        c.cycles += 2;
                                                        let t = (c.g[V0][0] as i64) < 0;
                                                        c.g[V1][0] =
                                                            sx(0u32
                                                                .wrapping_sub(c.g[V0][0] as u32));
                                                        if t {
                                                            break 'b_41328c;
                                                        } else {
                                                            c.cycles += 4;
                                                            c.sw(
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                c.g[A3][0],
                                                            );
                                                            c.sw(
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0xc),
                                                                c.g[V0][0],
                                                            );
                                                            let t = true;
                                                            c.sw(
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                0u64,
                                                            );
                                                            if t {
                                                                break 'b_41329c;
                                                            } else {
                                                                break 'b_41328c;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 4;
                                                    c.sw(
                                                        (c.g[A2][0] as u32).wrapping_add(0x8),
                                                        c.g[A3][0],
                                                    );
                                                    c.g[V0][0] = 0x1;
                                                    c.sw(
                                                        (c.g[A2][0] as u32).wrapping_add(0xc),
                                                        c.g[V1][0],
                                                    );
                                                    c.sw(
                                                        (c.g[A2][0] as u32).wrapping_add(0x4),
                                                        c.g[V0][0],
                                                    );
                                                    break 'b_41329c;
                                                }
                                                c.cycles += 7;
                                                c.g[A1][0] =
                                                    c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                                                c.g[V0][0] = 0x3fff0000;
                                                c.g[V0][0] = c.g[V0][0] | 0xfffe;
                                                c.g[V1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                                                c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[A3][0] = c.g[A1][0];
                                                if t {
                                                    break 'b_4132fc;
                                                } else {
                                                    c.cycles += 2;
                                                    c.g[A1][0] = 0x3fff0000;
                                                    c.g[A1][0] = c.g[A1][0] | 0xfffe;
                                                    'l_4132c0: loop {
                                                        c.cycles += 9;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x8));
                                                        c.g[A0][0] = sx((c.g[A3][0] as u32) << 1);
                                                        c.g[V1][0] =
                                                            sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        c.sw(
                                                            (c.g[A2][0] as u32).wrapping_add(0xc),
                                                            c.g[A0][0],
                                                        );
                                                        c.g[V0][0] =
                                                            sx((c.g[V0][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        c.g[V1][0] =
                                                            (c.g[A1][0] < c.g[V1][0]) as u64;
                                                        c.sw(
                                                            (c.g[A2][0] as u32).wrapping_add(0x8),
                                                            c.g[V0][0],
                                                        );
                                                        let t = c.g[V1][0] == 0u64;
                                                        c.g[A3][0] = c.g[A0][0];
                                                        if t {
                                                            if event_due(c) {
                                                                deliver_event_here(c, 0x0041_32c0);
                                                            }
                                                            continue 'l_4132c0;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[A1][0] = c.g[A0][0];
                                                            if t {
                                                                break 'b_4132fc;
                                                            } else {
                                                                break 'b_4132ec;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 4;
                                        c.sw((c.g[A2][0] as u32).wrapping_add(0x4), c.g[T1][0]);
                                        c.sw((c.g[A2][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                                        c.g[A1][0] = c.g[V0][0];
                                        c.sw((c.g[A2][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                                        break 'b_4132fc;
                                    }
                                    'b_413324: {
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x3;
                                        let t = (c.g[A1][0] as i64) >= 0;
                                        c.sw(c.g[A2][0] as u32, c.g[V0][0]);
                                        if t {
                                            break 'b_413324;
                                        } else {
                                            c.cycles += 7;
                                            c.g[V0][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                            c.g[A0][0] = sx((c.g[A1][0] as u32) >> 1);
                                            c.g[V1][0] = c.g[A1][0] & 0x1;
                                            c.g[V1][0] = c.g[V1][0] | c.g[A0][0];
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                            c.sw((c.g[A2][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                                            c.sw((c.g[A2][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                            break 'b_413324;
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = c.g[RA][0] as u32;
                                    c.g[V0][0] = c.g[A2][0];
                                    c.pc = t;
                                    return;
                                }
                            } else {
                                c.cycles += 2;
                                let t = c.g[V0][0] != 0u64;
                                if t {
                                    break 'b_41310c;
                                } else {
                                    c.cycles += 14;
                                    c.ldl(2, (c.g[T1][0] as u32).wrapping_add(0x7));
                                    c.ldr(2, c.g[T1][0] as u32);
                                    c.ldl(3, (c.g[T1][0] as u32).wrapping_add(0xf));
                                    c.ldr(3, (c.g[T1][0] as u32).wrapping_add(0x8));
                                    c.sdl(2, (c.g[A2][0] as u32).wrapping_add(0x7));
                                    c.sdr(2, c.g[A2][0] as u32);
                                    c.sdl(3, (c.g[A2][0] as u32).wrapping_add(0xf));
                                    c.sdr(3, (c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[V1][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                                    c.g[V0][0] = c.g[A2][0];
                                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                                    let t = c.g[RA][0] as u32;
                                    c.sw((c.g[A2][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                                    c.pc = t;
                                    return;
                                }
                            }
                        }
                    } else {
                        c.cycles += 2;
                        let t = c.g[V0][0] != 0u64;
                        if t {
                            break 'b_41310c;
                        } else {
                            c.cycles += 4;
                            c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                            c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                            let t = c.g[V0][0] == c.g[V1][0];
                            c.g[V0][0] = 0x530000;
                            if t {
                                break 'b_41310c;
                            } else {
                                c.cycles += 2;
                                let t = c.g[RA][0] as u32;
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5228));
                                c.pc = t;
                                return;
                            }
                        }
                    }
                } else {
                    break 'b_413120;
                }
            }
            c.cycles += 2;
            let t = c.g[RA][0] as u32;
            c.g[V0][0] = c.g[A1][0];
            c.pc = t;
            return;
        } else {
            break 'b_41310c;
        }
    }
    c.cycles += 2;
    let t = c.g[RA][0] as u32;
    c.g[V0][0] = c.g[T1][0];
    c.pc = t;
    return;
}

/// `int _sprintf_r(struct _reent *reent, char *str, const char *fmt, ...)`
/// (0x4177b0): `sprintf` backend. A stack `__sFILE` with `__SWR|__SSTR`
/// (0x208) flags funnels into `vfprintf`; the terminator is stored by hand.
pub fn sprintf_r(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 30;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
        c.g[T4][0] = c.g[A1][0];
        c.g[V0][0] = 0x7fff0000;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x54), c.g[A0][0]);
        c.g[A1][0] = c.g[A2][0];
        c.g[V0][0] |= 0xffff;
        c.g[V1][0] = 0x208;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V1][0]);
        c.g[A0][0] = c.g[SP][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0xb8), c.g[A3][0]);
        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb8));
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[T0][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[T1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[T2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xd8), c.g[T3][0]);
        c.swc1(12, (c.g[SP][0] as u32).wrapping_add(0xa8));
        c.swc1(14, (c.g[SP][0] as u32).wrapping_add(0xac));
        c.swc1(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.swc1(18, (c.g[SP][0] as u32).wrapping_add(0xb4));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[T4][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[V0][0]);
        c.sw(c.g[SP][0] as u32, c.g[T4][0]);
        c.g[RA][0] = sx(0x0041_7814);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        callee::VFPRINTF_DISPATCH.call(c, 0x0041_7814)?;
        c.g[V1][0] = c.lw(c.g[SP][0] as u32);
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.sb(c.g[V1][0] as u32, 0u64);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
        c.pc = ra;
        Ok(())
    });
}

/// `unsigned long _strtoul_r(reent*, const char *s, char **end, int base)`
/// (0x41a840): the `strtoul` backend. Skips whitespace via the ctype
/// table, takes an optional sign and `0x` prefix, picks base 8 for a
/// leading `0` (10 otherwise) when `base` is 0, then accumulates digits
/// with overflow clamping through `__udivdi3`/`__umoddi3`/`__muldi3`.
/// Overflow keeps consuming digits so the end pointer lands past them.
pub fn strtoul_r(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S7][0] = 0x4a0000;
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x637f));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[FP][0] = c.g[A2][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S3][0] = c.g[A3][0];
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
        // Skip whitespace (ctype class 8).
        loop {
            c.cycles += 7;
            c.g[S1][0] = c.lb(c.g[S2][0] as u32);
            c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
            c.g[V0][0] &= 0x8;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            if c.g[V0][0] == 0u64 {
                break;
            }
            if back_edge_unwinds(c, 0x0041_a890) {
                return Ok(());
            }
        }
        // Optional sign (0x41a8ac/0x41a8b8/0x41a8c8/0x41a8d0/0x41a8d4):
        // only a consumed sign advances `S2`.
        c.cycles += 3;
        c.g[V0][0] = 0x2d; // '-'
        if c.g[S1][0] == c.g[V0][0] {
            c.cycles += 4;
            c.g[S1][0] = c.lb(c.g[S2][0] as u32);
            c.g[V0][0] = 0x1;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.cycles += 1;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0x2b; // '+'
            if c.g[S1][0] == c.g[V0][0] {
                c.cycles += 1;
                c.g[S1][0] = c.lb(c.g[S2][0] as u32);
                c.cycles += 1;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            }
        }
        // Base selection (0x41a8d8/0x41a8e0).
        c.cycles += 2;
        c.g[V0][0] = 0x10;
        if c.g[S3][0] != 0 {
            c.cycles += 2;
        }
        if c.g[S3][0] == 0 || c.g[S3][0] == c.g[V0][0] {
            // `0x`/`0X` prefix forces base 16 (0x41a8e8). The `V0 = 0x78`
            // below is a delay slot: gen sets it even when `S1` is not `0`.
            c.cycles += 3;
            c.g[V0][0] = 0x30; // '0'
            c.g[V0][0] = 0x78; // 'x'
            if c.g[S1][0] == 0x30 {
                c.cycles += 3;
                c.g[V1][0] = c.lb(c.g[S2][0] as u32);
                c.g[V0][0] = 0x58; // 'X'
                if c.g[V1][0] == 0x78 {
                    // 'x' (0x41a8f4 -> 0x41a908).
                    c.cycles += 3;
                    c.g[S1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[S3][0] = 0x10;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x2));
                } else {
                    // (0x41a900).
                    c.cycles += 2;
                    if c.g[V1][0] == c.g[V0][0] {
                        // 'X' (0x41a908).
                        c.cycles += 3;
                        c.g[S1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x1));
                        c.g[S3][0] = 0x10;
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x2));
                    }
                }
            }
        }
        // Default base: 8 for a leading `0`, else 10 (0x41a914/0x41a91c).
        c.cycles += 2;
        c.g[S0][0] = c.g[S3][0];
        if c.g[S3][0] == 0 {
            c.cycles += 5;
            c.g[S3][0] = 0xa;
            c.g[V1][0] = 0x8;
            c.g[V0][0] = c.g[S1][0] ^ 0x30;
            if c.g[V0][0] == 0 {
                c.g[S3][0] = c.g[V1][0];
            }
            c.g[S0][0] = c.g[S3][0];
        }
        // Cutoff/cutlim for the overflow check: `ULONG_MAX / base`,
        // `ULONG_MAX % base`.
        c.cycles += 12;
        c.g[A0][0] = 0xffffffffffffffff;
        c.g[A1][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x0041_a940);
        c.g[S4][0] = 0u64;
        callee::UDIVDI3.call(c, 0x0041_a940)?;
        c.g[A0][0] = 0xffffffffffffffff;
        c.g[S5][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x0041_a950);
        c.g[A1][0] = c.g[S0][0];
        callee::UMODDI3.call(c, 0x0041_a950)?;
        c.g[S6][0] = c.g[V0][0] << 32;
        c.g[S6][0] = ((c.g[S6][0] as i64) >> 32) as u64;
        c.g[A0][0] = 0u64;
        // Digit bytes: entry from cutoff falls into classify (0x41a9ac);
        // 0x41a960 is the loop-back head. Overflow flags but keeps
        // consuming digits so the end pointer lands past them.
        loop {
            // Classify the current byte (0x41a9ac).
            c.cycles += 6;
            c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x637f));
            c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A1][0] = c.lbu(c.g[V0][0] as u32);
            c.g[V1][0] = c.g[A1][0] & 0x4;
            c.g[V0][0] = c.g[A1][0] & 0x3;
            if c.g[V1][0] != 0 {
                // Decimal digit (0x41a9c4).
                c.cycles += 2;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x30));
            } else {
                // Letter (or terminator): cutoff check first (0x41a9cc).
                c.cycles += 2;
                c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x57));
                if c.g[V0][0] == 0 {
                    break;
                }
                // Hex-adjust (0x41a9d4).
                c.cycles += 4;
                c.g[V0][0] = c.g[A1][0] & 0x1;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x37));
                if c.g[V0][0] == 0 {
                    c.g[S1][0] = c.g[V1][0];
                }
            }
            if back_edge_unwinds(c, 0x0041_a960) {
                return Ok(());
            }
            // Range check (0x41a960).
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            // Overflow check against cutoff/cutlim (0x41a96c).
            c.cycles += 2;
            c.g[V0][0] = (c.g[S5][0] < c.g[A0][0]) as u64;
            if (c.g[S4][0] as i64) < 0 {
                // Already overflowed: keep the flag, skip the multiply.
                c.cycles += 2;
                c.g[S4][0] = 0xffffffffffffffff;
            } else {
                c.cycles += 2;
                if c.g[V0][0] != 0 {
                    // Above cutoff: flag overflow, skip the multiply.
                    c.g[S4][0] = 0xffffffffffffffff;
                } else {
                    c.cycles += 2;
                    c.g[A1][0] = c.g[S0][0];
                    if c.g[A0][0] == c.g[S5][0] {
                        // At cutoff: the next digit must fit under cutlim.
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S6][0] as i64) < (c.g[S1][0] as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            c.cycles += 2;
                            c.g[S4][0] = 0xffffffffffffffff;
                        } else {
                            c.cycles += 3;
                            c.g[RA][0] = sx(0x0041_a9a0);
                            c.g[S4][0] = 0x1;
                            callee::MULDI3.call(c, 0x0041_a9a0)?;
                            c.g[A0][0] = c.g[S1][0].wrapping_add(c.g[V0][0]);
                        }
                    } else {
                        c.cycles += 3;
                        c.g[RA][0] = sx(0x0041_a9a0);
                        c.g[S4][0] = 0x1;
                        callee::MULDI3.call(c, 0x0041_a9a0)?;
                        c.g[A0][0] = c.g[S1][0].wrapping_add(c.g[V0][0]);
                    }
                }
            }
            // Load the next byte (0x41a9a4), back to classify.
            c.cycles += 2;
            c.g[S1][0] = c.lb(c.g[S2][0] as u32);
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
        }
        // Done: `errno` marker on overflow, negation, end pointer out.
        c.cycles += 2;
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
        if (c.g[S4][0] as i64) >= 0 {
            c.cycles += 2;
            c.g[V0][0] = 0u64.wrapping_sub(c.g[A0][0]);
            if c.g[V1][0] != 0 {
                c.g[A0][0] = c.g[V0][0];
            }
        } else {
            c.cycles += 5;
            c.g[V1][0] = c.lw(c.g[SP][0] as u32);
            c.g[V0][0] = 0x22;
            c.g[A0][0] = 0xffffffffffffffff;
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
        }
        c.cycles += 2;
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        if c.g[FP][0] == 0 {
            // No end pointer wanted.
        } else {
            c.cycles += 3;
            c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
            if c.g[S4][0] == 0 {
                c.g[V0][0] = c.g[V1][0];
            }
            c.sw(c.g[FP][0] as u32, c.g[V0][0]);
        }
        c.cycles += 13;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[V0][0] = c.g[A0][0];
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = ra;
        Ok(())
    });
}

/// `char *vfprintf_StrReverse(char*)` (0x41ae70): reverse a NUL-terminated
/// string in place; returns the original pointer.
pub fn vfprintf_str_reverse(c: &mut Cpu) {
    c.cycles += 4;
    c.g[T1][0] = c.g[A0][0];
    c.g[V0][0] = c.lb(c.g[T1][0] as u32);
    c.g[A3][0] = 0u64;
    if c.g[V0][0] != 0 {
        c.cycles += 2;
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
        loop {
            c.cycles += 7;
            c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[A3][0] as u32));
            c.g[V1][0] = c.lb(c.g[V0][0] as u32);
            if c.g[V1][0] == 0 {
                break;
            }
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
            if event_due(c) {
                deliver_event_here(c, 0x0041_ae88);
            }
        }
    }
    // `A3` is now `strlen + 1` (1 when the string was empty).
    c.cycles += 3;
    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
    c.g[T0][0] = 0u64;
    if (c.g[A3][0] as i64) > 0 {
        c.cycles += 2;
        c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[T1][0] as u32));
        c.g[A1][0] = c.g[T1][0];
        loop {
            c.cycles += 10;
            c.g[V0][0] = c.lbu(c.g[A2][0] as u32);
            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
            c.g[V1][0] = c.lb(c.g[A1][0] as u32);
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
            c.sb(c.g[A1][0] as u32, c.g[V0][0]);
            c.g[A0][0] = ((c.g[T0][0] as i64) < (c.g[A3][0] as i64)) as u64;
            c.sb(c.g[A2][0] as u32, c.g[V1][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
            if c.g[A0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0041_aeb8);
            }
        }
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[T1][0];
    abi::ret(c);
}

/// `char *vfprintf_IntToStr(char*, unsigned, int base)` (0x41aee8):
/// format an unsigned value into `buf`, reversing via StrReverse.
/// A negative input (sign bit set) gains a `-` prefix; its magnitude is
/// negated first when `base == 10`.
pub fn vfprintf_int_to_str(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 5;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.g[T1][0] = c.g[A1][0];
        c.g[T2][0] = sx((c.g[A0][0] as u32) >> 31);
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if c.g[T2][0] != 0 {
            c.cycles += 3;
            c.g[V1][0] = sx(0u32.wrapping_sub(c.g[A0][0] as u32));
            c.g[V0][0] = c.g[A2][0] ^ 0xa;
            if c.g[V0][0] == 0 {
                c.g[A0][0] = c.g[V1][0];
            }
        }
        c.cycles += 6;
        c.g[V0][0] = 0x450000;
        c.g[A3][0] = 0u64;
        c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4cb0));
        c.g[T0][0] = 0u64;
        c.divu(0, 4, 6);
        loop {
            // (Generated: two vacuous branch blocks here; net effect
            // is just the cycle counts below.)
            c.cycles += 2;
            c.cycles += 9;
            c.g[A1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[A3][0] as u32));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
            c.g[V1][0] = c.hi[0];
            c.g[A0][0] = c.lo[0];
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T3][0] as u32));
            c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
            c.sb(c.g[A1][0] as u32, c.g[V0][0]);
            c.cycles += 2;
            if c.g[A0][0] == 0 {
                break;
            }
            c.divu(0, 4, 6);
            if event_due(c) {
                deliver_event_here(c, 0x0041_af20);
            }
        }
        c.cycles += 2;
        c.g[V1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[A3][0] as u32));
        if c.g[T2][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = 0x2d;
            c.sb(c.g[V1][0] as u32, c.g[V0][0]);
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
        }
        c.cycles += 7;
        c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[A3][0] as u32));
        c.g[A0][0] = c.g[T1][0];
        c.g[RA][0] = sx(0x0041_af78);
        c.sb(c.g[V0][0] as u32, 0u64);
        callee::STR_REVERSE.call(c, 0x0041_af78)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `int vfprintf_FlushFile(FILE *fp)` (0x41b528): flush `fp` through
/// `BufferedWrite` with its `_file` descriptor.
pub fn vfprintf_flush_file(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.g[A1][0] = 0u64;
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[A2][0] = 0u64;
        c.g[A3][0] = 0x2;
        c.g[RA][0] = sx(0x0041_b544);
        c.g[A0][0] = c.lh((c.g[A0][0] as u32).wrapping_add(0xe));
        callee::VFPRINTF_BUFFERED_WRITE.call(c, 0x0041_b544)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `int vfprintf_BufferedWrite(int fd, const char *buf, size_t len, int mode)`
/// (0x41b550): append `len` bytes to the static buffer, flushing through
/// `_write` when it fills; returns `len`, or 0 if the flush wrote
/// nothing. Mode 1 writes through `_write` directly and returns its result.
pub fn vfprintf_buffered_write(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.g[V0][0] = 0x1;
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S3][0] = c.g[A2][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S4][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S6][0] = c.g[A1][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if c.g[A3][0] == c.g[V0][0] {
            // Direct `_write`, bypassing the buffer.
            c.cycles += 10;
            c.g[S0][0] = 0x450000;
            c.g[S1][0] = sx(0x530000u32.wrapping_sub(0x5168));
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4cd8));
            c.g[RA][0] = sx(0x0041_b5a0);
            c.g[A1][0] = c.g[S1][0];
            callee::WRITE.call(c, 0x0041_b5a0)?;
            c.g[V1][0] = 0x450000;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4cd8), 0u64);
            c.sw((c.g[V1][0] as u32).wrapping_add(0x4cdc), c.g[S1][0]);
        } else {
            c.cycles += 2;
            c.g[S0][0] = 0u64;
            if c.g[S3][0] != 0 {
                c.cycles += 6;
                c.g[V0][0] = 0x530000;
                c.g[S1][0] = 0x450000;
                c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5168));
                c.g[S2][0] = 0x450000;
                c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S0][0] as u32));
                let mut flushed_zero = false;
                loop {
                    c.cycles += 11;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4cdc));
                    c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                    c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4cd8));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4cdc));
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x4cd8), c.g[A2][0]);
                    // Gen keeps the `slti` result in `V0` (dead: the
                    // flush below overwrites it, the loop exit ignores it).
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 128) as u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4cdc), c.g[V1][0]);
                    if c.g[V0][0] == 0 {
                        // Buffer full: flush through `_write`.
                        c.cycles += 6;
                        c.g[A0][0] = c.g[S4][0];
                        c.g[RA][0] = sx(0x0041_b610);
                        c.g[A1][0] = c.g[S5][0];
                        callee::WRITE.call(c, 0x0041_b610)?;
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x4cdc), c.g[S5][0]);
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x4cd8), 0u64);
                        if c.g[V0][0] == 0 {
                            // Nothing written: return 0.
                            if back_edge_unwinds(c, 0x0041_b5b0) {
                                return Ok(());
                            }
                            c.cycles += 2;
                            c.g[V0][0] = 0u64;
                            flushed_zero = true;
                            break;
                        }
                    }
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = (c.g[S0][0] < c.g[S3][0]) as u64;
                    c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    if c.g[V0][0] == 0 {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0041_b5d8) {
                        return Ok(());
                    }
                }
                if !flushed_zero {
                    c.cycles += 1;
                    c.g[V0][0] = c.g[S0][0];
                }
            } else {
                // Empty write: return 0.
                c.cycles += 1;
                c.g[V0][0] = c.g[S0][0];
            }
        }
        c.cycles += 10;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = ra;
        Ok(())
    });
}

/// `char *vfprintf_InsertThousandsSep(char *dst, const char *start,
/// const char *end, int *added)` (0x41c788): copy a decimal float string
/// inserting `,` separators; returns `dst`, or `start` for exponents.
pub fn vfprintf_insert_thousands_sep(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[A1][0] as u32));
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x19));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[V1][0] = sx((c.g[V1][0] as u32) >> 4);
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[FP][0] = c.g[SP][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xa));
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(c.g[V1][0] as u32));
        c.g[S2][0] = c.g[A3][0];
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[S0][0] as u32));
        c.g[S1][0] = c.g[A0][0];
        c.g[T0][0] = 0u64;
        c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
        if c.g[S1][0] == 0 {
            c.cycles += 2;
            c.g[V0][0] = 0u64;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0u64;
            if c.g[A1][0] != 0 {
                c.cycles += 2;
                c.g[A0][0] = c.g[A1][0];
                if c.g[A2][0] == 0 {
                    c.cycles += 2;
                    c.g[V0][0] = 0u64;
                } else {
                    // Main path: scan the digits (single length check up
                    // front; the inner loop re-scans via `continue`).
                    c.cycles += 4;
                    c.sw(c.g[FP][0] as u32, 0u64);
                    c.g[V0][0] = (c.g[A2][0] < c.g[A0][0]) as u64;
                    c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                    if c.g[V0][0] == 0 {
                        c.cycles += 7;
                        c.g[T5][0] = 0x45;
                        c.g[T4][0] = 0x2e;
                        c.g[T3][0] = 0x65;
                        c.g[T2][0] = 0x1;
                        c.g[T1][0] = 0x2;
                        c.g[V1][0] = c.lb(c.g[A0][0] as u32);
                        'scan: loop {
                            // Classify one byte. Outcome 0 = advanced past a
                            // digit/other straight to the end check; 1 = 'e'
                            // (recorded, needs the shared advance); 2 =
                            // 'E'/'.' (needs the split-record tail, then
                            // the shared advance).
                            let path = 'classify: {
                                c.cycles += 2;
                                c.g[V0][0] = ((c.g[V1][0] as i64) < 70i64) as u64;
                                if c.g[V1][0] == c.g[T5][0] {
                                    // 'E': exponent marker. Mark it, then
                                    // advance below (no split record).
                                    c.cycles += 1;
                                    c.sw(c.g[FP][0] as u32, c.g[T1][0]);
                                    break 'classify 1;
                                }
                                c.cycles += 2;
                                if c.g[V0][0] != 0 {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                                    if c.g[V1][0] != c.g[T4][0] {
                                        // Digit: advance, to the end check.
                                        c.cycles += 2;
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                        break 'classify 0;
                                    }
                                    // '.': record at the tail below.
                                    break 'classify 2;
                                }
                                // Not a digit or dot: maybe 'e'.
                                c.cycles += 2;
                                if c.g[V1][0] == c.g[T3][0] {
                                    c.sw(c.g[FP][0] as u32, c.g[T1][0]);
                                    break 'classify 1;
                                }
                                c.cycles += 2;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                break 'classify 0;
                            };
                            if path == 2 {
                                // Shared split-record tail.
                                c.cycles += 2;
                                let split = c.g[V0][0] != 0u64;
                                c.sw((c.g[FP][0] as u32).wrapping_add(0x4), c.g[A0][0]);
                                if !split {
                                    c.cycles += 2;
                                    c.sw(c.g[FP][0] as u32, c.g[T2][0]);
                                }
                            }
                            if path != 0 {
                                // Shared advance.
                                c.cycles += 1;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                            }
                            // End check: past the end, or exponent seen.
                            c.cycles += 3;
                            c.g[V0][0] = (c.g[A2][0] < c.g[A0][0]) as u64;
                            let past_end = c.g[V0][0] != 0u64;
                            c.g[V0][0] = c.lw(c.g[FP][0] as u32);
                            if past_end {
                                break;
                            }
                            c.cycles += 2;
                            if c.g[V0][0] != c.g[T1][0] {
                                c.g[V1][0] = c.lb(c.g[A0][0] as u32);
                                if event_due(c) {
                                    deliver_event_here(c, 0x0041_c818);
                                }
                                continue 'scan;
                            } else {
                                break;
                            }
                        }
                    }
                    // (b_88c) Length check.
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[FP][0] as u32);
                    c.g[V0][0] = 0x2;
                    c.g[A0][0] = c.g[A2][0];
                    if c.g[V1][0] == c.g[V0][0] {
                        // Exponent: return the start.
                        c.cycles += 2;
                        c.g[V0][0] = c.g[A1][0];
                    } else {
                        // (b_8f4) Insert separators right to left.
                        c.cycles += 3;
                        c.g[V0][0] = (c.g[A1][0] < c.g[A0][0]) as u64;
                        c.g[T1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x4));
                        if c.g[V0][0] != 0 {
                            c.cycles += 4;
                            c.g[A2][0] = 0x3;
                            c.g[T3][0] = 0u64;
                            c.g[T2][0] = 0x2c;
                            c.g[V0][0] = c.lbu(c.g[A0][0] as u32);
                            loop {
                                c.cycles += 4;
                                c.g[V1][0] = (c.g[T1][0] < c.g[A0][0]) as u64;
                                c.sb(c.g[A3][0] as u32, c.g[V0][0]);
                                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
                                if c.g[V1][0] == 0 {
                                    // Group boundary accounting.
                                    c.cycles += 3;
                                    c.div(0, 8, 6);
                                    c.cycles += 3;
                                    c.g[V0][0] = c.hi[0];
                                    if c.g[V0][0] == 0 {
                                        c.cycles += 2;
                                        let t = c.g[T0][0] == 0u64;
                                        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                        if !t {
                                            c.cycles += 3;
                                            c.sb(c.g[A3][0] as u32, c.g[T2][0]);
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
                                        }
                                    } else {
                                        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                    }
                                }
                                c.cycles += 4;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                                c.g[V0][0] = (c.g[A1][0] < c.g[A0][0]) as u64;
                                if c.g[V0][0] == 0 {
                                    break;
                                }
                                c.g[V0][0] = c.lbu(c.g[A0][0] as u32);
                                if event_due(c) {
                                    deliver_event_here(c, 0x0041_c8a8);
                                }
                            }
                        }
                        // Copy the reordered digits over the input.
                        c.cycles += 9;
                        c.g[V0][0] = c.lbu(c.g[A0][0] as u32);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xa));
                        c.g[A1][0] = c.g[A3][0];
                        c.g[A0][0] = c.g[S1][0];
                        c.sb(c.g[A3][0] as u32, c.g[V0][0]);
                        c.g[RA][0] = sx(0x0041_c910);
                        c.g[A2][0] = c.g[S0][0];
                        callee::MEMCPY.call(c, 0x0041_c910)?;
                        c.sw(c.g[S2][0] as u32, c.g[S0][0]);
                        c.g[V0][0] = c.g[S1][0];
                    }
                }
            }
        }
        // Epilogue (0x41c918).
        c.cycles += 8;
        c.g[SP][0] = c.g[FP][0];
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = ra;
        Ok(())
    });
}

/// `long _strtol_r(reent*, const char *s, char **end, int base)`
/// (0x41e7a8): the `strtol` backend. Like `_strtoul_r` but with a sign
/// flag (`S7`) and `LONG_MIN`/`LONG_MAX` clamping.
pub fn strtol_r(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[FP][0] = 0x4a0000;
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x637f));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[S3][0] = c.g[A3][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S7][0] = 0u64;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A2][0]);
        c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        // Skip whitespace (ctype class 8).
        loop {
            c.cycles += 7;
            c.g[S1][0] = c.lb(c.g[S2][0] as u32);
            c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
            c.g[V0][0] &= 0x8;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            if c.g[V0][0] == 0u64 {
                break;
            }
            if back_edge_unwinds(c, 0x0041_e7f8) {
                return Ok(());
            }
        }
        // Optional sign; only a consumed sign advances `S2`.
        c.cycles += 3;
        c.g[V0][0] = 0x2d;
        if c.g[S1][0] == c.g[V0][0] {
            c.cycles += 3;
            c.g[S1][0] = c.lb(c.g[S2][0] as u32);
            c.g[S7][0] = 0x1;
            c.cycles += 1;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0x2b;
            if c.g[S1][0] == c.g[V0][0] {
                c.cycles += 1;
                c.g[S1][0] = c.lb(c.g[S2][0] as u32);
                c.cycles += 1;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            }
        }
        // Base selection.
        c.cycles += 2;
        c.g[V0][0] = 0x10;
        if c.g[S3][0] != 0 {
            c.cycles += 2;
        }
        if c.g[S3][0] == 0 || c.g[S3][0] == c.g[V0][0] {
            // `0x`/`0X` prefix forces base 16.
            c.cycles += 3;
            c.g[V0][0] = 0x30;
            // Delay slot of the check below: gen sets it even when the
            // first digit is not `0` (it feeds the modulo call).
            c.g[V0][0] = 0x78;
            if c.g[S1][0] == 0x30 {
                c.cycles += 3;
                c.g[V1][0] = c.lb(c.g[S2][0] as u32);
                c.g[V0][0] = 0x58;
                if c.g[V1][0] == 0x78 {
                    c.cycles += 3;
                    c.g[S1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[S3][0] = 0x10;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x2));
                } else {
                    c.cycles += 2;
                    if c.g[V1][0] == c.g[V0][0] {
                        c.cycles += 3;
                        c.g[S1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x1));
                        c.g[S3][0] = 0x10;
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x2));
                    }
                }
            }
        }
        // Default base: 8 for a leading `0`, else 10.
        c.cycles += 2;
        c.g[V1][0] = 0x8;
        if c.g[S3][0] == 0 {
            c.cycles += 3;
            c.g[S3][0] = 0xa;
            c.g[V0][0] = c.g[S1][0] ^ 0x30;
            if c.g[V0][0] == 0 {
                c.g[S3][0] = c.g[V1][0];
            }
        }
        // Cutoff/cutlim: `LONG_MAX`/`LONG_MIN` over the base.
        c.cycles += 18;
        c.g[V0][0] = 0xffffffffffffffffu64;
        c.g[V0][0] <<= 63;
        c.g[S4][0] = 0xffffffffffffffffu64;
        c.g[S4][0] >>= 1;
        if c.g[S7][0] != 0 {
            c.g[S4][0] = c.g[V0][0];
        }
        c.g[S0][0] = c.g[S3][0];
        c.g[A0][0] = c.g[S4][0];
        c.g[RA][0] = sx(0x0041_e8b0);
        c.g[A1][0] = c.g[S0][0];
        callee::UMODDI3.call(c, 0x0041_e8b0)?;
        c.g[S5][0] = 0u64;
        c.g[A0][0] = c.g[S4][0];
        c.g[S6][0] = c.g[V0][0] << 32;
        c.g[S6][0] = ((c.g[S6][0] as i64) >> 32) as u64;
        c.g[RA][0] = sx(0x0041_e8c8);
        c.g[A1][0] = c.g[S0][0];
        callee::UDIVDI3.call(c, 0x0041_e8c8)?;
        c.g[S4][0] = c.g[V0][0];
        c.g[A0][0] = 0u64;
        // Digit bytes: entry at classify; the range check is the back edge.
        // (The generator's `0x41e8d4` arm is dead: always jumps to classify.)
        loop {
            // Classify the current byte.
            c.cycles += 6;
            c.g[V0][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x637f));
            c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A1][0] = c.lbu(c.g[V0][0] as u32);
            c.g[V1][0] = c.g[A1][0] & 0x4;
            c.g[V0][0] = c.g[A1][0] & 0x3;
            if c.g[V1][0] != 0 {
                // Decimal digit.
                c.cycles += 2;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x30));
            } else {
                // Letter (or terminator): cutoff check first.
                c.cycles += 2;
                c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x57));
                if c.g[V0][0] == 0 {
                    break;
                }
                // Hex-adjust.
                c.cycles += 4;
                c.g[V0][0] = c.g[A1][0] & 0x1;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x37));
                if c.g[V0][0] == 0 {
                    c.g[S1][0] = c.g[V1][0];
                }
            }
            if back_edge_unwinds(c, 0x0041_e8d8) {
                return Ok(());
            }
            // Range check.
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            // Overflow check against cutoff/cutlim.
            c.cycles += 2;
            c.g[V0][0] = (c.g[S4][0] < c.g[A0][0]) as u64;
            if (c.g[S5][0] as i64) < 0 {
                c.cycles += 2;
                c.g[S5][0] = 0xffffffffffffffff;
            } else {
                c.cycles += 2;
                if c.g[V0][0] != 0 {
                    c.g[S5][0] = 0xffffffffffffffff;
                } else {
                    c.cycles += 2;
                    c.g[A1][0] = c.g[S0][0];
                    if c.g[A0][0] == c.g[S4][0] {
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S6][0] as i64) < (c.g[S1][0] as i64)) as u64;
                        if c.g[V0][0] == 0 {
                            c.cycles += 3;
                            c.g[RA][0] = sx(0x0041_e918);
                            c.g[S5][0] = 0x1;
                            callee::MULDI3.call(c, 0x0041_e918)?;
                            c.g[A0][0] = c.g[S1][0].wrapping_add(c.g[V0][0]);
                        } else {
                            c.cycles += 2;
                            c.g[S5][0] = 0xffffffffffffffff;
                        }
                    } else {
                        c.cycles += 3;
                        c.g[RA][0] = sx(0x0041_e918);
                        c.g[S5][0] = 0x1;
                        callee::MULDI3.call(c, 0x0041_e918)?;
                        c.g[A0][0] = c.g[S1][0].wrapping_add(c.g[V0][0]);
                    }
                }
            }
            // Load the next byte, back to classify.
            c.cycles += 2;
            c.g[S1][0] = c.lb(c.g[S2][0] as u32);
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
        }
        // Done: clamp on overflow, negate, end pointer out.
        c.cycles += 2;
        c.g[V0][0] = 0u64.wrapping_sub(c.g[A0][0]);
        if (c.g[S5][0] as i64) >= 0 {
            c.cycles += 1;
            if c.g[S7][0] != 0 {
                c.g[A0][0] = c.g[V0][0];
            }
        } else {
            c.cycles += 9;
            c.g[V0][0] = 0xffffffffffffffffu64;
            c.g[V0][0] <<= 63;
            c.g[A0][0] = 0xffffffffffffffffu64;
            c.g[A0][0] >>= 1;
            if c.g[S7][0] != 0 {
                c.g[A0][0] = c.g[V0][0];
            }
            c.g[V1][0] = 0x22;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            c.sw(c.g[V0][0] as u32, c.g[V1][0]);
        }
        c.cycles += 3;
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
        let no_end = c.g[V1][0] == 0u64;
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        if !no_end {
            c.cycles += 4;
            c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
            if c.g[S5][0] == 0 {
                c.g[V0][0] = c.g[V1][0];
            }
            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
        }
        c.cycles += 13;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[V0][0] = c.g[A0][0];
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = ra;
        Ok(())
    });
}

/// `char *_setlocale_r(reent *r, int category, const char *locale)`
/// (0x41ea38): select the `C`/default locale data, or return NULL for an
/// unknown locale; with `locale == NULL`, query the current setting.
pub fn setlocale_r(c: &mut Cpu) {
    guest(c, |c| {
        'b_41ebe8: {
            'b_41ebe4: {
                'b_41ebe0: {
                    'b_41ebc8: {
                        c.cycles += 11;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[S1][0] = c.g[A2][0];
                        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.g[S2][0] = c.g[A1][0];
                        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.g[S4][0] = c.g[A0][0];
                        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                        let t = c.g[S1][0] == 0u64;
                        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                        if t {
                            break 'b_41ebc8;
                        } else {
                            'b_41ebb0: {
                                'b_41eba8: {
                                    'b_41eba4: {
                                        'b_41eacc: {
                                            c.cycles += 3;
                                            c.g[V0][0] = 0x2;
                                            let t = c.g[S2][0] == c.g[V0][0];
                                            c.g[A1][0] = 0x4a0000;
                                            if t {
                                                break 'b_41eacc;
                                            } else {
                                                'b_41ea98: {
                                                    c.cycles += 5;
                                                    c.g[A0][0] = c.g[S1][0];
                                                    c.g[RA][0] = sx(0x0041ea7c);
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_sub(0x5830));
                                                    callee::STRCMP.call(c, 0x0041_ea7c)?;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[A0][0] = c.g[S1][0];
                                                    if t {
                                                        break 'b_41ea98;
                                                    } else {
                                                        c.cycles += 5;
                                                        c.g[A1][0] = 0x4a0000;
                                                        c.g[RA][0] = sx(0x0041ea90);
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_sub(0x5840));
                                                        callee::STRCMP.call(c, 0x0041_ea90)?;
                                                        let t = c.g[V0][0] != 0u64;
                                                        c.g[V0][0] = 0u64;
                                                        if t {
                                                            break 'b_41ebe8;
                                                        } else {
                                                            break 'b_41ea98;
                                                        }
                                                    }
                                                }
                                                c.cycles += 2;
                                                if c.g[S2][0] != 0u64 {
                                                    c.sw(
                                                        (c.g[S4][0] as u32).wrapping_add(0x34),
                                                        c.g[S1][0],
                                                    );
                                                    break 'b_41ebb0;
                                                } else {
                                                    c.cycles += 11;
                                                    c.g[S0][0] = 0x450000;
                                                    c.g[A0][0] = 0x450000;
                                                    c.g[S0][0] =
                                                        sx((c.g[S0][0] as u32)
                                                            .wrapping_add(0x5148));
                                                    c.g[A0][0] =
                                                        sx((c.g[A0][0] as u32)
                                                            .wrapping_add(0x5150));
                                                    c.g[RA][0] = sx(0x0041eab8);
                                                    c.g[A1][0] = c.g[S0][0];
                                                    callee::STRCPY.call(c, 0x0041_eab8)?;
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x0041eac4);
                                                    c.g[A1][0] = c.g[S1][0];
                                                    callee::STRCPY.call(c, 0x0041_eac4)?;
                                                    let t = true;
                                                    c.g[V1][0] = 0x450000;
                                                    if t {
                                                        break 'b_41eba4;
                                                    } else {
                                                        break 'b_41eacc;
                                                    }
                                                }
                                            }
                                        }
                                        'b_41eb48: {
                                            c.cycles += 8;
                                            c.g[V0][0] = 0x4a0000;
                                            c.g[A0][0] = c.g[S1][0];
                                            c.g[S0][0] =
                                                sx((c.g[V0][0] as u32).wrapping_sub(0x5830));
                                            c.g[S3][0] = 0x4a0000;
                                            c.g[RA][0] = sx(0x0041eae4);
                                            c.g[A1][0] = c.g[S0][0];
                                            callee::STRCMP.call(c, 0x0041_eae4)?;
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[A1][0] = 0x4a0000;
                                            if t {
                                                break 'b_41eb48;
                                            } else {
                                                c.cycles += 5;
                                                c.g[A0][0] = c.g[S1][0];
                                                c.g[RA][0] = sx(0x0041eaf8);
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x5840));
                                                callee::STRCMP.call(c, 0x0041_eaf8)?;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[A1][0] = c.g[S0][0];
                                                if t {
                                                    break 'b_41eb48;
                                                } else {
                                                    c.cycles += 4;
                                                    c.g[RA][0] = sx(0x0041eb08);
                                                    c.g[A0][0] = c.g[S1][0];
                                                    callee::STRCMP.call(c, 0x0041_eb08)?;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[A1][0] =
                                                        sx((c.g[S3][0] as u32)
                                                            .wrapping_sub(0x5828));
                                                    if t {
                                                        break 'b_41eb48;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[RA][0] = sx(0x0041eb18);
                                                        c.g[A0][0] = c.g[S1][0];
                                                        callee::STRCMP.call(c, 0x0041_eb18)?;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[A1][0] = 0x4a0000;
                                                        if t {
                                                            break 'b_41eb48;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[A0][0] = c.g[S1][0];
                                                            c.g[RA][0] = sx(0x0041eb2c);
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_sub(0x5820));
                                                            callee::STRCMP.call(c, 0x0041_eb2c)?;
                                                            let t = c.g[V0][0] == 0u64;
                                                            c.g[A1][0] = 0x4a0000;
                                                            if t {
                                                                break 'b_41eb48;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.g[A0][0] = c.g[S1][0];
                                                                c.g[RA][0] = sx(0x0041eb40);
                                                                c.g[A1][0] = sx((c.g[A1][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x5818));
                                                                callee::STRCMP
                                                                    .call(c, 0x0041_eb40)?;
                                                                let t = c.g[V0][0] != 0u64;
                                                                c.g[V0][0] = 0u64;
                                                                if t {
                                                                    break 'b_41ebe8;
                                                                } else {
                                                                    break 'b_41eb48;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        'b_41eb88: {
                                            c.cycles += 14;
                                            c.g[S0][0] = 0x450000;
                                            c.g[A0][0] = 0x450000;
                                            c.g[S0][0] =
                                                sx((c.g[S0][0] as u32).wrapping_add(0x5148));
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_add(0x5150));
                                            c.g[RA][0] = sx(0x0041eb60);
                                            c.g[A1][0] = c.g[S0][0];
                                            callee::STRCPY.call(c, 0x0041_eb60)?;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x0041eb6c);
                                            c.g[A1][0] = c.g[S1][0];
                                            callee::STRCPY.call(c, 0x0041_eb6c)?;
                                            c.g[A1][0] =
                                                sx((c.g[S3][0] as u32).wrapping_sub(0x5828));
                                            c.g[RA][0] = sx(0x0041eb78);
                                            c.g[A0][0] = c.g[S1][0];
                                            callee::STRCMP.call(c, 0x0041_eb78)?;
                                            let t = c.g[V0][0] != 0u64;
                                            c.g[V1][0] = 0x450000;
                                            if t {
                                                break 'b_41eb88;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.g[V0][0] = 0x8;
                                                if t {
                                                    break 'b_41eba8;
                                                } else {
                                                    break 'b_41eb88;
                                                }
                                            }
                                        }
                                        c.cycles += 5;
                                        c.g[RA][0] = sx(0x0041eb90);
                                        c.g[A0][0] = c.g[S1][0];
                                        callee::STRLEN.call(c, 0x0041_eb90)?;
                                        c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[V1][0] = 0x450000;
                                        if t {
                                            break 'b_41eba4;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[V0][0] = 0x2;
                                            if t {
                                                break 'b_41eba8;
                                            } else {
                                                break 'b_41eba4;
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = 0x1;
                                    break 'b_41eba8;
                                }
                                c.cycles += 2;
                                c.sw((c.g[V1][0] as u32).wrapping_add(0x5140), c.g[V0][0]);
                                c.sw((c.g[S4][0] as u32).wrapping_add(0x34), c.g[S1][0]);
                                break 'b_41ebb0;
                            }
                            c.cycles += 3;
                            c.g[V0][0] = 0x2;
                            let t = c.g[S2][0] != c.g[V0][0];
                            c.sw((c.g[S4][0] as u32).wrapping_add(0x30), c.g[S2][0]);
                            if t {
                                break 'b_41ebe0;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = 0x450000;
                                let t = true;
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5150));
                                if t {
                                    break 'b_41ebe8;
                                } else {
                                    break 'b_41ebc8;
                                }
                            }
                        }
                    }
                    c.cycles += 3;
                    c.g[V0][0] = 0x2;
                    if c.g[S2][0] != c.g[V0][0] {
                        c.g[V0][0] = 0x4a0000;
                        break 'b_41ebe4;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = 0x450000;
                        let t = true;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5148));
                        if t {
                            break 'b_41ebe8;
                        } else {
                            break 'b_41ebe0;
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = 0x4a0000;
                break 'b_41ebe4;
            }
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5830));
            break 'b_41ebe8;
        }
        c.cycles += 8;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = ra; // setlocale_r epilogue
        Ok(())
    });
}

/// `char *_gcvt(reent *r, double v, int ndigits, char *buf)` (0x421b98):
/// format `v` with `ndigits` significant digits into `buf` (like `%g`),
/// returning `buf`. Handles sign, zero, huge (via `print_e`), and the
/// `_dtoa_r` digit path with trailing-zero and alternate-form fixups.
pub fn _gcvt(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.g[T0][0] = sx((c.g[T0][0] as u32) << 24);
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S0][0] = c.g[A3][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S2][0] = c.g[A1][0];
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = 0u64;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S4][0] = c.g[A0][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = c.g[A2][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = c.g[S0][0];
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S6][0] = c.g[T1][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        c.g[S7][0] = sx(((c.g[T0][0] as u32) as i32 >> 24) as u32);
        // Sign: negate negatives, remember via the `S7` flag path below.
        c.g[A0][0] = c.g[S2][0];
        c.g[RA][0] = sx(0x0042_1bf0);
        c.g[A1][0] = c.g[S3][0];
        callee::CMPDF2.call(c, 0x0042_1bf0)?;
        c.g[A1][0] = c.g[S3][0];
        if (c.g[V0][0] as i64) < 0 {
            c.cycles += 5;
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x0042_1c04);
            c.g[A0][0] = c.g[S3][0];
            callee::SUBDF3.call(c, 0x0042_1c04)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S3][0];
        }
        // Zero check.
        c.cycles += 4;
        c.g[RA][0] = sx(0x0042_1c14);
        c.g[A0][0] = c.g[S2][0];
        callee::CMPDF2.call(c, 0x0042_1c14)?;
        let nonzero = c.g[V0][0] != 0u64;
        c.g[V0][0] = 0x30;
        if !nonzero {
            // Zero: `"0"` + NUL.
            c.cycles += 3;
            c.sb((c.g[S5][0] as u32).wrapping_add(0x1), 0u64);
            c.sb(c.g[S5][0] as u32, c.g[V0][0]);
            c.cycles += 1;
            c.g[V0][0] = c.g[S5][0];
        } else {
            // Nonzero: huge magnitudes go through `print_e`.
            let mut via_e = false;
            c.cycles += 11;
            c.g[A1][0] = 0xfc68;
            c.g[A1][0] <<= 16;
            c.g[A1][0] |= 0xdb8b;
            c.g[A1][0] <<= 16;
            c.g[A1][0] |= 0xac71;
            c.g[A1][0] <<= 14;
            c.g[A1][0] |= 0x32d;
            c.g[RA][0] = sx(0x0042_1c4c);
            c.g[A0][0] = c.g[S2][0];
            callee::CMPDF2.call(c, 0x0042_1c4c)?;
            c.g[A0][0] = c.g[S4][0];
            if (c.g[V0][0] as i64) <= 0 {
                via_e = true;
            } else {
                c.cycles += 7;
                c.g[RA][0] = sx(0x0042_1c5c);
                c.g[A0][0] = c.g[S1][0];
                callee::MPREC_LOG10.call(c, 0x0042_1c5c)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x0042_1c68);
                c.g[A0][0] = c.g[S2][0];
                callee::CMPDF2.call(c, 0x0042_1c68)?;
                c.g[A0][0] = c.g[S4][0];
                if (c.g[V0][0] as i64) >= 0 {
                    via_e = true;
                }
            }
            if via_e {
                // `print_e` path: exponent form into the buffer.
                c.cycles += 8;
                c.g[A2][0] = c.g[S2][0];
                c.g[A3][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                c.g[T0][0] = c.g[S7][0];
                c.g[T1][0] = c.g[S6][0];
                c.g[RA][0] = sx(0x0042_1c88);
                c.g[A1][0] = c.g[S5][0];
                callee::PRINT_E.call(c, 0x0042_1c88)?;
                c.g[V0][0] = c.g[S5][0];
            } else {
                // `dtoa` digits path.
                c.cycles += 6;
                c.g[A1][0] = 0xffc0;
                c.g[A1][0] <<= 46;
                c.g[RA][0] = sx(0x0042_1ca0);
                c.g[A0][0] = c.g[S2][0];
                callee::CMPDF2.call(c, 0x0042_1ca0)?;
                c.g[A1][0] = c.g[S2][0];
                if (c.g[V0][0] as i64) >= 0 {
                    // At least 1: `ndigits` significant digits, mode 2.
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = 0x2;
                } else {
                    // Below 1: `ndigits` digits after the point, mode 3.
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = 0x3;
                }
                c.cycles += 10;
                c.g[A3][0] = c.g[S1][0];
                c.g[T0][0] = c.g[SP][0];
                c.g[T1][0] = c.g[SP][0] | 0x4;
                c.g[RA][0] = sx(0x0042_1cd0);
                c.g[T2][0] = c.g[SP][0] | 0x8;
                callee::DTOA_R.call(c, 0x0042_1cd0)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                c.g[V0][0] = 0x270f;
                if c.g[V1][0] == c.g[V0][0] {
                    // `Infinity`: copy the whole word.
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0042_1cec);
                    c.g[A0][0] = c.g[S0][0];
                    callee::STRCPY.call(c, 0x0042_1cec)?;
                    c.g[V0][0] = c.g[S0][0];
                } else {
                    // Classify the first digit.
                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                    c.cycles += 2;
                    c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                    // Empty digits go straight to the length check; a
                    // nonpositive decpt skips the copy loop entirely.
                    let mut check_len = c.g[V0][0] == 0;
                    if c.g[V0][0] != 0 {
                        c.cycles += 2;
                        if (c.g[V1][0] as i64) > 0 {
                            // Leading digit before the point.
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, c.g[A0][0]);
                            // Copy digits, one per byte.
                            loop {
                                c.cycles += 9;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                                if c.g[V0][0] == 0 {
                                    break;
                                }
                                c.cycles += 2;
                                if (c.g[V1][0] as i64) <= 0 {
                                    break;
                                }
                                c.sb(c.g[S0][0] as u32, c.g[A0][0]);
                                if back_edge_unwinds(c, 0x0042_1d08) {
                                    return Ok(());
                                }
                            }
                            check_len = true;
                        }
                    }
                    // Zero-fill while the point is still ahead. Gen `0x421d40`
                    // skips the loop when `S1 <= 0` and `0x421d68` leaves
                    // it as soon as `S1 <= 0` again.
                    if check_len {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        if (c.g[V0][0] as i64) > 0 {
                            c.cycles += 2;
                            if (c.g[S1][0] as i64) > 0 {
                                c.cycles += 2;
                                c.g[V1][0] = 0x30;
                                c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                loop {
                                    c.cycles += 6;
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                                    if (c.g[V0][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                    if back_edge_unwinds(c, 0x0042_1d50) {
                                        return Ok(());
                                    }
                                }
                            }
                        }
                    }
                    // Close the `check_len` length check: point and
                    // fraction, unless suppressed entirely.
                    c.cycles += 2;
                    let mut tail_done = false;
                    if c.g[S6][0] == 0 {
                        // No alternate form: end here if no digits follow.
                        c.cycles += 3;
                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                        if c.g[V0][0] == 0 {
                            c.sb(c.g[S0][0] as u32, 0u64);
                            c.cycles += 1;
                            c.g[V0][0] = c.g[S5][0];
                            tail_done = true;
                        }
                    }
                    if !tail_done {
                        // Emit `.`, then the fraction digits.
                        c.cycles += 2;
                        c.g[V0][0] = 0x2e;
                        if c.g[S0][0] == c.g[S5][0] {
                            c.cycles += 4;
                            c.g[V0][0] = 0x30;
                            c.g[S0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                            c.sb(c.g[S5][0] as u32, c.g[V0][0]);
                            c.g[V0][0] = 0x2e;
                        }
                        c.cycles += 4;
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        if (c.g[V0][0] as i64) >= 0 {
                            // Nonnegative decpt: copy significant digits.
                            loop {
                                c.cycles += 1;
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                c.cycles += 2;
                                c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                if c.g[V0][0] == 0 {
                                    break;
                                }
                                c.cycles += 2;
                                if (c.g[S1][0] as i64) <= 0 {
                                    break;
                                }
                                c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                if back_edge_unwinds(c, 0x0042_1de0) {
                                    return Ok(());
                                }
                                c.cycles += 3;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                            }
                        } else {
                            // Negative decpt: zero-fill, then significant digits.
                            c.cycles += 2;
                            c.g[V1][0] = 0x30;
                            if (c.g[S1][0] as i64) > 0 {
                                c.cycles += 1;
                                c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                let mut to_dec = false;
                                loop {
                                    c.cycles += 6;
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                                    if (c.g[V0][0] as i64) >= 0 {
                                        to_dec = true;
                                        break;
                                    }
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                    if back_edge_unwinds(c, 0x0042_1db8) {
                                        return Ok(());
                                    }
                                }
                                if to_dec {
                                    loop {
                                        c.cycles += 1;
                                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                        c.cycles += 2;
                                        c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                        if c.g[V0][0] == 0 {
                                            break;
                                        }
                                        c.cycles += 2;
                                        if (c.g[S1][0] as i64) <= 0 {
                                            break;
                                        }
                                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                        if back_edge_unwinds(c, 0x0042_1de0) {
                                            return Ok(());
                                        }
                                        c.cycles += 3;
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    }
                                } else {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                    loop {
                                        c.cycles += 2;
                                        c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                        if c.g[V0][0] == 0 {
                                            break;
                                        }
                                        c.cycles += 2;
                                        if (c.g[S1][0] as i64) <= 0 {
                                            break;
                                        }
                                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                        if back_edge_unwinds(c, 0x0042_1de0) {
                                            return Ok(());
                                        }
                                        c.cycles += 3;
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                        c.cycles += 1;
                                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                    }
                                }
                            } else {
                                // No fraction digits wanted: straight on.
                                loop {
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                    c.cycles += 2;
                                    c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                    if c.g[V0][0] == 0 {
                                        break;
                                    }
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                    if back_edge_unwinds(c, 0x0042_1de0) {
                                        return Ok(());
                                    }
                                    c.cycles += 3;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                }
                            }
                        }
                        // Trailing `'0'` fill unless suppressed.
                        c.cycles += 2;
                        if c.g[S6][0] == 0 {
                            c.sb(c.g[S0][0] as u32, 0u64);
                        } else {
                            c.cycles += 2;
                            c.g[V0][0] = 0x30;
                            if (c.g[S1][0] as i64) > 0 {
                                loop {
                                    c.cycles += 7;
                                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    if back_edge_unwinds(c, 0x0042_1e10) {
                                        return Ok(());
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, 0u64);
                        }
                        c.cycles += 1;
                        c.g[V0][0] = c.g[S5][0];
                    }
                }
            }
        }
        c.cycles += 11;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = ra;
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// memmove / strcat / strncat
// ---------------------------------------------------------------------------

/// `int fseek(FILE *fp, long offset, int whence)` (0x417008): reposition
/// a stream. `whence` 0/1/2 with a working seek cookie get past
/// validation; anything else fails with `EINVAL`. The position math
/// discounts the buffered but unread bytes, then the cookie seeks.
pub fn fseek(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x100));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[S0][0] = c.g[A0][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S4][0] = c.g[A2][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        c.g[S6][0] = c.g[A1][0];
        if c.g[V0][0] == 0 {
            c.cycles += 3;
            c.g[V0][0] = 0x450000;
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x54), c.g[V1][0]);
        }
        c.cycles += 4;
        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
        if c.g[V0][0] == 0 {
            c.cycles += 3;
            c.g[RA][0] = sx(0x0041_7068);
            callee::SINIT.call(c, 0x0041_7068)?;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
        } else {
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
        }
        c.cycles += 4;
        c.g[V1][0] = 0x108;
        c.g[V0][0] &= 0x108;
        c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        if c.g[V0][0] == c.g[V1][0] {
            c.cycles += 2;
            c.g[RA][0] = sx(0x0041_7084);
            c.g[A0][0] = c.g[S0][0];
            callee::FFLUSH.call(c, 0x0041_7084)?;
        }
        c.cycles += 3;
        c.g[S5][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x28));
        c.g[V0][0] = 0x1;
        if c.g[S5][0] == 0 {
            // No seek cookie: `EINVAL` (0x1d). Generated 0x417090 falls
            // into 0x41716c, which sets `v0 = -1` before the shared tail.
            c.cycles += 2;
            c.g[V1][0] = 0x1d;
            c.cycles += 1;
            c.g[V0][0] = 0xffffffffffffffff;
            crate::game::misc::fseek_fail(c);
            return Ok(());
        }
        c.cycles += 2;
        let seek_cur = c.g[S4][0] == c.g[V0][0];
        c.g[V0][0] = ((c.g[S4][0] as i64) < 2i64) as u64;
        if !seek_cur {
            // 0x4170a0 validates the range first.
            c.cycles += 2;
            let above_one = c.g[V0][0] == 0u64;
            // Delay slot of the range check: `V0 = 2` on both paths.
            c.g[V0][0] = 0x2;
            if above_one {
                // `whence` above 1: 2 continues below, anything else fails.
                c.cycles += 2;
                c.g[V1][0] = 0x16;
                if c.g[S4][0] == c.g[V0][0] {
                    // `whence` 2: reset the known-position flag, then join
                    // the positioned tail.
                    c.cycles += 3;
                    c.g[S7][0] = 0u64;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    crate::game::misc::fseek_positioned(c)?;
                    return Ok(());
                }
                // Above `SEEK_END`: `EINVAL`.
                c.cycles += 2;
                c.g[V0][0] = 0xffffffffffffffff;
                crate::game::misc::fseek_fail(c);
                return Ok(());
            }
            // `whence` below 2 but not `SEEK_CUR`: 0 continues below,
            // anything else fails.
            c.cycles += 2;
            c.g[V1][0] = 0x16;
            if c.g[S4][0] == 0 {
                // `whence` 0: reset the known-position flag, then join the
                // positioned tail.
                c.cycles += 3;
                c.g[S7][0] = 0u64;
                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                crate::game::misc::fseek_positioned(c)?;
                return Ok(());
            }
            // Negative `whence`: `EINVAL`.
            c.cycles += 2;
            c.g[V0][0] = 0xffffffffffffffff;
            crate::game::misc::fseek_fail(c);
            return Ok(());
        }
        // `whence == SEEK_CUR` from here.
        c.cycles += 6;
        c.g[RA][0] = sx(0x0041_70d0);
        c.g[A0][0] = c.g[S0][0];
        callee::FFLUSH.call(c, 0x0041_70d0)?;
        c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[V1][0] &= 0x1000;
        if c.g[V1][0] != 0 {
            c.cycles += 1;
            c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            c.g[S2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
        } else {
            c.cycles += 8;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
            c.g[A1][0] = 0u64;
            let seek = c.g[S5][0] as u32;
            c.g[RA][0] = sx(0x0041_70f0);
            c.g[A2][0] = 0x1;
            call::call_ptr(c, seek, 0x0041_70f0)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[S2][0] == c.g[V0][0] {
                // Cookie reports failure.
                c.cycles += 2;
                c.g[V0][0] = 0xffffffffffffffff;
                c.cycles += 11;
                crate::game::misc::finish_fseek(c);
                return Ok(());
            }
            c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        }
        c.cycles += 3;
        c.g[V0][0] = c.g[V1][0] & 0x4;
        c.g[V0][0] = c.g[V1][0] & 0x8;
        if c.g[V1][0] & 0x4 == 0 {
            c.cycles += 2;
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            if c.g[V0][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                let present = c.g[V0][0] != 0u64;
                // Delay slot of the check below: computed on both paths.
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A2][0] as u32));
                if present {
                    c.cycles += 1;
                    c.g[S2][0] = c.g[S2][0].wrapping_add(c.g[V0][0]);
                }
            }
        } else {
            c.cycles += 5;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
            c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            if c.g[V1][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
            }
        }
        c.cycles += 4;
        c.g[S6][0] = c.g[S6][0].wrapping_add(c.g[S2][0]);
        c.g[S4][0] = 0u64;
        c.g[S7][0] = 0x1;
        crate::game::misc::fseek_positioned(c)?;
        Ok(())
    });
}

/// `int __smakebuf(FILE *fp)` (0x4174b0): make `fp` buffered. Unbuffered
/// files get a one-byte buffer at `fp + 0x43`; otherwise `fstat` and the
/// seek cookie pick the flags.
pub fn smakebuf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[V0][0] &= 0x2;
        // Delay slot of the check below: set on both paths.
        c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x43));
        if c.g[V0][0] != 0 {
            // Unbuffered: a one-byte buffer at `fp + 0x43`. The shared
            // tail below is skipped on this path.
            c.cycles += 5;
            c.g[V0][0] = 0x1;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
        } else {
            c.cycles += 3;
            c.g[A1][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0xe));
            if (c.g[A1][0] as i64) < 0 {
                c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            } else {
                c.cycles += 5;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x0041_74fc);
                c.g[A2][0] = c.g[SP][0];
                callee::FSTAT_R.call(c, 0x0041_74fc)?;
                let stat_failed = (c.g[V0][0] as i64) < 0;
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                if stat_failed {
                    // Only this path runs the block tail (`+1; V0 = flags`):
                    // every other arm breaks past it.
                    c.cycles += 1;
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                } else {
                    c.cycles += 4;
                    c.g[V1][0] = 0x8000;
                    c.g[V0][0] = c.g[V0][0] & 0xf000;
                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = 0x410000;
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x28));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7a30));
                        let is_tty = c.g[V1][0] != c.g[V0][0];
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                        if !is_tty {
                            // Non-tty char device: tail directly, without the
                            // shared `|= 0x800` below.
                            c.cycles += 4;
                            c.g[V1][0] = 0x400;
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), c.g[V1][0]);
                            c.g[V0][0] |= 0x400;
                            c.cycles += 9;
                            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x43));
                            c.g[V1][0] = 0x1;
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[A0][0]);
                            c.g[V0][0] |= 0x2;
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V1][0]);
                            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                            c.sw(c.g[S0][0] as u32, c.g[A0][0]);
                            c.cycles += 4;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                            let ra = c.g[RA][0] as u32;
                            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                            c.pc = ra;
                            return Ok(());
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] |= 0x800;
            c.cycles += 9;
            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x43));
            c.g[V1][0] = 0x1;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[A0][0]);
            c.g[V0][0] |= 0x2;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V1][0]);
            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            c.sw(c.g[S0][0] as u32, c.g[A0][0]);
        }
        c.cycles += 4;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = ra;
        Ok(())
    });
}

/// `int printf(const char *fmt, ...)` (0x4175c8): the global-`reent`
/// `stdout` is wired to the reent, then `vfprintf` formats into it.
pub fn printf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
        c.g[T4][0] = 0x450000;
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x58), c.g[A1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[A2][0]);
        c.g[A1][0] = c.g[A0][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x68), c.g[A3][0]);
        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x58));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[T0][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x78), c.g[T1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[T2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x88), c.g[T3][0]);
        c.swc1(12, (c.g[SP][0] as u32).wrapping_add(0x48));
        c.swc1(14, (c.g[SP][0] as u32).wrapping_add(0x4c));
        c.swc1(16, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.swc1(18, (c.g[SP][0] as u32).wrapping_add(0x54));
        c.g[V0][0] = c.lw((c.g[T4][0] as u32).wrapping_add(0x4944));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
        c.g[RA][0] = sx(0x0041_761c);
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
        callee::VFPRINTF_DISPATCH.call(c, 0x0041_761c)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = ra;
        Ok(())
    });
}

/// `int lflush(FILE *fp)` (0x417628): flush helper: always calls
/// `fflush` and returns its result.
pub fn lflush(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_7638);
        callee::FFLUSH.call(c, 0x0041_7638)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `int __srefill(FILE *fp)` (0x417648): refill a read buffer. Handles the
/// uninitialised-reent, unbuffered (`__SNBF`), short-read (`__SRD` with a
/// `__sread` cookie) and line-buffered cases, then calls the `FILE`'s read
/// cookie through the function table. Returns 0 on success, -1 on EOF.
pub fn srefill(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        if c.g[V0][0] == 0 {
            c.cycles += 5;
            c.g[V0][0] = 0x450000;
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x54), c.g[V1][0]);
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        } else {
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        }
        c.cycles += 3;
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
        if c.g[V0][0] == 0 {
            c.cycles += 3;
            c.g[RA][0] = sx(0x0041_768c);
            callee::SINIT.call(c, 0x0041_768c)?;
            c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        } else {
            c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        }
        c.cycles += 3;
        c.g[V0][0] = c.g[V1][0] & 0x20;
        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
        if c.g[V0][0] != 0 {
            // `__SNBF`: unbuffered, EOF.
            c.cycles += 2;
            c.g[V0][0] = 0xffffffffffffffff;
            c.cycles += 4;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
            let ra = c.g[RA][0] as u32;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.pc = ra;
            return Ok(());
        } else {
            c.cycles += 3;
            c.g[V0][0] = c.g[V1][0] & 0x4;
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[V0][0] = c.g[V1][0] & 0x10;
                let short = c.g[V0][0] != 0u64;
                c.g[V0][0] = c.g[V1][0] & 0x8;
                if !short {
                    // Neither `__SRD` nor `__SWR`: EOF.
                    c.cycles += 2;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.cycles += 4;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let ra = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.pc = ra;
                    return Ok(());
                } else if c.g[V0][0] != 0 {
                    // `__SWR` set: flush first.
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0041_76cc);
                    c.g[A0][0] = c.g[S0][0];
                    c.cycles += 4;
                    callee::FFLUSH.call(c, 0x0041_76cc)?;
                    let flush_failed = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0xffffffffffffffff;
                    if flush_failed {
                        c.cycles += 4;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                        let ra = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.pc = ra;
                        return Ok(());
                    }
                    c.cycles += 6;
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V0][0] &= 0xfff7;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), 0u64);
                    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.cycles += 3;
                    c.g[V0][0] |= 0x4;
                    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.cycles += 3;
                    c.g[V0][0] |= 0x4;
                    c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                }
            } else {
                // `__SRD` with a pending short read: account it first.
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
                c.cycles += 2;
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                    let empty = c.g[V0][0] == 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if empty {
                        c.cycles += 1;
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    } else {
                        c.cycles += 4;
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                        c.g[V0][0] = 0u64;
                        c.sw(c.g[S0][0] as u32, c.g[V1][0]);
                        // Gen `0x41770c` returns straight to the epilogue.
                        c.cycles += 4;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                        let ra = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.pc = ra;
                        return Ok(());
                    }
                }
            }
            if c.g[V0][0] == 0 {
                // No buffer yet (or a short read): make one, then settle
                // the flags and call the read cookie. Gen `0x417720`
                // (+2) falls into `0x417728` (+3) here.
                c.cycles += 5;
                c.g[RA][0] = sx(0x0041_7730);
                c.g[A0][0] = c.g[S0][0];
                callee::SMAKEBUF.call(c, 0x0041_7730)?;
                c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            } else {
                c.cycles += 2;
                c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            }
            c.cycles += 3;
            c.g[V0][0] &= 0x3;
            let plain = c.g[V0][0] == 0u64;
            c.g[A1][0] = 0x410000;
            if !plain {
                c.cycles += 3;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x0041_774c);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7628));
                callee::FWALK.call(c, 0x0041_774c)?;
            }
            c.cycles += 13;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x20));
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
            c.g[A1][0] = c.g[V1][0];
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
            let read = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x0041_7768);
            c.sw(c.g[S0][0] as u32, c.g[V1][0]);
            call::call_ptr(c, read, 0x0041_7768)?;
            c.g[V1][0] = c.g[V0][0];
            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
            c.g[V0][0] &= 0xdfff;
            let got = (c.g[V1][0] as i64) > 0;
            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            if !got {
                c.cycles += 2;
                if c.g[V1][0] != 0u64 {
                    c.g[V0][0] |= 0x40;
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
                } else {
                    c.cycles += 2;
                    c.g[V0][0] |= 0x20;
                }
                c.cycles += 2;
                c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                if back_edge_unwinds(c, 0x0041_76b4) {
                    return Ok(());
                }
                // Back at the `__SNBF` head: EOF (-1).
                c.cycles += 2;
                c.g[V0][0] = 0xffffffffffffffff;
            } else {
                c.cycles += 1;
                c.g[V0][0] = 0u64;
            }
        }
        c.cycles += 4;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = ra;
        Ok(())
    });
}

/// `int sscanf(const char *str, const char *fmt, ...)` (0x4178b0): `scanf`
/// from a string. Measures the string, then funnels into `__svfscanf`
/// through a stack `__sFILE` with `__SRD|__SSTR` (4) flags.
pub fn sscanf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 38;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xf0));
        c.g[V0][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[V1][0] = 0x4;
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[A2][0]);
        c.g[S0][0] = c.g[A1][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[A3][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[T0][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xd8), c.g[T1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[T2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xe8), c.g[T3][0]);
        c.swc1(12, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.swc1(14, (c.g[SP][0] as u32).wrapping_add(0xb4));
        c.swc1(16, (c.g[SP][0] as u32).wrapping_add(0xb8));
        c.swc1(18, (c.g[SP][0] as u32).wrapping_add(0xbc));
        c.sw(c.g[SP][0] as u32, c.g[V0][0]);
        c.g[RA][0] = sx(0x0041_7900);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V0][0]);
        callee::STRLEN.call(c, 0x0041_7900)?;
        c.g[A0][0] = 0x450000;
        c.g[V1][0] = 0x410000;
        c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4944));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x78a8));
        c.g[A1][0] = c.g[S0][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[V0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x54), c.g[A2][0]);
        c.g[A0][0] = c.g[SP][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[V1][0]);
        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x30), 0u64);
        c.g[RA][0] = sx(0x0041_7938);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x44), 0u64);
        callee::SVFSCANF.call(c, 0x0041_7938)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
        c.pc = ra;
        Ok(())
    });
}

/// `unsigned char *__sccl(char *tab, const unsigned char *fmt)`
/// (0x4185d0): `scanf` `%[...]` helper. Fills the 256-byte table at `tab`
/// with the negate flag, then sets one byte per class member (`a-z` ranges
/// included); `]` ends the class, NUL ends the format. Returns the format
/// position past `]` (or at the NUL).
pub fn sccl(c: &mut Cpu) {
    c.cycles += 4;
    c.g[A2][0] = c.lb(c.g[A1][0] as u32);
    c.g[V0][0] = 0x5e; // '^'
    let no_caret = c.g[A2][0] != c.g[V0][0];
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
    c.g[T0][0] = 0u64;
    if !no_caret {
        c.cycles += 4;
        c.g[A2][0] = c.lb(c.g[A1][0] as u32);
        c.g[T0][0] = 0x1;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
    } else {
        c.cycles += 1;
    }
    c.cycles += 3;
    c.g[A3][0] = 0xff;
    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xff));
    loop {
        c.cycles += 7;
        c.sb(c.g[V0][0] as u32, c.g[T0][0]);
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
        let more = (c.g[A3][0] as i64) >= 0;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0041_8600);
        }
    }
    'done: {
        c.cycles += 2;
        c.g[V0][0] = 0x1;
        if c.g[A2][0] == 0u64 {
            // Empty class: stop at the NUL.
            c.cycles += 2;
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
            break 'done;
        }
        c.cycles += 1;
        c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T0][0] as u32));
        'outer: loop {
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
            'inner: loop {
                c.cycles += 2;
                c.sb(c.g[V0][0] as u32, c.g[T0][0]);
                c.g[A3][0] = c.lb(c.g[A1][0] as u32);
                'char: loop {
                    {
                        c.cycles += 3;
                        c.g[V0][0] = 0x2d; // '-'
                        let dash = c.g[A3][0] == c.g[V0][0];
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                        if !dash {
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[A3][0] as i64) < 46i64) as u64;
                            let below_dash = c.g[V0][0] != 0u64;
                            c.g[V0][0] = 0x5d; // ']'
                            if below_dash {
                                // Below `-`: a lone member; NUL ends the
                                // format at `a1 - 1`, like an empty class.
                                c.cycles += 2;
                                c.g[A2][0] = c.g[A3][0];
                                if c.g[A3][0] == 0u64 {
                                    c.cycles += 2;
                                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                                    break 'done;
                                }
                                c.cycles += 2;
                                c.g[V0][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                if event_due(c) {
                                    deliver_event_here(c, 0x0041_8634);
                                }
                                continue 'inner;
                            }
                            c.cycles += 2;
                            c.g[A2][0] = c.g[A3][0];
                            if c.g[A3][0] == c.g[V0][0] {
                                // `]`: the class ends here.
                                c.cycles += 2;
                                c.g[V0][0] = c.g[A1][0];
                                break 'done;
                            }
                            c.cycles += 2;
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                            if event_due(c) {
                                deliver_event_here(c, 0x0041_8634);
                            }
                            continue 'inner;
                        }
                    }
                    // A `-` opens a range: the bound follows.
                    'range: {
                        c.cycles += 4;
                        c.g[A3][0] = c.lb(c.g[A1][0] as u32);
                        c.g[V0][0] = 0x5d; // ']'
                        let closed = c.g[A3][0] == c.g[V0][0];
                        c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
                        if !closed {
                            c.cycles += 2;
                            if c.g[V0][0] == 0u64 {
                                // Ordinary upper bound: consume it, fill.
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                break 'range;
                            }
                        }
                        // `]` (or an inverted range): the `-` was
                        // literal; restart the member loop from `-`.
                        c.cycles += 2;
                        c.g[A2][0] = 0x2d;
                        if event_due(c) {
                            deliver_event_here(c, 0x0041_8630);
                        }
                        continue 'outer;
                    }
                    loop {
                        c.cycles += 7;
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[V1][0] = ((c.g[A2][0] as i64) < (c.g[A3][0] as i64)) as u64;
                        let more = c.g[V1][0] != 0u64;
                        c.sb(c.g[V0][0] as u32, c.g[T0][0]);
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0041_8698);
                        }
                    }
                    c.cycles += 2;
                    c.g[A3][0] = c.lb(c.g[A1][0] as u32);
                    if event_due(c) {
                        deliver_event_here(c, 0x0041_863c);
                    }
                    continue 'char;
                }
            }
        }
    }
    let ra = c.g[RA][0] as u32;
    c.pc = ra;
}

/// `int vsprintf(char *str, const char *fmt, va_list ap)` (0x4186c8):
/// the global-reent `sprintf` core: same stack `__sFILE` as `_sprintf_r`.
pub fn vsprintf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        c.g[V0][0] = 0x450000;
        c.g[V1][0] = 0x7fff0000;
        c.g[T0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
        c.g[A3][0] = c.g[A0][0];
        c.g[V1][0] |= 0xffff;
        c.g[V0][0] = 0x208;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[V1][0]);
        c.g[A0][0] = c.g[SP][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A3][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x54), c.g[T0][0]);
        c.g[RA][0] = sx(0x0041_8708);
        c.sw(c.g[SP][0] as u32, c.g[A3][0]);
        callee::VFPRINTF_DISPATCH.call(c, 0x0041_8708)?;
        c.g[V1][0] = c.lw(c.g[SP][0] as u32);
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.sb(c.g[V1][0] as u32, 0u64);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = ra;
        Ok(())
    });
}

/// `int vsnprintf(char *str, size_t n, const char *fmt, va_list ap)`
/// (0x418720): bounded `vsprintf`. Returns -1 when the output is
/// truncated, and always NUL-terminates.
pub fn vsnprintf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 27;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.g[V0][0] = 0x450000;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[V1][0] = c.g[A0][0];
        c.g[S0][0] = c.g[A1][0];
        c.g[T0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
        c.g[A1][0] = c.g[A2][0];
        c.g[V0][0] = 0x208;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
        c.g[A0][0] = c.g[SP][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
        c.g[A2][0] = c.g[A3][0];
        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[S0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[S0][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
        c.g[RA][0] = sx(0x0041_8768);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x54), c.g[T0][0]);
        callee::VFPRINTF_DISPATCH.call(c, 0x0041_8768)?;
        c.g[S0][0] = (c.g[S0][0] < c.g[V0][0]) as u64;
        c.g[V1][0] = 0xffffffffffffffff;
        c.g[A0][0] = c.lw(c.g[SP][0] as u32);
        if c.g[S0][0] != 0 {
            c.g[V0][0] = c.g[V1][0];
        }
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.sb(c.g[A0][0] as u32, 0u64);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = ra;
        Ok(())
    });
}

/// `char *fcvt(double value, int ndigit, int *decpt, int *sign)`
/// (0x418d48): `fcvtbuf` with a NULL buffer (`t0`), so the digits land in
/// the reent buffer.
pub fn fcvt(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_8d58);
        c.g[T0][0] = 0u64;
        callee::FCVTBUF.call(c, 0x0041_8d58)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `char *gcvtf(float value, int ndigit, char *buf)` (0x418db8): widen
/// to double, then `gcvt`.
pub fn gcvtf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.g[A0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_8dd4);
        c.g[S1][0] = c.g[A1][0];
        callee::EXTENDSFDF2.call(c, 0x0041_8dd4)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x0041_8de4);
        c.g[A0][0] = c.g[V0][0];
        callee::GCVT_DISPATCH.call(c, 0x0041_8de4)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = ra;
        Ok(())
    });
}

/// `char *ecvt(double value, int ndigit, int *decpt, int *sign)`
/// (0x418df8): `ecvtbuf` with a NULL buffer (`t0`), so the digits land in
/// the reent buffer.
pub fn ecvt(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_8e08);
        c.g[T0][0] = 0u64;
        callee::ECVTBUF.call(c, 0x0041_8e08)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `char *ecvtf(float value, int ndigit, int *decpt, int *sign)`
/// (0x418e18): widen to double, then `ecvt`.
pub fn ecvtf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S0][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S1][0] = c.g[A1][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_8e3c);
        c.g[S2][0] = c.g[A2][0];
        callee::EXTENDSFDF2.call(c, 0x0041_8e3c)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A3][0] = c.g[S2][0];
        c.g[RA][0] = sx(0x0041_8e50);
        c.g[A0][0] = c.g[V0][0];
        callee::ECVT.call(c, 0x0041_8e50)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    });
}

/// `char *gcvt(double value, int ndigit, char *buf)` (0x418e68): leading
/// `-` for negatives, then `_gcvt`; returns `buf`.
pub fn gcvt(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S0][0] = c.g[A1][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S1][0] = c.g[A2][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S3][0] = c.g[A0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[S2][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x0041_8e98);
        c.g[A1][0] = 0u64;
        callee::CMPDF2.call(c, 0x0041_8e98)?;
        let nonneg = (c.g[V0][0] as i64) >= 0;
        c.g[V0][0] = 0x450000;
        if !nonneg {
            // Negative: stash `-`, shrink the precision.
            c.cycles += 5;
            c.g[V0][0] = 0x2d;
            c.g[S2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
            c.sb(c.g[S1][0] as u32, c.g[V0][0]);
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
            c.g[V0][0] = 0x450000;
        }
        c.cycles += 16;
        c.g[A1][0] = c.g[S3][0];
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
        c.g[A2][0] = c.g[S0][0];
        c.g[A3][0] = c.g[S2][0];
        c.g[T0][0] = 0x67;
        c.g[RA][0] = sx(0x0041_8ed0);
        c.g[T1][0] = 0u64;
        callee::GCVT.call(c, 0x0041_8ed0)?;
        if c.g[V0][0] == 0 {
            c.g[S1][0] = 0u64;
        }
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[V0][0] = c.g[S1][0];
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = ra;
        Ok(())
    });
}

/// `double strtod(const char *s, char **end)` (0x41a7e8): reentrant
/// conversion through the global reent's `_strtod_r`.
pub fn strtod(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        c.g[V0][0] = c.g[A0][0];
        c.g[V1][0] = 0x450000;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.g[A2][0] = c.g[A1][0];
        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4944));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_a808);
        c.g[A1][0] = c.g[V0][0];
        callee::STRTOD_R.call(c, 0x0041_a808)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `float strtof(const char *s, char **end)` (0x41a818): `strtod`
/// narrowed with `__truncdfsf2`.
pub fn strtof(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_a828);
        callee::STRTOD.call(c, 0x0041_a828)?;
        c.g[RA][0] = sx(0x0041_a830);
        c.g[A0][0] = c.g[V0][0];
        callee::TRUNCDFSF2.call(c, 0x0041_a830)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `int vfiprintf_BufferedWrite(int fd, const char *buf, size_t len, int mode)`
/// (0x41c938): same algorithm as `vfprintf_BufferedWrite` on `vfiprintf`'s
/// static buffer.
pub fn vfiprintf_buffered_write(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.g[V0][0] = 0x1;
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S3][0] = c.g[A2][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S4][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S6][0] = c.g[A1][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if c.g[A3][0] == c.g[V0][0] {
            // Direct `_write`, bypassing the buffer.
            c.cycles += 10;
            c.g[S0][0] = 0x450000;
            c.g[S1][0] = sx(0x530000u32.wrapping_sub(0x50e8));
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4ce0));
            c.g[RA][0] = sx(0x0041_c988);
            c.g[A1][0] = c.g[S1][0];
            callee::WRITE.call(c, 0x0041_c988)?;
            c.g[V1][0] = 0x450000;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4ce0), 0u64);
            c.sw((c.g[V1][0] as u32).wrapping_add(0x4ce4), c.g[S1][0]);
        } else {
            c.cycles += 2;
            c.g[S0][0] = 0u64;
            if c.g[S3][0] != 0 {
                c.cycles += 6;
                c.g[V0][0] = 0x530000;
                c.g[S1][0] = 0x450000;
                c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x50e8));
                c.g[S2][0] = 0x450000;
                c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S0][0] as u32));
                let mut flushed_zero = false;
                loop {
                    c.cycles += 11;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4ce4));
                    c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                    c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4ce0));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4ce4));
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x4ce0), c.g[A2][0]);
                    // Gen keeps the `slti` result in `V0` (dead: the
                    // flush below overwrites it, the loop exit ignores it).
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 128) as u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4ce4), c.g[V1][0]);
                    if c.g[V0][0] == 0 {
                        // Buffer full: flush through `_write`.
                        c.cycles += 6;
                        c.g[A0][0] = c.g[S4][0];
                        c.g[RA][0] = sx(0x0041_c9f8);
                        c.g[A1][0] = c.g[S5][0];
                        callee::WRITE.call(c, 0x0041_c9f8)?;
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x4ce4), c.g[S5][0]);
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x4ce0), 0u64);
                        if c.g[V0][0] == 0 {
                            // Nothing written: return 0.
                            if back_edge_unwinds(c, 0x0041_c998) {
                                return Ok(());
                            }
                            c.cycles += 2;
                            c.g[V0][0] = 0u64;
                            flushed_zero = true;
                            break;
                        }
                    }
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = (c.g[S0][0] < c.g[S3][0]) as u64;
                    c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    if c.g[V0][0] == 0 {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0041_c9c0) {
                        return Ok(());
                    }
                }
                if !flushed_zero {
                    c.cycles += 1;
                    c.g[V0][0] = c.g[S0][0];
                }
            } else {
                // Empty write: return 0.
                c.cycles += 1;
                c.g[V0][0] = c.g[S0][0];
            }
        }
        c.cycles += 10;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = ra;
        Ok(())
    });
}

/// `int vfiprintf(FILE *fp, const char *fmt, va_list ap)` (0x41ca40):
/// `vfprintf` on `fp` with the reent stored in the `FILE`.
pub fn vfiprintf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.g[V0][0] = c.g[A0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[V1][0] = c.g[A1][0];
        c.g[A3][0] = c.g[A2][0];
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x54));
        c.g[RA][0] = sx(0x0041_ca64);
        c.g[A2][0] = c.g[V1][0];
        callee::VFIPRINTF_R.call(c, 0x0041_ca64)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = ra;
        Ok(())
    });
}

/// `int fflush(FILE *fp)` (0x41fe30): flush `fp`, or every file via
/// `_fwalk` when `fp` is NULL. Returns 0, or EOF when the write fails.
pub fn fflush(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S1][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if c.g[S1][0] == 0 {
            // Flush every file.
            c.cycles += 7;
            c.g[V0][0] = 0x450000;
            c.g[A1][0] = sx(0x420000u32.wrapping_sub(0x1d0));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
            c.g[RA][0] = sx(0x0041_fe60);
            callee::FWALK.call(c, 0x0041_fe60)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        } else {
            // Flush one file: wire its reent, then its write buffer.
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            if c.g[V0][0] == 0 {
                c.cycles += 5;
                c.g[V0][0] = 0x450000;
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
                c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V1][0]);
            }
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0041_fe9c);
                callee::SINIT.call(c, 0x0041_fe9c)?;
            } else {
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            }
            c.g[V1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xc));
            c.cycles += 3;
            c.g[V0][0] = 0u64;
            if c.g[V1][0] & 0x8 == 0 {
                // Nothing buffered for writing.
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
            } else {
                c.cycles += 3;
                c.g[S2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                if c.g[S2][0] == 0 {
                    // Nothing to write: short epilogue (no `ff24`).
                    c.cycles += 2;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] &= 0x3;
                    c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                    c.g[A0][0] = 0u64;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S2][0] as u32));
                    if c.g[V1][0] == 0 {
                        c.cycles += 1;
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    }
                    c.cycles += 2;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    let mut failed = false;
                    if (c.g[S0][0] as i64) > 0 {
                        c.cycles += 1;
                        loop {
                            c.cycles += 8;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                            c.g[A1][0] = c.g[S2][0];
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                            c.g[A2][0] = c.g[S0][0];
                            let target = c.g[V0][0] as u32;
                            call::call_ptr(c, target, 0x0041_ff0c)?;
                            c.g[V1][0] = c.g[V0][0];
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                            if (c.g[V1][0] as i64) > 0 {
                                c.cycles += 2;
                                c.g[S2][0] =
                                    sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                if (c.g[S0][0] as i64) > 0 {
                                    if back_edge_unwinds(c, 0x0041_fef8) {
                                        return Ok(());
                                    }
                                    continue;
                                }
                                break;
                            }
                            if back_edge_unwinds(c, 0x0041_fec0) {
                                return Ok(());
                            }
                            // Write error: mark `__SERR`, return EOF.
                            c.cycles += 5;
                            c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V0][0] = 0xffffffffffffffff;
                            c.g[V1][0] |= 0x40;
                            c.sh((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                            failed = true;
                            break;
                        }
                    }
                    if !failed {
                        c.cycles += 1;
                        c.g[V0][0] = 0u64;
                    }
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                }
            }
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    });
}

/// `FILE *std(FILE *fp, int flags, int fd, reent *r)` (0x41ff40): wire a
/// stock `FILE` (`stdin`/`stdout`/`stderr` shape) at `fp`.
pub fn std(c: &mut Cpu) {
    c.cycles += 22;
    c.g[V0][0] = sx(0x410000u32.wrapping_add(0x7948));
    c.g[V1][0] = sx(0x410000u32.wrapping_add(0x79b0));
    c.g[T0][0] = sx(0x410000u32.wrapping_add(0x7a30));
    c.g[T1][0] = sx(0x410000u32.wrapping_add(0x7a98));
    c.sw((c.g[A0][0] as u32).wrapping_add(0x54), c.g[A3][0]);
    c.sh((c.g[A0][0] as u32).wrapping_add(0xc), c.g[A1][0]);
    c.sh((c.g[A0][0] as u32).wrapping_add(0xe), c.g[A2][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x20), c.g[V0][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x24), c.g[V1][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x28), c.g[T0][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x2c), c.g[T1][0]);
    c.sw(c.g[A0][0] as u32, 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x10), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x18), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
    abi::ret(c);
}

/// `struct __sFileExt *__sfmoreglue(reent *r, int n)` (0x41ff98):
/// allocate a glue block with `n` more `FILE`s. Returns the block, or
/// NULL when the allocation fails.
pub fn sfmoreglue(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.g[V0][0] = 0x58;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S1][0] = c.g[A1][0];
        c.mult(0, 18, 17, 2);
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_ffc0);
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xc));
        callee::MALLOC_R.call(c, 0x0041_ffc0)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        if c.g[S0][0] == 0 {
            c.cycles += 1;
            c.g[V0][0] = 0u64;
        } else {
            c.cycles += 9;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[S1][0]);
            c.sw(c.g[S0][0] as u32, 0u64);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = c.g[S2][0];
            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[RA][0] = sx(0x0041_ffe8);
            c.g[A1][0] = 0u64;
            callee::MEMSET.call(c, 0x0041_ffe8)?;
            c.g[V0][0] = c.g[S0][0];
        }
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    });
}

/// `FILE *__sfp(reent *r)` (0x420010): find a free `FILE` slot,
/// extending the glue via `__sfmoreglue` (and `__sinit` on first use).
/// Returns the slot, or NULL + `ENOMEM` when extension fails.
pub fn sfp(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S1][0] = c.g[A0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
        c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1d8));
        if c.g[V0][0] == 0 {
            c.cycles += 2;
            c.g[RA][0] = sx(0x0042_0038);
            callee::SINIT.call(c, 0x0042_0038)?;
        }
        loop {
            // Scan one glue block for a closed (`_flags == 0`) slot.
            c.cycles += 4;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            let mut found = false;
            if (c.g[V1][0] as i64) >= 0 {
                // Walk the slots of this block.
                loop {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh((c.g[A0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    if c.g[V0][0] == 0 {
                        found = true;
                        break;
                    }
                    c.cycles += 4;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x58));
                    if (c.g[V1][0] as i64) < 0 {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0042_0048);
                    }
                }
            }
            if found {
                // Claim the free slot.
                c.cycles += 16;
                c.g[V0][0] = 0x1;
                c.g[V1][0] = 0xffffffffffffffff;
                c.sh((c.g[A0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                c.sh((c.g[A0][0] as u32).wrapping_add(0xe), c.g[V1][0]);
                c.g[V0][0] = c.g[A0][0];
                c.sw((c.g[A0][0] as u32).wrapping_add(0x54), c.g[S1][0]);
                c.sw(c.g[A0][0] as u32, 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x8), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x4), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x10), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x14), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x18), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x30), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x34), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x44), 0u64);
                c.sw((c.g[A0][0] as u32).wrapping_add(0x48), 0u64);
                break;
            }
            // No free slot in this block: next glue, or extend it.
            c.cycles += 3;
            c.g[V0][0] = c.lw(c.g[S0][0] as u32);
            if c.g[V0][0] != 0 {
                c.g[S0][0] = c.lw(c.g[S0][0] as u32);
                if event_due(c) {
                    deliver_event_here(c, 0x0042_0038);
                }
                continue;
            }
            c.cycles += 5;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x0042_007c);
            c.g[A1][0] = 0x4;
            callee::SFMOREGLUE.call(c, 0x0042_007c)?;
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            if c.g[V0][0] == 0 {
                // Extension failed: `ENOMEM`, NULL out.
                c.cycles += 4;
                c.g[V1][0] = 0xc;
                c.g[V0][0] = 0u64;
                c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                break;
            }
            c.cycles += 2;
            c.g[S0][0] = c.lw(c.g[S0][0] as u32);
            if event_due(c) {
                deliver_event_here(c, 0x0042_0038);
            }
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = ra;
        Ok(())
    });
}

/// `void __sinit(reent *r)` (0x4200f0): wire up `stdin`/`stdout`/`stderr`
/// via `std`.
pub fn sinit(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 35;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        c.g[V0][0] = sx(0x410000u32.wrapping_add(0x6fc0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S0][0] = c.g[A0][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[V1][0] = 0x1;
        c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1e4));
        c.sw((c.g[S0][0] as u32).wrapping_add(0x3c), c.g[V0][0]);
        c.sw((c.g[S0][0] as u32).wrapping_add(0x38), c.g[V1][0]);
        c.g[A0][0] = c.g[S1][0];
        c.g[A3][0] = c.g[S0][0];
        c.g[A1][0] = 0x4;
        c.g[RA][0] = sx(0x0042_0130);
        c.g[A2][0] = 0u64;
        callee::STD.call(c, 0x0042_0130)?;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x23c));
        c.g[A3][0] = c.g[S0][0];
        c.g[A1][0] = 0x9;
        c.g[RA][0] = sx(0x0042_0144);
        c.g[A2][0] = 0x1;
        callee::STD.call(c, 0x0042_0144)?;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x294));
        c.g[A3][0] = c.g[S0][0];
        c.g[A1][0] = 0xa;
        c.g[RA][0] = sx(0x0042_0158);
        c.g[A2][0] = 0x2;
        callee::STD.call(c, 0x0042_0158)?;
        c.g[V0][0] = 0x3;
        c.sw((c.g[S0][0] as u32).wrapping_add(0x1e0), c.g[S1][0]);
        c.sw((c.g[S0][0] as u32).wrapping_add(0x1dc), c.g[V0][0]);
        c.sw((c.g[S0][0] as u32).wrapping_add(0x1d8), 0u64);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = ra;
        Ok(())
    });
}

/// `size_t fread_bcopy(void *dst, const void *src, size_t n)` (0x420228):
/// copy `n` bytes from the buffer cursor, bumping both.
pub fn fread_bcopy(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
    if c.g[A2][0] == 0 {
        c.cycles += 2;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    c.g[A2][0] = 0xffffffffffff0000u64 | 0xffffu64;
    loop {
        c.cycles += 7;
        c.g[V0][0] = c.lbu(c.g[A1][0] as u32);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
        c.sb(c.g[A0][0] as u32, c.g[V0][0]);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
        if c.g[V1][0] == c.g[A2][0] {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0042_0238);
        }
    }
    c.cycles += 2;
    abi::ret(c);
}

/// `size_t fread(void *dst, size_t size, size_t nmemb, FILE *fp)`
/// (0x420260): copy buffered bytes, refilling via `__srefill` until the
/// request is met or the refill fails. Returns full items, or 0/partial.
pub fn fread(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S4][0] = c.g[A1][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S6][0] = c.g[A2][0];
        c.mult(0, 19, 22, 20);
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S1][0] = c.g[A3][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        // NOTE: `mult` above wrote the total into `S3`.
        let mut direct_epilogue = false;
        if c.g[S3][0] == 0 {
            // Empty read: return 0.
            c.cycles += 2;
            c.g[V0][0] = 0u64;
        } else {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
            if (c.g[V0][0] as i64) < 0 {
                c.sw((c.g[S1][0] as u32).wrapping_add(0x4), 0u64);
            }
            c.cycles += 5;
            c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
            c.g[S2][0] = c.g[A0][0];
            c.g[V0][0] = (c.g[S0][0] < c.g[S3][0]) as u64;
            c.g[S5][0] = c.g[S3][0];
            if c.g[V0][0] == 0 {
                // Everything is buffered: single copy below.
            } else {
                // Copy the buffered part, then refill and repeat.
                c.cycles += 2;
                c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                loop {
                    c.cycles += 12;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0042_02f0);
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    callee::FREAD_BCOPY.call(c, 0x0042_02f0)?;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[RA][0] = sx(0x0042_0308);
                    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                    callee::SREFILL.call(c, 0x0042_0308)?;
                    let failed = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_sub(c.g[S3][0] as u32));
                    if failed {
                        // Refill failed: return completed items.
                        if back_edge_unwinds(c, 0x0042_02a0) {
                            return Ok(());
                        }
                        c.cycles += 2;
                        c.cycles += 4;
                        c.divu(0, 2, 20);
                        c.g[V0][0] = c.lo[0];
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                        direct_epilogue = true;
                        break;
                    }
                    c.cycles += 4;
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = (c.g[S0][0] < c.g[S3][0]) as u64;
                    if c.g[V0][0] == 0 {
                        break;
                    }
                    c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                    if back_edge_unwinds(c, 0x0042_02e0) {
                        return Ok(());
                    }
                }
            }
            if !direct_epilogue {
                // Copy the (remaining) buffered bytes, update the cursor.
                c.cycles += 11;
                c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x0042_0330);
                c.g[A2][0] = c.g[S3][0];
                callee::FREAD_BCOPY.call(c, 0x0042_0330)?;
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.g[S6][0];
                c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[S3][0] as u32));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S3][0] as u32));
                c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[A0][0]);
                c.sw(c.g[S1][0] as u32, c.g[V1][0]);
            }
        }
        if !direct_epilogue {
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        }
        c.cycles += 9;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = ra;
        Ok(())
    });
}

/// `int ungetc(int c, FILE *fp)` (0x420378): push `c` back onto
/// `fp` (or flush and buffer it), returning `c`, or `EOF` when the
/// stream cannot take it.
pub fn ungetc(c: &mut Cpu) {
    guest(c, |c| {
        // 0x4204f8: push `S1` back onto the stream `S0`; a flush
        // failure reports -1 below and skips the store-back.
        let mut ok = true;
        c.cycles += 8;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        c.g[V0][0] = 0xffffffffffffffff;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.g[A1][0];
        c.g[S1][0] = c.g[A0][0];
        let t = c.g[S1][0] == c.g[V0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if !t {
            // 0x4203b8: fetch the stream's buffer pointer.
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
            if c.g[V0][0] == 0u64 {
                c.cycles += 5;
                c.g[V0][0] = 0x450000;
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), c.g[V1][0]);
            }
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
            // 0x4203d0: initialise the stream if it has no buffer.
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
            if c.g[V0][0] == 0u64 {
                c.cycles += 3;
                c.g[RA][0] = sx(0x004203cc);
                callee::SINIT.call(c, 0x0042_03cc)?;
            }
            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            // 0x420480 / 0x420460 / 0x420458 / 0x420424: when the
            // stream is readable, flush a dirty buffer so the pushback
            // below lands in a clean one.
            c.cycles += 4;
            c.g[V1][0] = c.g[V0][0] & 0xffdf;
            c.g[V0][0] = c.g[V1][0] & 0x4;
            let t = c.g[V0][0] != 0u64;
            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
            if !t {
                c.cycles += 3;
                c.g[V0][0] = c.g[V1][0] & 0x10;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = c.g[V1][0] & 0x8;
                if t {
                    // No slot check below: report -1.
                    c.cycles += 2;
                    c.g[V0][0] = 0xffffffffffffffff;
                    ok = false;
                } else {
                    // 0x42041c: flush a dirty buffer; a flush failure
                    // reports -1 below and skips the store-back.
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                    } else {
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x004203fc);
                        c.g[A0][0] = c.g[S0][0];
                        callee::FFLUSH.call(c, 0x0042_03fc)?;
                        let t = c.g[V0][0] != 0u64;
                        c.g[V0][0] = 0xffffffffffffffff;
                        if t {
                            ok = false;
                        } else {
                            c.cycles += 6;
                            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), 0u64);
                            c.g[V0][0] = c.g[V0][0] & 0xfff7;
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x18), 0u64);
                            c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                            c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
                        }
                    }
                    if ok {
                        c.cycles += 2;
                        c.g[V0][0] = c.g[V0][0] | 0x4;
                        c.sh((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    }
                }
            }
            // 0x420460: when the buffer has no slot, spill it and
            // report -1 below; otherwise store the byte back below.
            if ok {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
                let t = c.g[V0][0] == 0u64;
                c.g[S1][0] = c.g[S1][0] & 0xff;
                if t {
                    // 0x4204c4: the slow path rescans the buffer for
                    // the byte; finding it reports it below, missing
                    // it initialises the buffer below that.
                    let mut need_init = true;
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    if c.g[V0][0] == 0u64 {
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    } else {
                        c.cycles += 4;
                        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                        c.g[V0][0] = (c.g[V0][0] < c.g[A0][0]) as u64;
                        if c.g[V0][0] == 0u64 {
                            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = c.lbu((c.g[A0][0] as u32).wrapping_sub(0x1));
                            if c.g[V0][0] != c.g[S1][0] {
                                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            } else {
                                c.cycles += 7;
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] = c.g[S1][0];
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                                need_init = false;
                            }
                        }
                    }
                    if need_init {
                        c.cycles += 13;
                        c.g[V0][0] = 0x1;
                        c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                        c.g[A3][0] = sx((c.g[S0][0] as u32).wrapping_add(0x40));
                        c.g[A1][0] = 0x3;
                        c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x42));
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x3c), c.g[A0][0]);
                        c.g[V0][0] = c.g[S1][0];
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x38), c.g[V1][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x30), c.g[A3][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x34), c.g[A1][0]);
                        c.sw(c.g[S0][0] as u32, c.g[A2][0]);
                        c.sb((c.g[S0][0] as u32).wrapping_add(0x42), c.g[S1][0]);
                    }
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                        c.cycles += 8;
                        c.g[V0][0] = c.g[S1][0];
                        c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                        c.sw(c.g[S0][0] as u32, c.g[V1][0]);
                        c.sb((c.g[A0][0] as u32).wrapping_sub(0x1), c.g[S1][0]);
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                    } else {
                        c.cycles += 5;
                        c.g[A1][0] = 0x4a0000;
                        c.g[A0][0] = 0x1;
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x5760));
                        c.g[RA][0] = sx(0x00420458);
                        c.g[A2][0] = 0x44;
                        callee::WRITE.call(c, 0x0042_0458)?;
                        c.cycles += 2;
                        c.g[V0][0] = 0xffffffffffffffff;
                    }
                }
            }
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        Ok(())
    });
}

/// `Bigint *__i2b(reent *r, int v)` (0x420978): wrap `v` in a
/// freshly `_Balloc`'d one-digit Bignum.
pub fn i2b(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x20));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.g[A1][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x00420990);
        c.g[A1][0] = 0x1;
        callee::BALLOC.call(c, 0x0042_0990)?;
        c.g[V1][0] = c.g[V0][0];
        c.g[A0][0] = 0x1;
        c.sw((c.g[V1][0] as u32).wrapping_add(0x14), c.g[S0][0]);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A0][0]);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = t;
        Ok(())
    });
}

/// `char *print_f(double v, ...)` (0x421530): format `v` in
/// fixed (`%f`-style) notation through `_dtoa_r`, copying the digits
/// into the caller buffer.
pub fn print_f(c: &mut Cpu) {
    guest(c, |c| {
        'b_4216d4: {
            'b_42158c: {
                c.cycles += 19;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[T0][0] = c.g[SP][0];
                c.g[S0][0] = c.g[A1][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[A1][0] = c.g[A2][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A2][0] = c.g[T2][0];
                c.g[S1][0] = c.g[A3][0];
                c.g[S2][0] = c.g[T1][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                c.g[T1][0] = c.g[SP][0] | 0x4;
                c.g[RA][0] = sx(0x00421568);
                c.g[T2][0] = c.g[SP][0] | 0x8;
                callee::DTOA_R.call(c, 0x0042_1568)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                c.g[V0][0] = 0x270f;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A2][0] = c.g[A1][0];
                if t {
                    break 'b_42158c;
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00421584);
                    c.g[A0][0] = c.g[S0][0];
                    callee::STRCPY.call(c, 0x0042_1584)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        break 'b_4216d4;
                    } else {
                        break 'b_42158c;
                    }
                }
            }
            'b_4215f8: {
                'b_4215c8: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                    if t {
                        break 'b_4215c8;
                    } else {
                        c.cycles += 2;
                        let t = (c.g[V1][0] as i64) <= 0;
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        if t {
                            break 'b_4215f8;
                        } else {
                            'l_4215a0: loop {
                                c.cycles += 8;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.sb(c.g[S0][0] as u32, c.g[A0][0]);
                                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                let t = c.g[V0][0] == 0u64;
                                c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                                if t {
                                    break 'b_4215c8;
                                } else {
                                    c.cycles += 2;
                                    let t = (c.g[V1][0] as i64) > 0;
                                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0042_15a0);
                                        }
                                        continue 'l_4215a0;
                                    } else {
                                        break 'b_4215c8;
                                    }
                                }
                            }
                        }
                    }
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                let t = (c.g[V0][0] as i64) <= 0;

                if t {
                    break 'b_4215f8;
                } else {
                    c.cycles += 1;
                    c.g[V1][0] = 0x30;
                    'l_4215d8: loop {
                        c.cycles += 7;
                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                        let t = (c.g[V0][0] as i64) > 0;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x0042_15d8);
                            }
                            continue 'l_4215d8;
                        } else {
                            c.cycles += 1;
                            c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                            break 'b_4215f8;
                        }
                    }
                }
            }
            'b_4216d0: {
                'b_42160c: {
                    c.cycles += 2;
                    let t = c.g[S2][0] != 0u64;

                    if t {
                        break 'b_42160c;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                        if c.g[V0][0] == 0u64 {
                            c.sb(c.g[S0][0] as u32, 0u64);
                            break 'b_4216d0;
                        } else {
                            break 'b_42160c;
                        }
                    }
                }
                'b_421624: {
                    c.cycles += 2;
                    let t = c.g[A1][0] != c.g[A2][0];
                    c.g[V0][0] = 0x2e;
                    if t {
                        break 'b_421624;
                    } else {
                        c.cycles += 4;
                        c.g[V0][0] = 0x30;
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = 0x2e;
                        break 'b_421624;
                    }
                }
                'b_421668: {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if t {
                        break 'b_421668;
                    } else {
                        c.cycles += 2;
                        let t = (c.g[S1][0] as i64) <= 0;
                        c.g[V0][0] = c.g[V1][0];
                        if t {
                            break 'b_421668;
                        } else {
                            c.cycles += 3;
                            c.g[V1][0] = 0x30;
                            c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                            'l_421648: loop {
                                'b_421664: {
                                    c.cycles += 4;
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    let t = (c.g[V0][0] as i64) >= 0;
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    if t {
                                        break 'b_421664;
                                    } else {
                                        c.cycles += 3;
                                        if (c.g[S1][0] as i64) > 0 {
                                            c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                            if event_due(c) {
                                                deliver_event_here(c, 0x0042_1648);
                                            }
                                            continue 'l_421648;
                                        } else {
                                            break 'b_421664;
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                                break 'b_421668;
                            }
                        }
                    }
                }
                'b_4216a0: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                    if t {
                        break 'b_4216a0;
                    } else {
                        c.cycles += 2;
                        if (c.g[S1][0] as i64) <= 0 {
                            c.sb(c.g[S0][0] as u32, 0u64);
                            break 'b_4216d0;
                        } else {
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                            'l_421680: loop {
                                c.cycles += 6;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                let t = c.g[V0][0] == 0u64;
                                c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                if t {
                                    break 'b_4216a0;
                                } else {
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) > 0 {
                                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0042_1680);
                                        }
                                        continue 'l_421680;
                                    } else {
                                        break 'b_4216a0;
                                    }
                                }
                            }
                        }
                    }
                }
                c.cycles += 2;
                if (c.g[S1][0] as i64) <= 0 {
                    c.sb(c.g[S0][0] as u32, 0u64);
                    break 'b_4216d0;
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = 0x30;
                    'l_4216b0: loop {
                        c.cycles += 7;
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                        let t = (c.g[S1][0] as i64) > 0;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x0042_16b0);
                            }
                            continue 'l_4216b0;
                        } else {
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, 0u64);
                            break 'b_4216d0;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
            break 'b_4216d4;
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = t;
        Ok(())
    });
}

/// `char *print_e(double v, ...)` (0x4216e8): format `v` in
/// scientific (`%e`-style) notation through `_dtoa_r`, copying the
/// digits into the caller buffer.
pub fn print_e(c: &mut Cpu) {
    guest(c, |c| {
        let epi = |c: &mut Cpu| {
            c.cycles += 7;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
            c.pc = t;
        };
        {
            {
                c.cycles += 25;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                c.g[T0][0] = sx((c.g[T0][0] as u32) << 24);
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T2][0] = c.g[SP][0] | 0x8;
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S0][0] = c.g[A1][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S4][0] = c.g[A3][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[A1][0] = c.g[A2][0];
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S2][0] = sx(((c.g[T0][0] as u32) as i32 >> 24) as u32);
                c.g[S3][0] = c.g[T1][0];
                c.g[S1][0] = c.g[S4][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                c.g[A2][0] = 0x2;
                c.g[A3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                c.g[T0][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x00421738);
                c.g[T1][0] = c.g[SP][0] | 0x4;
                callee::DTOA_R.call(c, 0x0042_1738)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                c.g[V0][0] = 0x270f;
                if c.g[V1][0] != c.g[V0][0] {
                    c.g[V0][0] = c.lbu(c.g[A1][0] as u32);
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00421754);
                    c.g[A0][0] = c.g[S0][0];
                    callee::STRCPY.call(c, 0x0042_1754)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    epi(c);
                    return Ok(());
                }
            }
            {
                {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    let t = c.g[S3][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    // The += 2 runs only on the S3 == 0 path; post-774
                    // runs unless this is the S1 == 0 re-check with
                    // digits remaining (which skips to next sibling).
                    if !t {
                        c.cycles += 2;
                    }
                    if t || c.g[S1][0] != 0u64 {
                        c.cycles += 4;
                        c.g[V0][0] = 0x2e;
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                    } else {
                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                    }
                }
            }
            {
                {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                    if t {
                        // NUL byte: the 'g' marker store below, then next.
                        c.cycles += 1;
                        c.g[V0][0] = 0x67;
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = 0x67;
                        if (c.g[S4][0] as i64) > 0 {
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                            loop {
                                c.cycles += 6;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                let t = c.g[V0][0] == 0u64;
                                c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                if t {
                                    break;
                                } else {
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) > 0 {
                                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0042_1798);
                                        }
                                        continue;
                                    } else {
                                        break;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[V0][0] = 0x67;
                        }
                    }
                }
            }
            {
                // Long skips to the next sibling ride this flag; the
                // guarded blocks below run only while it stays clear.
                let mut skip_804 = false;
                {
                    c.cycles += 2;
                    let t = c.g[S2][0] != c.g[V0][0];
                    c.g[V0][0] = 0x47;
                    if !t {
                        c.cycles += 2;
                        c.g[S2][0] = 0x65;
                        skip_804 = true;
                    }
                }
                if !skip_804 {
                    c.cycles += 2;
                    let t = c.g[S2][0] != c.g[V0][0];
                    if !t {
                        c.cycles += 2;
                        c.g[S2][0] = 0x45;
                        skip_804 = true;
                    }
                }
                if !skip_804 {
                    c.cycles += 2;
                    c.g[V0][0] = 0x30;
                    if (c.g[S1][0] as i64) > 0 {
                        c.cycles += 1;
                        loop {
                            c.cycles += 7;
                            c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                            let t = (c.g[S1][0] as i64) > 0;
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0042_17e8);
                                }
                                continue;
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
            {
                {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.sb(c.g[S0][0] as u32, c.g[S2][0]);
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                    if t {
                        c.cycles += 2;
                        c.g[V0][0] = 0x2b;
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = 0x2d;
                        c.g[V1][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                    }
                }
            }
            {
                c.cycles += 4;
                c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                c.g[V0][0] = ((c.g[A0][0] as i64) < 100i64) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                if !t {
                    // Both divide-check arms fall through: keep the divide.
                    c.cycles += 4;
                    c.g[V0][0] = 0x64;
                    c.div(0, 4, 2);
                    c.cycles += 8;
                    c.g[V1][0] = c.lo[0];
                    c.mult(0, 2, 3, 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                }
            }
            {
                // Both arms fall through: keep the setup.
                c.cycles += 3;
                c.g[V1][0] = 0xa;
            }
            c.cycles += 13;
            c.div(0, 4, 3);
            c.g[V0][0] = c.lo[0];
            c.mult(0, 3, 2, 3);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x30));
            c.sb(c.g[S0][0] as u32, c.g[V0][0]);
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
            c.sb((c.g[S0][0] as u32).wrapping_add(0x1), 0u64);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            c.sw(c.g[SP][0] as u32, c.g[A0][0]);
            c.g[V0][0] = c.lbu(c.g[SP][0] as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x30));
            c.sb(c.g[S0][0] as u32, c.g[V0][0]);
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
            epi(c);
            return Ok(());
        }
    });
}

/// `char *fcvtbuf(double v, int ndigits, ...)` (0x4218d8): `fcvt`-style
/// conversion backend. Keeps a per-reent buffer (growing it through
/// `_realloc_r`), formats `v` with `_dtoa_r`, copies the digits and
/// pads with `'0'` to `ndigits`. Returns NULL when out of memory.
pub fn fcvtbuf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S0][0] = c.g[T0][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S2][0] = 0u64;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = c.g[A0][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S4][0] = c.g[A1][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = 0x450000;
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S6][0] = c.g[A2][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S7][0] = c.g[A3][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        // Returns NULL through the shared epilogue.
        let mut failed = false;
        if c.g[S0][0] == 0 {
            // No caller buffer: use (or grow) the reent buffer.
            c.cycles += 5;
            c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x50));
            if (c.g[S4][0] as i64) < (c.g[V0][0] as i64) {
                // Fits: reuse the reent buffer.
                c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
            } else {
                // Grow the reent buffer through `_realloc_r`.
                c.cycles += 7;
                c.g[S1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x0042_1944);
                c.g[A2][0] = c.g[S1][0];
                callee::REALLOC_R.call(c, 0x0042_1944)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V0][0] = 0u64;
                if c.g[S0][0] == 0 {
                    failed = true;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x54), c.g[S0][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x50), c.g[S1][0]);
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
                }
            }
            if !failed {
                c.cycles += 1;
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x54));
            }
        }
        if failed {
            c.g[V0][0] = 0u64;
        } else {
            // Format through `_dtoa_r`: sign check picks fixed (3) vs
            // float (2) mode.
            c.cycles += 7;
            c.g[A1][0] = 0xffc0;
            c.g[A1][0] <<= 46;
            c.g[S1][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x0042_1978);
            c.g[A0][0] = c.g[S3][0];
            callee::CMPDF2.call(c, 0x0042_1978)?;
            c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
            let huge = (c.g[V0][0] as i64) >= 0;
            let mut mode = 3u64;
            if huge {
                c.cycles += 4;
            } else {
                c.cycles += 6;
                c.g[A1][0] = 0xbff0;
                c.g[A1][0] <<= 48;
                c.g[RA][0] = sx(0x0042_1990);
                c.g[A0][0] = c.g[S3][0];
                callee::CMPDF2.call(c, 0x0042_1990)?;
                c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
                if (c.g[V0][0] as i64) <= 0 {
                    c.cycles += 4;
                } else {
                    c.cycles += 5;
                    mode = 2;
                }
            }
            c.g[A1][0] = c.g[S3][0];
            c.g[T0][0] = c.g[S6][0];
            c.g[T1][0] = c.g[S7][0];
            c.cycles += 5;
            c.g[A3][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x0042_19c8);
            c.g[T2][0] = c.g[SP][0];
            c.g[A2][0] = mode;
            callee::DTOA_R.call(c, 0x0042_19c8)?;
            c.g[V1][0] = c.g[V0][0];
            // Copy digits until the end pointer, then pad with `'0'`.
            loop {
                c.cycles += 4;
                c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                if !(c.g[V1][0] < c.g[V0][0]) {
                    break;
                }
                c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                if back_edge_unwinds(c, 0x0042_19d0) {
                    return Ok(());
                }
                c.cycles += 4;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
            }
            // Pad with `'0'` up to `ndigits`.
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S4][0] as i64)) as u64;
            c.g[S2][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S2][0] as u32));
            if c.g[V0][0] == 0 {
                c.cycles += 2;
                c.sb(c.g[S0][0] as u32, 0u64);
                c.g[V0][0] = c.g[S1][0];
            } else {
                c.cycles += 1;
                c.g[V0][0] = 0x30;
                loop {
                    c.cycles += 7;
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if c.g[S2][0] == 0 {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0042_1a00) {
                        return Ok(());
                    }
                }
                c.cycles += 2;
                c.sb(c.g[S0][0] as u32, 0u64);
                c.g[V0][0] = c.g[S1][0];
            }
        }
        c.cycles += 11;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = ra;
        Ok(())
    });
}

/// `char *ecvtbuf(double v, ...)` (0x421a50): `ecvt`-style
/// conversion backend: `_dtoa_r` digits into the caller buffer (or the
/// reent buffer when NULL) with the decimal point and sign out.
pub fn ecvtbuf(c: &mut Cpu) {
    guest(c, |c| {
        // 0x421b6c / 0x421adc / 0x421ad8: size the conversion buffer;
        // a failed reallocation reports below and skips the convert,
        // copy and pad below.
        let mut ok = true;
        c.cycles += 18;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S0][0] = c.g[T0][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S1][0] = 0u64;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = c.g[A1][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S4][0] = 0x450000;
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = c.g[A2][0];
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S6][0] = c.g[A3][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S7][0] = c.g[A0][0];
        let t = c.g[S0][0] != 0u64;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        if !t {
            c.cycles += 5;
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x50));
            c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] == 0u64 {
                c.cycles += 7;
                c.g[S2][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x00421abc);
                c.g[A2][0] = c.g[S2][0];
                callee::REALLOC_R.call(c, 0x0042_1abc)?;
                c.g[S0][0] = c.g[V0][0];
                let t = c.g[S0][0] == 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    ok = false;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x54), c.g[S0][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x50), c.g[S2][0]);
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
                }
            } else {
                c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
            }
            if ok {
                c.cycles += 1;
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x54));
            }
        }
        // 0x421b3c: convert the value, then copy the digits while
        // the destination has room.
        if ok {
            c.cycles += 14;
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
            c.g[A1][0] = c.g[S7][0];
            c.g[T0][0] = c.g[S5][0];
            c.g[T1][0] = c.g[S6][0];
            c.g[A2][0] = 0x2;
            c.g[A3][0] = c.g[S3][0];
            c.g[T2][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x00421b00);
            c.g[S2][0] = c.g[S0][0];
            callee::DTOA_R.call(c, 0x0042_1b00)?;
            c.g[V1][0] = c.lw(c.g[SP][0] as u32);
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = (c.g[A0][0] < c.g[V1][0]) as u64;
            let t = c.g[V1][0] == 0u64;
            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
            if !t {
                c.cycles += 1;
                loop {
                    c.cycles += 8;
                    c.g[V0][0] = c.lbu(c.g[A0][0] as u32);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[V0][0] = (c.g[A0][0] < c.g[V0][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0042_1b18);
                        }
                        continue;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
                    break;
                }
            }
        }
        // 0x421b64: pad the field with spaces.
        if ok {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_sub(c.g[S1][0] as u32));
            if !t {
                c.cycles += 1;
                c.g[V0][0] = 0x30;
                loop {
                    c.cycles += 7;
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    let t = c.g[S1][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0042_1b48);
                        }
                        continue;
                    }
                    break;
                }
            }
        }
        if ok {
            c.cycles += 2;
            c.sb(c.g[S0][0] as u32, 0u64);
            c.g[V0][0] = c.g[S2][0];
        }
        c.cycles += 11;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        Ok(())
    });
}

/// `int quorem(Bigint *b, Bigint *S)` (0x422560): divide `b` by `S`
/// in place, returning the quotient digit. Long-division estimate via
/// `divu`, subtract/add fixup loops, and a final `__mcmp` correction.
pub fn quorem(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.g[T5][0] = c.g[A1][0];
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S4][0] = c.g[A0][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[S0][0] = c.lw((c.g[T5][0] as u32).wrapping_add(0x10));
        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
        c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
        let narrow = c.g[V0][0] != 0u64;
        c.g[V0][0] = 0u64;
        if narrow {
            // `b` narrower than `S`: quotient digit 0.
        } else {
            // Quotient estimate `S5 = n/d`.
            c.cycles += 14;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
            c.g[T3][0] = sx((c.g[T5][0] as u32).wrapping_add(0x14));
            c.g[V1][0] = sx((c.g[S0][0] as u32) << 2);
            c.g[T2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x14));
            c.g[S3][0] = sx((c.g[T3][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[T0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = c.lw(c.g[S3][0] as u32);
            c.g[S6][0] = c.g[T3][0];
            c.g[V1][0] = c.lw(c.g[T0][0] as u32);
            c.g[S1][0] = c.g[T2][0];
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
            c.divu(0, 3, 2);
            // (The `V0 == 0` arm rejoins at `0x25d8` either way.)
            c.cycles += 4;
            c.g[S5][0] = c.lo[0];
            c.g[S2][0] = c.g[S5][0];
            c.g[T4][0] = 0u64;
            if c.g[S2][0] == 0 {
                // Zero estimate: skip the subtract loop.
                c.cycles += 1;
                c.g[A1][0] = c.g[T5][0];
            } else {
                // Subtract `S2 * S` from `b`, limb by limb.
                c.cycles += 2;
                c.g[V1][0] = 0u64;
                loop {
                    c.cycles += 26;
                    c.g[A0][0] = c.lw(c.g[T3][0] as u32);
                    c.g[A2][0] = c.lw(c.g[T2][0] as u32);
                    c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[A0][0] & 0xffff;
                    c.g[A3][0] = (c.g[S3][0] < c.g[T3][0]) as u64;
                    c.mult(0, 5, 2, 18);
                    c.g[A0][0] = sx((c.g[A0][0] as u32) >> 16);
                    c.mult(0, 4, 4, 18);
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A1][0] = c.g[V0][0] & 0xffff;
                    c.g[V1][0] = c.g[A2][0] & 0xffff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 16);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A1][0] as u32));
                    c.g[T1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T4][0] as u32));
                    c.g[A2][0] = sx((c.g[A2][0] as u32) >> 16);
                    c.g[V0][0] = c.g[T1][0] & 0xffff;
                    c.g[T4][0] = sx(((c.g[V1][0] as u32) as i32 >> 16) as u32);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[T4][0] as u32));
                    c.sh(c.g[T2][0] as u32, c.g[V1][0]);
                    c.sh((c.g[T2][0] as u32).wrapping_add(0x2), c.g[A1][0]);
                    c.g[V1][0] = sx((c.g[T1][0] as u32) >> 16);
                    c.g[T4][0] = sx(((c.g[A1][0] as u32) as i32 >> 16) as u32);
                    c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x4));
                    if c.g[A3][0] != 0 {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0042_25f0) {
                        return Ok(());
                    }
                }
                // Trim leading zero limbs off `b`.
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[T0][0] as u32);
                c.g[A1][0] = c.g[T5][0];
                if c.g[V0][0] == 0 {
                    c.cycles += 2;
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x4));
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S1][0] < c.g[T0][0]) as u64;
                    if c.g[V0][0] != 0 {
                        // Zero-skip loop back through `0x2670`.
                        loop {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw(c.g[T0][0] as u32);
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x4));
                            if c.g[V0][0] != 0 {
                                // Nonzero limb: store the trimmed width,
                                // same as the tail trim and generated 0x268c.
                                c.cycles += 1;
                                c.sw((c.g[S4][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                                break;
                            }
                            if back_edge_unwinds(c, 0x0042_2670) {
                                return Ok(());
                            }
                            c.cycles += 1;
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                            c.cycles += 3;
                            c.g[V0][0] = (c.g[S1][0] < c.g[T0][0]) as u64;
                            if c.g[V0][0] == 0 {
                                c.sw((c.g[S4][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                                break;
                            }
                        }
                    } else {
                        c.sw((c.g[S4][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                    }
                    c.cycles += 1;
                    c.g[A1][0] = c.g[T5][0];
                }
            }
            // Correction: compare, then add back while negative.
            c.cycles += 4;
            c.g[RA][0] = sx(0x0042_269c);
            c.g[A0][0] = c.g[S4][0];
            callee::MCMP.call(c, 0x0042_269c)?;
            c.g[T3][0] = c.g[S6][0];
            if (c.g[V0][0] as i64) < 0 {
                // Over-subtracted: quotient digit stands, return it.
                c.cycles += 1;
                c.g[V0][0] = c.g[S2][0];
            } else {
                // Add `S` back until `b` is nonnegative.
                c.cycles += 5;
                c.g[S2][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                c.g[T4][0] = 0u64;
                c.g[V1][0] = 0u64;
                c.g[T2][0] = c.g[S1][0];
                c.g[A3][0] = sx((c.g[S0][0] as u32) << 2);
                loop {
                    c.cycles += 24;
                    c.g[A0][0] = c.lw(c.g[T3][0] as u32);
                    c.g[A1][0] = c.lw(c.g[T2][0] as u32);
                    c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[A0][0] & 0xffff;
                    c.g[A2][0] = sx((c.g[A0][0] as u32) >> 16);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.g[V0][0] & 0xffff;
                    c.g[V1][0] = c.g[A1][0] & 0xffff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 16);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                    c.g[T1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T4][0] as u32));
                    c.g[V0][0] = c.g[T1][0] & 0xffff;
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 16);
                    c.g[T4][0] = sx(((c.g[V1][0] as u32) as i32 >> 16) as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[T4][0] as u32));
                    c.sh(c.g[T2][0] as u32, c.g[V1][0]);
                    c.sh((c.g[T2][0] as u32).wrapping_add(0x2), c.g[A1][0]);
                    c.g[V1][0] = sx((c.g[T1][0] as u32) >> 16);
                    c.g[T4][0] = sx(((c.g[A1][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = (c.g[S3][0] < c.g[T3][0]) as u64;
                    c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x4));
                    if c.g[V0][0] != 0 {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0042_26b8) {
                        return Ok(());
                    }
                }
                // Trim a zero tail the same way as the head.
                c.cycles += 4;
                c.g[T0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                c.g[V0][0] = c.lw(c.g[T0][0] as u32);
                let tail_nonzero = c.g[V0][0] != 0u64;
                c.g[V0][0] = c.g[S2][0];
                if !tail_nonzero {
                    c.cycles += 2;
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x4));
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S1][0] < c.g[T0][0]) as u64;
                    if c.g[V0][0] == 0 {
                        c.sw((c.g[S4][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                    } else {
                        loop {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw(c.g[T0][0] as u32);
                            if c.g[V0][0] != 0 {
                                c.cycles += 1;
                                c.sw((c.g[S4][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                                break;
                            }
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x4));
                            if back_edge_unwinds(c, 0x0042_2730) {
                                return Ok(());
                            }
                            c.cycles += 1;
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                            c.cycles += 3;
                            c.g[V0][0] = (c.g[S1][0] < c.g[T0][0]) as u64;
                            if c.g[V0][0] == 0 {
                                c.sw((c.g[S4][0] as u32).wrapping_add(0x10), c.g[S0][0]);
                                break;
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.g[S2][0];
                }
            }
        }
        c.cycles += 10;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = ra;
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// _sbrk

/// Game heap base (`u32` at `0x450000 + 0x516c`): the break `sbrk` grows.
/// Bit `0x10000` of cop0 Status is the break lock `sbrk` spins on.
pub(crate) const SBRK_HEAP: u32 = 0x0045_0000;

// ---------------------------------------------------------------------------
// _write

/// Tty-init flag (`u32` at `0x450000 + 0x5168`): set once the tty channel
/// is open, so later `_write`/`_read` calls go straight to it.
pub(crate) const TTY_FLAG: u32 = SBRK_HEAP;

pub(crate) const TTY_FLAG_OFF: u32 = 0x5168;

/// `int _write(int fd, const void *buf, int n)` (0x424368): only fds 1-2
/// reach the tty (anything else is `-1`); the first of them opens the
/// channel and retries, a failed open is `-1`.
pub fn write(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
        frame_sd(c, frame, 0x20, c.g[S2][0]);
        c.g[A0][0] = (c.g[A0][0] < 2) as u64;
        frame_sd(c, frame, 0x10, c.g[S1][0]);
        c.g[S2][0] = c.g[A2][0];
        frame.save_ra(c, 0x30);
        c.g[S1][0] = c.g[A1][0];
        frame_sd(c, frame, 0, c.g[S0][0]);
        if c.g[A0][0] != 0 {
            c.cycles += 4;
            c.g[S0][0] = TTY_FLAG as u64;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF));
            c.g[A0][0] = c.g[S1][0];
            let mut write_it = c.g[V0][0] != 0;
            if !write_it {
                c.cycles += 4;
                callee::TTY_INIT.call(c, 0x0042_43a8)?;
                write_it = c.g[V0][0] != 0;
                c.g[V0][0] = 1;
                if write_it {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF), c.g[V0][0]);
                    c.g[A0][0] = c.g[S1][0];
                }
            }
            if write_it {
                c.cycles += 4;
                c.g[A1][0] = c.g[S2][0];
                callee::TTY_WRITE.call(c, 0x0042_43c0)?;
                frame.restore_ra(c, 0x30);
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0xffff_ffff_ffff_ffff;
                frame.restore_ra(c, 0x30);
            }
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0xffff_ffff_ffff_ffff;
            frame.restore_ra(c, 0x30);
        }
        c.cycles += 5;
        c.g[S2][0] = frame_ld(c, frame, 0x20);
        c.g[S1][0] = frame_ld(c, frame, 0x10);
        c.g[S0][0] = frame_ld(c, frame, 0);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// _read

/// `int _read(int fd, void *buf, int n)` (0x4243e8): only fd 0 reads the
/// tty (anything else is `-1`); the first read opens the channel and
/// retries, a failed open is `-1`.
pub fn read(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x40);
        frame_sd(c, frame, 0x20, c.g[S2][0]);
        frame_sd(c, frame, 0x10, c.g[S1][0]);
        c.g[S2][0] = c.g[A2][0];
        frame.save_ra(c, 0x30);
        c.g[S1][0] = c.g[A1][0];
        let is_zero = c.g[A0][0] == 0;
        frame_sd(c, frame, 0, c.g[S0][0]);
        if !is_zero {
            c.cycles += 2;
            c.g[V0][0] = 0xffff_ffff_ffff_ffff;
            frame.restore_ra(c, 0x30);
        } else {
            c.cycles += 4;
            c.g[S0][0] = TTY_FLAG as u64;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF));
            c.g[A0][0] = c.g[S1][0];
            let mut read_it = c.g[V0][0] != 0;
            if !read_it {
                c.cycles += 4;
                callee::TTY_INIT.call(c, 0x0042_4420)?;
                read_it = c.g[V0][0] != 0;
                c.g[V0][0] = 1;
                if read_it {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF), c.g[V0][0]);
                    c.g[A0][0] = c.g[S1][0];
                }
            }
            if read_it {
                c.cycles += 4;
                c.g[A1][0] = c.g[S2][0];
                callee::TTY_READ.call(c, 0x0042_4438)?;
                frame.restore_ra(c, 0x30);
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0xffff_ffff_ffff_ffff;
                frame.restore_ra(c, 0x30);
            }
        }
        c.cycles += 5;
        c.g[S2][0] = frame_ld(c, frame, 0x20);
        c.g[S1][0] = frame_ld(c, frame, 0x10);
        c.g[S0][0] = frame_ld(c, frame, 0);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// _open

/// `int _open(const char *path, int flags, int mode)` (0x424460): the
/// newlib glue has no filesystem of its own, so it reports the errno the
/// re-entrant struct carries and returns `-1`.
pub fn open(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        callee::GETREENT.call(c, 0x0042_4470)?;
        c.g[V1][0] = 0x5;
        frame.restore_ra(c, 0);
        c.sw(c.g[V0][0] as u32, c.g[V1][0]);
        c.g[V0][0] = 0xffff_ffff_ffff_ffff;
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// _close

/// `int _close(int fd)` (0x424488): always `-1` (no fds to close).
pub fn close(c: &mut Cpu) {
    c.cycles += 2;
    let t = c.g[RA][0] as u32;
    c.g[V0][0] = 0xffff_ffff_ffff_ffff;
    c.pc = t;
}

// ---------------------------------------------------------------------------
// _lseek

/// `off_t _lseek(int fd, off_t off, int whence)` (0x424498): always `-1`
/// (nothing seekable).
pub fn lseek(c: &mut Cpu) {
    c.cycles += 2;
    let t = c.g[RA][0] as u32;
    c.g[V0][0] = 0xffff_ffff_ffff_ffff;
    c.pc = t;
}

pub(crate) mod vfprintf_r_arm {

    /// `' '`
    pub(crate) const SPACE: u32 = 0x0041_b8d4;

    /// `'#'`
    pub(crate) const ALT: u32 = 0x0041_b8ec;

    /// `'\''`
    pub(crate) const GROUP: u32 = 0x0041_b8f4;

    /// `'*'`
    pub(crate) const STAR: u32 = 0x0041_b8fc;

    /// `'-'`
    pub(crate) const MINUS: u32 = 0x0041_b914;

    /// `'+'`
    pub(crate) const PLUS: u32 = 0x0041_b91c;

    /// `'.'`
    pub(crate) const DOT: u32 = 0x0041_b928;

    /// `'0'`
    pub(crate) const ZERO: u32 = 0x0041_b99c;

    /// `'1'..='9'`
    pub(crate) const DIGIT: u32 = 0x0041_b9a4;

    /// `'L'`
    pub(crate) const LONG_DOUBLE: u32 = 0x0041_b9d8;

    /// `'h'`
    pub(crate) const SHORT: u32 = 0x0041_b9e0;

    /// `'l'`
    pub(crate) const LONG: u32 = 0x0041_b9e8;

    /// `'q'`
    pub(crate) const QUAD: u32 = 0x0041_b9fc;

    /// `'c'`
    pub(crate) const CHAR: u32 = 0x0041_ba04;

    /// `'D'`
    pub(crate) const LONG_DECIMAL: u32 = 0x0041_ba30;

    /// `'d'`, `'i'`
    pub(crate) const DECIMAL: u32 = 0x0041_ba34;

    /// `'e'`, `'E'`, `'f'`, `'g'`, `'G'`
    pub(crate) const FLOAT: u32 = 0x0041_ba84;

    /// `'n'`
    pub(crate) const COUNT: u32 = 0x0041_bbb0;

    /// `'O'`
    pub(crate) const LONG_OCTAL: u32 = 0x0041_bc18;

    /// `'o'`
    pub(crate) const OCTAL: u32 = 0x0041_bc1c;

    /// `'p'`
    pub(crate) const POINTER: u32 = 0x0041_bc5c;

    /// `'s'`
    pub(crate) const STRING: u32 = 0x0041_bc80;

    /// `'U'`
    pub(crate) const LONG_UNSIGNED: u32 = 0x0041_bce4;

    /// `'u'`
    pub(crate) const UNSIGNED: u32 = 0x0041_bce8;

    /// `'X'`
    pub(crate) const HEX_UPPER: u32 = 0x0041_bd28;

    /// `'x'`
    pub(crate) const HEX_LOWER: u32 = 0x0041_bd34;

    /// Every other character, `'%'` and NUL included.
    pub(crate) const OTHER: u32 = 0x0041_bf28;
}

// ---------------------------------------------------------------------------
// `_dtoa_r`: layout. Variable names are newlib `dtoa.c`'s, matched to the
// generated body by what each slot holds.

/// Entry and end of the original (for the out-of-range `pc` hook).
pub(crate) const DTOA_R_ENTRY: u32 = 0x0042_2780;

pub(crate) const DTOA_R_END: u32 = 0x0042_3964;

// Loop heads with an event check on their back edge: the trampoline re-enters
// the function there after an unwind.

/// `for (j = 4; 20 + j <= i; j <<= 1) result_k++`.
pub(crate) const DTOA_R_HEAD_RESULT_K: u32 = 0x0042_2c40;

/// Quick path, `k > 0`: `ds *= bigtens[i]` per set bit of `k >> 4`.
pub(crate) const DTOA_R_HEAD_QUICK_DIVISOR: u32 = 0x0042_2ce8;

/// Quick path, `k < 0`: `d *= bigtens[i]` per set bit of `-k >> 4`.
pub(crate) const DTOA_R_HEAD_QUICK_SCALE: u32 = 0x0042_2d60;

/// Quick path, shortest digits (Steele & White): `eps *= 10; d *= 10`.
pub(crate) const DTOA_R_HEAD_QUICK_SHORTEST: u32 = 0x0042_2ed0;

/// Quick path, `ilim` digits.
pub(crate) const DTOA_R_HEAD_QUICK_FIXED: u32 = 0x0042_2fa0;

/// Quick path, `while (*--s == '0')`.
pub(crate) const DTOA_R_HEAD_QUICK_TRIM: u32 = 0x0042_3028;

/// Small integer: one digit per `d / ds`.
pub(crate) const DTOA_R_HEAD_SMALL_INT: u32 = 0x0042_30f4;

/// `bump_up: while (*--s == '9')`.
pub(crate) const DTOA_R_HEAD_BUMP_UP: u32 = 0x0042_3188;

/// Bignum shortest digits (`leftright`): `b`, `mlo`, `mhi` times 10.
pub(crate) const DTOA_R_HEAD_SHORTEST: u32 = 0x0042_3608;

/// Bignum `ilim` digits: `b` times 10.
pub(crate) const DTOA_R_HEAD_FIXED: u32 = 0x0042_37c8;

/// `roundoff: while (*--s == '9')`.
pub(crate) const DTOA_R_HEAD_ROUND_OFF: u32 = 0x0042_3860;

/// `while (*--s == '0')` after the last bignum digit.
pub(crate) const DTOA_R_HEAD_TRIM_ZEROS: u32 = 0x0042_38ac;

/// The jump table's targets for `switch (mode)` (modes 0..5, the table at
/// `DTOA_R_MODE_TABLE`).
pub(crate) const DTOA_R_CASE_SHORTEST: u32 = 0x0042_2bc4;

/// Mode 2: `leftright = 0`, then mode 4.
pub(crate) const DTOA_R_CASE_DIGITS: u32 = 0x0042_2bdc;

/// Mode 4: `ndigits` significant digits.
pub(crate) const DTOA_R_CASE_DIGITS_LR: u32 = 0x0042_2be0;

/// Mode 3: `leftright = 0`, then mode 5.
pub(crate) const DTOA_R_CASE_DECIMALS: u32 = 0x0042_2c00;

/// Mode 5: `ndigits` digits after the decimal point.
pub(crate) const DTOA_R_CASE_DECIMALS_LR: u32 = 0x0042_2c04;

/// Stack frame and the callee-saved slots.
pub(crate) const DTOA_R_FRAME: u32 = 0x100;

pub(crate) const DTOA_R_SAVE_RA: u32 = 0x60;

pub(crate) const DTOA_R_SAVE_FP: u32 = 0x70;

pub(crate) const DTOA_R_SAVE_S7: u32 = 0x80;

pub(crate) const DTOA_R_SAVE_S6: u32 = 0x90;

pub(crate) const DTOA_R_SAVE_S5: u32 = 0xa0;

pub(crate) const DTOA_R_SAVE_S4: u32 = 0xb0;

pub(crate) const DTOA_R_SAVE_S3: u32 = 0xc0;

pub(crate) const DTOA_R_SAVE_S2: u32 = 0xd0;

pub(crate) const DTOA_R_SAVE_S1: u32 = 0xe0;

pub(crate) const DTOA_R_SAVE_S0: u32 = 0xf0;

// Locals in the frame (dtoa.c names).

/// `be` (written by `d2b`).
pub(crate) const DTOA_R_SLOT_BE: u32 = 0x0;

/// `bbits` (written by `d2b`).
pub(crate) const DTOA_R_SLOT_BBITS: u32 = 0x4;

/// The arguments `mode`, `ndigits`, `decpt`, `rve`.
pub(crate) const DTOA_R_SLOT_MODE: u32 = 0x8;

pub(crate) const DTOA_R_SLOT_NDIGITS: u32 = 0xc;

pub(crate) const DTOA_R_SLOT_DECPT: u32 = 0x10;

pub(crate) const DTOA_R_SLOT_RVE: u32 = 0x14;

/// Powers of 2 and 5 in `b`.
pub(crate) const DTOA_R_SLOT_B2: u32 = 0x18;

pub(crate) const DTOA_R_SLOT_B5: u32 = 0x1c;

/// `ilim`, `ilim0` (the quick path's copy), `ilim1`, `k0`.
pub(crate) const DTOA_R_SLOT_ILIM: u32 = 0x20;

pub(crate) const DTOA_R_SLOT_ILIM0: u32 = 0x24;

pub(crate) const DTOA_R_SLOT_ILIM1: u32 = 0x28;

pub(crate) const DTOA_R_SLOT_K0: u32 = 0x2c;

pub(crate) const DTOA_R_SLOT_K_CHECK: u32 = 0x30;

pub(crate) const DTOA_R_SLOT_LEFTRIGHT: u32 = 0x34;

/// Powers of 2 and 5 in `S`.
pub(crate) const DTOA_R_SLOT_S2: u32 = 0x38;

pub(crate) const DTOA_R_SLOT_S5: u32 = 0x3c;

/// `spec_case` (left unwritten for modes 2..5, as in dtoa.c).
pub(crate) const DTOA_R_SLOT_SPEC_CASE: u32 = 0x40;

pub(crate) const DTOA_R_SLOT_DENORM: u32 = 0x44;

/// The Bigints `b`, `mlo`, `mhi`, `S`.
pub(crate) const DTOA_R_SLOT_B: u32 = 0x48;

pub(crate) const DTOA_R_SLOT_MLO: u32 = 0x4c;

pub(crate) const DTOA_R_SLOT_MHI: u32 = 0x50;

pub(crate) const DTOA_R_SLOT_BIG_S: u32 = 0x54;

/// `s0`: the result string (the reent's `_result` Bigint).
pub(crate) const DTOA_R_SLOT_DIGITS: u32 = 0x58;

/// `struct _reent` fields: `_result`, `_result_k`.
pub(crate) const DTOA_R_REENT_RESULT: u32 = 0x40;

pub(crate) const DTOA_R_REENT_RESULT_K: u32 = 0x44;

/// `Bigint` fields: `k`, `maxwds`, `sign`, `wds`, `x[]` (`next` at 0).
pub(crate) const DTOA_R_BIGINT_K: u32 = 0x4;

pub(crate) const DTOA_R_BIGINT_MAXWDS: u32 = 0x8;

pub(crate) const DTOA_R_BIGINT_SIGN: u32 = 0xc;

pub(crate) const DTOA_R_BIGINT_WDS: u32 = 0x10;

pub(crate) const DTOA_R_BIGINT_X: u32 = 0x14;

/// `Bcopy` copies `sign` and `wds` with the words.
pub(crate) const DTOA_R_BIGINT_COPY_HEADER: u32 = 0x8;

/// The `lui` the original materialises before each table address.
pub(crate) const DTOA_R_DATA_PAGE: u64 = 0x004a_0000;

/// `tens[0..=22]`, `bigtens[0..5]` (1e16 .. 1e256) and its last entry.
pub(crate) const DTOA_R_TENS: u32 = 0x0049_a8f8;

pub(crate) const DTOA_R_BIGTENS: u32 = 0x0049_a9c0;

pub(crate) const DTOA_R_BIGTEN_LAST: u32 = 0x0049_a9e0;

/// `switch (mode)` jump table (six words).
pub(crate) const DTOA_R_MODE_TABLE: u32 = 0x0049_aac0;

/// `"Infinity"`, `"NaN"`, `"0"`.
pub(crate) const DTOA_R_STR_INFINITY: u32 = 0x0049_aaa0;

pub(crate) const DTOA_R_STR_NAN: u32 = 0x0049_aab0;

pub(crate) const DTOA_R_STR_ZERO: u32 = 0x0049_aab8;

/// `*rve = s[3] ? s + 8 : s + 3` for the two special strings.
pub(crate) const DTOA_R_NAN_LEN: u32 = 3;

pub(crate) const DTOA_R_INFINITY_LEN: u32 = 8;

/// `*decpt` for Infinity and NaN.
pub(crate) const DTOA_R_SPECIAL_DECPT: u64 = 9999;

// IEEE double fields (high word unless noted).
pub(crate) const DTOA_R_LOW_WORD: u64 = 0xffff_ffff;

pub(crate) const DTOA_R_SIGN_CLEAR: u64 = 0x7fff_ffff;

pub(crate) const DTOA_R_EXP_MASK: u64 = 0x7ff0_0000;

pub(crate) const DTOA_R_EXP_SHIFT: u32 = 20;

pub(crate) const DTOA_R_EXP_FIELD: u64 = 0x7ff;

/// `Frac_mask1` and `Exp_11` (1.0's high word).
pub(crate) const DTOA_R_FRAC_MASK1: u64 = 0x000f_ffff;

pub(crate) const DTOA_R_EXP_11: u64 = 0x3ff0_0000;

/// The 52 fraction bits of the whole double.
pub(crate) const DTOA_R_MANTISSA: u64 = 0x000f_ffff_ffff_ffff;

/// `Bias`, `Bias + P - 1`, `Bias + P - 2` and that minus 32.
pub(crate) const DTOA_R_BIAS: u64 = 0x3ff;

pub(crate) const DTOA_R_BIAS_P: u32 = 0x433;

pub(crate) const DTOA_R_DENORM_BIAS: u32 = 0x432;

pub(crate) const DTOA_R_DENORM_HI_SHIFT: u32 = 0x412;

/// A denormal's `x` fits one word below 33 bits.
pub(crate) const DTOA_R_WORD_BITS_PLUS1: u64 = 33;

/// `-31 * Exp_msk1` and `-(P - 1) * Exp_msk1` on the high word.
pub(crate) const DTOA_R_DENORM_EXP_ADJUST: u64 = 0xffff_ffff_fe10_0000;

pub(crate) const DTOA_R_EPS_EXP_ADJUST: u64 = 0xffff_ffff_fcc0_0000;

/// `1 + P` (the `i` of a normal number in mode 0/1).
pub(crate) const DTOA_R_ONE_PLUS_P: u64 = 54;

/// `Log2P`.
pub(crate) const DTOA_R_LOG2P: u32 = 1;

/// `Ten_pmax + 1`, `Quick_max + 1`, `Int_max + 1` (exclusive bounds).
pub(crate) const DTOA_R_TEN_PMAX_END: u64 = 23;

pub(crate) const DTOA_R_QUICK_MAX_END: u64 = 15;

pub(crate) const DTOA_R_INT_MAX_END: u64 = 15;

/// `Bletch` (`k >> 4` bit for the 1e256 pre-division).
pub(crate) const DTOA_R_BLETCH: u64 = 0x10;

/// `mode < 0 || mode > 9` becomes 0; `mode > 5` drops 4 and the quick path.
pub(crate) const DTOA_R_MODES: u64 = 10;

pub(crate) const DTOA_R_QUICK_MODES: u64 = 6;

pub(crate) const DTOA_R_MODE_FOLD: u64 = 4;

/// The `switch (mode)` cases.
pub(crate) const DTOA_R_SWITCH_CASES: u64 = 6;

/// `i = 18` for modes 0 and 1.
pub(crate) const DTOA_R_SHORTEST_I: u64 = 18;

/// `sizeof(Bigint) - sizeof(ULong)` and `sizeof(ULong)`.
pub(crate) const DTOA_R_BIGINT_HEADER: u32 = 0x14;

pub(crate) const DTOA_R_ULONG_SIZE: u64 = 4;

pub(crate) const DTOA_R_DOUBLE_SIZE: u32 = 8;

/// `ieps` start values: 2 (conservative), 3 after the 1e256 division.
pub(crate) const DTOA_R_IEPS: u64 = 2;

/// A quotient needs 4 leading zero bits in the top word of `S`.
pub(crate) const DTOA_R_WORD_BITS: u64 = 32;

pub(crate) const DTOA_R_WORD_BIT_MASK: u64 = 0x1f;

pub(crate) const DTOA_R_LEAD_ZEROS: u64 = 4;

/// `mode < 2`, `mode > 2`.
pub(crate) const DTOA_R_MODE_BIG: u64 = 2;

pub(crate) const DTOA_R_MODE_FCVT: u64 = 3;

/// Digits.
pub(crate) const DTOA_R_CHAR_0: u64 = 0x30;

pub(crate) const DTOA_R_CHAR_1: u64 = 0x31;

pub(crate) const DTOA_R_CHAR_9: u64 = 0x39;

// Doubles the original builds in registers.
pub(crate) const DTOA_R_HALF: u64 = 0x3fe0_0000_0000_0000;

pub(crate) const DTOA_R_ONE: u64 = 0x3ff0_0000_0000_0000;

pub(crate) const DTOA_R_ONE_AND_HALF: u64 = 0x3ff8_0000_0000_0000;

pub(crate) const DTOA_R_FIVE: u64 = 0x4014_0000_0000_0000;

pub(crate) const DTOA_R_SEVEN: u64 = 0x401c_0000_0000_0000;

pub(crate) const DTOA_R_TEN: u64 = 0x4024_0000_0000_0000;

/// `log10(x) ~ (x - 1.5) * 0.289529654602168 + 0.1760912590558` near 1.5,
/// plus `i * log10(2)` (0.301029995663981).
pub(crate) const DTOA_R_LOG10_SLOPE: u64 = 0x3fd2_87a7_636f_4361;

pub(crate) const DTOA_R_LOG10_AT_1_5: u64 = 0x3fc6_8a28_8b60_c8b3;

pub(crate) const DTOA_R_LOG10_OF_2: u64 = 0x3fd3_4413_509f_79fb;

/// Where the function goes next: the joins of the original's control flow
/// (dtoa.c's labels) and the loop heads it can be re-entered at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DtoaRStep {
    /// `result_k` loop (head).
    ResultKLoop,
    /// `Balloc` the result string, then the quick path or not.
    AllocResult,
    /// Quick path loops (heads).
    QuickDivisorLoop,
    QuickScaleLoop,
    /// Quick path: the `k_check` fix-up and `eps`.
    QuickEps,
    /// Quick path digit loops (heads); `scale` enters at the head.
    QuickShortest {
        scale: bool,
    },
    QuickFixed,
    QuickTrimZeros,
    /// "Do we have a small integer?"
    SmallInt,
    SmallIntLoop,
    /// `bump_up`, with `v1 = '9'`.
    BumpUp,
    BumpUpLoop,
    /// The Bignum set-up.
    Bignum,
    /// `no_digits`, `one_digit` (with `v0 = '1'`, `v1 = s0`).
    NoDigits,
    OneDigit,
    /// The Bignum digit loops; `scale` enters at the head.
    Digits,
    ShortestLoop {
        scale: bool,
    },
    FixedLoop {
        scale: bool,
    },
    /// "Round off last digit" (with `a1 = b`).
    RoundLast,
    /// `roundoff` and its loop (head).
    RoundOff,
    RoundOffLoop,
    /// `while (*--s == '0')` (head).
    TrimZeros,
    /// `s++`, then `ret`.
    RetAfterDigit,
    /// `ret` (free `S`, `mlo`, `mhi`) and `ret1` (free `b`, finish).
    Ret,
    Ret1 {
        b_loaded: bool,
    },
    /// Returned to the caller.
    Done,
}

/// A step's outcome: the next step, or unwind now.
pub(crate) type DtoaRFlow = Result<DtoaRStep, Unwound>;

/// What follows a digit of the Bignum shortest-digits loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DtoaRDigit {
    /// Stored the final digit (then `s++; goto ret`).
    Stored,
    /// `round_9_up` (sets `v1 = '9'` first).
    RoundNine,
    /// `round_9_up` with `v1 = '9'` already set.
    RoundNineLoaded,
    /// Store the digit and go on (or round off after `ilim` digits).
    Next,
}

/// `char *_dtoa_r(struct _reent *ptr, double d, int mode, int ndigits,
/// int *decpt, int *sign, char **rve)` (0x422780, newlib): converts `d` to
/// a string of decimal digits in the reent's `_result` Bigint (freeing the
/// previous one) and returns it, `*decpt` the decimal point position
/// (9999 for Infinity/NaN), `*sign` the sign and `*rve` the end. Modes 0/1
/// give the shortest digits that read back as `d`, 2/4 `ndigits`
/// significant digits and 3/5 `ndigits` after the point (6..9 as 2..5
/// without the floating-point shortcut). Tries double arithmetic first,
/// then exact Bignum arithmetic (the mprec helpers), with correct
/// rounding. Resumable at its twelve loop heads (event checks).
pub fn dtoa_r(c: &mut Cpu) {
    use DtoaRStep::*;
    guest(c, |c| {
        let mut step = match c.pc {
            DTOA_R_ENTRY => dtoa_r_begin(c)?,
            pc => match dtoa_r_resume_step(pc) {
                Some(step) => step,
                None => {
                    c.jump_out(pc, DTOA_R_ENTRY, DTOA_R_END);
                    return Ok(());
                }
            },
        };
        loop {
            step = match step {
                ResultKLoop => dtoa_r_result_k_loop(c)?,
                AllocResult => dtoa_r_alloc_result(c)?,
                QuickDivisorLoop => dtoa_r_quick_divisor_loop(c)?,
                QuickScaleLoop => dtoa_r_quick_scale_loop(c)?,
                QuickEps => dtoa_r_quick_eps(c)?,
                QuickShortest { scale } => dtoa_r_quick_shortest(c, scale)?,
                QuickFixed => dtoa_r_quick_fixed(c)?,
                QuickTrimZeros => dtoa_r_quick_trim_zeros(c)?,
                SmallInt => dtoa_r_small_int(c)?,
                SmallIntLoop => dtoa_r_small_int_loop(c)?,
                BumpUp => dtoa_r_bump_up(c)?,
                BumpUpLoop => dtoa_r_bump_up_loop(c)?,
                Bignum => dtoa_r_bignum(c)?,
                NoDigits => dtoa_r_no_digits(c),
                OneDigit => dtoa_r_one_digit(c),
                Digits => dtoa_r_digits(c)?,
                ShortestLoop { scale } => dtoa_r_shortest_loop(c, scale)?,
                FixedLoop { scale } => dtoa_r_fixed_loop(c, scale)?,
                RoundLast => dtoa_r_round_last(c)?,
                RoundOff => dtoa_r_round_off(c)?,
                RoundOffLoop => dtoa_r_round_off_loop(c)?,
                TrimZeros => dtoa_r_trim_zeros(c)?,
                RetAfterDigit => {
                    c.cycles += 1;
                    c.g[S5][0] = addu(c.g[S5][0], 1);
                    Ret
                }
                Ret => dtoa_r_ret(c)?,
                Ret1 { b_loaded } => dtoa_r_ret1(c, b_loaded)?,
                Done => return Ok(()),
            };
        }
    })
}

/// The step a resume address (a loop head) continues with.
pub(crate) fn dtoa_r_resume_step(pc: u32) -> Option<DtoaRStep> {
    use DtoaRStep::*;
    Some(match pc {
        DTOA_R_HEAD_RESULT_K => ResultKLoop,
        DTOA_R_HEAD_QUICK_DIVISOR => QuickDivisorLoop,
        DTOA_R_HEAD_QUICK_SCALE => QuickScaleLoop,
        DTOA_R_HEAD_QUICK_SHORTEST => QuickShortest { scale: true },
        DTOA_R_HEAD_QUICK_FIXED => QuickFixed,
        DTOA_R_HEAD_QUICK_TRIM => QuickTrimZeros,
        DTOA_R_HEAD_SMALL_INT => SmallIntLoop,
        DTOA_R_HEAD_BUMP_UP => BumpUpLoop,
        DTOA_R_HEAD_SHORTEST => ShortestLoop { scale: true },
        DTOA_R_HEAD_FIXED => FixedLoop { scale: true },
        DTOA_R_HEAD_ROUND_OFF => RoundOffLoop,
        DTOA_R_HEAD_TRIM_ZEROS => TrimZeros,
        _ => return None,
    })
}

// ---------------------------------------------------------------- helpers

/// `lw slot(sp)`.
pub(crate) fn dtoa_r_lw(c: &mut Cpu, slot: u32) -> u64 {
    let at = sp(c).wrapping_add(slot);
    c.lw(at)
}

/// `sw v, slot(sp)`.
pub(crate) fn dtoa_r_sw(c: &mut Cpu, slot: u32, v: u64) {
    let at = sp(c).wrapping_add(slot);
    c.sw(at, v);
}

/// `*s = digit` (the low byte of `v`) at the cursor `s5`.
pub(crate) fn dtoa_r_put(c: &mut Cpu, v: u64) {
    let at = r32(c, S5);
    c.sb(at, v);
}

/// A double's high word (`word0`, `dsra32`).
pub(crate) fn dtoa_r_word0(x: u64) -> u64 {
    ((x as i64) >> 32) as u64
}

/// A double's low word, sign-extended (`word1`, `dsll32; dsra32`).
pub(crate) fn dtoa_r_word1(x: u64) -> u64 {
    (((x << 32) as i64) >> 32) as u64
}

/// A soft-float call `op(a, b)` returning `v0`.
pub(crate) fn dtoa_r_float(
    c: &mut Cpu,
    op: Callee,
    a: u64,
    b: u64,
    ret: u32,
) -> Result<u64, Unwound> {
    c.g[A0][0] = a;
    c.g[A1][0] = b;
    op.call(c, ret)?;
    Ok(c.g[V0][0])
}

/// A one-argument soft-float call `op(a)` (`a1` left alone).
pub(crate) fn dtoa_r_float1(c: &mut Cpu, op: Callee, a: u64, ret: u32) -> Result<u64, Unwound> {
    c.g[A0][0] = a;
    op.call(c, ret)?;
    Ok(c.g[V0][0])
}

/// `multadd(ptr, b, m, 0)`.
pub(crate) fn dtoa_r_multadd(c: &mut Cpu, b: u64, m: u64, ret: u32) -> Result<u64, Unwound> {
    c.g[A1][0] = b;
    c.g[A0][0] = c.g[S7][0];
    c.g[A2][0] = m;
    c.g[A3][0] = 0;
    callee::MULTADD.call(c, ret)?;
    Ok(c.g[V0][0])
}

/// `ptr, b, n` for `lshift`/`pow5mult` (`a1` already set): returns `v0`.
pub(crate) fn dtoa_r_big_n(c: &mut Cpu, op: Callee, n: u64, ret: u32) -> Result<u64, Unwound> {
    c.g[A2][0] = n;
    c.g[A0][0] = c.g[S7][0];
    op.call(c, ret)?;
    Ok(c.g[V0][0])
}

// ------------------------------------------- prologue and special values

/// Prologue, the old result, the sign, Infinity/NaN/zero, then the
/// estimate of `k` and the mode set-up.
pub(crate) fn dtoa_r_begin(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 20;
    let frame = Frame::open(c, DTOA_R_FRAME);
    frame.save(c, S0, DTOA_R_SAVE_S0);
    frame.save(c, S3, DTOA_R_SAVE_S3);
    c.g[S0][0] = c.g[T1][0]; // sign
    frame.save(c, S7, DTOA_R_SAVE_S7);
    c.g[S3][0] = c.g[A1][0]; // d
    frame.save(c, S1, DTOA_R_SAVE_S1);
    c.g[S7][0] = c.g[A0][0]; // ptr
    frame.save(c, S2, DTOA_R_SAVE_S2);
    frame.save(c, S4, DTOA_R_SAVE_S4);
    frame.save(c, S5, DTOA_R_SAVE_S5);
    frame.save(c, S6, DTOA_R_SAVE_S6);
    frame.save(c, FP, DTOA_R_SAVE_FP);
    frame.save_ra(c, DTOA_R_SAVE_RA);
    let (mode, ndigits, decpt, rve) = (c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T2][0]);
    dtoa_r_sw(c, DTOA_R_SLOT_MODE, mode);
    let ptr = r32(c, S7);
    c.g[V1][0] = c.lw(ptr.wrapping_add(DTOA_R_REENT_RESULT));
    dtoa_r_sw(c, DTOA_R_SLOT_NDIGITS, ndigits);
    dtoa_r_sw(c, DTOA_R_SLOT_DECPT, decpt);
    dtoa_r_sw(c, DTOA_R_SLOT_RVE, rve);
    if c.g[V1][0] != 0 {
        dtoa_r_free_result(c)?;
    }
    dtoa_r_sign(c);

    c.cycles += 5;
    let d = c.g[S3][0];
    c.g[S0][0] = dtoa_r_word0(d);
    c.g[V1][0] = DTOA_R_EXP_MASK;
    c.g[V0][0] = c.g[S0][0] & DTOA_R_EXP_MASK;
    c.g[A0][0] = d;
    if c.g[V0][0] == DTOA_R_EXP_MASK {
        return Ok(dtoa_r_inf_nan(c));
    }
    // if (!d) ...
    c.cycles += 4;
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0042_289c)?;
    let nonzero = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S7][0];
    if !nonzero {
        return Ok(dtoa_r_zero(c));
    }
    dtoa_r_estimate_k(c)?;
    dtoa_r_choose_mode(c)
}

/// `ptr->_result->_k = ptr->_result_k; ->_maxwds = 1 << _result_k;
/// Bfree(ptr, ptr->_result); ptr->_result = 0` (`v1` = the result).
pub(crate) fn dtoa_r_free_result(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 10;
    let ptr = r32(c, S7);
    let result = r32(c, V1);
    c.g[A1][0] = c.lw(ptr.wrapping_add(DTOA_R_REENT_RESULT_K));
    c.g[V0][0] = 1;
    let k = c.g[A1][0];
    c.sw(result.wrapping_add(DTOA_R_BIGINT_K), k);
    c.g[V1][0] = c.lw(ptr.wrapping_add(DTOA_R_REENT_RESULT_K));
    c.g[A1][0] = c.lw(ptr.wrapping_add(DTOA_R_REENT_RESULT));
    c.g[V0][0] = sx(1u32 << (c.g[V1][0] as u32 & 31));
    let (result, maxwds) = (r32(c, A1), c.g[V0][0]);
    c.sw(result.wrapping_add(DTOA_R_BIGINT_MAXWDS), maxwds);
    c.g[A1][0] = c.lw(ptr.wrapping_add(DTOA_R_REENT_RESULT));
    callee::BFREE.call(c, 0x0042_27f4)?;
    let ptr = r32(c, S7);
    c.sw(ptr.wrapping_add(DTOA_R_REENT_RESULT), 0);
    Ok(())
}

/// `*sign` from the sign bit, which is then cleared in `d`.
pub(crate) fn dtoa_r_sign(c: &mut Cpu) {
    c.cycles += 3;
    let word0 = dtoa_r_word0(c.g[S3][0]);
    c.g[A0][0] = word0;
    let sign = r32(c, S0);
    if (word0 as i64) >= 0 {
        c.sw(sign, 0);
        return;
    }
    c.cycles += 10;
    c.g[V0][0] = (word0 & DTOA_R_SIGN_CLEAR) << 32;
    c.g[V1][0] = 1;
    c.sw(sign, 1);
    c.g[S3][0] = c.g[S3][0] & DTOA_R_LOW_WORD | c.g[V0][0];
}

/// Infinity or NaN: `*decpt = 9999`, the string and its end.
pub(crate) fn dtoa_r_inf_nan(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 7;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_DECPT);
    c.g[V1][0] = DTOA_R_SPECIAL_DECPT;
    c.g[V0][0] = c.g[S3][0] & DTOA_R_MANTISSA;
    let decpt = r32(c, A0);
    c.sw(decpt, DTOA_R_SPECIAL_DECPT);
    let text = if c.g[V0][0] != 0 {
        c.cycles += 2;
        DTOA_R_STR_NAN
    } else {
        c.cycles += 3;
        DTOA_R_STR_INFINITY
    };
    c.g[V0][0] = DTOA_R_DATA_PAGE;
    c.g[S5][0] = sx(text);
    c.cycles += 3;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_RVE);
    c.g[A0][0] = sx(text.wrapping_add(DTOA_R_INFINITY_LEN));
    if c.g[V0][0] != 0 {
        c.cycles += 6;
        c.g[V0][0] = c.lb(text.wrapping_add(DTOA_R_NAN_LEN));
        c.g[V1][0] = sx(text.wrapping_add(DTOA_R_NAN_LEN));
        if c.g[V0][0] != 0 {
            c.g[V1][0] = c.g[A0][0];
        }
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_RVE);
        let (rve, end) = (r32(c, A0), c.g[V1][0]);
        c.sw(rve, end);
    }
    dtoa_r_return_string(c)
}

/// Zero: `*decpt = 1`, `"0"`.
pub(crate) fn dtoa_r_zero(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 7;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_DECPT);
    c.g[V0][0] = 1;
    c.g[V1][0] = DTOA_R_DATA_PAGE;
    let decpt = r32(c, A0);
    c.sw(decpt, 1);
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_RVE);
    c.g[S5][0] = sx(DTOA_R_STR_ZERO);
    if c.g[V0][0] != 0 {
        c.cycles += 3;
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_RVE);
        c.g[V0][0] = addu(c.g[S5][0], 1);
        let (rve, end) = (r32(c, V1), c.g[V0][0]);
        c.sw(rve, end);
    }
    dtoa_r_return_string(c)
}

/// Return the constant string in `s5`.
pub(crate) fn dtoa_r_return_string(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 2;
    c.g[V0][0] = c.g[S5][0];
    dtoa_r_epilogue(c)
}

/// Restore the saved registers and return (`v0` = the string).
pub(crate) fn dtoa_r_epilogue(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 12;
    let frame = Frame { size: DTOA_R_FRAME };
    frame.restore(c, S0, DTOA_R_SAVE_S0);
    frame.restore(c, S1, DTOA_R_SAVE_S1);
    frame.restore(c, S2, DTOA_R_SAVE_S2);
    frame.restore(c, S3, DTOA_R_SAVE_S3);
    frame.restore(c, S4, DTOA_R_SAVE_S4);
    frame.restore(c, S5, DTOA_R_SAVE_S5);
    frame.restore(c, S6, DTOA_R_SAVE_S6);
    frame.restore(c, S7, DTOA_R_SAVE_S7);
    frame.restore(c, FP, DTOA_R_SAVE_FP);
    frame.restore_ra(c, DTOA_R_SAVE_RA);
    frame.close(c);
    DtoaRStep::Done
}

// ------------------------------------- d2b and the estimate of k

/// `b = d2b(d, &be, &bbits)`; `d2` = `d` scaled to [1, 2) with its binary
/// exponent `i` (s4), `k` (fp) = floor(log10(d)) estimated from it, `k_check`,
/// and the powers of 2 and 5 in `b` and `S`.
pub(crate) fn dtoa_r_estimate_k(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 8;
    c.g[A1][0] = c.g[S3][0];
    c.g[A2][0] = c.g[SP][0];
    c.g[A3][0] = c.g[SP][0] | DTOA_R_SLOT_BBITS as u64;
    callee::D2B.call(c, 0x0042_28e4)?;
    c.g[V1][0] = sx(r32(c, S0) >> DTOA_R_EXP_SHIFT);
    c.g[S4][0] = c.g[V1][0] & DTOA_R_EXP_FIELD;
    let b = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_B, b);
    if c.g[S4][0] != 0 {
        dtoa_r_normal_d2(c);
    } else {
        dtoa_r_denormal_d2(c)?;
    }

    // ds = (d2 - 1.5) * 0.289529654602168 + 0.1760912590558 + i * log10(2)
    c.cycles += 46;
    let d2 = c.g[S6][0];
    let t = dtoa_r_float(c, callee::SUBDF3, d2, DTOA_R_ONE_AND_HALF, 0x0042_2a10)?;
    let t = dtoa_r_float(c, callee::MULDF3, t, DTOA_R_LOG10_SLOPE, 0x0042_2a34)?;
    c.g[S0][0] = dtoa_r_float(c, callee::ADDDF3, t, DTOA_R_LOG10_AT_1_5, 0x0042_2a58)?;
    let i = c.g[S4][0];
    let fi = dtoa_r_float1(c, callee::FLOATSIDF, i, 0x0042_2a64)?;
    let t = dtoa_r_float(c, callee::MULDF3, fi, DTOA_R_LOG10_OF_2, 0x0042_2a88)?;
    let near = c.g[S0][0];
    c.g[S2][0] = dtoa_r_float(c, callee::ADDDF3, near, t, 0x0042_2a94)?;
    let ds = c.g[S2][0];
    c.g[FP][0] = dtoa_r_float1(c, callee::FIXDFSI, ds, 0x0042_2aa0)?;
    let ds = c.g[S2][0];
    let order = dtoa_r_float(c, callee::CMPDF2, ds, 0, 0x0042_2ab0)?;
    c.g[V0][0] = 1;
    if (order as i64) < 0 {
        // if (ds < 0. && ds != k) k--;
        c.cycles += 8;
        let k = c.g[FP][0];
        let fk = dtoa_r_float1(c, callee::FLOATSIDF, k, 0x0042_2ac0)?;
        let ds = c.g[S2][0];
        let inexact = dtoa_r_float(c, callee::CMPDF2, ds, fk, 0x0042_2acc)?;
        c.g[V1][0] = subu(c.g[FP][0], 1);
        if inexact != 0 {
            c.g[FP][0] = c.g[V1][0];
        }
        c.g[V0][0] = 1;
    }

    // k_check = 1; if (k >= 0 && k <= Ten_pmax) { if (d < tens[k]) k--; k_check = 0; }
    c.cycles += 4;
    let one = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_K_CHECK, one);
    let k = c.g[FP][0];
    c.g[V0][0] = DTOA_R_DATA_PAGE;
    if k < DTOA_R_TEN_PMAX_END {
        c.cycles += 11;
        c.g[V0][0] = sx(DTOA_R_TENS);
        c.g[V1][0] = addu(sll(k, 3), c.g[V0][0]);
        c.g[A0][0] = c.g[S3][0];
        dtoa_r_sw(c, DTOA_R_SLOT_K_CHECK, 0);
        let at = r32(c, V1);
        c.g[A1][0] = c.ld(at);
        callee::CMPDF2.call(c, 0x0042_2b04)?;
        c.g[V1][0] = (-1 < c.g[V0][0] as i64) as u64;
        c.g[A0][0] = subu(c.g[FP][0], 1);
        if c.g[V1][0] == 0 {
            c.g[FP][0] = c.g[A0][0];
        }
    }

    // j = bbits - i - 1: the powers of 2 (b2, s2); then of 5 (b5, s5).
    c.cycles += 4;
    c.g[V0][0] = subu(c.g[S1][0], c.g[S4][0]);
    c.g[S0][0] = subu(c.g[V0][0], 1);
    if (c.g[S0][0] as i64) < 0 {
        c.g[S0][0] = subu(0, c.g[S0][0]);
        c.cycles += 2;
        dtoa_r_sw(c, DTOA_R_SLOT_S2, 0);
        let b2 = c.g[S0][0];
        dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
    } else {
        c.cycles += 3;
        let s2 = c.g[S0][0];
        dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
        dtoa_r_sw(c, DTOA_R_SLOT_B2, 0);
    }
    c.cycles += 2;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
    let k = c.g[FP][0];
    if (k as i64) < 0 {
        c.cycles += 6;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
        c.g[V0][0] = subu(0, k);
        let b5 = c.g[V0][0];
        dtoa_r_sw(c, DTOA_R_SLOT_B5, b5);
        c.g[A0][0] = subu(c.g[A0][0], k);
        dtoa_r_sw(c, DTOA_R_SLOT_S5, 0);
        let b2 = c.g[A0][0];
        dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
    } else {
        c.cycles += 5;
        dtoa_r_sw(c, DTOA_R_SLOT_B5, 0);
        c.g[V1][0] = addu(c.g[V1][0], k);
        dtoa_r_sw(c, DTOA_R_SLOT_S5, k);
        let s2 = c.g[V1][0];
        dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
    }
    Ok(())
}

/// Normal `d`: `d2 = d` with the exponent of 1.0, `i -= Bias`, `denorm = 0`.
pub(crate) fn dtoa_r_normal_d2(c: &mut Cpu) {
    c.cycles += 20;
    let d = c.g[S3][0];
    c.g[V1][0] = (dtoa_r_word0(d) & DTOA_R_FRAC_MASK1) << 32;
    c.g[A1][0] = DTOA_R_LOW_WORD;
    let d2 = d & DTOA_R_LOW_WORD | c.g[V1][0];
    c.g[A0][0] = DTOA_R_EXP_11;
    c.g[V0][0] = (dtoa_r_word0(d2) | DTOA_R_EXP_11) << 32;
    c.g[S4][0] = subu(c.g[S4][0], DTOA_R_BIAS);
    dtoa_r_sw(c, DTOA_R_SLOT_DENORM, 0);
    c.g[S6][0] = d2 & DTOA_R_LOW_WORD | c.g[V0][0];
    c.g[S1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BBITS);
}

/// Denormal `d`: `i = bbits + be + 1074`, `x` = the top 32 significant
/// bits, `d2 = x` with the exponent lowered by 31, `i -= 1075`, `denorm = 1`.
pub(crate) fn dtoa_r_denormal_d2(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 8;
    let bbits = dtoa_r_lw(c, DTOA_R_SLOT_BBITS);
    c.g[V0][0] = bbits;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BE);
    c.g[S1][0] = bbits;
    c.g[V1][0] = addu(bbits, c.g[V1][0]);
    c.g[S4][0] = addu(c.g[V1][0], DTOA_R_DENORM_BIAS as u64);
    c.g[V0][0] = slt(c.g[S4][0], DTOA_R_WORD_BITS_PLUS1);
    let word1 = dtoa_r_word1(c.g[S3][0]);
    if c.g[V0][0] != 0 {
        // x = word1(d) << (32 - i)
        c.g[V1][0] = subu(0, c.g[S4][0]);
        c.cycles += 5;
        c.g[V0][0] = sx((word1 as u32) << (c.g[V1][0] as u32 & 31)) << 32;
        c.g[A0][0] = c.g[V0][0] >> 32;
    } else {
        // x = word0(d) << (64 - i) | word1(d) >> (i - 32)
        c.cycles += 10;
        c.g[V0][0] = addu(c.g[V1][0], DTOA_R_DENORM_HI_SHIFT as u64);
        c.g[V1][0] = subu(0, c.g[S4][0]);
        c.g[A0][0] = sx((word1 as u32) >> (c.g[V0][0] as u32 & 31));
        c.g[V1][0] = (sx(r32(c, S0) << (c.g[V1][0] as u32 & 31)) | c.g[A0][0]) << 32;
        c.g[A0][0] = c.g[V1][0] >> 32;
    }
    // d2 = (double) x (unsigned: the halving arm never runs, x < 2^32).
    c.cycles += 2;
    let x = c.g[A0][0];
    c.g[V0][0] = x >> 1;
    if (x as i64) < 0 {
        c.cycles += 7;
        c.g[A0][0] = x & 1 | c.g[V0][0];
        callee::FLOATDIDF.call(c, 0x0042_29c4)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[V0][0];
        callee::ADDDF3.call(c, 0x0042_29d0)?;
    } else {
        c.cycles += 4;
        callee::FLOATDIDF.call(c, 0x0042_29b0)?;
    }
    c.g[S6][0] = c.g[V0][0];
    c.cycles += 11;
    c.g[A0][0] = DTOA_R_LOW_WORD;
    c.g[V0][0] = DTOA_R_DENORM_EXP_ADJUST;
    let d2 = c.g[S6][0];
    c.g[V1][0] = addu(dtoa_r_word0(d2), DTOA_R_DENORM_EXP_ADJUST) << 32;
    c.g[A0][0] = 1;
    dtoa_r_sw(c, DTOA_R_SLOT_DENORM, 1);
    c.g[S4][0] = subu(c.g[S4][0], DTOA_R_BIAS_P as u64);
    c.g[S6][0] = d2 & DTOA_R_LOW_WORD | c.g[V1][0];
    Ok(())
}

// --------------------------------------------------- mode and result_k

/// Clamp `mode`, `try_quick` (s2), `leftright`, the `switch (mode)` (`ilim`,
/// `ilim1`, `i` in s4), then the result's size class.
pub(crate) fn dtoa_r_choose_mode(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 7;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MODE);
    c.g[S2][0] = 1;
    c.g[V1][0] = (c.g[A0][0] < DTOA_R_MODES) as u64;
    if c.g[V1][0] == 0 {
        c.g[A0][0] = 0;
    }
    c.g[V0][0] = slt(c.g[A0][0], DTOA_R_QUICK_MODES);
    let mode = c.g[A0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_MODE, mode);
    if c.g[V0][0] == 0 {
        c.cycles += 3;
        c.g[A0][0] = subu(mode, DTOA_R_MODE_FOLD);
        c.g[S2][0] = 0;
        let mode = c.g[A0][0];
        dtoa_r_sw(c, DTOA_R_SLOT_MODE, mode);
    }
    c.cycles += 6;
    c.g[V0][0] = 1;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MODE);
    dtoa_r_sw(c, DTOA_R_SLOT_LEFTRIGHT, 1);
    let in_switch = c.g[V1][0] < DTOA_R_SWITCH_CASES;
    c.g[V0][0] = DTOA_R_DATA_PAGE;
    if in_switch {
        c.cycles += 6;
        c.g[V0][0] = sx(DTOA_R_MODE_TABLE);
        c.g[V1][0] = addu(sll(c.g[V1][0], 2), c.g[V0][0]);
        let at = r32(c, V1);
        c.g[A0][0] = c.lw(at);
        match r32(c, A0) {
            DTOA_R_CASE_SHORTEST => {
                c.cycles += 6;
                c.g[A0][0] = u64::MAX;
                c.g[S4][0] = DTOA_R_SHORTEST_I;
                dtoa_r_sw(c, DTOA_R_SLOT_ILIM1, u64::MAX);
                dtoa_r_sw(c, DTOA_R_SLOT_ILIM, u64::MAX);
                dtoa_r_sw(c, DTOA_R_SLOT_NDIGITS, 0);
            }
            DTOA_R_CASE_DIGITS => {
                c.cycles += 1;
                dtoa_r_sw(c, DTOA_R_SLOT_LEFTRIGHT, 0);
                dtoa_r_mode_digits(c);
            }
            DTOA_R_CASE_DIGITS_LR => dtoa_r_mode_digits(c),
            DTOA_R_CASE_DECIMALS => {
                c.cycles += 1;
                dtoa_r_sw(c, DTOA_R_SLOT_LEFTRIGHT, 0);
                dtoa_r_mode_decimals(c);
            }
            DTOA_R_CASE_DECIMALS_LR => dtoa_r_mode_decimals(c),
            target => {
                c.jump_out(target, DTOA_R_ENTRY, DTOA_R_END);
                return Err(Unwound);
            }
        }
    }
    // for (ptr->_result_k = 0; 20 + j <= i; j <<= 1) ptr->_result_k++;
    c.cycles += 6;
    let ptr = r32(c, S7);
    c.sw(ptr.wrapping_add(DTOA_R_REENT_RESULT_K), 0);
    c.g[S0][0] = DTOA_R_ULONG_SIZE;
    c.g[V0][0] = (c.g[S4][0] < DTOA_R_BIGINT_HEADER as u64 + DTOA_R_ULONG_SIZE) as u64;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    c.g[S1][0] = (c.g[V1][0] < DTOA_R_QUICK_MAX_END) as u64;
    if c.g[V0][0] != 0 {
        return Ok(DtoaRStep::AllocResult);
    }
    c.cycles += 1;
    c.g[V1][0] = 0;
    Ok(DtoaRStep::ResultKLoop)
}

/// Modes 2/4: `if (ndigits <= 0) ndigits = 1; ilim = ilim1 = i = ndigits`.
pub(crate) fn dtoa_r_mode_digits(c: &mut Cpu) {
    c.cycles += 8;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_NDIGITS);
    c.g[S4][0] = 1;
    c.g[V0][0] = slt(0, c.g[V1][0]);
    if c.g[V0][0] != 0 {
        c.g[S4][0] = c.g[V1][0];
    }
    let i = c.g[S4][0];
    dtoa_r_sw(c, DTOA_R_SLOT_NDIGITS, i);
    dtoa_r_sw(c, DTOA_R_SLOT_ILIM1, i);
    dtoa_r_sw(c, DTOA_R_SLOT_ILIM, i);
}

/// Modes 3/5: `i = ndigits + k + 1; ilim = i; ilim1 = i - 1; if (i <= 0) i = 1`.
pub(crate) fn dtoa_r_mode_decimals(c: &mut Cpu) {
    c.cycles += 8;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_NDIGITS);
    c.g[V1][0] = 1;
    c.g[V0][0] = addu(c.g[A0][0], c.g[FP][0]);
    c.g[S4][0] = addu(c.g[V0][0], 1);
    let ilim1 = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_ILIM1, ilim1);
    let ilim = c.g[S4][0];
    dtoa_r_sw(c, DTOA_R_SLOT_ILIM, ilim);
    c.g[V0][0] = slt(0, c.g[S4][0]);
    if c.g[V0][0] == 0 {
        c.g[S4][0] = c.g[V1][0];
    }
}

/// `result_k++` while `20 + j <= i` (j in s0, the count in v1).
pub(crate) fn dtoa_r_result_k_loop(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 7;
        c.g[S0][0] = sll(c.g[S0][0], 1);
        c.g[V0][0] = addu(c.g[S0][0], DTOA_R_BIGINT_HEADER as u64);
        c.g[V0][0] = (c.g[S4][0] < c.g[V0][0]) as u64;
        c.g[V1][0] = addu(c.g[V1][0], 1);
        if c.g[V0][0] != 0 {
            break;
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_RESULT_K) {
            return Err(Unwound);
        }
    }
    c.cycles += 1;
    let (ptr, result_k) = (r32(c, S7), c.g[V1][0]);
    c.sw(ptr.wrapping_add(DTOA_R_REENT_RESULT_K), result_k);
    Ok(DtoaRStep::AllocResult)
}

/// `ptr->_result = Balloc(ptr, ptr->_result_k); s = s0 = _result`, then the
/// quick path when `0 <= ilim <= Quick_max` (s1) and `try_quick` (s2).
pub(crate) fn dtoa_r_alloc_result(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 7;
    let ptr = r32(c, S7);
    c.g[A1][0] = c.lw(ptr.wrapping_add(DTOA_R_REENT_RESULT_K));
    c.g[A0][0] = c.g[S7][0];
    callee::BALLOC.call(c, 0x0042_2c6c)?;
    let digits = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_DIGITS, digits);
    let ptr = r32(c, S7);
    c.sw(ptr.wrapping_add(DTOA_R_REENT_RESULT), digits);
    c.g[S5][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
    if c.g[S1][0] == 0 {
        return Ok(DtoaRStep::SmallInt);
    }
    c.cycles += 2;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    if c.g[S2][0] == 0 {
        return Ok(DtoaRStep::SmallInt);
    }
    dtoa_r_quick_start(c)
}

// ------------------------------------------------- the quick path

/// "Try to get by with floating-point arithmetic": keep `d2 = d` (s6),
/// `k0`, `ilim0`, `ieps = 2` (s4), and scale `d` (s3) by `10^-k`.
pub(crate) fn dtoa_r_quick_start(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 5;
    c.g[S6][0] = c.g[S3][0];
    let k = c.g[FP][0];
    dtoa_r_sw(c, DTOA_R_SLOT_K0, k);
    c.g[S4][0] = DTOA_R_IEPS;
    let ilim = c.g[A0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_ILIM0, ilim);
    if (k as i64) > 0 {
        // ds = tens[k & 0xf]; j = k >> 4
        c.cycles += 9;
        c.g[V0][0] = sx(DTOA_R_TENS);
        c.g[V1][0] = addu(sll(k & 0xf, 3), c.g[V0][0]);
        c.g[S0][0] = sra(k, 4);
        c.g[V0][0] = c.g[S0][0] & DTOA_R_BLETCH;
        let at = r32(c, V1);
        c.g[S2][0] = c.ld(at);
        if c.g[V0][0] != 0 {
            // prevent overflows: d /= bigtens[n_bigtens - 1]
            c.cycles += 7;
            c.g[V0][0] = DTOA_R_DATA_PAGE;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.ld(DTOA_R_BIGTEN_LAST);
            c.g[S0][0] &= DTOA_R_BLETCH - 1;
            c.g[S4][0] = DTOA_R_IEPS + 1;
            callee::DIVDF3.call(c, 0x0042_2cd4)?;
            c.g[S3][0] = c.g[V0][0];
        }
        c.cycles += 2;
        c.g[V0][0] = DTOA_R_DATA_PAGE;
        if c.g[S0][0] == 0 {
            return dtoa_r_quick_divide(c);
        }
        c.cycles += 2;
        c.g[S1][0] = sx(DTOA_R_BIGTENS);
        return Ok(DtoaRStep::QuickDivisorLoop);
    }
    // j1 = -k: d *= tens[j1 & 0xf], then bigtens per bit of j1 >> 4.
    c.cycles += 3;
    c.g[S1][0] = subu(0, k);
    c.g[V1][0] = DTOA_R_DATA_PAGE;
    if c.g[S1][0] == 0 {
        return Ok(DtoaRStep::QuickEps);
    }
    c.cycles += 10;
    let j1 = c.g[S1][0];
    c.g[V1][0] = sx(DTOA_R_TENS);
    c.g[V0][0] = addu(sll(j1 & 0xf, 3), c.g[V1][0]);
    c.g[A1][0] = c.g[S3][0];
    let at = r32(c, V0);
    c.g[A0][0] = c.ld(at);
    c.g[S0][0] = sra(j1, 4);
    callee::MULDF3.call(c, 0x0042_2d50)?;
    c.g[S3][0] = c.g[V0][0];
    if c.g[S0][0] == 0 {
        return Ok(DtoaRStep::QuickEps);
    }
    c.cycles += 2;
    c.g[V0][0] = DTOA_R_DATA_PAGE;
    c.g[S1][0] = sx(DTOA_R_BIGTENS);
    Ok(DtoaRStep::QuickScaleLoop)
}

/// `for (; j; j >>= 1, i++) if (j & 1) { ieps++; ds *= bigtens[i]; }`
/// (j in s0, `&bigtens[i]` in s1, ds in s2), then `d /= ds`.
pub(crate) fn dtoa_r_quick_divisor_loop(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 3;
        c.g[V0][0] = c.g[S0][0] & 1;
        c.g[A0][0] = c.g[S2][0];
        if c.g[V0][0] != 0 {
            c.cycles += 4;
            let at = r32(c, S1);
            c.g[A1][0] = c.ld(at);
            c.g[S4][0] = addu(c.g[S4][0], 1);
            callee::MULDF3.call(c, 0x0042_2d00)?;
            c.g[S2][0] = c.g[V0][0];
        }
        c.cycles += 3;
        c.g[S0][0] = sra(c.g[S0][0], 1);
        c.g[S1][0] = addu(c.g[S1][0], DTOA_R_DOUBLE_SIZE as u64);
        if c.g[S0][0] == 0 {
            break;
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_QUICK_DIVISOR) {
            return Err(Unwound);
        }
    }
    dtoa_r_quick_divide(c)
}

/// `d /= ds`.
pub(crate) fn dtoa_r_quick_divide(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 5;
    let (d, ds) = (c.g[S3][0], c.g[S2][0]);
    c.g[S3][0] = dtoa_r_float(c, callee::DIVDF3, d, ds, 0x0042_2d1c)?;
    Ok(DtoaRStep::QuickEps)
}

/// `for (j = j1 >> 4; j; j >>= 1, i++) if (j & 1) { ieps++; d *= bigtens[i]; }`.
pub(crate) fn dtoa_r_quick_scale_loop(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 3;
        c.g[V0][0] = c.g[S0][0] & 1;
        c.g[A1][0] = c.g[S3][0];
        if c.g[V0][0] != 0 {
            c.cycles += 4;
            let at = r32(c, S1);
            c.g[A0][0] = c.ld(at);
            c.g[S4][0] = addu(c.g[S4][0], 1);
            callee::MULDF3.call(c, 0x0042_2d78)?;
            c.g[S3][0] = c.g[V0][0];
        }
        c.cycles += 3;
        c.g[S0][0] = sra(c.g[S0][0], 1);
        c.g[S1][0] = addu(c.g[S1][0], DTOA_R_DOUBLE_SIZE as u64);
        if c.g[S0][0] == 0 {
            break;
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_QUICK_SCALE) {
            return Err(Unwound);
        }
    }
    Ok(DtoaRStep::QuickEps)
}

/// `if (k_check && d < 1. && ilim > 0)` (fast_failed when `ilim1 <= 0`, else
/// one digit less), `eps = ieps * d + 7` less `P - 1` in the exponent (s2),
/// then the digit loop by `ilim` and `leftright`.
pub(crate) fn dtoa_r_quick_eps(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 3;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_K_CHECK);
    if c.g[V0][0] != 0 {
        c.cycles += 6;
        let d = c.g[S3][0];
        let order = dtoa_r_float(c, callee::CMPDF2, d, DTOA_R_ONE, 0x0042_2da4)?;
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        if (order as i64) < 0 {
            c.cycles += 2;
            if (c.g[V1][0] as i64) > 0 {
                c.cycles += 3;
                c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM1);
                c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM1);
                if (c.g[A0][0] as i64) <= 0 {
                    return dtoa_r_fast_failed(c, true);
                }
                // ilim = ilim1; k--; d *= 10.; ieps++;
                c.cycles += 8;
                c.g[A1][0] = c.g[S3][0];
                c.g[A0][0] = DTOA_R_TEN;
                c.g[FP][0] = subu(c.g[FP][0], 1);
                let ilim1 = c.g[V0][0];
                dtoa_r_sw(c, DTOA_R_SLOT_ILIM, ilim1);
                c.g[S4][0] = addu(c.g[S4][0], 1);
                callee::MULDF3.call(c, 0x0042_2ddc)?;
                c.g[S3][0] = c.g[V0][0];
            }
        }
    }
    c.cycles += 21;
    let ieps = c.g[S4][0];
    let f = dtoa_r_float1(c, callee::FLOATSIDF, ieps, 0x0042_2de8)?;
    let d = c.g[S3][0];
    let t = dtoa_r_float(c, callee::MULDF3, f, d, 0x0042_2df4)?;
    let eps = dtoa_r_float(c, callee::ADDDF3, t, DTOA_R_SEVEN, 0x0042_2e04)?;
    c.g[A0][0] = DTOA_R_LOW_WORD;
    c.g[V0][0] = DTOA_R_EPS_EXP_ADJUST;
    c.g[V1][0] = addu(dtoa_r_word0(eps), DTOA_R_EPS_EXP_ADJUST) << 32;
    c.g[S2][0] = eps & DTOA_R_LOW_WORD | c.g[V1][0];
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    if c.g[V1][0] == 0 {
        return dtoa_r_quick_ilim_zero(c);
    }
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_LEFTRIGHT);
    c.cycles += 2;
    c.g[V1][0] = DTOA_R_DATA_PAGE;
    if c.g[A0][0] == 0 {
        return dtoa_r_quick_fixed_start(c);
    }
    dtoa_r_quick_shortest_start(c)
}

/// `ilim == 0`: `S = mhi = 0; d -= 5`; one digit if `d > eps`, none if
/// `d < -eps`, else fast_failed.
pub(crate) fn dtoa_r_quick_ilim_zero(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 12;
    dtoa_r_sw(c, DTOA_R_SLOT_MHI, 0);
    dtoa_r_sw(c, DTOA_R_SLOT_BIG_S, 0);
    let d = c.g[S3][0];
    c.g[S0][0] = dtoa_r_float(c, callee::SUBDF3, d, DTOA_R_FIVE, 0x0042_2e4c)?;
    let (rest, eps) = (c.g[S0][0], c.g[S2][0]);
    let above = dtoa_r_float(c, callee::CMPDF2, rest, eps, 0x0042_2e5c)?;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
    if (above as i64) > 0 {
        return Ok(dtoa_r_one_char(c));
    }
    c.cycles += 8;
    let eps = c.g[S2][0];
    let minus_eps = dtoa_r_float(c, callee::SUBDF3, 0, eps, 0x0042_2e70)?;
    let rest = c.g[S0][0];
    let below = dtoa_r_float(c, callee::CMPDF2, rest, minus_eps, 0x0042_2e7c)?;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM0);
    if (below as i64) < 0 {
        return Ok(DtoaRStep::NoDigits);
    }
    dtoa_r_fast_failed(c, false)
}

/// `fast_failed: s = s0; d = d2; k = k0; ilim = ilim0` (`ilim0` already in
/// `v1` unless `reload`).
pub(crate) fn dtoa_r_fast_failed(c: &mut Cpu, reload: bool) -> DtoaRFlow {
    c.cycles += 2;
    if reload {
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM0);
    }
    c.g[S3][0] = c.g[S6][0];
    c.cycles += 3;
    c.g[FP][0] = dtoa_r_lw(c, DTOA_R_SLOT_K0);
    let ilim0 = c.g[V1][0];
    dtoa_r_sw(c, DTOA_R_SLOT_ILIM, ilim0);
    c.g[S5][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
    Ok(DtoaRStep::SmallInt)
}

/// `one_digit` comes next: `v0 = '1'`.
pub(crate) fn dtoa_r_one_char(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 1;
    c.g[V0][0] = DTOA_R_CHAR_1;
    DtoaRStep::OneDigit
}

/// `bump_up` comes next: `v1 = '9'`.
pub(crate) fn dtoa_r_nine_ahead(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 1;
    c.g[V1][0] = DTOA_R_CHAR_9;
    DtoaRStep::BumpUp
}

/// Steele & White: `eps = 0.5 / tens[ilim - 1] - eps; i = 0` (s4).
pub(crate) fn dtoa_r_quick_shortest_start(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 15;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    c.g[V1][0] = sx(DTOA_R_TENS);
    c.g[S4][0] = 0;
    c.g[V0][0] = addu(sll(subu(c.g[A0][0], 1), 3), c.g[V1][0]);
    let at = r32(c, V0);
    let ten_ilim = c.ld(at);
    let q = dtoa_r_float(c, callee::DIVDF3, DTOA_R_HALF, ten_ilim, 0x0042_2ebc)?;
    let eps = c.g[S2][0];
    c.g[S2][0] = dtoa_r_float(c, callee::SUBDF3, q, eps, 0x0042_2ec8)?;
    Ok(DtoaRStep::QuickShortest { scale: false })
}

/// `L = d; d -= L; *s++ = '0' + L;` ret1 if `d < eps`, bump_up if
/// `1 - d < eps`, fast_failed after `ilim` digits, else `eps *= 10; d *= 10`
/// (the head; d in s3, the remainder in s0).
pub(crate) fn dtoa_r_quick_shortest(c: &mut Cpu, mut scale: bool) -> DtoaRFlow {
    loop {
        if scale {
            c.cycles += 10;
            let eps = c.g[S2][0];
            c.g[S2][0] = dtoa_r_float(c, callee::MULDF3, DTOA_R_TEN, eps, 0x0042_2ee0)?;
            let rest = c.g[S0][0];
            c.g[S3][0] = dtoa_r_float(c, callee::MULDF3, DTOA_R_TEN, rest, 0x0042_2ef4)?;
        }
        scale = true;
        c.cycles += 17;
        let d = c.g[S3][0];
        c.g[S1][0] = dtoa_r_float1(c, callee::FIXDFSI, d, 0x0042_2f00)?;
        let l = c.g[S1][0];
        let fl = dtoa_r_float1(c, callee::FLOATSIDF, l, 0x0042_2f0c)?;
        let d = c.g[S3][0];
        c.g[S0][0] = dtoa_r_float(c, callee::SUBDF3, d, fl, 0x0042_2f18)?;
        c.g[A1][0] = c.g[S2][0];
        c.g[V0][0] = addu(c.g[S1][0], DTOA_R_CHAR_0);
        c.g[A0][0] = c.g[S0][0];
        let digit = c.g[V0][0];
        dtoa_r_put(c, digit);
        c.g[S5][0] = addu(c.g[S5][0], 1);
        callee::CMPDF2.call(c, 0x0042_2f34)?;
        let below = c.g[V0][0];
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
        if (below as i64) < 0 {
            return Ok(DtoaRStep::Ret1 { b_loaded: true });
        }
        c.cycles += 9;
        let rest = c.g[S0][0];
        let gap = dtoa_r_float(c, callee::SUBDF3, DTOA_R_ONE, rest, 0x0042_2f4c)?;
        let eps = c.g[S2][0];
        let close = dtoa_r_float(c, callee::CMPDF2, gap, eps, 0x0042_2f58)?;
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        if (close as i64) < 0 {
            return Ok(dtoa_r_nine_ahead(c));
        }
        c.cycles += 4;
        c.g[S4][0] = addu(c.g[S4][0], 1);
        c.g[V0][0] = slt(c.g[S4][0], c.g[V1][0]);
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM0);
        if c.g[V0][0] == 0 {
            return dtoa_r_fast_failed(c, false);
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_QUICK_SHORTEST) {
            return Err(Unwound);
        }
    }
}

/// `ilim` digits: `eps *= tens[ilim - 1]; i = 1` (s4).
pub(crate) fn dtoa_r_quick_fixed_start(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 10;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    c.g[V1][0] = sx(DTOA_R_TENS);
    c.g[S4][0] = 1;
    c.g[V0][0] = addu(sll(subu(c.g[A0][0], 1), 3), c.g[V1][0]);
    let at = r32(c, V0);
    let ten_ilim = c.ld(at);
    let eps = c.g[S2][0];
    c.g[S2][0] = dtoa_r_float(c, callee::MULDF3, ten_ilim, eps, 0x0042_2f9c)?;
    Ok(DtoaRStep::QuickFixed)
}

/// `L = d; d -= L; *s++ = '0' + L;` at `i == ilim`: bump_up if
/// `d > 0.5 + eps`, strip zeros and ret1 if `d < 0.5 - eps`, else
/// fast_failed; otherwise `d *= 10` (the head).
pub(crate) fn dtoa_r_quick_fixed(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 14;
        let d = c.g[S3][0];
        c.g[S1][0] = dtoa_r_float1(c, callee::FIXDFSI, d, 0x0042_2fa8)?;
        let l = c.g[S1][0];
        let fl = dtoa_r_float1(c, callee::FLOATSIDF, l, 0x0042_2fb4)?;
        let d = c.g[S3][0];
        c.g[S0][0] = dtoa_r_float(c, callee::SUBDF3, d, fl, 0x0042_2fc0)?;
        c.g[V0][0] = addu(c.g[S1][0], DTOA_R_CHAR_0);
        let digit = c.g[V0][0];
        dtoa_r_put(c, digit);
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        let last = c.g[S4][0] == c.g[V0][0];
        c.g[S5][0] = addu(c.g[S5][0], 1);
        if last {
            c.cycles += 9;
            let eps = c.g[S2][0];
            let high = dtoa_r_float(c, callee::ADDDF3, DTOA_R_HALF, eps, 0x0042_2fe8)?;
            let rest = c.g[S0][0];
            let above = dtoa_r_float(c, callee::CMPDF2, rest, high, 0x0042_2ff4)?;
            c.g[V1][0] = DTOA_R_CHAR_9;
            if (above as i64) > 0 {
                return Ok(DtoaRStep::BumpUp);
            }
            c.cycles += 9;
            let eps = c.g[S2][0];
            let low = dtoa_r_float(c, callee::SUBDF3, DTOA_R_HALF, eps, 0x0042_300c)?;
            let rest = c.g[S0][0];
            let below = dtoa_r_float(c, callee::CMPDF2, rest, low, 0x0042_3018)?;
            c.g[V1][0] = DTOA_R_CHAR_0;
            if (below as i64) >= 0 {
                return dtoa_r_fast_failed(c, true);
            }
            c.cycles += 2;
            c.g[S5][0] = subu(c.g[S5][0], 1);
            return Ok(DtoaRStep::QuickTrimZeros);
        }
        c.cycles += 7;
        let rest = c.g[S0][0];
        c.g[S4][0] = addu(c.g[S4][0], 1);
        c.g[S3][0] = dtoa_r_float(c, callee::MULDF3, DTOA_R_TEN, rest, 0x0042_3060)?;
        if back_edge_unwinds(c, DTOA_R_HEAD_QUICK_FIXED) {
            return Err(Unwound);
        }
    }
}

/// `while (*--s == '0'); s++;` then ret1 (`v1 = '0'`, s5 at the last digit).
pub(crate) fn dtoa_r_quick_trim_zeros(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 7;
        let at = r32(c, S5);
        c.g[V0][0] = c.lb(at);
        if c.g[V0][0] != c.g[V1][0] {
            break;
        }
        c.g[S5][0] = subu(c.g[S5][0], 1);
        if back_edge_unwinds(c, DTOA_R_HEAD_QUICK_TRIM) {
            return Err(Unwound);
        }
    }
    c.cycles += 2;
    c.g[S5][0] = addu(c.g[S5][0], 1);
    Ok(DtoaRStep::Ret1 { b_loaded: false })
}

// ------------------------------------------------- small integers

/// `if (be >= 0 && k <= Int_max)`: `ds = tens[k]` (s2); with `ndigits < 0
/// && ilim <= 0` no digits or one; else the digit loop (`i` = 1 in s4).
pub(crate) fn dtoa_r_small_int(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 3;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BE);
    c.g[V0][0] = slt(c.g[FP][0], DTOA_R_INT_MAX_END);
    if (c.g[V1][0] as i64) < 0 {
        return Ok(DtoaRStep::Bignum);
    }
    c.cycles += 2;
    let small_k = c.g[V0][0] != 0;
    c.g[V0][0] = DTOA_R_DATA_PAGE;
    if !small_k {
        return Ok(DtoaRStep::Bignum);
    }
    c.cycles += 6;
    c.g[V0][0] = sx(DTOA_R_TENS);
    c.g[V1][0] = addu(sll(c.g[FP][0], 3), c.g[V0][0]);
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_NDIGITS);
    let at = r32(c, V1);
    c.g[S2][0] = c.ld(at);
    if (c.g[A0][0] as i64) >= 0 {
        c.cycles += 1;
        c.g[S4][0] = 1;
    } else {
        c.cycles += 3;
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        c.g[S4][0] = 1;
        if (c.g[V0][0] as i64) <= 0 {
            // S = mhi = 0; if (ilim < 0 || d <= 5 * ds) goto no_digits;
            c.cycles += 3;
            dtoa_r_sw(c, DTOA_R_SLOT_MHI, 0);
            dtoa_r_sw(c, DTOA_R_SLOT_BIG_S, 0);
            if (c.g[V0][0] as i64) < 0 {
                return Ok(DtoaRStep::NoDigits);
            }
            c.cycles += 9;
            let ds = c.g[S2][0];
            let five_ds = dtoa_r_float(c, callee::MULDF3, ds, DTOA_R_FIVE, 0x0042_30d0)?;
            let d = c.g[S3][0];
            let above = dtoa_r_float(c, callee::CMPDF2, d, five_ds, 0x0042_30dc)?;
            c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
            if (above as i64) <= 0 {
                return Ok(DtoaRStep::NoDigits);
            }
            c.cycles += 2;
            c.g[V0][0] = DTOA_R_CHAR_1;
            return Ok(DtoaRStep::OneDigit);
        }
    }
    c.cycles += 1;
    c.g[A1][0] = c.g[S2][0];
    Ok(DtoaRStep::SmallIntLoop)
}

/// `L = d / ds; d -= L * ds; *s++ = '0' + L;` at `i == ilim` round
/// (`d + d` against `ds`, ties to even); stop when `d *= 10` is 0 (the
/// remainder stays in a1, `ds` in s2).
pub(crate) fn dtoa_r_small_int_loop(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 19;
        c.g[A0][0] = c.g[S3][0];
        callee::DIVDF3.call(c, 0x0042_30fc)?;
        let q = c.g[V0][0];
        c.g[S1][0] = dtoa_r_float1(c, callee::FIXDFSI, q, 0x0042_3104)?;
        let l = c.g[S1][0];
        let fl = dtoa_r_float1(c, callee::FLOATSIDF, l, 0x0042_3110)?;
        let ds = c.g[S2][0];
        let l_ds = dtoa_r_float(c, callee::MULDF3, fl, ds, 0x0042_311c)?;
        let d = c.g[S3][0];
        c.g[A1][0] = dtoa_r_float(c, callee::SUBDF3, d, l_ds, 0x0042_3128)?;
        c.g[V0][0] = addu(c.g[S1][0], DTOA_R_CHAR_0);
        let digit = c.g[V0][0];
        dtoa_r_put(c, digit);
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        let last = c.g[S4][0] == c.g[V1][0];
        c.g[S5][0] = addu(c.g[S5][0], 1);
        if last {
            c.cycles += 8;
            c.g[A0][0] = c.g[A1][0];
            callee::ADDDF3.call(c, 0x0042_3148)?;
            c.g[S0][0] = c.g[V0][0];
            let (twice, ds) = (c.g[S0][0], c.g[S2][0]);
            let above = dtoa_r_float(c, callee::CMPDF2, twice, ds, 0x0042_3158)?;
            c.g[V1][0] = DTOA_R_CHAR_9;
            if (above as i64) > 0 {
                return Ok(DtoaRStep::BumpUp);
            }
            c.cycles += 5;
            let (twice, ds) = (c.g[S0][0], c.g[S2][0]);
            let unequal = dtoa_r_float(c, callee::CMPDF2, twice, ds, 0x0042_316c)?;
            c.g[V0][0] = c.g[S1][0] & 1;
            if unequal != 0 {
                return Ok(DtoaRStep::Ret1 { b_loaded: false });
            }
            c.cycles += 2;
            if c.g[V0][0] == 0 {
                c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
                return Ok(DtoaRStep::Ret1 { b_loaded: true });
            }
            return Ok(dtoa_r_nine_ahead(c));
        }
        c.cycles += 10;
        c.g[A0][0] = DTOA_R_TEN;
        callee::MULDF3.call(c, 0x0042_31d0)?;
        c.g[A1][0] = 0;
        c.g[A0][0] = c.g[V0][0];
        c.g[S3][0] = c.g[V0][0];
        callee::CMPDF2.call(c, 0x0042_31e0)?;
        let zero = c.g[V0][0] == 0;
        c.g[S4][0] = addu(c.g[S4][0], 1);
        if zero {
            return Ok(DtoaRStep::Ret1 { b_loaded: false });
        }
        c.cycles += 2;
        c.g[A1][0] = c.g[S2][0];
        if back_edge_unwinds(c, DTOA_R_HEAD_SMALL_INT) {
            return Err(Unwound);
        }
    }
}

/// `bump_up: while (*--s == '9') if (s == s0) { k++; *s = '0'; break; }
/// ++*s++;` then ret1 (`v1 = '9'`).
pub(crate) fn dtoa_r_bump_up(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 2;
    c.g[A0][0] = DTOA_R_CHAR_0;
    c.g[S5][0] = subu(c.g[S5][0], 1);
    dtoa_r_bump_up_loop(c)
}

/// The `bump_up` loop (head; `a0 = '0'`, `v1 = '9'`).
pub(crate) fn dtoa_r_bump_up_loop(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 3;
        let at = r32(c, S5);
        c.g[V0][0] = c.lb(at);
        let not_nine = c.g[V0][0] != c.g[V1][0];
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
        if not_nine {
            break;
        }
        c.cycles += 4;
        if c.g[S5][0] != c.g[V0][0] {
            c.g[S5][0] = subu(c.g[S5][0], 1);
            if back_edge_unwinds(c, DTOA_R_HEAD_BUMP_UP) {
                return Err(Unwound);
            }
            continue;
        }
        // All nines: k++, *s = '0' (made '1' below).
        c.cycles += 2;
        let (first, zero) = (r32(c, V0), c.g[A0][0]);
        c.sb(first, zero);
        c.g[FP][0] = addu(c.g[FP][0], 1);
        break;
    }
    c.cycles += 5;
    let at = r32(c, S5);
    c.g[V0][0] = addu(c.lbu(at), 1);
    let digit = c.g[V0][0];
    dtoa_r_put(c, digit);
    c.g[S5][0] = addu(c.g[S5][0], 1);
    Ok(DtoaRStep::Ret1 { b_loaded: false })
}

// ------------------------------------------------- the Bignum set-up

/// `m2 = b2` (s1), `m5 = b5` (s2), `mhi = mlo = 0`, `mode < 2` (s6); `mhi`
/// for leftright, the shared powers of 2, the 5s into `b` and `S`,
/// `spec_case`, the normalising shift and the `k_check` fix-up; then
/// `no_digits`, `one_digit` or the digit loops.
pub(crate) fn dtoa_r_bignum(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 8;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MODE);
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_LEFTRIGHT);
    c.g[S1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
    c.g[S6][0] = slt(c.g[A0][0], DTOA_R_MODE_BIG);
    c.g[S2][0] = dtoa_r_lw(c, DTOA_R_SLOT_B5);
    dtoa_r_sw(c, DTOA_R_SLOT_MLO, 0);
    dtoa_r_sw(c, DTOA_R_SLOT_MHI, 0);
    if c.g[V0][0] != 0 {
        dtoa_r_bignum_mhi(c)?;
    }
    dtoa_r_bignum_share_twos(c);
    dtoa_r_bignum_fives(c)?;
    dtoa_r_bignum_divisor(c)?;
    dtoa_r_bignum_spec_case(c);
    dtoa_r_bignum_normalise(c)?;
    dtoa_r_bignum_check_k(c)
}

/// leftright: `i` = the bits of `mhi` (s4) (mode < 2: `denorm ? be + 1075
/// : 1 + P - bbits`; else `ilim` with `m5`/`s5`/`b5` balanced against
/// `ilim - 1`), `b2 += i; s2 += i; mhi = i2b(1)` (`v1` = `be`).
pub(crate) fn dtoa_r_bignum_mhi(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 2;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_DENORM);
    if c.g[S6][0] != 0 {
        c.cycles += 2;
        c.g[S4][0] = addu(c.g[V1][0], DTOA_R_BIAS_P as u64);
        if c.g[A0][0] == 0 {
            c.cycles += 4;
            c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BBITS);
            c.g[V0][0] = DTOA_R_ONE_PLUS_P;
            c.g[S4][0] = subu(c.g[V0][0], c.g[V1][0]);
        }
        c.cycles += 1;
        c.g[A0][0] = c.g[S7][0];
    } else {
        // j = ilim - 1; if (m5 >= j) m5 -= j; else { s5 += j -= m5; b5 += j; m5 = 0; }
        c.cycles += 6;
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B5);
        c.g[S0][0] = subu(c.g[V0][0], 1);
        c.g[V0][0] = slt(c.g[V1][0], c.g[S0][0]);
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B5);
        if c.g[V0][0] == 0 {
            c.cycles += 2;
            c.g[S2][0] = subu(c.g[V1][0], c.g[S0][0]);
        } else {
            c.cycles += 7;
            c.g[S2][0] = 0;
            c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S5);
            c.g[S0][0] = subu(c.g[S0][0], c.g[A0][0]);
            c.g[A0][0] = addu(c.g[A0][0], c.g[S0][0]);
            c.g[V0][0] = addu(c.g[V0][0], c.g[S0][0]);
            let (b5, s5) = (c.g[A0][0], c.g[V0][0]);
            dtoa_r_sw(c, DTOA_R_SLOT_B5, b5);
            dtoa_r_sw(c, DTOA_R_SLOT_S5, s5);
        }
        // if ((i = ilim) < 0) { m2 -= i; i = 0; }
        c.cycles += 3;
        c.g[S4][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        c.g[A0][0] = c.g[S7][0];
        if (c.g[S4][0] as i64) < 0 {
            c.cycles += 3;
            c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
            c.g[S1][0] = subu(c.g[V1][0], c.g[S4][0]);
            c.g[S4][0] = 0;
            c.cycles += 1;
            c.g[A0][0] = c.g[S7][0];
        }
    }
    c.cycles += 9;
    c.g[A1][0] = 1;
    callee::I2B.call(c, 0x0042_3290)?;
    let mhi = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
    c.g[A0][0] = addu(c.g[A0][0], c.g[S4][0]);
    c.g[V0][0] = addu(c.g[V0][0], c.g[S4][0]);
    let (s2, b2) = (c.g[A0][0], c.g[V0][0]);
    dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
    dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
    Ok(())
}

/// `if (m2 > 0 && s2 > 0) { i = min(m2, s2); b2 -= i; m2 -= i; s2 -= i; }`.
pub(crate) fn dtoa_r_bignum_share_twos(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
    if (c.g[S1][0] as i64) <= 0 {
        return;
    }
    c.cycles += 2;
    c.g[S4][0] = c.g[V1][0];
    if (c.g[V1][0] as i64) <= 0 {
        return;
    }
    c.cycles += 8;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
    c.g[V0][0] = slt(c.g[S1][0], c.g[S4][0]);
    if c.g[V0][0] != 0 {
        c.g[S4][0] = c.g[S1][0];
    }
    c.g[V1][0] = subu(c.g[V1][0], c.g[S4][0]);
    c.g[A0][0] = subu(c.g[A0][0], c.g[S4][0]);
    let s2 = c.g[V1][0];
    dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
    c.g[S1][0] = subu(c.g[S1][0], c.g[S4][0]);
    let b2 = c.g[A0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
}

/// `if (b5 > 0)`: leftright multiplies `mhi` by `5^m5` and `b` by it, then
/// `b` by `5^(b5 - m5)`; otherwise `b = pow5mult(b, b5)`.
pub(crate) fn dtoa_r_bignum_fives(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 3;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B5);
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_LEFTRIGHT);
    if (c.g[V0][0] as i64) <= 0 {
        return Ok(());
    }
    c.cycles += 2;
    if c.g[V1][0] == 0 {
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
        c.cycles += 2;
        c.g[A0][0] = c.g[S7][0];
        c.g[A2][0] = dtoa_r_lw(c, DTOA_R_SLOT_B5);
    } else {
        c.cycles += 2;
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
        if (c.g[S2][0] as i64) > 0 {
            // mhi = pow5mult(mhi, m5); b1 = mult(mhi, b); Bfree(b); b = b1;
            c.cycles += 12;
            let m5 = c.g[S2][0];
            let mhi = dtoa_r_big_n(c, callee::POW5MULT, m5, 0x0042_3304)?;
            dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
            c.g[A0][0] = c.g[S7][0];
            c.g[A2][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
            c.g[A1][0] = mhi;
            callee::MULTIPLY.call(c, 0x0042_3318)?;
            c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
            c.g[A0][0] = c.g[S7][0];
            let b1 = c.g[V0][0];
            dtoa_r_sw(c, DTOA_R_SLOT_B, b1);
            callee::BFREE.call(c, 0x0042_3328)?;
        }
        c.cycles += 4;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B5);
        c.g[S0][0] = subu(c.g[A0][0], c.g[S2][0]);
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
        if c.g[S0][0] == 0 {
            return Ok(());
        }
        c.cycles += 3;
        c.g[A2][0] = c.g[S0][0];
        c.g[A0][0] = c.g[S7][0];
    }
    c.cycles += 3;
    callee::POW5MULT.call(c, 0x0042_3354)?;
    let b = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_B, b);
    Ok(())
}

/// `S = i2b(1); if (s5 > 0) S = pow5mult(S, s5)`.
pub(crate) fn dtoa_r_bignum_divisor(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 7;
    c.g[A0][0] = c.g[S7][0];
    c.g[A1][0] = 1;
    callee::I2B.call(c, 0x0042_3364)?;
    let s = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_BIG_S, s);
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S5);
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 4;
        let s5 = c.g[V0][0];
        let s = dtoa_r_big_n(c, callee::POW5MULT, s5, 0x0042_3380)?;
        dtoa_r_sw(c, DTOA_R_SLOT_BIG_S, s);
    }
    Ok(())
}

/// Modes 0/1: `spec_case` = `d` is a normalised power of 2 (then
/// `b2++, s2++`); leaves `v1 = s5`.
pub(crate) fn dtoa_r_bignum_spec_case(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_S5);
    if c.g[S6][0] == 0 {
        return;
    }
    c.cycles += 5;
    c.g[V0][0] = c.g[S3][0] & DTOA_R_MANTISSA;
    if c.g[V0][0] != 0 {
        dtoa_r_sw(c, DTOA_R_SLOT_SPEC_CASE, 0);
    } else {
        c.cycles += 5;
        c.g[V0][0] = dtoa_r_word0(c.g[S3][0]) & DTOA_R_EXP_MASK;
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            dtoa_r_sw(c, DTOA_R_SLOT_SPEC_CASE, 0);
        } else {
            c.cycles += 8;
            c.g[V0][0] = 1;
            c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
            c.g[V1][0] = addu(c.g[V1][0], DTOA_R_LOG2P as u64);
            dtoa_r_sw(c, DTOA_R_SLOT_SPEC_CASE, 1);
            c.g[A0][0] = addu(c.g[A0][0], DTOA_R_LOG2P as u64);
            let (b2, s2) = (c.g[V1][0], c.g[A0][0]);
            dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
            dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
        }
    }
    c.cycles += 1;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_S5);
}

/// Shift `b`, `S` (and `m2`) so `S`'s top word has 4 leading zero bits:
/// `i = ((s5 ? 32 - hi0bits(S->x[S->wds - 1]) : 1) + s2) & 0x1f` (taken
/// from 32 when not 0), then `b <<= b2`, `S <<= s2`.
pub(crate) fn dtoa_r_bignum_normalise(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 2;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
    if c.g[V1][0] != 0 {
        c.cycles += 9;
        let s = r32(c, A0);
        c.g[V0][0] = c.lw(s.wrapping_add(DTOA_R_BIGINT_WDS));
        c.g[V0][0] = addu(c.g[A0][0], sll(subu(c.g[V0][0], 1), 2));
        let top = r32(c, V0).wrapping_add(DTOA_R_BIGINT_X);
        c.g[A0][0] = c.lw(top);
        callee::HI0BITS.call(c, 0x0042_33fc)?;
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
        c.g[V0][0] = subu(c.g[V1][0], c.g[V0][0]);
    } else {
        c.cycles += 2;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
        c.g[V0][0] = addu(c.g[A0][0], 1);
    }
    c.cycles += 3;
    c.g[S4][0] = c.g[V0][0] & DTOA_R_WORD_BIT_MASK;
    c.g[V0][0] = DTOA_R_WORD_BITS;
    if c.g[S4][0] != 0 {
        c.cycles += 1;
        c.g[S4][0] = subu(c.g[V0][0], c.g[S4][0]);
    }
    c.cycles += 3;
    let over = slt(c.g[S4][0], DTOA_R_LEAD_ZEROS + 1) == 0;
    c.g[V0][0] = slt(c.g[S4][0], DTOA_R_LEAD_ZEROS);
    if over {
        // i > 4: i -= 4
        c.cycles += 9;
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
        c.g[S4][0] = subu(c.g[S4][0], DTOA_R_LEAD_ZEROS);
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
        c.g[S1][0] = addu(c.g[S1][0], c.g[S4][0]);
        c.g[V0][0] = addu(c.g[V0][0], c.g[S4][0]);
        c.g[V1][0] = addu(c.g[V1][0], c.g[S4][0]);
        let (s2, b2) = (c.g[V0][0], c.g[V1][0]);
        dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
        dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
    } else {
        c.cycles += 2;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
        if c.g[V0][0] != 0 {
            // i < 4: i += 28
            c.cycles += 7;
            c.g[S4][0] = addu(c.g[S4][0], (DTOA_R_WORD_BITS - DTOA_R_LEAD_ZEROS) as u64);
            c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
            c.g[S1][0] = addu(c.g[S1][0], c.g[S4][0]);
            c.g[A0][0] = addu(c.g[A0][0], c.g[S4][0]);
            c.g[V0][0] = addu(c.g[V0][0], c.g[S4][0]);
            let (s2, b2) = (c.g[A0][0], c.g[V0][0]);
            dtoa_r_sw(c, DTOA_R_SLOT_S2, s2);
            dtoa_r_sw(c, DTOA_R_SLOT_B2, b2);
        }
    }
    c.cycles += 3;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B2);
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
    if (c.g[V1][0] as i64) > 0 {
        c.cycles += 4;
        let b2 = c.g[V1][0];
        let b = dtoa_r_big_n(c, callee::LSHIFT, b2, 0x0042_348c)?;
        dtoa_r_sw(c, DTOA_R_SLOT_B, b);
    }
    c.cycles += 3;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_S2);
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
    if (c.g[A0][0] as i64) > 0 {
        c.cycles += 4;
        let s2 = c.g[A0][0];
        let s = dtoa_r_big_n(c, callee::LSHIFT, s2, 0x0042_34a8)?;
        dtoa_r_sw(c, DTOA_R_SLOT_BIG_S, s);
    }
    Ok(())
}

/// `if (k_check && cmp(b, S) < 0) { k--; b *= 10; mhi *= 10 (leftright);
/// ilim = ilim1; }`, then for `ilim <= 0 && mode > 2` no digits unless
/// `b > 5 * S` (one digit); else the digit loops (`a0` = leftright).
pub(crate) fn dtoa_r_bignum_check_k(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 3;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_K_CHECK);
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
    if c.g[V0][0] == 0 {
        c.cycles += 1;
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    } else {
        c.cycles += 4;
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
        callee::MCMP.call(c, 0x0042_34c0)?;
        let below = (c.g[V0][0] as i64) < 0;
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        if below {
            c.cycles += 9;
            let b = dtoa_r_lw(c, DTOA_R_SLOT_B);
            let b = dtoa_r_multadd(c, b, 10, 0x0042_34dc)?;
            c.g[FP][0] = subu(c.g[FP][0], 1);
            c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_LEFTRIGHT);
            dtoa_r_sw(c, DTOA_R_SLOT_B, b);
            if c.g[V1][0] != 0 {
                c.cycles += 6;
                let mhi = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
                let mhi = dtoa_r_multadd(c, mhi, 10, 0x0042_3500)?;
                dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
            }
            c.cycles += 2;
            c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM1);
            let ilim1 = c.g[A0][0];
            dtoa_r_sw(c, DTOA_R_SLOT_ILIM, ilim1);
            c.cycles += 1;
            c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        }
    }
    c.cycles += 2;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_LEFTRIGHT);
    if (c.g[V0][0] as i64) > 0 {
        return Ok(DtoaRStep::Digits);
    }
    c.cycles += 4;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MODE);
    c.g[V0][0] = slt(c.g[V1][0], DTOA_R_MODE_FCVT);
    if c.g[V0][0] != 0 {
        return Ok(DtoaRStep::Digits);
    }
    c.cycles += 3;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
    if (c.g[A0][0] as i64) < 0 {
        return Ok(DtoaRStep::NoDigits);
    }
    // if (cmp(b, S = multadd(S, 5, 0)) <= 0) goto no_digits;
    c.cycles += 10;
    c.g[A0][0] = c.g[S7][0];
    c.g[A2][0] = 5;
    c.g[A3][0] = 0;
    callee::MULTADD.call(c, 0x0042_3544)?;
    let s = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_BIG_S, s);
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
    c.g[A1][0] = s;
    callee::MCMP.call(c, 0x0042_3554)?;
    let above = (c.g[V0][0] as i64) > 0;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
    if above {
        return Ok(dtoa_r_one_char(c));
    }
    Ok(DtoaRStep::NoDigits)
}

/// `no_digits: k = -1 - ndigits; goto ret`.
pub(crate) fn dtoa_r_no_digits(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 3;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_NDIGITS);
    c.g[FP][0] = !c.g[V0][0];
    DtoaRStep::Ret
}

/// `one_digit: *s++ = '1'; k++; goto ret` (`v0 = '1'`, `v1 = s0`).
pub(crate) fn dtoa_r_one_digit(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 4;
    c.g[FP][0] = addu(c.g[FP][0], 1);
    c.g[S5][0] = addu(c.g[V1][0], 1);
    let (first, one) = (r32(c, V1), c.g[V0][0]);
    c.sb(first, one);
    DtoaRStep::Ret
}

// ------------------------------------------------- Bignum digits

/// `i = 1` (s4); without leftright the plain loop; else `mhi <<= m2`,
/// `mlo = mhi` (a copy shifted once more for `spec_case`), the low bit of
/// `word1(d)` in s6, and the shortest-digits loop.
pub(crate) fn dtoa_r_digits(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 2;
    c.g[S4][0] = 1;
    if c.g[A0][0] == 0 {
        return Ok(DtoaRStep::FixedLoop { scale: false });
    }
    c.cycles += 2;
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
    if (c.g[S1][0] as i64) > 0 {
        c.cycles += 4;
        let m2 = c.g[S1][0];
        let mhi = dtoa_r_big_n(c, callee::LSHIFT, m2, 0x0042_3598)?;
        dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
    }
    c.cycles += 4;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_SPEC_CASE);
    let mhi = c.g[V0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_MLO, mhi);
    if c.g[V1][0] != 0 {
        // mhi = Balloc(mhi->k); Bcopy(mhi, mlo); mhi = lshift(mhi, Log2P);
        c.cycles += 17;
        let mlo = r32(c, V0);
        c.g[A1][0] = c.lw(mlo.wrapping_add(DTOA_R_BIGINT_K));
        c.g[A0][0] = c.g[S7][0];
        callee::BALLOC.call(c, 0x0042_35b8)?;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MLO);
        let mlo = r32(c, A0);
        c.g[A2][0] = c.lw(mlo.wrapping_add(DTOA_R_BIGINT_WDS));
        let mhi = c.g[V0][0];
        dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
        c.g[A2][0] = sll(c.g[A2][0], 2);
        c.g[A0][0] = addu(mhi, DTOA_R_BIGINT_SIGN as u64);
        c.g[A2][0] = addu(c.g[A2][0], DTOA_R_BIGINT_COPY_HEADER as u64);
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MLO);
        c.g[A1][0] = addu(c.g[V0][0], DTOA_R_BIGINT_SIGN as u64);
        callee::MEMCPY.call(c, 0x0042_35dc)?;
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
        let mhi = dtoa_r_big_n(c, callee::LSHIFT, DTOA_R_LOG2P as u64, 0x0042_35ec)?;
        dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
    }
    c.cycles += 5;
    c.g[V0][0] = dtoa_r_word1(c.g[S3][0]);
    c.g[S4][0] = 1;
    c.g[S6][0] = c.g[V0][0] & 1;
    Ok(DtoaRStep::ShortestLoop { scale: false })
}

/// `for (i = 1;; i++)`: `dig = quorem(b, S) + '0'` (s3), `j = cmp(b, mlo)`
/// (s0), `j1 = delta->sign ? 1 : cmp(b, delta)` (s1) with `delta = diff(S,
/// mhi)`; stop at the shortest digits that round back to `d`, else store
/// the digit, round off after `ilim` digits or `b`, `mlo`, `mhi` times 10
/// (the head).
pub(crate) fn dtoa_r_shortest_loop(c: &mut Cpu, mut scale: bool) -> DtoaRFlow {
    loop {
        if scale {
            dtoa_r_shortest_scale(c)?;
        }
        scale = true;
        c.cycles += 16;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
        callee::QUOREM.call(c, 0x0042_368c)?;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
        c.g[S3][0] = addu(c.g[V0][0], DTOA_R_CHAR_0);
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MLO);
        callee::MCMP.call(c, 0x0042_369c)?;
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
        c.g[S0][0] = c.g[V0][0];
        c.g[A2][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
        c.g[A0][0] = c.g[S7][0];
        callee::MDIFF.call(c, 0x0042_36b0)?;
        c.g[S2][0] = c.g[V0][0];
        let delta = r32(c, S2);
        c.g[V0][0] = c.lw(delta.wrapping_add(DTOA_R_BIGINT_SIGN));
        let negative = c.g[V0][0] != 0;
        c.g[S1][0] = 1;
        if !negative {
            c.cycles += 4;
            c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
            c.g[A1][0] = c.g[S2][0];
            callee::MCMP.call(c, 0x0042_36cc)?;
            c.g[S1][0] = c.g[V0][0];
        }
        c.cycles += 5;
        c.g[A1][0] = c.g[S2][0];
        c.g[A0][0] = c.g[S7][0];
        callee::BFREE.call(c, 0x0042_36dc)?;
        c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MODE);
        match dtoa_r_shortest_digit(c)? {
            DtoaRDigit::Stored => return Ok(DtoaRStep::RetAfterDigit),
            DtoaRDigit::RoundNine => {
                c.cycles += 1;
                c.g[V1][0] = DTOA_R_CHAR_9;
                return Ok(dtoa_r_round_nine(c));
            }
            DtoaRDigit::RoundNineLoaded => return Ok(dtoa_r_round_nine(c)),
            DtoaRDigit::Next => {}
        }
        c.cycles += 4;
        let digit = c.g[S3][0];
        dtoa_r_put(c, digit);
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        let last = c.g[S4][0] == c.g[A0][0];
        c.g[S5][0] = addu(c.g[S5][0], 1);
        if last {
            c.cycles += 2;
            c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
            return Ok(DtoaRStep::RoundLast);
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_SHORTEST) {
            return Err(Unwound);
        }
    }
}

/// `b = multadd(b, 10, 0)`; `mlo = mhi = multadd(mhi, 10, 0)` when they
/// are one Bigint, else both; `i++`.
pub(crate) fn dtoa_r_shortest_scale(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 9;
    let b = dtoa_r_lw(c, DTOA_R_SLOT_B);
    let b = dtoa_r_multadd(c, b, 10, 0x0042_361c)?;
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MLO);
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
    let shared = c.g[V1][0] == c.g[A0][0];
    dtoa_r_sw(c, DTOA_R_SLOT_B, b);
    if shared {
        c.cycles += 8;
        let mhi = c.g[A0][0];
        let m = dtoa_r_multadd(c, mhi, 10, 0x0042_3640)?;
        dtoa_r_sw(c, DTOA_R_SLOT_MHI, m);
        dtoa_r_sw(c, DTOA_R_SLOT_MLO, m);
    } else {
        c.cycles += 12;
        let mlo = dtoa_r_lw(c, DTOA_R_SLOT_MLO);
        let mlo = dtoa_r_multadd(c, mlo, 10, 0x0042_3660)?;
        let mhi = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
        dtoa_r_sw(c, DTOA_R_SLOT_MLO, mlo);
        let mhi = dtoa_r_multadd(c, mhi, 10, 0x0042_3678)?;
        dtoa_r_sw(c, DTOA_R_SLOT_MHI, mhi);
    }
    c.cycles += 1;
    c.g[S4][0] = addu(c.g[S4][0], 1);
    Ok(())
}

/// The tests on `j` (s0) and `j1` (s1) after a digit (v0 = `mode`):
/// - `j1 == 0 && mode == 0 && !(word1(d) & 1)`: round to even on the tie;
/// - `j < 0 || (j == 0 && mode == 0 && even)`: `b <<= 1` and round the
///   digit by `cmp(b, S)` when `j1 > 0`;
/// - `j1 > 0`: the digit plus one;
/// - otherwise store the digit and go on.
pub(crate) fn dtoa_r_shortest_digit(c: &mut Cpu) -> Result<DtoaRDigit, Unwound> {
    'general: {
        if c.g[S1][0] != 0 {
            break 'general;
        }
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            break 'general;
        }
        c.cycles += 2;
        c.g[V1][0] = DTOA_R_CHAR_9;
        if c.g[S6][0] != 0 {
            break 'general;
        }
        c.cycles += 2;
        let nine = c.g[S3][0] == c.g[V1][0];
        c.g[V0][0] = slt(0, c.g[S0][0]);
        if nine {
            return Ok(DtoaRDigit::RoundNine);
        }
        // if (j > 0) dig++; *s++ = dig; goto ret;
        c.cycles += 3;
        c.g[S3][0] = addu(c.g[V0][0], c.g[S3][0]);
        let digit = c.g[S3][0];
        dtoa_r_put(c, digit);
        return Ok(DtoaRDigit::Stored);
    }
    c.cycles += 2;
    let low = 'low: {
        if (c.g[S0][0] as i64) < 0 {
            break 'low true;
        }
        c.cycles += 2;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MODE);
        if c.g[S0][0] != 0 {
            break 'low false;
        }
        c.cycles += 2;
        if c.g[A0][0] != 0 {
            break 'low false;
        }
        c.cycles += 2;
        c.g[S6][0] == 0
    };
    if !low {
        c.cycles += 2;
        c.g[V0][0] = DTOA_R_CHAR_9;
        if (c.g[S1][0] as i64) <= 0 {
            return Ok(DtoaRDigit::Next);
        }
        // j1 > 0: if (dig == '9') goto round_9_up; *s++ = dig + 1; goto ret;
        c.cycles += 2;
        let nine = c.g[S3][0] == c.g[V0][0];
        c.g[V0][0] = addu(c.g[S3][0], 1);
        if nine {
            return Ok(DtoaRDigit::RoundNine);
        }
        c.cycles += 2;
        let digit = c.g[V0][0];
        dtoa_r_put(c, digit);
        return Ok(DtoaRDigit::Stored);
    }
    c.cycles += 2;
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
    if (c.g[S1][0] as i64) > 0 {
        // b = lshift(b, 1); j1 = cmp(b, S);
        // if ((j1 > 0 || (j1 == 0 && dig & 1)) && dig++ == '9') goto round_9_up;
        c.cycles += 10;
        let b = dtoa_r_big_n(c, callee::LSHIFT, 1, 0x0042_373c)?;
        dtoa_r_sw(c, DTOA_R_SLOT_B, b);
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
        c.g[A0][0] = b;
        callee::MCMP.call(c, 0x0042_374c)?;
        c.g[S1][0] = c.g[V0][0];
        if (c.g[S1][0] as i64) > 0 {
            c.g[S3][0] = addu(c.g[S3][0], 1);
        } else {
            c.cycles += 2;
            if c.g[S1][0] != 0 {
                let digit = c.g[S3][0];
                dtoa_r_put(c, digit);
                return Ok(DtoaRDigit::Stored);
            }
            c.cycles += 3;
            c.g[V0][0] = c.g[S3][0] & 1;
            if c.g[V0][0] == 0 {
                let digit = c.g[S3][0];
                dtoa_r_put(c, digit);
                return Ok(DtoaRDigit::Stored);
            }
            c.cycles += 1;
            c.g[S3][0] = addu(c.g[S3][0], 1);
        }
        c.cycles += 3;
        c.g[V0][0] = DTOA_R_CHAR_9 + 1;
        let overflow = c.g[S3][0] == c.g[V0][0];
        c.g[V1][0] = DTOA_R_CHAR_9;
        if overflow {
            return Ok(DtoaRDigit::RoundNineLoaded);
        }
    }
    c.cycles += 2;
    let digit = c.g[S3][0];
    dtoa_r_put(c, digit);
    Ok(DtoaRDigit::Stored)
}

/// `round_9_up: *s++ = '9'; goto roundoff` (`v1 = '9'`).
pub(crate) fn dtoa_r_round_nine(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 3;
    let nine = c.g[V1][0];
    dtoa_r_put(c, nine);
    c.g[S5][0] = addu(c.g[S5][0], 1);
    c.cycles += 1;
    c.g[S5][0] = subu(c.g[S5][0], 1);
    DtoaRStep::RoundOff
}

/// `for (i = 1;; i++) { *s++ = dig = quorem(b, S) + '0'; if (i >= ilim)
/// break; b = multadd(b, 10, 0); }` (the multiply is the head).
pub(crate) fn dtoa_r_fixed_loop(c: &mut Cpu, mut scale: bool) -> DtoaRFlow {
    loop {
        if scale {
            c.cycles += 7;
            let b = dtoa_r_lw(c, DTOA_R_SLOT_B);
            let b = dtoa_r_multadd(c, b, 10, 0x0042_37dc)?;
            c.g[S4][0] = addu(c.g[S4][0], 1);
            dtoa_r_sw(c, DTOA_R_SLOT_B, b);
        }
        scale = true;
        c.cycles += 9;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
        callee::QUOREM.call(c, 0x0042_37f0)?;
        c.g[S3][0] = addu(c.g[V0][0], DTOA_R_CHAR_0);
        c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_ILIM);
        let digit = c.g[S3][0];
        dtoa_r_put(c, digit);
        c.g[V0][0] = slt(c.g[S4][0], c.g[V1][0]);
        c.g[S5][0] = addu(c.g[S5][0], 1);
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
            return Ok(DtoaRStep::RoundLast);
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_FIXED) {
            return Err(Unwound);
        }
    }
}

/// "Round off last digit": `b = lshift(b, 1); j = cmp(b, S)`; roundoff when
/// `j > 0 || (j == 0 && dig & 1)`, else strip trailing zeros (`a1 = b`).
pub(crate) fn dtoa_r_round_last(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 10;
    let b = dtoa_r_big_n(c, callee::LSHIFT, 1, 0x0042_3818)?;
    dtoa_r_sw(c, DTOA_R_SLOT_B, b);
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
    c.g[A0][0] = b;
    callee::MCMP.call(c, 0x0042_3828)?;
    c.g[S0][0] = c.g[V0][0];
    if (c.g[S0][0] as i64) > 0 {
        c.g[S5][0] = subu(c.g[S5][0], 1);
        return Ok(DtoaRStep::RoundOff);
    }
    c.cycles += 2;
    c.g[V1][0] = DTOA_R_CHAR_0;
    if c.g[S0][0] != 0 {
        c.cycles += 1;
        c.g[S5][0] = subu(c.g[S5][0], 1);
        return Ok(DtoaRStep::TrimZeros);
    }
    c.cycles += 3;
    c.g[V0][0] = c.g[S3][0] & 1;
    if c.g[V0][0] == 0 {
        c.g[S5][0] = subu(c.g[S5][0], 1);
        return Ok(DtoaRStep::TrimZeros);
    }
    c.cycles += 1;
    c.g[S5][0] = subu(c.g[S5][0], 1);
    Ok(DtoaRStep::RoundOff)
}

/// `roundoff: while (*--s == '9') if (s == s0) { k++; *s++ = '1'; goto
/// ret; } ++*s++;` (s5 already at the last digit).
pub(crate) fn dtoa_r_round_off(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 4;
    c.g[V1][0] = DTOA_R_CHAR_9;
    let at = r32(c, S5);
    c.g[V0][0] = c.lb(at);
    if c.g[V0][0] != c.g[V1][0] {
        c.g[V0][0] = c.lbu(at);
        return Ok(dtoa_r_round_bump(c));
    }
    c.cycles += 1;
    dtoa_r_round_off_loop(c)
}

/// The `roundoff` loop (head; `v1 = '9'`).
pub(crate) fn dtoa_r_round_off_loop(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 3;
        c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
        let at_start = c.g[S5][0] == c.g[A0][0];
        c.g[S5][0] = subu(c.g[S5][0], 1);
        if at_start {
            c.cycles += 6;
            c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
            c.g[V0][0] = DTOA_R_CHAR_1;
            c.g[FP][0] = addu(c.g[FP][0], 1);
            let (first, one) = (r32(c, V1), c.g[V0][0]);
            c.sb(first, one);
            c.g[S5][0] = addu(c.g[V1][0], 1);
            return Ok(DtoaRStep::Ret);
        }
        c.cycles += 4;
        let at = r32(c, S5);
        c.g[V0][0] = c.lb(at);
        if c.g[V0][0] != c.g[V1][0] {
            c.cycles += 1;
            c.g[V0][0] = c.lbu(at);
            return Ok(dtoa_r_round_bump(c));
        }
        if back_edge_unwinds(c, DTOA_R_HEAD_ROUND_OFF) {
            return Err(Unwound);
        }
    }
}

/// `++*s++` (the digit in v0).
pub(crate) fn dtoa_r_round_bump(c: &mut Cpu) -> DtoaRStep {
    c.cycles += 3;
    c.g[V0][0] = addu(c.g[V0][0], 1);
    let digit = c.g[V0][0];
    dtoa_r_put(c, digit);
    DtoaRStep::RetAfterDigit
}

/// `while (*--s == '0'); s++;` (head; `v1 = '0'`, s5 at the last digit).
pub(crate) fn dtoa_r_trim_zeros(c: &mut Cpu) -> DtoaRFlow {
    loop {
        c.cycles += 7;
        let at = r32(c, S5);
        c.g[V0][0] = c.lb(at);
        if c.g[V0][0] != c.g[V1][0] {
            break;
        }
        c.g[S5][0] = subu(c.g[S5][0], 1);
        if back_edge_unwinds(c, DTOA_R_HEAD_TRIM_ZEROS) {
            return Err(Unwound);
        }
    }
    Ok(DtoaRStep::RetAfterDigit)
}

// ------------------------------------------------- return

/// `ret: Bfree(S); if (mhi) { if (mlo && mlo != mhi) Bfree(mlo); Bfree(mhi); }`.
pub(crate) fn dtoa_r_ret(c: &mut Cpu) -> DtoaRFlow {
    c.cycles += 6;
    c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_BIG_S);
    c.g[A0][0] = c.g[S7][0];
    callee::BFREE.call(c, 0x0042_38d8)?;
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_MLO);
    if c.g[A0][0] != 0 {
        c.cycles += 2;
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            let shared = c.g[V0][0] == c.g[A0][0];
            c.g[A1][0] = c.g[V0][0];
            if !shared {
                c.cycles += 2;
                c.g[A0][0] = c.g[S7][0];
                callee::BFREE.call(c, 0x0042_38fc)?;
            }
            c.cycles += 1;
            c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_MHI);
        }
        c.cycles += 2;
        c.g[A0][0] = c.g[S7][0];
        callee::BFREE.call(c, 0x0042_3908)?;
    }
    Ok(DtoaRStep::Ret1 { b_loaded: false })
}

/// `ret1: Bfree(b); *s = 0; *decpt = k + 1; if (rve) *rve = s; return s0`
/// (`a1 = b` already when `b_loaded`).
pub(crate) fn dtoa_r_ret1(c: &mut Cpu, b_loaded: bool) -> DtoaRFlow {
    if !b_loaded {
        c.cycles += 1;
        c.g[A1][0] = dtoa_r_lw(c, DTOA_R_SLOT_B);
    }
    c.cycles += 9;
    c.g[A0][0] = c.g[S7][0];
    callee::BFREE.call(c, 0x0042_3914)?;
    dtoa_r_put(c, 0);
    c.g[V0][0] = addu(c.g[FP][0], 1);
    c.g[V1][0] = dtoa_r_lw(c, DTOA_R_SLOT_DECPT);
    let (decpt, point) = (r32(c, V1), c.g[V0][0]);
    c.sw(decpt, point);
    c.g[A0][0] = dtoa_r_lw(c, DTOA_R_SLOT_RVE);
    if c.g[A0][0] != 0 {
        let (rve, end) = (r32(c, A0), c.g[S5][0]);
        c.sw(rve, end);
    }
    c.cycles += 1;
    c.g[V0][0] = dtoa_r_lw(c, DTOA_R_SLOT_DIGITS);
    Ok(dtoa_r_epilogue(c))
}

// ---------------------------------------------------------------------------
// 0x0041b728 _vfprintf_r

/// Entry of `_vfprintf_r`; every other address inside it resumes the
/// generated body.
pub(crate) const VFPRINTF_R_ENTRY: u32 = 0x0041_b728;

/// First address past `_vfprintf_r` (for `jump_out`).
pub(crate) const VFPRINTF_R_END: u32 = 0x0041_c788;

/// Stack frame size.
pub(crate) const VFPRINTF_R_FRAME: u32 = 0x250;

/// Callee-saved registers and their quadword slots.
pub(crate) const VFPRINTF_R_SAVED: [(usize, u32); 9] = [
    (S0, 0x240),
    (S1, 0x230),
    (S2, 0x220),
    (S3, 0x210),
    (S4, 0x200),
    (S5, 0x1f0),
    (S6, 0x1e0),
    (S7, 0x1d0),
    (FP, 0x1c0),
];

/// Saved `ra`.
pub(crate) const VFPRINTF_R_SLOT_RA: u32 = 0x1b0;

// Frame slots (offsets from `sp`).
/// One-character fields (`%c`, an unknown conversion) and the output of the
/// thousands grouping of a decimal.
pub(crate) const VFPRINTF_R_SLOT_BUF: u32 = 0x10;

/// Integer digits are written backwards from here.
pub(crate) const VFPRINTF_R_SLOT_NUM_END: u32 = 0x16c;

/// The `0x`/`0X` prefix (two bytes).
pub(crate) const VFPRINTF_R_SLOT_PREFIX: u32 = 0x170;

/// The second prefix byte (the conversion character).
pub(crate) const VFPRINTF_R_SLOT_PREFIX_X: u32 = VFPRINTF_R_SLOT_PREFIX + 1;

/// `wchar_t` converted from the format by `_mbtowc_r` (read as a halfword).
pub(crate) const VFPRINTF_R_SLOT_WC: u32 = 0x180;

/// Sign character: `'-'`, `'+'`, `' '` or 0.
pub(crate) const VFPRINTF_R_SLOT_SIGN: u32 = 0x182;

/// `mbstate_t` for `_mbtowc_r`.
pub(crate) const VFPRINTF_R_SLOT_MBSTATE: u32 = 0x184;

/// Length of the converted string (`size`).
pub(crate) const VFPRINTF_R_SLOT_SIZE: u32 = 0x188;

/// Characters written so far (the return value).
pub(crate) const VFPRINTF_R_SLOT_RET: u32 = 0x18c;

/// Field width.
pub(crate) const VFPRINTF_R_SLOT_WIDTH: u32 = 0x190;

/// Precision of an integer conversion (`dprec`; 0 for the others).
pub(crate) const VFPRINTF_R_SLOT_DPREC: u32 = 0x194;

/// Width of the field without padding: `max(size, dprec)` plus sign/prefix.
pub(crate) const VFPRINTF_R_SLOT_REALSZ: u32 = 0x198;

/// Digit table of a hex conversion.
pub(crate) const VFPRINTF_R_SLOT_XDIGS: u32 = 0x19c;

/// `flags & LEFT`, kept for the trailing padding.
pub(crate) const VFPRINTF_R_SLOT_LEFT: u32 = 0x1a0;

/// `&wc` and `&mbstate`, reloaded for every `_mbtowc_r` call.
pub(crate) const VFPRINTF_R_SLOT_PWC: u32 = 0x1a4;

pub(crate) const VFPRINTF_R_SLOT_PMBSTATE: u32 = 0x1a8;

// `FILE` fields (the file is in `s1`).
pub(crate) const VFPRINTF_R_FILE_P: u32 = 0x0;

pub(crate) const VFPRINTF_R_FILE_W: u32 = 0x8;

pub(crate) const VFPRINTF_R_FILE_FLAGS: u32 = 0xc;

pub(crate) const VFPRINTF_R_FILE_FD: u32 = 0xe;

pub(crate) const VFPRINTF_R_FILE_BF_SIZE: u32 = 0x14;

/// `__SSTR`: a string buffer (sprintf), filled in place; any other file
/// goes through `vfprintf_BufferedWrite`.
pub(crate) const VFPRINTF_R_SSTR: u64 = 0x200;

/// `'L'`: long double (parsed, never read).
pub(crate) const VFPRINTF_R_LONGDBL: u64 = 0x8;

/// `flags & (LEFT | ZEROPAD)`, kept in `s7` once the field is formatted;
/// it equals `ZEROPAD` for a zero-padded right-justified field.
pub(crate) const VFPRINTF_R_PADDING: u64 = LEFT | ZEROPAD;

// Integer bases (`s2`).
pub(crate) const VFPRINTF_R_OCT: u64 = 0;

pub(crate) const VFPRINTF_R_DEC: u64 = 1;

pub(crate) const VFPRINTF_R_HEX: u64 = 2;

/// Each `va_list` argument takes one 8-byte slot.
pub(crate) const VFPRINTF_R_ARG_SLOT: u32 = 8;

/// Padding is written 16 characters at a time.
pub(crate) const VFPRINTF_R_PAD_CHUNK: u32 = 16;

/// `_impure_ptr`, the reent handed to `_mbtowc_r`.
pub(crate) const VFPRINTF_R_IMPURE_PTR: u32 = 0x0045_4944;

/// The byte limit handed to `_mbtowc_r` (newlib passes `MB_CUR_MAX` there).
pub(crate) const VFPRINTF_R_MB_CUR_MAX: u32 = 0x0045_5140;

/// `lui 0x4a`: the high half the read-only tables below are addressed from.
pub(crate) const VFPRINTF_R_RODATA_HI: u32 = 0x004a_0000;

/// The conversion jump table (one word per character `' '..='x'`).
pub(crate) const VFPRINTF_R_SPEC_TABLE: u32 = VFPRINTF_R_RODATA_HI - 0x5bd0;

pub(crate) const VFPRINTF_R_SPEC_FIRST: u32 = b' ' as u32;

pub(crate) const VFPRINTF_R_SPEC_COUNT: u64 = 0x59;

/// 16 blanks / 16 zeros for padding.
pub(crate) const VFPRINTF_R_BLANKS: u32 = VFPRINTF_R_RODATA_HI - 0x5c50;

pub(crate) const VFPRINTF_R_ZEROS: u32 = VFPRINTF_R_RODATA_HI - 0x5c40;

/// `"0123456789abcdef"` / `"0123456789ABCDEF"`.
pub(crate) const VFPRINTF_R_DIGITS_LOWER: u32 = VFPRINTF_R_RODATA_HI - 0x5c30;

pub(crate) const VFPRINTF_R_DIGITS_UPPER: u32 = VFPRINTF_R_RODATA_HI - 0x5c10;

/// `"(null)"` for a null `%s`.
pub(crate) const VFPRINTF_R_NULL_STR: u32 = VFPRINTF_R_RODATA_HI - 0x5c18;

/// `"bug in vfprintf: bad base"`.
pub(crate) const VFPRINTF_R_BAD_BASE: u32 = VFPRINTF_R_RODATA_HI - 0x5bf8;

/// The doubles 1.0 (the `%g` exponent of zero) and -4.0.
pub(crate) const VFPRINTF_R_DOUBLE_ONE: u64 = 0x3ff0_0000_0000_0000;

pub(crate) const VFPRINTF_R_DOUBLE_MINUS_FOUR: u64 = 0xc010_0000_0000_0000;

// Back-edge heads (event checks).
pub(crate) const VFPRINTF_R_HEAD_FORMAT: u32 = 0x0041_b780;

pub(crate) const VFPRINTF_R_HEAD_SCAN: u32 = 0x0041_b788;

pub(crate) const VFPRINTF_R_HEAD_READ: u32 = 0x0041_b8a4;

pub(crate) const VFPRINTF_R_HEAD_ADVANCE: u32 = 0x0041_b8a8;

pub(crate) const VFPRINTF_R_HEAD_DISPATCH: u32 = 0x0041_b8ac;

pub(crate) const VFPRINTF_R_HEAD_PREC_DIGITS: u32 = 0x0041_b968;

pub(crate) const VFPRINTF_R_HEAD_WIDTH_DIGITS: u32 = 0x0041_b9b0;

pub(crate) const VFPRINTF_R_HEAD_OCT: u32 = 0x0041_bdf0;

pub(crate) const VFPRINTF_R_HEAD_DEC: u32 = 0x0041_be40;

pub(crate) const VFPRINTF_R_HEAD_HEX: u32 = 0x0041_be98;

/// Return addresses of one inlined write (the `__sfvwrite` fast path):
/// copying the run, filling the rest of the buffer, `vfprintf_BufferedWrite`.
#[derive(Clone, Copy)]
pub(crate) struct VfprintfRWrite {
    copy: u32,
    fill: u32,
    buffered: u32,
}

pub(crate) const VFPRINTF_R_LITERAL_WRITE: VfprintfRWrite = VfprintfRWrite {
    copy: 0x0041_b7f8,
    fill: 0x0041_b820,
    buffered: 0x0041_b85c,
};

/// One of the four padding loops; they differ in the table, the registers
/// gcc gave the inline 16-byte copy, and whether a register holds 1 for the
/// `_file` fix-up.
pub(crate) struct VfprintfRPad {
    table: u32,
    setup_cycles: u64,
    one: Option<usize>,
    chunk_base: usize,
    chunk_regs: [usize; 2],
    head: u32,
    chunk_copy: u32,
    chunk_buffered: u32,
    rest: VfprintfRWrite,
}

/// Blanks before a right-justified field.
pub(crate) const VFPRINTF_R_PAD_BLANKS_BEFORE: VfprintfRPad = VfprintfRPad {
    table: VFPRINTF_R_BLANKS,
    setup_cycles: 2,
    one: None,
    chunk_base: A2,
    chunk_regs: [V1, A0],
    head: 0x0041_bfb0,
    chunk_copy: 0x0041_c018,
    chunk_buffered: 0x0041_c054,
    rest: VfprintfRWrite {
        copy: 0x0041_c090,
        fill: 0x0041_c0b8,
        buffered: 0x0041_c0f4,
    },
};

/// Zeros up to the width (`%0`).
pub(crate) const VFPRINTF_R_PAD_ZEROS_WIDTH: VfprintfRPad = VfprintfRPad {
    table: VFPRINTF_R_ZEROS,
    setup_cycles: 3,
    one: Some(S5),
    chunk_base: V1,
    chunk_regs: [A0, A1],
    head: 0x0041_c250,
    chunk_copy: 0x0041_c2b8,
    chunk_buffered: 0x0041_c2ec,
    rest: VfprintfRWrite {
        copy: 0x0041_c328,
        fill: 0x0041_c350,
        buffered: 0x0041_c38c,
    },
};

/// Zeros up to the precision of an integer.
pub(crate) const VFPRINTF_R_PAD_ZEROS_PREC: VfprintfRPad = VfprintfRPad {
    table: VFPRINTF_R_ZEROS,
    setup_cycles: 2,
    one: Some(S5),
    chunk_base: A0,
    chunk_regs: [A1, A2],
    head: 0x0041_c3b0,
    chunk_copy: 0x0041_c418,
    chunk_buffered: 0x0041_c44c,
    rest: VfprintfRWrite {
        copy: 0x0041_c488,
        fill: 0x0041_c4b0,
        buffered: 0x0041_c4ec,
    },
};

/// Blanks after a left-justified field.
pub(crate) const VFPRINTF_R_PAD_BLANKS_AFTER: VfprintfRPad = VfprintfRPad {
    table: VFPRINTF_R_BLANKS,
    setup_cycles: 3,
    one: Some(S4),
    chunk_base: A2,
    chunk_regs: [V1, A0],
    head: 0x0041_c5b0,
    chunk_copy: 0x0041_c618,
    chunk_buffered: 0x0041_c64c,
    rest: VfprintfRWrite {
        copy: 0x0041_c688,
        fill: 0x0041_c6b0,
        buffered: 0x0041_c6ec,
    },
};

/// How the literal run before a conversion ended.
pub(crate) enum VfprintfRLiteralEnd {
    /// A `%`: parse the conversion.
    Conversion,
    /// The end of the format (`v0` holds the file flags).
    EndOfFormat,
    /// A full string buffer: return the count (`v0`) at once.
    BufferFull,
}

/// Where the conversion parser continues after a flag or modifier.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum VfprintfRParse {
    /// Read the next format character, then advance.
    ReadChar,
    /// The character is already in `s6`: advance past it.
    Advance,
    /// `s6` holds a character the pointer is already past: dispatch it.
    Dispatch,
}

impl VfprintfRParse {
    fn head(self) -> u32 {
        match self {
            VfprintfRParse::ReadChar => VFPRINTF_R_HEAD_READ,
            VfprintfRParse::Advance => VFPRINTF_R_HEAD_ADVANCE,
            VfprintfRParse::Dispatch => VFPRINTF_R_HEAD_DISPATCH,
        }
    }
}

/// What a conversion produced.
pub(crate) enum VfprintfRConverted {
    /// A string at `s4` of `size` characters to pad and write.
    Field,
    /// `%n` stored the count.
    Stored,
    /// A NUL after the `%`: the format ends.
    EndOfFormat,
}

/// The outcome of one conversion-table arm.
pub(crate) enum VfprintfRSpec {
    Next(VfprintfRParse),
    Done(VfprintfRConverted),
}

/// `int _vfprintf_r(struct _reent *r, FILE *fp, const char *fmt, va_list ap)`
/// (0x41b728): newlib's printf engine as this build has it. Copies the
/// literal runs of `fmt`, parses each `%` conversion (flags, width,
/// precision, length) and formats its argument from `ap` (8-byte slots):
/// integers in octal, decimal or hex, `%c`, `%s`, `%p`, `%n`, and floats
/// through `vfprintf_FloatToStr` (`%g` picks `%e` or `%f` from `log10|x|`).
/// Then it pads the field, writes the sign or `0x` prefix and the digits. A
/// `__SSTR` file (sprintf) is filled in place; any other goes through
/// `vfprintf_BufferedWrite` and is flushed at the end. Returns the number of
/// characters, or `_bf._size` once a string buffer is full.
///
/// Entered anywhere but its start, it resumes in the generated body.
pub fn vfprintf_r(c: &mut Cpu) {
    use VfprintfRConverted::{EndOfFormat, Field, Stored};
    if c.pc != VFPRINTF_R_ENTRY {
        return vfprintf_r_resume(c);
    }
    guest(c, |c| {
        vfprintf_r_prologue(c)?;
        loop {
            // The next literal run starts at `fmt`; it ends at a '%'.
            c.cycles += 2;
            c.g[S4][0] = c.g[FP][0];
            c.g[S2][0] = b'%' as u64;
            vfprintf_r_scan_literal(c)?;
            vfprintf_r_write_literal(c)?;
            match vfprintf_r_literal_end(c) {
                VfprintfRLiteralEnd::Conversion => {}
                VfprintfRLiteralEnd::EndOfFormat => return vfprintf_r_finish(c),
                VfprintfRLiteralEnd::BufferFull => {
                    vfprintf_r_epilogue(c);
                    return Ok(());
                }
            }
            match vfprintf_r_conversion(c)? {
                Field => vfprintf_r_emit(c)?,
                Stored => {}
                EndOfFormat => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
                    return vfprintf_r_finish(c);
                }
            }
            vfprintf_r_back_edge(c, VFPRINTF_R_HEAD_FORMAT);
        }
    })
}

/// Native resume of `vfprintf_r` (converted from the `entries` body): any entry
/// other than 0x0041b728, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn vfprintf_r_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0041b728 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x250));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x230));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.g[S3][0] = c.g[A3][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x240));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x220));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x1b0), c.g[RA][0]);
                    c.g[RA][0] = sx(0x0041b764);
                    c.g[FP][0] = c.g[A2][0];
                    Callee {
                        addr: 0x0041ec48,
                        f: ee::s15::localeconv,
                    }
                    .call(c, 0x0041b764)?;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x180));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a4), c.g[V0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a8), c.g[V1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x184), 0u64);
                    pc = 0x0041b780;
                    continue;
                }
                0x0041b780 => {
                    c.cycles += 2;
                    c.g[S4][0] = c.g[FP][0];
                    c.g[S2][0] = 0x25;
                    pc = 0x0041b788;
                    continue;
                }
                0x0041b788 => {
                    c.cycles += 11;
                    c.g[A1][0] = 0x450000;
                    c.g[A2][0] = 0x450000;
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4944));
                    c.g[A3][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x5140));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                    c.g[A2][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x0041b7a8);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                    Callee {
                        addr: 0x00418958,
                        f: ee::s15::_mbtowc_r,
                    }
                    .call(c, 0x0041b7a8)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = c.lhu((c.g[SP][0] as u32).wrapping_add(0x180));
                    if t {
                        pc = 0x0041b7c0;
                        continue;
                    }
                    pc = 0x0041b7b4;
                    continue;
                }
                0x0041b7b4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != c.g[S2][0];
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    if t {
                        if back_edge_unwinds(c, 0x0041b788) {
                            return Ok(());
                        }
                        pc = 0x0041b788;
                        continue;
                    }
                    pc = 0x0041b7bc;
                    continue;
                }
                0x0041b7bc => {
                    c.cycles += 1;
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x1));
                    pc = 0x0041b7c0;
                    continue;
                }
                0x0041b7c0 => {
                    c.cycles += 3;
                    c.g[S2][0] = sx((c.g[FP][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                    let t = c.g[S2][0] == 0u64;

                    if t {
                        pc = 0x0041b868;
                        continue;
                    }
                    pc = 0x0041b7cc;
                    continue;
                }
                0x0041b7cc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041b838;
                        continue;
                    }
                    pc = 0x0041b7dc;
                    continue;
                }
                0x0041b7dc => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        pc = 0x0041b814;
                        continue;
                    }
                    pc = 0x0041b7ec;
                    continue;
                }
                0x0041b7ec => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041b7f8);
                    c.g[A2][0] = c.g[S2][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041b7f8)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S2][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041b85c;
                        continue;
                    }
                    pc = 0x0041b814;
                    continue;
                }
                0x0041b814 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041b820);
                    c.g[A1][0] = c.g[S4][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041b820)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041b85c;
                        continue;
                    }
                    pc = 0x0041b838;
                    continue;
                }
                0x0041b838 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041b84c;
                        continue;
                    }
                    pc = 0x0041b840;
                    continue;
                }
                0x0041b840 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041b84c;
                    continue;
                }
                0x0041b84c => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0041b85c);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041b85c)?;
                    pc = 0x0041b85c;
                    continue;
                }
                0x0041b85c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), c.g[V0][0]);
                    pc = 0x0041b868;
                    continue;
                }
                0x0041b868 => {
                    c.cycles += 2;

                    if (c.g[S0][0] as i64) <= 0 {
                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c734;
                        continue;
                    }
                    pc = 0x0041b870;
                    continue;
                }
                0x0041b870 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));

                    if (c.g[V0][0] as i64) > 0 {
                        c.sb((c.g[SP][0] as u32).wrapping_add(0x182), 0u64);
                        pc = 0x0041b890;
                        continue;
                    }
                    pc = 0x0041b87c;
                    continue;
                }
                0x0041b87c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0041c758;
                        continue;
                    }
                    pc = 0x0041b88c;
                    continue;
                }
                0x0041b88c => {
                    c.cycles += 1;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), 0u64);
                    pc = 0x0041b890;
                    continue;
                }
                0x0041b890 => {
                    c.cycles += 5;
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x194), 0u64);
                    c.g[S5][0] = 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), 0u64);
                    c.g[S7][0] = 0xffffffffffffffff;
                    pc = 0x0041b8a4;
                    continue;
                }
                0x0041b8a4 => {
                    c.cycles += 1;
                    c.g[S6][0] = c.lb(c.g[FP][0] as u32);
                    pc = 0x0041b8a8;
                    continue;
                }
                0x0041b8a8 => {
                    c.cycles += 1;
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    pc = 0x0041b8ac;
                    continue;
                }
                0x0041b8ac => {
                    c.cycles += 4;
                    c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x20));
                    c.g[V0][0] = (c.g[V1][0] < 0x59u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x0041bf28;
                        continue;
                    }
                    pc = 0x0041b8bc;
                    continue;
                }
                0x0041b8bc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5bd0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0041b8d4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lb((c.g[SP][0] as u32).wrapping_add(0x182));

                    if c.g[V0][0] != 0u64 {
                        c.g[S6][0] = c.lb(c.g[FP][0] as u32);
                        if back_edge_unwinds(c, 0x0041b8a8) {
                            return Ok(());
                        }
                        pc = 0x0041b8a8;
                        continue;
                    }
                    pc = 0x0041b8e0;
                    continue;
                }
                0x0041b8e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x20;
                    let t = true;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b8ec;
                    continue;
                }
                0x0041b8ec => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x1;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b8f4;
                    continue;
                }
                0x0041b8f4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x200;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b8fc;
                    continue;
                }
                0x0041b8fc => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), c.g[V1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b90c;
                    continue;
                }
                0x0041b90c => {
                    c.cycles += 2;
                    c.g[V1][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), c.g[V1][0]);
                    pc = 0x0041b914;
                    continue;
                }
                0x0041b914 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x4;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b91c;
                    continue;
                }
                0x0041b91c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x2b;
                    let t = true;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b928;
                    continue;
                }
                0x0041b928 => {
                    c.cycles += 4;
                    c.g[S6][0] = c.lb(c.g[FP][0] as u32);
                    c.g[V0][0] = 0x2a;
                    let t = c.g[S6][0] != c.g[V0][0];
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0041b954;
                        continue;
                    }
                    pc = 0x0041b938;
                    continue;
                }
                0x0041b938 => {
                    c.cycles += 7;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0xfffffffffffffffe;
                    c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    c.g[S7][0] = 0xffffffffffffffff;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    let t = true;
                    if c.g[V0][0] != 0 {
                        c.g[S7][0] = c.g[S0][0];
                    }
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b954;
                    continue;
                }
                0x0041b954 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x0041b988;
                        continue;
                    }
                    pc = 0x0041b964;
                    continue;
                }
                0x0041b964 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0xa;
                    pc = 0x0041b968;
                    continue;
                }
                0x0041b968 => {
                    c.cycles += 8;
                    c.mult(0, 2, 16, 3);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x30));
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    c.g[S6][0] = c.lb(c.g[FP][0] as u32);
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0041b968) {
                            return Ok(());
                        }
                        pc = 0x0041b968;
                        continue;
                    }
                    pc = 0x0041b988;
                    continue;
                }
                0x0041b988 => {
                    c.cycles += 5;
                    c.g[V0][0] = 0xfffffffffffffffe;
                    c.g[S7][0] = 0xffffffffffffffff;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    let t = true;
                    if c.g[V0][0] != 0 {
                        c.g[S7][0] = c.g[S0][0];
                    }
                    if t {
                        if back_edge_unwinds(c, 0x0041b8ac) {
                            return Ok(());
                        }
                        pc = 0x0041b8ac;
                        continue;
                    }
                    pc = 0x0041b99c;
                    continue;
                }
                0x0041b99c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x80;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b9a4;
                    continue;
                }
                0x0041b9a4 => {
                    c.cycles += 3;
                    c.g[S0][0] = 0u64;
                    c.g[V1][0] = 0xa;
                    pc = 0x0041b9b0;
                    continue;
                }
                0x0041b9b0 => {
                    c.cycles += 8;
                    c.mult(0, 2, 16, 3);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x30));
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    c.g[S6][0] = c.lb(c.g[FP][0] as u32);
                    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0041b9b0) {
                            return Ok(());
                        }
                        pc = 0x0041b9b0;
                        continue;
                    }
                    pc = 0x0041b9d0;
                    continue;
                }
                0x0041b9d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), c.g[S0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b8ac) {
                            return Ok(());
                        }
                        pc = 0x0041b8ac;
                        continue;
                    }
                    pc = 0x0041b9d8;
                    continue;
                }
                0x0041b9d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x8;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b9e0;
                    continue;
                }
                0x0041b9e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x40;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b9e8;
                    continue;
                }
                0x0041b9e8 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lb(c.g[FP][0] as u32);
                    c.g[V0][0] = 0x6c;

                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[S5][0] = c.g[S5][0] | 0x10;
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041b9f8;
                    continue;
                }
                0x0041b9f8 => {
                    c.cycles += 1;
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    pc = 0x0041b9fc;
                    continue;
                }
                0x0041b9fc => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S5][0] = c.g[S5][0] | 0x20;
                    if t {
                        if back_edge_unwinds(c, 0x0041b8a4) {
                            return Ok(());
                        }
                        pc = 0x0041b8a4;
                        continue;
                    }
                    pc = 0x0041ba04;
                    continue;
                }
                0x0041ba04 => {
                    c.cycles += 11;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0x1;
                    c.g[V1][0] = c.lbu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    c.g[A0][0] = c.g[S5][0] & 0x4;
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A0][0]);
                    let t = true;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), 0u64);
                    if t {
                        pc = 0x0041bf4c;
                        continue;
                    }
                    pc = 0x0041ba30;
                    continue;
                }
                0x0041ba30 => {
                    c.cycles += 1;
                    c.g[S5][0] = c.g[S5][0] | 0x10;
                    pc = 0x0041ba34;
                    continue;
                }
                0x0041ba34 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x20;

                    if c.g[V0][0] != 0u64 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                        pc = 0x0041ba50;
                        continue;
                    }
                    pc = 0x0041ba40;
                    continue;
                }
                0x0041ba40 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x10;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S5][0] & 0x40;
                    if t {
                        pc = 0x0041ba58;
                        continue;
                    }
                    pc = 0x0041ba4c;
                    continue;
                }
                0x0041ba4c => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041ba50;
                    continue;
                }
                0x0041ba50 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041ba6c;
                        continue;
                    }
                    pc = 0x0041ba58;
                    continue;
                }
                0x0041ba58 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0041ba68;
                        continue;
                    }
                    pc = 0x0041ba60;
                    continue;
                }
                0x0041ba60 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lh((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041ba6c;
                        continue;
                    }
                    pc = 0x0041ba68;
                    continue;
                }
                0x0041ba68 => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041ba6c;
                    continue;
                }
                0x0041ba6c => {
                    c.cycles += 2;
                    let t = (c.g[S0][0] as i64) >= 0;
                    c.g[S2][0] = 0x1;
                    if t {
                        pc = 0x0041bd90;
                        continue;
                    }
                    pc = 0x0041ba74;
                    continue;
                }
                0x0041ba74 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x2d;
                    c.g[S0][0] = 0u64.wrapping_sub(c.g[S0][0]);
                    let t = true;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), c.g[V0][0]);
                    if t {
                        pc = 0x0041bd90;
                        continue;
                    }
                    pc = 0x0041ba84;
                    continue;
                }
                0x0041ba84 => {
                    c.cycles += 8;
                    c.g[V0][0] = !(0u64 | c.g[S7][0]);
                    c.g[V1][0] = 0x6;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if c.g[V0][0] == 0 {
                        c.g[S7][0] = c.g[V1][0];
                    }
                    c.g[S4][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    c.g[V0][0] = 0x67;
                    let t = c.g[S6][0] == c.g[V0][0];
                    c.g[A3][0] = 0u64;
                    if t {
                        pc = 0x0041bab0;
                        continue;
                    }
                    pc = 0x0041baa4;
                    continue;
                }
                0x0041baa4 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x47;
                    let t = c.g[S6][0] != c.g[V0][0];
                    c.g[V0][0] = c.g[S5][0] & 0x1;
                    if t {
                        pc = 0x0041bb54;
                        continue;
                    }
                    pc = 0x0041bab0;
                    continue;
                }
                0x0041bab0 => {
                    c.cycles += 6;
                    c.g[S2][0] = 0u64;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0041bac0);
                    c.g[A1][0] = c.g[S2][0];
                    Callee {
                        addr: 0x00412500,
                        f: ee::s15::__cmpdf2,
                    }
                    .call(c, 0x0041bac0)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = c.g[S4][0];
                    if t {
                        pc = 0x0041baf8;
                        continue;
                    }
                    pc = 0x0041bac8;
                    continue;
                }
                0x0041bac8 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0041bad4);
                    c.g[A1][0] = c.g[S2][0];
                    Callee {
                        addr: 0x00412500,
                        f: ee::s15::__cmpdf2,
                    }
                    .call(c, 0x0041bad4)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x0041bae8;
                        continue;
                    }
                    pc = 0x0041badc;
                    continue;
                }
                0x0041badc => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0041bae4);
                    c.g[A1][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00411f70,
                        f: ee::s15::__subdf3,
                    }
                    .call(c, 0x0041bae4)?;
                    c.g[S0][0] = c.g[V0][0];
                    pc = 0x0041bae8;
                    continue;
                }
                0x0041bae8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0041baf0);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0041f9d8,
                        f: ee::s15::__ieee754_log10,
                    }
                    .call(c, 0x0041baf0)?;
                    let t = true;
                    c.g[S0][0] = c.g[V0][0];
                    if t {
                        pc = 0x0041bb00;
                        continue;
                    }
                    pc = 0x0041baf8;
                    continue;
                }
                0x0041baf8 => {
                    c.cycles += 2;
                    c.g[S0][0] = 0xffc0;
                    c.g[S0][0] = c.g[S0][0] << 46;
                    pc = 0x0041bb00;
                    continue;
                }
                0x0041bb00 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0xc010;
                    c.g[A1][0] = c.g[A1][0] << 48;
                    c.g[RA][0] = sx(0x0041bb10);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00412500,
                        f: ee::s15::__cmpdf2,
                    }
                    .call(c, 0x0041bb10)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[A0][0] = c.g[S6][0] ^ 0x67;
                    if t {
                        pc = 0x0041bb34;
                        continue;
                    }
                    pc = 0x0041bb18;
                    continue;
                }
                0x0041bb18 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0041bb20);
                    c.g[A0][0] = c.g[S7][0];
                    Callee {
                        addr: 0x00412550,
                        f: ee::s15::__floatsidf,
                    }
                    .call(c, 0x0041bb20)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041bb2c);
                    c.g[A1][0] = c.g[V0][0];
                    Callee {
                        addr: 0x00412500,
                        f: ee::s15::__cmpdf2,
                    }
                    .call(c, 0x0041bb2c)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[A0][0] = c.g[S6][0] ^ 0x67;
                    if t {
                        pc = 0x0041bb48;
                        continue;
                    }
                    pc = 0x0041bb34;
                    continue;
                }
                0x0041bb34 => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x65;
                    c.g[V1][0] = 0x45;
                    c.g[S6][0] = c.g[V0][0];
                    let t = true;
                    if c.g[A0][0] != 0 {
                        c.g[S6][0] = c.g[V1][0];
                    }
                    if t {
                        pc = 0x0041bb4c;
                        continue;
                    }
                    pc = 0x0041bb48;
                    continue;
                }
                0x0041bb48 => {
                    c.cycles += 1;
                    c.g[S6][0] = 0x66;
                    pc = 0x0041bb4c;
                    continue;
                }
                0x0041bb4c => {
                    c.cycles += 2;
                    c.g[A3][0] = 0x1;
                    c.g[V0][0] = c.g[S5][0] & 0x1;
                    pc = 0x0041bb54;
                    continue;
                }
                0x0041bb54 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0041bb64;
                        continue;
                    }
                    pc = 0x0041bb5c;
                    continue;
                }
                0x0041bb5c => {
                    c.cycles += 2;
                    c.g[A3][0] = 0u64;
                    if c.g[S7][0] == 0 {
                        c.g[S7][0] = c.g[V0][0];
                    }
                    pc = 0x0041bb64;
                    continue;
                }
                0x0041bb64 => {
                    c.cycles += 14;
                    c.g[A1][0] = c.g[S7][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0041bb78);
                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x182));
                    Callee {
                        addr: 0x0041af88,
                        f: ee::s15::vfprintf_FloatToStr,
                    }
                    .call(c, 0x0041bb78)?;
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    c.g[A1][0] = c.g[S5][0] & 0x4;
                    c.g[S4][0] = c.g[V0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A1][0]);
                    c.g[RA][0] = sx(0x0041bb90);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00416810,
                        f: ee::s15::strlen,
                    }
                    .call(c, 0x0041bb90)?;
                    c.g[V1][0] = c.g[S5][0] & 0x200;
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    if t {
                        pc = 0x0041bf4c;
                        continue;
                    }
                    pc = 0x0041bb9c;
                    continue;
                }
                0x0041bb9c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[A2][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.g[A1][0] = c.g[A0][0];
                    if t {
                        pc = 0x0041bf08;
                        continue;
                    }
                    pc = 0x0041bbb0;
                    continue;
                }
                0x0041bbb0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x20;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0041bbcc;
                        continue;
                    }
                    pc = 0x0041bbbc;
                    continue;
                }
                0x0041bbbc => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sd(c.g[V0][0] as u32, c.g[A2][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b780) {
                            return Ok(());
                        }
                        pc = 0x0041b780;
                        continue;
                    }
                    pc = 0x0041bbcc;
                    continue;
                }
                0x0041bbcc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x10;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0041bbe8;
                        continue;
                    }
                    pc = 0x0041bbd8;
                    continue;
                }
                0x0041bbd8 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sd(c.g[V0][0] as u32, c.g[V1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b780) {
                            return Ok(());
                        }
                        pc = 0x0041b780;
                        continue;
                    }
                    pc = 0x0041bbe8;
                    continue;
                }
                0x0041bbe8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x40;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0041bc04;
                        continue;
                    }
                    pc = 0x0041bbf4;
                    continue;
                }
                0x0041bbf4 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sh(c.g[V0][0] as u32, c.g[A0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b780) {
                            return Ok(());
                        }
                        pc = 0x0041b780;
                        continue;
                    }
                    pc = 0x0041bc04;
                    continue;
                }
                0x0041bc04 => {
                    c.cycles += 5;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = true;
                    c.sw(c.g[V0][0] as u32, c.g[A1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b780) {
                            return Ok(());
                        }
                        pc = 0x0041b780;
                        continue;
                    }
                    pc = 0x0041bc18;
                    continue;
                }
                0x0041bc18 => {
                    c.cycles += 1;
                    c.g[S5][0] = c.g[S5][0] | 0x10;
                    pc = 0x0041bc1c;
                    continue;
                }
                0x0041bc1c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x20;

                    if c.g[V0][0] != 0u64 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                        pc = 0x0041bc38;
                        continue;
                    }
                    pc = 0x0041bc28;
                    continue;
                }
                0x0041bc28 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x10;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S5][0] & 0x40;
                    if t {
                        pc = 0x0041bc40;
                        continue;
                    }
                    pc = 0x0041bc34;
                    continue;
                }
                0x0041bc34 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041bc38;
                    continue;
                }
                0x0041bc38 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bc54;
                        continue;
                    }
                    pc = 0x0041bc40;
                    continue;
                }
                0x0041bc40 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0041bc50;
                        continue;
                    }
                    pc = 0x0041bc48;
                    continue;
                }
                0x0041bc48 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lhu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bc54;
                        continue;
                    }
                    pc = 0x0041bc50;
                    continue;
                }
                0x0041bc50 => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lwu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041bc54;
                    continue;
                }
                0x0041bc54 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = 0u64;
                    if t {
                        pc = 0x0041bd8c;
                        continue;
                    }
                    pc = 0x0041bc5c;
                    continue;
                }
                0x0041bc5c => {
                    c.cycles += 9;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5c30));
                    c.g[S2][0] = 0x2;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x19c), c.g[V0][0]);
                    c.g[S5][0] = c.g[S5][0] | 0x2;
                    c.g[S6][0] = 0x78;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bd8c;
                        continue;
                    }
                    pc = 0x0041bc80;
                    continue;
                }
                0x0041bc80 => {
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[S4][0] = c.lw((c.g[S3][0] as u32).wrapping_sub(0x8));
                    let t = c.g[S4][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x0041bc94;
                        continue;
                    }
                    pc = 0x0041bc90;
                    continue;
                }
                0x0041bc90 => {
                    c.cycles += 1;
                    c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5c18));
                    pc = 0x0041bc94;
                    continue;
                }
                0x0041bc94 => {
                    c.cycles += 2;
                    let t = (c.g[S7][0] as i64) < 0;
                    c.g[A0][0] = c.g[S4][0];
                    if t {
                        pc = 0x0041bcc4;
                        continue;
                    }
                    pc = 0x0041bc9c;
                    continue;
                }
                0x0041bc9c => {
                    c.cycles += 5;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0041bca8);
                    c.g[A2][0] = c.g[S7][0];
                    Callee {
                        addr: 0x0041ec70,
                        f: ee::s15::memchr,
                    }
                    .call(c, 0x0041bca8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                    if t {
                        pc = 0x0041bcbc;
                        continue;
                    }
                    pc = 0x0041bcb0;
                    continue;
                }
                0x0041bcb0 => {
                    c.cycles += 3;
                    c.g[V1][0] = ((c.g[S7][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    if t {
                        pc = 0x0041bcd0;
                        continue;
                    }
                    pc = 0x0041bcbc;
                    continue;
                }
                0x0041bcbc => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[S7][0]);
                    if t {
                        pc = 0x0041bcd0;
                        continue;
                    }
                    pc = 0x0041bcc4;
                    continue;
                }
                0x0041bcc4 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0041bccc);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x00416810,
                        f: ee::s15::strlen,
                    }
                    .call(c, 0x0041bccc)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    pc = 0x0041bcd0;
                    continue;
                }
                0x0041bcd0 => {
                    c.cycles += 5;
                    c.g[A2][0] = c.g[S5][0] & 0x4;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), 0u64);
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A2][0]);
                    if t {
                        pc = 0x0041bf4c;
                        continue;
                    }
                    pc = 0x0041bce4;
                    continue;
                }
                0x0041bce4 => {
                    c.cycles += 1;
                    c.g[S5][0] = c.g[S5][0] | 0x10;
                    pc = 0x0041bce8;
                    continue;
                }
                0x0041bce8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x20;

                    if c.g[V0][0] != 0u64 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                        pc = 0x0041bd04;
                        continue;
                    }
                    pc = 0x0041bcf4;
                    continue;
                }
                0x0041bcf4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x10;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S5][0] & 0x40;
                    if t {
                        pc = 0x0041bd0c;
                        continue;
                    }
                    pc = 0x0041bd00;
                    continue;
                }
                0x0041bd00 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041bd04;
                    continue;
                }
                0x0041bd04 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bd20;
                        continue;
                    }
                    pc = 0x0041bd0c;
                    continue;
                }
                0x0041bd0c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0041bd1c;
                        continue;
                    }
                    pc = 0x0041bd14;
                    continue;
                }
                0x0041bd14 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lhu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bd20;
                        continue;
                    }
                    pc = 0x0041bd1c;
                    continue;
                }
                0x0041bd1c => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lwu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041bd20;
                    continue;
                }
                0x0041bd20 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S2][0] = 0x1;
                    if t {
                        pc = 0x0041bd8c;
                        continue;
                    }
                    pc = 0x0041bd28;
                    continue;
                }
                0x0041bd28 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x4a0000;
                    let t = true;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5c10));
                    if t {
                        pc = 0x0041bd3c;
                        continue;
                    }
                    pc = 0x0041bd34;
                    continue;
                }
                0x0041bd34 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0x4a0000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5c30));
                    pc = 0x0041bd3c;
                    continue;
                }
                0x0041bd3c => {
                    c.cycles += 4;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x19c), c.g[V0][0]);
                    c.g[V0][0] = c.g[S5][0] & 0x20;

                    if c.g[V0][0] != 0u64 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                        pc = 0x0041bd5c;
                        continue;
                    }
                    pc = 0x0041bd4c;
                    continue;
                }
                0x0041bd4c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x10;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[S5][0] & 0x40;
                    if t {
                        pc = 0x0041bd64;
                        continue;
                    }
                    pc = 0x0041bd58;
                    continue;
                }
                0x0041bd58 => {
                    c.cycles += 1;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    pc = 0x0041bd5c;
                    continue;
                }
                0x0041bd5c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.ld((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bd78;
                        continue;
                    }
                    pc = 0x0041bd64;
                    continue;
                }
                0x0041bd64 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0041bd74;
                        continue;
                    }
                    pc = 0x0041bd6c;
                    continue;
                }
                0x0041bd6c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = c.lhu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    if t {
                        pc = 0x0041bd78;
                        continue;
                    }
                    pc = 0x0041bd74;
                    continue;
                }
                0x0041bd74 => {
                    c.cycles += 1;
                    c.g[S0][0] = c.lwu((c.g[S3][0] as u32).wrapping_sub(0x8));
                    pc = 0x0041bd78;
                    continue;
                }
                0x0041bd78 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.g[S5][0] & 0x1;
                    let t = c.g[V1][0] == 0u64;
                    c.g[S2][0] = 0x2;
                    if t {
                        pc = 0x0041bd8c;
                        continue;
                    }
                    pc = 0x0041bd84;
                    continue;
                }
                0x0041bd84 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.g[S5][0] | 0x2;
                    if c.g[S0][0] != 0 {
                        c.g[S5][0] = c.g[V0][0];
                    }
                    pc = 0x0041bd8c;
                    continue;
                }
                0x0041bd8c => {
                    c.cycles += 1;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), 0u64);
                    pc = 0x0041bd90;
                    continue;
                }
                0x0041bd90 => {
                    c.cycles += 2;
                    let t = (c.g[S7][0] as i64) < 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x194), c.g[S7][0]);
                    if t {
                        pc = 0x0041bda0;
                        continue;
                    }
                    pc = 0x0041bd98;
                    continue;
                }
                0x0041bd98 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0xffffffffffffff7f;
                    c.g[S5][0] = c.g[S5][0] & c.g[V0][0];
                    pc = 0x0041bda0;
                    continue;
                }
                0x0041bda0 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != 0u64;
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x16c));
                    if t {
                        pc = 0x0041bdbc;
                        continue;
                    }
                    pc = 0x0041bda8;
                    continue;
                }
                0x0041bda8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[S5][0] & 0x4;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[V0][0]);
                    if t {
                        pc = 0x0041bee4;
                        continue;
                    }
                    pc = 0x0041bdbc;
                    continue;
                }
                0x0041bdbc => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[S2][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[S5][0] & 0x4;
                    if t {
                        pc = 0x0041be28;
                        continue;
                    }
                    pc = 0x0041bdc8;
                    continue;
                }
                0x0041bdc8 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x0041bde0;
                        continue;
                    }
                    pc = 0x0041bdd0;
                    continue;
                }
                0x0041bdd0 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x0041be88;
                        continue;
                    }
                    pc = 0x0041bdd8;
                    continue;
                }
                0x0041bdd8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S5][0] & 0x4;
                    if t {
                        pc = 0x0041bec8;
                        continue;
                    }
                    pc = 0x0041bde0;
                    continue;
                }
                0x0041bde0 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S5][0] & 0x4;
                    c.g[V1][0] = c.g[S5][0] & 0x1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A0][0]);
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    pc = 0x0041bdf0;
                    continue;
                }
                0x0041bdf0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.g[S0][0] & 0x7;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0].wrapping_add(0x30);
                    c.g[S0][0] = c.g[S0][0] >> 3;
                    c.g[V0][0] = c.g[V0][0] & 0xff;
                    let t = c.g[S0][0] != 0u64;
                    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041bdf0) {
                            return Ok(());
                        }
                        pc = 0x0041bdf0;
                        continue;
                    }
                    pc = 0x0041be0c;
                    continue;
                }
                0x0041be0c => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V1][0] = 0x30;
                    if t {
                        pc = 0x0041bee4;
                        continue;
                    }
                    pc = 0x0041be14;
                    continue;
                }
                0x0041be14 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0041bee8;
                        continue;
                    }
                    pc = 0x0041be1c;
                    continue;
                }
                0x0041be1c => {
                    c.cycles += 3;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    let t = true;
                    c.sb(c.g[S4][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041bee8;
                        continue;
                    }
                    pc = 0x0041be28;
                    continue;
                }
                0x0041be28 => {
                    c.cycles += 4;
                    c.g[V0][0] = (c.g[S0][0] < 0xau64) as u64;
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A1][0]);
                    if t {
                        pc = 0x0041be74;
                        continue;
                    }
                    pc = 0x0041be38;
                    continue;
                }
                0x0041be38 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x0041be40;
                    continue;
                }
                0x0041be40 => {
                    c.cycles += 13;
                    c.g[RA][0] = sx(0x0041be48);
                    c.g[A1][0] = 0xa;
                    Callee {
                        addr: 0x0042dad8,
                        f: ee::s15::__umoddi3,
                    }
                    .call(c, 0x0041be48)?;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0].wrapping_add(0x30);
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = c.g[V0][0] & 0xff;
                    c.g[A1][0] = 0xa;
                    c.g[RA][0] = sx(0x0041be64);
                    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
                    Callee {
                        addr: 0x00411538,
                        f: ee::s15::__udivdi3,
                    }
                    .call(c, 0x0041be64)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = (c.g[S0][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        if back_edge_unwinds(c, 0x0041be40) {
                            return Ok(());
                        }
                        pc = 0x0041be40;
                        continue;
                    }
                    pc = 0x0041be74;
                    continue;
                }
                0x0041be74 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[S0][0].wrapping_add(0x30);
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0] & 0xff;
                    let t = true;
                    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x0041bee4;
                        continue;
                    }
                    pc = 0x0041be88;
                    continue;
                }
                0x0041be88 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S5][0] & 0x4;
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A2][0]);
                    pc = 0x0041be98;
                    continue;
                }
                0x0041be98 => {
                    c.cycles += 10;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    c.g[V0][0] = c.g[S0][0] & 0xf;
                    c.g[V0][0] = c.g[V0][0] << 32;
                    c.g[V0][0] = ((c.g[V0][0] as i64) >> 32) as u64;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S0][0] = c.g[S0][0] >> 4;
                    c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                    let t = c.g[S0][0] != 0u64;
                    c.sb(c.g[S4][0] as u32, c.g[V1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041be98) {
                            return Ok(());
                        }
                        pc = 0x0041be98;
                        continue;
                    }
                    pc = 0x0041bec0;
                    continue;
                }
                0x0041bec0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0041bee8;
                        continue;
                    }
                    pc = 0x0041bec8;
                    continue;
                }
                0x0041bec8 => {
                    c.cycles += 7;
                    c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5bf8));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A0][0]);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0041bedc);
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    Callee {
                        addr: 0x00416810,
                        f: ee::s15::strlen,
                    }
                    .call(c, 0x0041bedc)?;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    if t {
                        pc = 0x0041bf4c;
                        continue;
                    }
                    pc = 0x0041bee4;
                    continue;
                }
                0x0041bee4 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0041bee8;
                    continue;
                }
                0x0041bee8 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] != c.g[V0][0];
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                    if t {
                        pc = 0x0041bf1c;
                        continue;
                    }
                    pc = 0x0041bef0;
                    continue;
                }
                0x0041bef0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x200;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        pc = 0x0041bf18;
                        continue;
                    }
                    pc = 0x0041befc;
                    continue;
                }
                0x0041befc => {
                    c.cycles += 3;
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x16c));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x188));
                    pc = 0x0041bf08;
                    continue;
                }
                0x0041bf08 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0041bf10);
                    Callee {
                        addr: 0x0041c788,
                        f: ee::s15::vfprintf_InsertThousandsSep,
                    }
                    .call(c, 0x0041bf10)?;
                    let t = true;
                    c.g[S4][0] = c.g[V0][0];
                    if t {
                        pc = 0x0041bf4c;
                        continue;
                    }
                    pc = 0x0041bf18;
                    continue;
                }
                0x0041bf18 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                    pc = 0x0041bf1c;
                    continue;
                }
                0x0041bf1c => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16c));
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    if t {
                        pc = 0x0041bf4c;
                        continue;
                    }
                    pc = 0x0041bf28;
                    continue;
                }
                0x0041bf28 => {
                    c.cycles += 2;
                    let t = c.g[S6][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0041c730;
                        continue;
                    }
                    pc = 0x0041bf30;
                    continue;
                }
                0x0041bf30 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.g[S5][0] & 0x4;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S6][0]);
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    c.g[S7][0] = c.g[S5][0] & 0x84;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x182), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[A1][0]);
                    pc = 0x0041bf4c;
                    continue;
                }
                0x0041bf4c => {
                    c.cycles += 7;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.g[V1][0] = c.lb((c.g[SP][0] as u32).wrapping_add(0x182));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    if c.g[V0][0] == 0 {
                        c.g[A0][0] = c.g[A2][0];
                    }
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x198), c.g[A0][0]);
                    if t {
                        pc = 0x0041bf74;
                        continue;
                    }
                    pc = 0x0041bf68;
                    continue;
                }
                0x0041bf68 => {
                    c.cycles += 3;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x198), c.g[A0][0]);
                    if t {
                        pc = 0x0041bf84;
                        continue;
                    }
                    pc = 0x0041bf74;
                    continue;
                }
                0x0041bf74 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[V0][0] = c.g[S5][0] & 0x2;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x198), c.g[A1][0]);
                    pc = 0x0041bf84;
                    continue;
                }
                0x0041bf84 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != 0u64;
                    c.g[V0][0] = c.lb((c.g[SP][0] as u32).wrapping_add(0x182));
                    if t {
                        pc = 0x0041c0f8;
                        continue;
                    }
                    pc = 0x0041bf8c;
                    continue;
                }
                0x0041bf8c => {
                    c.cycles += 5;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t {
                        pc = 0x0041c0f4;
                        continue;
                    }
                    pc = 0x0041bfa0;
                    continue;
                }
                0x0041bfa0 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = 0x4a0000;
                    if t {
                        pc = 0x0041c064;
                        continue;
                    }
                    pc = 0x0041bfa8;
                    continue;
                }
                0x0041bfa8 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041bfb0;
                    continue;
                }
                0x0041bfb0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c030;
                        continue;
                    }
                    pc = 0x0041bfbc;
                    continue;
                }
                0x0041bfbc => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                        pc = 0x0041c010;
                        continue;
                    }
                    pc = 0x0041bfcc;
                    continue;
                }
                0x0041bfcc => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[V0][0] as u32);
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c054;
                        continue;
                    }
                    pc = 0x0041c010;
                    continue;
                }
                0x0041c010 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041c018);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c018)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c054;
                        continue;
                    }
                    pc = 0x0041c030;
                    continue;
                }
                0x0041c030 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c044;
                        continue;
                    }
                    pc = 0x0041c038;
                    continue;
                }
                0x0041c038 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c044;
                    continue;
                }
                0x0041c044 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041c054);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c054)?;
                    pc = 0x0041c054;
                    continue;
                }
                0x0041c054 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                        if back_edge_unwinds(c, 0x0041bfb0) {
                            return Ok(());
                        }
                        pc = 0x0041bfb0;
                        continue;
                    }
                    pc = 0x0041c064;
                    continue;
                }
                0x0041c064 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c0d0;
                        continue;
                    }
                    pc = 0x0041c074;
                    continue;
                }
                0x0041c074 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    if t {
                        pc = 0x0041c0ac;
                        continue;
                    }
                    pc = 0x0041c084;
                    continue;
                }
                0x0041c084 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c090);
                    c.g[A2][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c090)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c0f4;
                        continue;
                    }
                    pc = 0x0041c0ac;
                    continue;
                }
                0x0041c0ac => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c0b8);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c0b8)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c0f4;
                        continue;
                    }
                    pc = 0x0041c0d0;
                    continue;
                }
                0x0041c0d0 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c0e4;
                        continue;
                    }
                    pc = 0x0041c0d8;
                    continue;
                }
                0x0041c0d8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c0e4;
                    continue;
                }
                0x0041c0e4 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041c0f4);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c0f4)?;
                    pc = 0x0041c0f4;
                    continue;
                }
                0x0041c0f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lb((c.g[SP][0] as u32).wrapping_add(0x182));
                    pc = 0x0041c0f8;
                    continue;
                }
                0x0041c0f8 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x182));
                    if t {
                        pc = 0x0041c170;
                        continue;
                    }
                    pc = 0x0041c100;
                    continue;
                }
                0x0041c100 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c144;
                        continue;
                    }
                    pc = 0x0041c110;
                    continue;
                }
                0x0041c110 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 2i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                        pc = 0x0041c13c;
                        continue;
                    }
                    pc = 0x0041c120;
                    continue;
                }
                0x0041c120 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.sb(c.g[V0][0] as u32, c.g[V1][0]);
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0041c1c4;
                        continue;
                    }
                    pc = 0x0041c13c;
                    continue;
                }
                0x0041c13c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x182));
                    if t {
                        pc = 0x0041c1d4;
                        continue;
                    }
                    pc = 0x0041c144;
                    continue;
                }
                0x0041c144 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c158;
                        continue;
                    }
                    pc = 0x0041c14c;
                    continue;
                }
                0x0041c14c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c158;
                    continue;
                }
                0x0041c158 => {
                    c.cycles += 6;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x182));
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x0041c168);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c168)?;
                    let t = true;
                    c.g[V0][0] = 0x80;
                    if t {
                        pc = 0x0041c220;
                        continue;
                    }
                    pc = 0x0041c170;
                    continue;
                }
                0x0041c170 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S5][0] & 0x2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x30;
                    if t {
                        pc = 0x0041c21c;
                        continue;
                    }
                    pc = 0x0041c17c;
                    continue;
                }
                0x0041c17c => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x170), c.g[V0][0]);
                    c.g[V1][0] = c.g[V1][0] & 0x200;
                    let t = c.g[V1][0] == 0u64;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x171), c.g[S6][0]);
                    if t {
                        pc = 0x0041c1f4;
                        continue;
                    }
                    pc = 0x0041c190;
                    continue;
                }
                0x0041c190 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 3i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                        pc = 0x0041c1d0;
                        continue;
                    }
                    pc = 0x0041c1a0;
                    continue;
                }
                0x0041c1a0 => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V1][0] = c.lb((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[A0][0] = c.lb((c.g[SP][0] as u32).wrapping_add(0x171));
                    c.sb(c.g[V0][0] as u32, c.g[V1][0]);
                    c.sb((c.g[V0][0] as u32).wrapping_add(0x1), c.g[A0][0]);
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2));
                    pc = 0x0041c1c4;
                    continue;
                }
                0x0041c1c4 => {
                    c.cycles += 3;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c21c;
                        continue;
                    }
                    pc = 0x0041c1d0;
                    continue;
                }
                0x0041c1d0 => {
                    c.cycles += 1;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
                    pc = 0x0041c1d4;
                    continue;
                }
                0x0041c1d4 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041c1dc);
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c1dc)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c21c;
                        continue;
                    }
                    pc = 0x0041c1f4;
                    continue;
                }
                0x0041c1f4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c20c;
                        continue;
                    }
                    pc = 0x0041c200;
                    continue;
                }
                0x0041c200 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c20c;
                    continue;
                }
                0x0041c20c => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[A2][0] = 0x2;
                    c.g[RA][0] = sx(0x0041c21c);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c21c)?;
                    pc = 0x0041c21c;
                    continue;
                }
                0x0041c21c => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x80;
                    pc = 0x0041c220;
                    continue;
                }
                0x0041c220 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    if t {
                        pc = 0x0041c390;
                        continue;
                    }
                    pc = 0x0041c228;
                    continue;
                }
                0x0041c228 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t {
                        pc = 0x0041c38c;
                        continue;
                    }
                    pc = 0x0041c23c;
                    continue;
                }
                0x0041c23c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = 0x4a0000;
                    if t {
                        pc = 0x0041c2fc;
                        continue;
                    }
                    pc = 0x0041c244;
                    continue;
                }
                0x0041c244 => {
                    c.cycles += 3;
                    c.g[S5][0] = 0x1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041c250;
                    continue;
                }
                0x0041c250 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c2d0;
                        continue;
                    }
                    pc = 0x0041c25c;
                    continue;
                }
                0x0041c25c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                        pc = 0x0041c2b0;
                        continue;
                    }
                    pc = 0x0041c26c;
                    continue;
                }
                0x0041c26c => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    c.ldl(4, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(4, c.g[V1][0] as u32);
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(5, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(4, c.g[V0][0] as u32);
                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c2ec;
                        continue;
                    }
                    pc = 0x0041c2b0;
                    continue;
                }
                0x0041c2b0 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041c2b8);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c2b8)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c2ec;
                        continue;
                    }
                    pc = 0x0041c2d0;
                    continue;
                }
                0x0041c2d0 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[S5][0]);
                        pc = 0x0041c2d8;
                        continue;
                    }
                    pc = 0x0041c2d8;
                    continue;
                }
                0x0041c2d8 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041c2ec);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c2ec)?;
                    pc = 0x0041c2ec;
                    continue;
                }
                0x0041c2ec => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                        if back_edge_unwinds(c, 0x0041c250) {
                            return Ok(());
                        }
                        pc = 0x0041c250;
                        continue;
                    }
                    pc = 0x0041c2fc;
                    continue;
                }
                0x0041c2fc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c368;
                        continue;
                    }
                    pc = 0x0041c30c;
                    continue;
                }
                0x0041c30c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    if t {
                        pc = 0x0041c344;
                        continue;
                    }
                    pc = 0x0041c31c;
                    continue;
                }
                0x0041c31c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c328);
                    c.g[A2][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c328)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c38c;
                        continue;
                    }
                    pc = 0x0041c344;
                    continue;
                }
                0x0041c344 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c350);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c350)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c38c;
                        continue;
                    }
                    pc = 0x0041c368;
                    continue;
                }
                0x0041c368 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c37c;
                        continue;
                    }
                    pc = 0x0041c370;
                    continue;
                }
                0x0041c370 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c37c;
                    continue;
                }
                0x0041c37c => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041c38c);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c38c)?;
                    pc = 0x0041c38c;
                    continue;
                }
                0x0041c38c => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    pc = 0x0041c390;
                    continue;
                }
                0x0041c390 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t {
                        pc = 0x0041c4ec;
                        continue;
                    }
                    pc = 0x0041c3a0;
                    continue;
                }
                0x0041c3a0 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = 0x4a0000;
                    if t {
                        pc = 0x0041c45c;
                        continue;
                    }
                    pc = 0x0041c3a8;
                    continue;
                }
                0x0041c3a8 => {
                    c.cycles += 2;
                    c.g[S5][0] = 0x1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041c3b0;
                    continue;
                }
                0x0041c3b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c430;
                        continue;
                    }
                    pc = 0x0041c3bc;
                    continue;
                }
                0x0041c3bc => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                        pc = 0x0041c410;
                        continue;
                    }
                    pc = 0x0041c3cc;
                    continue;
                }
                0x0041c3cc => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    c.ldl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[A0][0] as u32);
                    c.ldl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[V0][0] as u32);
                    c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c44c;
                        continue;
                    }
                    pc = 0x0041c410;
                    continue;
                }
                0x0041c410 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041c418);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c418)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c44c;
                        continue;
                    }
                    pc = 0x0041c430;
                    continue;
                }
                0x0041c430 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[S5][0]);
                        pc = 0x0041c438;
                        continue;
                    }
                    pc = 0x0041c438;
                    continue;
                }
                0x0041c438 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041c44c);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c44c)?;
                    pc = 0x0041c44c;
                    continue;
                }
                0x0041c44c => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                        if back_edge_unwinds(c, 0x0041c3b0) {
                            return Ok(());
                        }
                        pc = 0x0041c3b0;
                        continue;
                    }
                    pc = 0x0041c45c;
                    continue;
                }
                0x0041c45c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c4c8;
                        continue;
                    }
                    pc = 0x0041c46c;
                    continue;
                }
                0x0041c46c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    if t {
                        pc = 0x0041c4a4;
                        continue;
                    }
                    pc = 0x0041c47c;
                    continue;
                }
                0x0041c47c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c488);
                    c.g[A2][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c488)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c4ec;
                        continue;
                    }
                    pc = 0x0041c4a4;
                    continue;
                }
                0x0041c4a4 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c4b0);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c4b0)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c4ec;
                        continue;
                    }
                    pc = 0x0041c4c8;
                    continue;
                }
                0x0041c4c8 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c4dc;
                        continue;
                    }
                    pc = 0x0041c4d0;
                    continue;
                }
                0x0041c4d0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c4dc;
                    continue;
                }
                0x0041c4dc => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c40));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041c4ec);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c4ec)?;
                    pc = 0x0041c4ec;
                    continue;
                }
                0x0041c4ec => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    if t {
                        pc = 0x0041c558;
                        continue;
                    }
                    pc = 0x0041c4fc;
                    continue;
                }
                0x0041c4fc => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    if t {
                        pc = 0x0041c534;
                        continue;
                    }
                    pc = 0x0041c50c;
                    continue;
                }
                0x0041c50c => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x0041c514);
                    c.g[A1][0] = c.g[S4][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c514)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c580;
                        continue;
                    }
                    pc = 0x0041c534;
                    continue;
                }
                0x0041c534 => {
                    c.cycles += 9;
                    c.g[A2][0] = c.g[V1][0];
                    c.g[RA][0] = sx(0x0041c540);
                    c.g[A1][0] = c.g[S4][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c540)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c580;
                        continue;
                    }
                    pc = 0x0041c558;
                    continue;
                }
                0x0041c558 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c570;
                        continue;
                    }
                    pc = 0x0041c564;
                    continue;
                }
                0x0041c564 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c570;
                    continue;
                }
                0x0041c570 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[RA][0] = sx(0x0041c580);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c580)?;
                    pc = 0x0041c580;
                    continue;
                }
                0x0041c580 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    let t = c.g[A1][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    if t {
                        pc = 0x0041c6ec;
                        continue;
                    }
                    pc = 0x0041c58c;
                    continue;
                }
                0x0041c58c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    let t = (c.g[S0][0] as i64) <= 0;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;
                    if t {
                        pc = 0x0041c6ec;
                        continue;
                    }
                    pc = 0x0041c59c;
                    continue;
                }
                0x0041c59c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = 0x4a0000;
                    if t {
                        pc = 0x0041c65c;
                        continue;
                    }
                    pc = 0x0041c5a4;
                    continue;
                }
                0x0041c5a4 => {
                    c.cycles += 3;
                    c.g[S4][0] = 0x1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041c5b0;
                    continue;
                }
                0x0041c5b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c630;
                        continue;
                    }
                    pc = 0x0041c5bc;
                    continue;
                }
                0x0041c5bc => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                        pc = 0x0041c610;
                        continue;
                    }
                    pc = 0x0041c5cc;
                    continue;
                }
                0x0041c5cc => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[V0][0] as u32);
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c64c;
                        continue;
                    }
                    pc = 0x0041c610;
                    continue;
                }
                0x0041c610 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x0041c618);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c618)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c64c;
                        continue;
                    }
                    pc = 0x0041c630;
                    continue;
                }
                0x0041c630 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[S4][0]);
                        pc = 0x0041c638;
                        continue;
                    }
                    pc = 0x0041c638;
                    continue;
                }
                0x0041c638 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    c.g[A2][0] = 0x10;
                    c.g[RA][0] = sx(0x0041c64c);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c64c)?;
                    pc = 0x0041c64c;
                    continue;
                }
                0x0041c64c => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 17i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                        if back_edge_unwinds(c, 0x0041c5b0) {
                            return Ok(());
                        }
                        pc = 0x0041c5b0;
                        continue;
                    }
                    pc = 0x0041c65c;
                    continue;
                }
                0x0041c65c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        pc = 0x0041c6c8;
                        continue;
                    }
                    pc = 0x0041c66c;
                    continue;
                }
                0x0041c66c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    if t {
                        pc = 0x0041c6a4;
                        continue;
                    }
                    pc = 0x0041c67c;
                    continue;
                }
                0x0041c67c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c688);
                    c.g[A2][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c688)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    if t {
                        pc = 0x0041c6ec;
                        continue;
                    }
                    pc = 0x0041c6a4;
                    continue;
                }
                0x0041c6a4 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[RA][0] = sx(0x0041c6b0);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    Callee {
                        addr: 0x0041605c,
                        f: ee::s15::memcpy,
                    }
                    .call(c, 0x0041c6b0)?;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                    if t {
                        pc = 0x0041c6ec;
                        continue;
                    }
                    pc = 0x0041c6c8;
                    continue;
                }
                0x0041c6c8 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                        pc = 0x0041c6dc;
                        continue;
                    }
                    pc = 0x0041c6d0;
                    continue;
                }
                0x0041c6d0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    pc = 0x0041c6dc;
                    continue;
                }
                0x0041c6dc => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x5c50));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0041c6ec);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c6ec)?;
                    pc = 0x0041c6ec;
                    continue;
                }
                0x0041c6ec => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = (c.g[V0][0] as i64) > 0;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    if t {
                        pc = 0x0041c714;
                        continue;
                    }
                    pc = 0x0041c6f8;
                    continue;
                }
                0x0041c6f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    if t {
                        pc = 0x0041c718;
                        continue;
                    }
                    pc = 0x0041c708;
                    continue;
                }
                0x0041c708 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b780) {
                            return Ok(());
                        }
                        pc = 0x0041b780;
                        continue;
                    }
                    pc = 0x0041c714;
                    continue;
                }
                0x0041c714 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    pc = 0x0041c718;
                    continue;
                }
                0x0041c718 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    if c.g[V0][0] == 0 {
                        c.g[A0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), c.g[A1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0041b780) {
                            return Ok(());
                        }
                        pc = 0x0041b780;
                        continue;
                    }
                    pc = 0x0041c730;
                    continue;
                }
                0x0041c730 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    pc = 0x0041c734;
                    continue;
                }
                0x0041c734 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x200;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    if t {
                        pc = 0x0041c758;
                        continue;
                    }
                    pc = 0x0041c740;
                    continue;
                }
                0x0041c740 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xe));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0041c754);
                    c.g[A3][0] = 0x1;
                    Callee {
                        addr: 0x0041b550,
                        f: ee::s15::vfprintf_BufferedWrite,
                    }
                    .call(c, 0x0041c754)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    pc = 0x0041c758;
                    continue;
                }
                0x0041c758 => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x240));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x230));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x220));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1b0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x250));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0041b728, 0x0041c788);
                    return Ok(());
                }
            }
        }
    });
}

/// Address of a frame slot.
#[inline]
pub(crate) fn vfprintf_r_slot(c: &Cpu, slot: u32) -> u32 {
    sp(c).wrapping_add(slot)
}

/// Address of a field of the output `FILE` (`s1`).
#[inline]
pub(crate) fn vfprintf_r_file(c: &Cpu, field: u32) -> u32 {
    (c.g[S1][0] as u32).wrapping_add(field)
}

/// `ap += 8`: take the next argument slot.
#[inline]
pub(crate) fn vfprintf_r_next_arg(c: &mut Cpu) {
    c.g[S3][0] = addu(c.g[S3][0], VFPRINTF_R_ARG_SLOT as u64);
}

/// The slot just taken (`-8(ap)`).
#[inline]
pub(crate) fn vfprintf_r_arg(c: &Cpu) -> u32 {
    (c.g[S3][0] as u32).wrapping_sub(VFPRINTF_R_ARG_SLOT)
}

/// The event check at a loop's back edge (the generated loop carries on
/// whatever the event asks).
#[inline]
pub(crate) fn vfprintf_r_back_edge(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

/// Push the frame, save `s0`-`s7`, `fp` and `ra`; `s1` = the file, `s3` =
/// `ap`, `fp` = `fmt`; call `localeconv` (result unused); clear the count
/// and the multibyte state.
pub(crate) fn vfprintf_r_prologue(c: &mut Cpu) -> Flow {
    c.cycles += 22;
    let frame = Frame::open(c, VFPRINTF_R_FRAME);
    for (reg, slot) in VFPRINTF_R_SAVED {
        frame.save(c, reg, slot);
    }
    frame.save_ra(c, VFPRINTF_R_SLOT_RA);
    c.g[S1][0] = c.g[A1][0];
    c.g[S3][0] = c.g[A3][0];
    c.g[FP][0] = c.g[A2][0];
    callee::LOCALECONV.call(c, 0x0041_b764)?;
    c.g[V0][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WC));
    c.g[V1][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_MBSTATE));
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET), 0);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PWC), c.g[V0][0]);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PMBSTATE), c.g[V1][0]);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_MBSTATE), 0);
    Ok(())
}

/// Step `fmt` over multibyte characters until a `'%'` (left on it) or the
/// end (`s0 = n <= 0`).
pub(crate) fn vfprintf_r_scan_literal(c: &mut Cpu) -> Flow {
    loop {
        c.cycles += 11;
        c.g[A0][0] = c.lw(VFPRINTF_R_IMPURE_PTR);
        c.g[A3][0] = c.lw(VFPRINTF_R_MB_CUR_MAX);
        c.g[A1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PWC));
        c.g[A2][0] = c.g[FP][0];
        c.g[T0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PMBSTATE));
        callee::MBTOWC_R.call(c, 0x0041_b7a8)?;
        c.g[S0][0] = c.g[V0][0];
        let stop = (c.g[S0][0] as i64) <= 0;
        c.g[V0][0] = c.lhu(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WC));
        if stop {
            return Ok(());
        }
        c.cycles += 2;
        let percent = c.g[V0][0] == c.g[S2][0];
        let n = c.g[S0][0] as u32;
        c.g[FP][0] = addu(c.g[FP][0], n as u64);
        if percent {
            c.cycles += 1;
            c.g[FP][0] = subu(c.g[FP][0], 1);
            return Ok(());
        }
        vfprintf_r_back_edge(c, VFPRINTF_R_HEAD_SCAN);
    }
}

/// Write the run `s4..fmt` (length in `s2`) and count it.
pub(crate) fn vfprintf_r_write_literal(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[S2][0] = subu(c.g[FP][0], c.g[S4][0]);
    if c.g[S2][0] == 0 {
        return Ok(());
    }
    let start = c.g[S4][0];
    vfprintf_r_write(c, start, S2, VFPRINTF_R_LITERAL_WRITE)?;
    c.cycles += 3;
    c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    let n = c.g[S2][0] as u32;
    c.g[V0][0] = addu(c.g[V0][0], n as u64);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET), c.g[V0][0]);
    Ok(())
}

/// After a literal run: the end of the format, a full string buffer, or a
/// conversion (with the sign cleared).
pub(crate) fn vfprintf_r_literal_end(c: &mut Cpu) -> VfprintfRLiteralEnd {
    c.cycles += 2;
    if (c.g[S0][0] as i64) <= 0 {
        c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
        return VfprintfRLiteralEnd::EndOfFormat;
    }
    c.cycles += 3;
    c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    if (c.g[V0][0] as i64) <= 0 {
        c.cycles += 4;
        c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS)) & VFPRINTF_R_SSTR;
        let string = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
        if string {
            return VfprintfRLiteralEnd::BufferFull;
        }
        c.cycles += 1;
    }
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), 0);
    VfprintfRLiteralEnd::Conversion
}

/// Write `n` (register `len`) bytes from `src`: copied into a string
/// buffer (as much as fits), or through `vfprintf_BufferedWrite`.
pub(crate) fn vfprintf_r_write(c: &mut Cpu, src: u64, len: usize, at: VfprintfRWrite) -> Flow {
    c.cycles += 4;
    c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS)) & VFPRINTF_R_SSTR;
    if c.g[V0][0] == 0 {
        c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
        vfprintf_r_buffered_fd(c);
        c.cycles += 4;
        c.g[A1][0] = src;
        c.g[A2][0] = c.g[len][0];
        c.g[A3][0] = 0;
        return callee::VFPRINTF_BUFFERED_WRITE.call(c, at.buffered);
    }
    c.cycles += 4;
    c.g[A2][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    c.g[V0][0] = slt(c.g[len][0], c.g[A2][0]);
    let fits = c.g[V0][0] != 0;
    c.g[A1][0] = src;
    if fits {
        c.cycles += 10;
        c.g[A0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
        c.g[A2][0] = c.g[len][0];
        callee::MEMCPY.call(c, at.copy)?;
        let n = c.g[len][0] as u32;
        vfprintf_r_advance(c, n);
    } else {
        c.cycles += 9;
        c.g[A0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
        c.g[A1][0] = src;
        callee::MEMCPY.call(c, at.fill)?;
        vfprintf_r_fill(c);
    }
    Ok(())
}

/// `a0 = _file` for `vfprintf_BufferedWrite`; when the whole flags/file
/// word (in `v0`) is 0, `_file` is set to 1 first.
pub(crate) fn vfprintf_r_buffered_fd(c: &mut Cpu) {
    c.cycles += 2;
    if c.g[V0][0] == 0 {
        c.cycles += 3;
        c.g[V0][0] = 1;
        c.sh(vfprintf_r_file(c, VFPRINTF_R_FILE_FD), c.g[V0][0]);
    }
    c.g[A0][0] = c.lh(vfprintf_r_file(c, VFPRINTF_R_FILE_FD));
}

/// `_p += n; _w -= n` after copying `n` bytes (both fields reloaded).
pub(crate) fn vfprintf_r_advance(c: &mut Cpu, n: u32) {
    c.g[V1][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
    c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    c.g[V1][0] = addu(c.g[V1][0], n as u64);
    c.g[V0][0] = subu(c.g[V0][0], n as u64);
    c.sw(vfprintf_r_file(c, VFPRINTF_R_FILE_P), c.g[V1][0]);
    c.sw(vfprintf_r_file(c, VFPRINTF_R_FILE_W), c.g[V0][0]);
}

/// `_p += _w; _w = 0` after filling the rest of the buffer.
pub(crate) fn vfprintf_r_fill(c: &mut Cpu) {
    c.g[V1][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
    c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    c.sw(vfprintf_r_file(c, VFPRINTF_R_FILE_W), 0);
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.sw(vfprintf_r_file(c, VFPRINTF_R_FILE_P), c.g[V1][0]);
}

/// Parse one conversion: reset flags (`s5`), width, precision (`s7` = -1)
/// and walk the flag/modifier characters until a conversion arm finishes.
pub(crate) fn vfprintf_r_conversion(c: &mut Cpu) -> Result<VfprintfRConverted, Unwound> {
    use VfprintfRParse::{Advance, ReadChar};
    use VfprintfRSpec::{Done, Next};
    c.cycles += 5;
    c.g[FP][0] = addu(c.g[FP][0], 1);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_DPREC), 0);
    c.g[S5][0] = 0;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH), 0);
    c.g[S7][0] = u64::MAX;
    let mut at = ReadChar;
    loop {
        if at == ReadChar {
            c.cycles += 1;
            c.g[S6][0] = c.lb(c.g[FP][0] as u32);
            at = Advance;
        }
        if at == Advance {
            c.cycles += 1;
            c.g[FP][0] = addu(c.g[FP][0], 1);
        }
        match vfprintf_r_spec(c)? {
            Next(next) => {
                vfprintf_r_back_edge(c, next.head());
                at = next;
            }
            Done(done) => return Ok(done),
        }
    }
}

/// Dispatch the character in `s6` through the game's conversion table.
pub(crate) fn vfprintf_r_spec(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    use vfprintf_r_arm as arm;
    use VfprintfRParse::ReadChar;
    use VfprintfRSpec::Next;
    c.cycles += 4;
    c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_sub(VFPRINTF_R_SPEC_FIRST));
    let in_table = c.g[V1][0] < VFPRINTF_R_SPEC_COUNT;
    c.g[V0][0] = VFPRINTF_R_RODATA_HI as u64;
    if !in_table {
        return Ok(vfprintf_r_spec_other(c));
    }
    c.cycles += 6;
    let index = c.g[V1][0] as u32;
    c.g[V0][0] = sx(VFPRINTF_R_SPEC_TABLE);
    c.g[V1][0] = sx(VFPRINTF_R_SPEC_TABLE.wrapping_add(index << 2));
    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
    let target = c.g[A0][0] as u32;
    Ok(match target {
        arm::SPACE => vfprintf_r_flag_space(c),
        arm::ALT => vfprintf_r_flag(c, ALT),
        arm::GROUP => vfprintf_r_flag(c, GROUP),
        arm::STAR => vfprintf_r_width_arg(c),
        arm::MINUS => vfprintf_r_flag(c, LEFT),
        arm::PLUS => {
            c.cycles += 3;
            c.g[V0][0] = b'+' as u64;
            c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), c.g[V0][0]);
            Next(ReadChar)
        }
        arm::DOT => vfprintf_r_precision(c),
        arm::ZERO => vfprintf_r_flag(c, ZEROPAD),
        arm::DIGIT => vfprintf_r_width_digits(c),
        arm::LONG_DOUBLE => vfprintf_r_flag(c, VFPRINTF_R_LONGDBL),
        arm::SHORT => vfprintf_r_flag(c, SHORTINT),
        arm::LONG => vfprintf_r_long(c),
        arm::QUAD => vfprintf_r_flag(c, LONGLONG),
        arm::CHAR => vfprintf_r_char(c),
        arm::LONG_DECIMAL => {
            c.cycles += 1;
            c.g[S5][0] |= LONGINT;
            vfprintf_r_signed(c)?
        }
        arm::DECIMAL => vfprintf_r_signed(c)?,
        arm::FLOAT => vfprintf_r_float(c)?,
        arm::COUNT => vfprintf_r_store_count(c),
        arm::LONG_OCTAL => {
            c.cycles += 1;
            c.g[S5][0] |= LONGINT;
            vfprintf_r_unsigned(c, VFPRINTF_R_OCT)?
        }
        arm::OCTAL => vfprintf_r_unsigned(c, VFPRINTF_R_OCT)?,
        arm::POINTER => vfprintf_r_pointer(c)?,
        arm::STRING => vfprintf_r_string(c)?,
        arm::LONG_UNSIGNED => {
            c.cycles += 1;
            c.g[S5][0] |= LONGINT;
            vfprintf_r_unsigned(c, VFPRINTF_R_DEC)?
        }
        arm::UNSIGNED => vfprintf_r_unsigned(c, VFPRINTF_R_DEC)?,
        arm::HEX_UPPER => {
            c.cycles += 3;
            c.g[V0][0] = sx(VFPRINTF_R_DIGITS_UPPER);
            vfprintf_r_hex(c)?
        }
        arm::HEX_LOWER => {
            c.cycles += 2;
            c.g[V0][0] = sx(VFPRINTF_R_DIGITS_LOWER);
            vfprintf_r_hex(c)?
        }
        arm::OTHER => vfprintf_r_spec_other(c),
        _ => {
            c.jump_out(target, VFPRINTF_R_ENTRY, VFPRINTF_R_END);
            return Err(Unwound);
        }
    })
}

/// A flag that only sets a bit.
pub(crate) fn vfprintf_r_flag(c: &mut Cpu, flag: u64) -> VfprintfRSpec {
    use VfprintfRParse::ReadChar;
    use VfprintfRSpec::Next;
    c.cycles += 2;
    c.g[S5][0] |= flag;
    Next(ReadChar)
}

/// `' '`: a blank sign unless one is set (then the next character is
/// read here).
pub(crate) fn vfprintf_r_flag_space(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRParse::{Advance, ReadChar};
    use VfprintfRSpec::Next;
    c.cycles += 3;
    c.g[V0][0] = c.lb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
    if c.g[V0][0] != 0 {
        c.g[S6][0] = c.lb(c.g[FP][0] as u32);
        return Next(Advance);
    }
    c.cycles += 3;
    c.g[V0][0] = b' ' as u64;
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), c.g[V0][0]);
    Next(ReadChar)
}

/// `'*'`: the width from the next argument; a negative one means `'-'`.
pub(crate) fn vfprintf_r_width_arg(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRParse::ReadChar;
    use VfprintfRSpec::Next;
    c.cycles += 4;
    vfprintf_r_next_arg(c);
    c.g[V1][0] = c.lw(vfprintf_r_arg(c));
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH), c.g[V1][0]);
    if (c.g[V1][0] as i64) >= 0 {
        return Next(ReadChar);
    }
    c.cycles += 2;
    c.g[V1][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH), c.g[V1][0]);
    vfprintf_r_flag(c, LEFT)
}

/// `prec = s0 > -2 ? s0 : -1` (a negative precision means none).
pub(crate) fn vfprintf_r_set_precision(c: &mut Cpu) {
    c.g[S7][0] = u64::MAX;
    c.g[V0][0] = slt(c.g[V0][0], c.g[S0][0]);
    if c.g[V0][0] != 0 {
        c.g[S7][0] = c.g[S0][0];
    }
}

/// `v0 = (s6 - '0') < 10`.
pub(crate) fn vfprintf_r_is_digit(c: &mut Cpu) -> bool {
    c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_sub(b'0' as u32));
    c.g[V0][0] = (c.g[V0][0] < 10) as u64;
    c.g[V0][0] != 0
}

/// `'.'`: the precision, from the next argument (`.*`) or the digits.
pub(crate) fn vfprintf_r_precision(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRParse::{Dispatch, ReadChar};
    use VfprintfRSpec::Next;
    c.cycles += 4;
    c.g[S6][0] = c.lb(c.g[FP][0] as u32);
    c.g[V0][0] = b'*' as u64;
    let star = c.g[S6][0] == c.g[V0][0];
    c.g[FP][0] = addu(c.g[FP][0], 1);
    if star {
        c.cycles += 7;
        vfprintf_r_next_arg(c);
        c.g[V0][0] = -2i64 as u64;
        c.g[S0][0] = c.lw(vfprintf_r_arg(c));
        vfprintf_r_set_precision(c);
        return Next(ReadChar);
    }
    c.cycles += 4;
    let digit = vfprintf_r_is_digit(c);
    c.g[S0][0] = 0;
    if digit {
        c.cycles += 1;
        c.g[V1][0] = 10;
        vfprintf_r_decimal_digits(c, VFPRINTF_R_HEAD_PREC_DIGITS);
    }
    c.cycles += 5;
    c.g[V0][0] = -2i64 as u64;
    vfprintf_r_set_precision(c);
    Next(Dispatch)
}

/// `s0 = s0 * 10 + digit` over the digits from `s6` on (`v1` = 10); `s6`
/// ends on the first non-digit, `fmt` one past it.
pub(crate) fn vfprintf_r_decimal_digits(c: &mut Cpu, head: u32) {
    loop {
        c.cycles += 8;
        c.mult(0, V0, S0, V1);
        c.g[V0][0] = subu(c.g[V0][0], b'0' as u64);
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
        c.g[S6][0] = c.lb(c.g[FP][0] as u32);
        let more = vfprintf_r_is_digit(c);
        c.g[FP][0] = addu(c.g[FP][0], 1);
        if !more {
            return;
        }
        vfprintf_r_back_edge(c, head);
    }
}

/// `'1'..='9'`: the width digits.
pub(crate) fn vfprintf_r_width_digits(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRParse::Dispatch;
    use VfprintfRSpec::Next;
    c.cycles += 3;
    c.g[S0][0] = 0;
    c.g[V1][0] = 10;
    vfprintf_r_decimal_digits(c, VFPRINTF_R_HEAD_WIDTH_DIGITS);
    c.cycles += 2;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH), c.g[S0][0]);
    Next(Dispatch)
}

/// `'l'`: long, or `"ll"` (long long, as `'q'`).
pub(crate) fn vfprintf_r_long(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRParse::ReadChar;
    use VfprintfRSpec::Next;
    c.cycles += 4;
    c.g[V1][0] = c.lb(c.g[FP][0] as u32);
    c.g[V0][0] = b'l' as u64;
    if c.g[V1][0] != c.g[V0][0] {
        c.g[S5][0] |= LONGINT;
        return Next(ReadChar);
    }
    c.cycles += 1;
    c.g[FP][0] = addu(c.g[FP][0], 1);
    vfprintf_r_flag(c, LONGLONG)
}

/// `'c'`: the argument's low byte, staged in the frame.
pub(crate) fn vfprintf_r_char(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRConverted::Field;
    use VfprintfRSpec::Done;
    c.cycles += 11;
    vfprintf_r_next_arg(c);
    c.g[V0][0] = 1;
    c.g[V1][0] = c.lbu(vfprintf_r_arg(c));
    c.g[A0][0] = c.g[S5][0] & LEFT;
    c.g[S4][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_BUF));
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_BUF), c.g[V1][0]);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A0][0]);
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), 0);
    Done(Field)
}

/// Fetch an integer argument into `s0`: the whole slot for long and long
/// long, a halfword for short, else a word (sign- or zero-extended).
pub(crate) fn vfprintf_r_fetch_int(c: &mut Cpu, signed: bool) {
    c.cycles += 3;
    c.g[V0][0] = c.g[S5][0] & LONGLONG;
    let mut wide = c.g[V0][0] != 0;
    if wide {
        vfprintf_r_next_arg(c);
    } else {
        c.cycles += 3;
        c.g[V0][0] = c.g[S5][0] & LONGINT;
        wide = c.g[V0][0] != 0;
        c.g[V0][0] = c.g[S5][0] & SHORTINT;
        if wide {
            c.cycles += 1;
            vfprintf_r_next_arg(c);
        }
    }
    if wide {
        c.cycles += 2;
        c.g[S0][0] = c.ld(vfprintf_r_arg(c));
        return;
    }
    c.cycles += 2;
    let short = c.g[V0][0] != 0;
    vfprintf_r_next_arg(c);
    let arg = vfprintf_r_arg(c);
    c.g[S0][0] = match (short, signed) {
        (true, true) => {
            c.cycles += 2;
            c.lh(arg)
        }
        (true, false) => {
            c.cycles += 2;
            c.lhu(arg)
        }
        (false, true) => {
            c.cycles += 1;
            c.lw(arg)
        }
        (false, false) => {
            c.cycles += 1;
            c.lwu(arg)
        }
    };
}

/// `'d'`, `'i'`: a signed decimal; a negative value gets a `'-'` and is
/// negated.
pub(crate) fn vfprintf_r_signed(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    vfprintf_r_fetch_int(c, true);
    c.cycles += 2;
    let negative = (c.g[S0][0] as i64) < 0;
    c.g[S2][0] = VFPRINTF_R_DEC;
    if negative {
        c.cycles += 4;
        c.g[V0][0] = b'-' as u64;
        c.g[S0][0] = c.g[S0][0].wrapping_neg();
        c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), c.g[V0][0]);
    }
    vfprintf_r_number(c)
}

/// `'o'`, `'u'`: an unsigned integer in `base`.
pub(crate) fn vfprintf_r_unsigned(c: &mut Cpu, base: u64) -> Result<VfprintfRSpec, Unwound> {
    vfprintf_r_fetch_int(c, false);
    c.cycles += 2;
    c.g[S2][0] = base;
    vfprintf_r_unsigned_number(c)
}

/// `'x'`, `'X'` (digit table in `v0`): hex, with the `0x` prefix for `'#'`
/// and a non-zero value.
pub(crate) fn vfprintf_r_hex(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    c.cycles += 1;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_XDIGS), c.g[V0][0]);
    vfprintf_r_fetch_int(c, false);
    c.cycles += 3;
    c.g[V1][0] = c.g[S5][0] & ALT;
    let alt = c.g[V1][0] != 0;
    c.g[S2][0] = VFPRINTF_R_HEX;
    if alt {
        c.cycles += 2;
        c.g[V0][0] = c.g[S5][0] | HASHX;
        if c.g[S0][0] != 0 {
            c.g[S5][0] = c.g[V0][0];
        }
    }
    vfprintf_r_unsigned_number(c)
}

/// `'p'`: the pointer (a sign-extended word) as `%#x`.
pub(crate) fn vfprintf_r_pointer(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    c.cycles += 9;
    vfprintf_r_next_arg(c);
    c.g[V0][0] = sx(VFPRINTF_R_DIGITS_LOWER);
    c.g[S2][0] = VFPRINTF_R_HEX;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_XDIGS), c.g[V0][0]);
    c.g[S5][0] |= HASHX;
    c.g[S6][0] = b'x' as u64;
    c.g[S0][0] = c.lw(vfprintf_r_arg(c));
    vfprintf_r_unsigned_number(c)
}

/// An unsigned conversion has no sign.
pub(crate) fn vfprintf_r_unsigned_number(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    c.cycles += 1;
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), 0);
    vfprintf_r_number(c)
}

/// Format the integer `s0` in base `s2` backwards from `NUM_END` into `s4`
/// (`dprec` = the precision, which also cancels `'0'`); a zero with
/// precision 0 has no digits.
pub(crate) fn vfprintf_r_number(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    c.cycles += 2;
    let precision = (c.g[S7][0] as i64) >= 0;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_DPREC), c.g[S7][0]);
    if precision {
        c.cycles += 2;
        c.g[V0][0] = !ZEROPAD;
        c.g[S5][0] &= c.g[V0][0];
    }
    c.cycles += 2;
    let nonzero = c.g[S0][0] != 0;
    c.g[S4][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_NUM_END));
    if !nonzero {
        c.cycles += 5;
        c.g[V0][0] = c.g[S5][0] & LEFT;
        c.g[V1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_DPREC));
        c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
        let no_digits = c.g[V1][0] == 0;
        c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[V0][0]);
        if no_digits {
            c.cycles += 1;
            c.g[V0][0] = 1;
            return vfprintf_r_number_size(c);
        }
    }
    c.cycles += 3;
    c.g[V0][0] = VFPRINTF_R_DEC;
    let decimal = c.g[S2][0] == c.g[V0][0];
    c.g[A1][0] = c.g[S5][0] & LEFT;
    if decimal {
        vfprintf_r_decimal(c)?;
        return vfprintf_r_number_size(c);
    }
    c.cycles += 2;
    let octal = c.g[S2][0] == VFPRINTF_R_OCT;
    c.g[V0][0] = VFPRINTF_R_HEX;
    if octal {
        vfprintf_r_octal(c);
        return vfprintf_r_number_size(c);
    }
    c.cycles += 2;
    let hex = c.g[S2][0] == c.g[V0][0];
    c.g[V0][0] = VFPRINTF_R_RODATA_HI as u64;
    if hex {
        vfprintf_r_hexadecimal(c);
        return vfprintf_r_number_size(c);
    }
    c.cycles += 2;
    c.g[A0][0] = c.g[S5][0] & LEFT;
    vfprintf_r_bad_base(c)
}

/// Octal digits; `'#'` adds a leading `'0'` unless there is one.
pub(crate) fn vfprintf_r_octal(c: &mut Cpu) {
    c.cycles += 4;
    c.g[A0][0] = c.g[S5][0] & LEFT;
    c.g[V1][0] = c.g[S5][0] & ALT;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A0][0]);
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    loop {
        c.cycles += 7;
        c.g[V0][0] = c.g[S0][0] & 7;
        c.g[S4][0] = subu(c.g[S4][0], 1);
        c.g[V0][0] = c.g[V0][0].wrapping_add(b'0' as u64) & 0xff;
        c.g[S0][0] >>= 3;
        let more = c.g[S0][0] != 0;
        c.sb(c.g[S4][0] as u32, c.g[V0][0]);
        if !more {
            break;
        }
        vfprintf_r_back_edge(c, VFPRINTF_R_HEAD_OCT);
    }
    c.cycles += 2;
    let alt = c.g[V1][0] != 0;
    c.g[V1][0] = b'0' as u64;
    if !alt {
        c.cycles += 1;
        c.g[V0][0] = 1;
        return;
    }
    c.cycles += 2;
    let leading_zero = c.g[V0][0] == c.g[V1][0];
    c.g[V0][0] = 1;
    if !leading_zero {
        c.cycles += 3;
        c.g[S4][0] = subu(c.g[S4][0], 1);
        c.sb(c.g[S4][0] as u32, c.g[V1][0]);
    }
}

/// Decimal digits (64-bit, through `__umoddi3`/`__udivdi3` while `s0 >= 10`).
pub(crate) fn vfprintf_r_decimal(c: &mut Cpu) -> Flow {
    c.cycles += 4;
    c.g[V0][0] = (c.g[S0][0] < 10) as u64;
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    let single = c.g[V0][0] != 0;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A1][0]);
    if !single {
        c.cycles += 2;
        c.g[A0][0] = c.g[S0][0];
        loop {
            c.cycles += 13;
            c.g[A1][0] = 10;
            callee::UMODDI3.call(c, 0x0041_be48)?;
            c.g[S4][0] = subu(c.g[S4][0], 1);
            c.g[V0][0] = c.g[V0][0].wrapping_add(b'0' as u64);
            c.g[A0][0] = c.g[S0][0];
            c.g[V0][0] &= 0xff;
            c.g[A1][0] = 10;
            c.sb(c.g[S4][0] as u32, c.g[V0][0]);
            callee::UDIVDI3.call(c, 0x0041_be64)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[V0][0] = (c.g[S0][0] < 10) as u64;
            let more = c.g[V0][0] == 0;
            c.g[A0][0] = c.g[S0][0];
            if !more {
                break;
            }
            vfprintf_r_back_edge(c, VFPRINTF_R_HEAD_DEC);
        }
    }
    c.cycles += 5;
    c.g[V0][0] = c.g[S0][0].wrapping_add(b'0' as u64) & 0xff;
    c.g[S4][0] = subu(c.g[S4][0], 1);
    c.sb(c.g[S4][0] as u32, c.g[V0][0]);
    c.cycles += 1;
    c.g[V0][0] = 1;
    Ok(())
}

/// Hex digits through the table at `XDIGS`.
pub(crate) fn vfprintf_r_hexadecimal(c: &mut Cpu) {
    c.cycles += 4;
    c.g[A2][0] = c.g[S5][0] & LEFT;
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A2][0]);
    loop {
        c.cycles += 10;
        c.g[V1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_XDIGS));
        // The nibble, sign-extended from 32 bits (`dsll32`/`dsra32`).
        c.g[V0][0] = sx((c.g[S0][0] & 0xf) as u32);
        c.g[S4][0] = subu(c.g[S4][0], 1);
        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[S0][0] >>= 4;
        c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
        let more = c.g[S0][0] != 0;
        c.sb(c.g[S4][0] as u32, c.g[V1][0]);
        if !more {
            break;
        }
        vfprintf_r_back_edge(c, VFPRINTF_R_HEAD_HEX);
    }
    c.cycles += 2;
    c.g[V0][0] = 1;
}

/// A base other than 0/1/2 (never set): the field is the error message.
pub(crate) fn vfprintf_r_bad_base(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    use VfprintfRConverted::Field;
    use VfprintfRSpec::Done;
    c.cycles += 7;
    c.g[S4][0] = sx(VFPRINTF_R_BAD_BASE);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A0][0]);
    c.g[A0][0] = c.g[S4][0];
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    callee::STRLEN.call(c, 0x0041_bedc)?;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
    Ok(Done(Field))
}

/// `size = NUM_END - s4` (`v0` = 1 on entry); a grouped (`'\''`) decimal
/// is copied with separators into `BUF` instead.
pub(crate) fn vfprintf_r_number_size(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    use VfprintfRConverted::Field;
    use VfprintfRSpec::Done;
    c.cycles += 2;
    let decimal = c.g[S2][0] == c.g[V0][0];
    c.g[V0][0] = sx(sp(c).wrapping_sub(c.g[S4][0] as u32));
    if decimal {
        c.cycles += 3;
        c.g[V0][0] = c.g[S5][0] & GROUP;
        let grouped = c.g[V0][0] != 0;
        c.g[A1][0] = c.g[S4][0];
        if grouped {
            c.cycles += 3;
            c.g[A2][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_NUM_END));
            c.g[A0][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_BUF));
            c.g[A3][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
            vfprintf_r_insert_thousands(c)?;
            return Ok(Done(Field));
        }
        c.cycles += 1;
        c.g[V0][0] = sx(sp(c).wrapping_sub(c.g[S4][0] as u32));
    }
    c.cycles += 3;
    c.g[V0][0] = addu(c.g[V0][0], VFPRINTF_R_SLOT_NUM_END as u64);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
    Ok(Done(Field))
}

/// `s4 = vfprintf_InsertThousandsSep(a0, a1, a2, &size)`.
pub(crate) fn vfprintf_r_insert_thousands(c: &mut Cpu) -> Flow {
    c.cycles += 4;
    callee::INSERT_THOUSANDS_SEP.call(c, 0x0041_bf10)?;
    c.g[S4][0] = c.g[V0][0];
    Ok(())
}

/// `'e'`, `'E'`, `'f'`, `'g'`, `'G'`: the double in the next slot, precision
/// 6 by default, through `vfprintf_FloatToStr` (`a3` = trim trailing zeros:
/// set by `%g`, cleared by `'#'`, which also turns precision 0 into 1).
pub(crate) fn vfprintf_r_float(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    use VfprintfRConverted::Field;
    use VfprintfRSpec::Done;
    c.cycles += 8;
    c.g[V0][0] = !c.g[S7][0];
    c.g[V1][0] = 6;
    vfprintf_r_next_arg(c);
    if c.g[V0][0] == 0 {
        c.g[S7][0] = c.g[V1][0];
    }
    c.g[S4][0] = c.ld(vfprintf_r_arg(c));
    c.g[V0][0] = b'g' as u64;
    let mut general = c.g[S6][0] == c.g[V0][0];
    c.g[A3][0] = 0;
    if !general {
        c.cycles += 3;
        c.g[V0][0] = b'G' as u64;
        general = c.g[S6][0] == c.g[V0][0];
        c.g[V0][0] = c.g[S5][0] & ALT;
    }
    if general {
        vfprintf_r_float_general(c)?;
    }
    c.cycles += 2;
    let alt = c.g[V0][0] != 0;
    c.g[V0][0] = 1;
    if alt {
        c.cycles += 2;
        c.g[A3][0] = 0;
        if c.g[S7][0] == 0 {
            c.g[S7][0] = c.g[V0][0];
        }
    }
    c.cycles += 14;
    c.g[A1][0] = c.g[S7][0];
    c.g[A0][0] = c.g[S4][0];
    c.g[A2][0] = c.g[S6][0];
    c.g[T0][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
    callee::VFPRINTF_FLOAT_TO_STR.call(c, 0x0041_bb78)?;
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    c.g[A1][0] = c.g[S5][0] & LEFT;
    c.g[S4][0] = c.g[V0][0];
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A1][0]);
    c.g[A0][0] = c.g[S4][0];
    callee::STRLEN.call(c, 0x0041_bb90)?;
    c.g[V1][0] = c.g[S5][0] & GROUP;
    let grouped = c.g[V1][0] != 0;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
    if grouped {
        c.cycles += 5;
        c.g[A0][0] = c.g[S4][0];
        c.g[A3][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
        c.g[A2][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A1][0] = c.g[A0][0];
        vfprintf_r_insert_thousands(c)?;
    }
    Ok(Done(Field))
}

/// `%g`: `%e` style (`'e'`/`'E'` in `s6`) when `log10|x|` (1.0 for zero) is
/// below -4 or not below the precision, else `%f`; trims zeros (`a3` = 1).
pub(crate) fn vfprintf_r_float_general(c: &mut Cpu) -> Flow {
    c.cycles += 6;
    c.g[S2][0] = 0;
    c.g[A0][0] = c.g[S4][0];
    c.g[A1][0] = c.g[S2][0];
    callee::CMPDF2.call(c, 0x0041_bac0)?;
    let zero = c.g[V0][0] == 0;
    c.g[S0][0] = c.g[S4][0];
    if zero {
        c.cycles += 2;
        c.g[S0][0] = VFPRINTF_R_DOUBLE_ONE;
    } else {
        c.cycles += 5;
        c.g[A0][0] = c.g[S4][0];
        c.g[A1][0] = c.g[S2][0];
        callee::CMPDF2.call(c, 0x0041_bad4)?;
        let negative = (c.g[V0][0] as i64) < 0;
        c.g[A0][0] = c.g[S2][0];
        if negative {
            c.cycles += 3;
            c.g[A1][0] = c.g[S4][0];
            callee::SUBDF3.call(c, 0x0041_bae4)?;
            c.g[S0][0] = c.g[V0][0];
        }
        c.cycles += 4;
        c.g[A0][0] = c.g[S0][0];
        callee::IEEE754_LOG10.call(c, 0x0041_baf0)?;
        c.g[S0][0] = c.g[V0][0];
    }
    c.cycles += 6;
    c.g[A1][0] = VFPRINTF_R_DOUBLE_MINUS_FOUR;
    c.g[A0][0] = c.g[S0][0];
    callee::CMPDF2.call(c, 0x0041_bb10)?;
    let mut exponential = (c.g[V0][0] as i64) < 0;
    c.g[A0][0] = c.g[S6][0] ^ b'g' as u64;
    if !exponential {
        c.cycles += 7;
        c.g[A0][0] = c.g[S7][0];
        callee::FLOATSIDF.call(c, 0x0041_bb20)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[V0][0];
        callee::CMPDF2.call(c, 0x0041_bb2c)?;
        exponential = (c.g[V0][0] as i64) >= 0;
        c.g[A0][0] = c.g[S6][0] ^ b'g' as u64;
    }
    if exponential {
        c.cycles += 5;
        c.g[V0][0] = b'e' as u64;
        c.g[V1][0] = b'E' as u64;
        c.g[S6][0] = c.g[V0][0];
        if c.g[A0][0] != 0 {
            c.g[S6][0] = c.g[V1][0];
        }
    } else {
        c.cycles += 1;
        c.g[S6][0] = b'f' as u64;
    }
    c.cycles += 2;
    c.g[A3][0] = 1;
    c.g[V0][0] = c.g[S5][0] & ALT;
    Ok(())
}

/// `'s'`: the string (`"(null)"` for NULL), its length bounded by the
/// precision through `memchr`.
pub(crate) fn vfprintf_r_string(c: &mut Cpu) -> Result<VfprintfRSpec, Unwound> {
    use VfprintfRConverted::Field;
    use VfprintfRSpec::Done;
    c.cycles += 4;
    vfprintf_r_next_arg(c);
    c.g[S4][0] = c.lw(vfprintf_r_arg(c));
    let null = c.g[S4][0] == 0;
    c.g[V0][0] = VFPRINTF_R_RODATA_HI as u64;
    if null {
        c.cycles += 1;
        c.g[S4][0] = sx(VFPRINTF_R_NULL_STR);
    }
    c.cycles += 2;
    let unbounded = (c.g[S7][0] as i64) < 0;
    c.g[A0][0] = c.g[S4][0];
    if unbounded {
        c.cycles += 3;
        callee::STRLEN.call(c, 0x0041_bccc)?;
        c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
    } else {
        c.cycles += 5;
        c.g[A1][0] = 0;
        c.g[A2][0] = c.g[S7][0];
        callee::MEMCHR.call(c, 0x0041_bca8)?;
        let no_nul = c.g[V0][0] == 0;
        c.g[V0][0] = subu(c.g[V0][0], c.g[S4][0]);
        let mut clip = no_nul;
        if !no_nul {
            c.cycles += 3;
            c.g[V1][0] = slt(c.g[S7][0], c.g[V0][0]);
            clip = c.g[V1][0] != 0;
            c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
        }
        if clip {
            c.cycles += 2;
            c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[S7][0]);
        }
    }
    c.cycles += 5;
    c.g[A2][0] = c.g[S5][0] & LEFT;
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), 0);
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A2][0]);
    Ok(Done(Field))
}

/// `'n'`: store the count through the pointer argument (doubleword for
/// long and long long, halfword for short, else word).
pub(crate) fn vfprintf_r_store_count(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRConverted::Stored;
    use VfprintfRSpec::Done;
    c.cycles += 3;
    c.g[V0][0] = c.g[S5][0] & LONGLONG;
    let long_long = c.g[V0][0] != 0;
    c.g[A2][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    if long_long {
        c.cycles += 4;
        vfprintf_r_next_arg(c);
        c.g[V0][0] = c.lw(vfprintf_r_arg(c));
        c.sd(c.g[V0][0] as u32, c.g[A2][0]);
        return Done(Stored);
    }
    c.cycles += 3;
    c.g[V0][0] = c.g[S5][0] & LONGINT;
    let long = c.g[V0][0] != 0;
    c.g[V1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    if long {
        c.cycles += 4;
        vfprintf_r_next_arg(c);
        c.g[V0][0] = c.lw(vfprintf_r_arg(c));
        c.sd(c.g[V0][0] as u32, c.g[V1][0]);
        return Done(Stored);
    }
    c.cycles += 3;
    c.g[V0][0] = c.g[S5][0] & SHORTINT;
    let short = c.g[V0][0] != 0;
    c.g[A0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    if short {
        c.cycles += 4;
        vfprintf_r_next_arg(c);
        c.g[V0][0] = c.lw(vfprintf_r_arg(c));
        c.sh(c.g[V0][0] as u32, c.g[A0][0]);
        return Done(Stored);
    }
    c.cycles += 5;
    vfprintf_r_next_arg(c);
    c.g[A1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    c.g[V0][0] = c.lw(vfprintf_r_arg(c));
    c.sw(c.g[V0][0] as u32, c.g[A1][0]);
    Done(Stored)
}

/// Any other character: NUL ends the format, anything else (`'%'` too) is
/// printed as a one-character field.
pub(crate) fn vfprintf_r_spec_other(c: &mut Cpu) -> VfprintfRSpec {
    use VfprintfRConverted::{EndOfFormat, Field};
    use VfprintfRSpec::Done;
    c.cycles += 2;
    let end = c.g[S6][0] == 0;
    c.g[V0][0] = 1;
    if end {
        return Done(EndOfFormat);
    }
    c.cycles += 7;
    c.g[A1][0] = c.g[S5][0] & LEFT;
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_BUF), c.g[S6][0]);
    c.g[S4][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_BUF));
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE), c.g[V0][0]);
    c.g[S7][0] = c.g[S5][0] & VFPRINTF_R_PADDING;
    c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN), 0);
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT), c.g[A1][0]);
    Done(Field)
}

/// Write a formatted field: blanks (right-justified), sign or prefix,
/// zeros (`'0'`), zeros to the precision, the string, blanks
/// (left-justified), then count `max(width, realsz)`.
pub(crate) fn vfprintf_r_emit(c: &mut Cpu) -> Flow {
    c.cycles += 7;
    c.g[A2][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
    c.g[A0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_DPREC));
    c.g[V1][0] = c.lb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
    c.g[V0][0] = slt(c.g[A2][0], c.g[A0][0]);
    if c.g[V0][0] == 0 {
        c.g[A0][0] = c.g[A2][0];
    }
    let signed = c.g[V1][0] != 0;
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ), c.g[A0][0]);
    if signed {
        c.cycles += 3;
        c.g[A0][0] = addu(c.g[A0][0], 1);
        c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ), c.g[A0][0]);
    } else {
        c.cycles += 4;
        c.g[A1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ));
        c.g[V0][0] = c.g[S5][0] & HASHX;
        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
        c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ), c.g[A1][0]);
    }

    c.cycles += 2;
    let right_blanks = c.g[S7][0] == 0;
    c.g[V0][0] = c.lb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
    if right_blanks {
        c.cycles += 5;
        c.g[A2][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH));
        c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ));
        vfprintf_r_pad_gap(c, A2, V0, &VFPRINTF_R_PAD_BLANKS_BEFORE)?;
        c.cycles += 1;
        c.g[V0][0] = c.lb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
    }

    vfprintf_r_sign_and_prefix(c)?;

    c.cycles += 2;
    let zero_padded = c.g[S7][0] == c.g[V0][0];
    c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
    if zero_padded {
        c.cycles += 5;
        c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH));
        c.g[V1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ));
        vfprintf_r_pad_gap(c, V0, V1, &VFPRINTF_R_PAD_ZEROS_WIDTH)?;
        c.cycles += 1;
        c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
    }

    c.cycles += 4;
    c.g[A0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_DPREC));
    vfprintf_r_pad_gap(c, A0, V0, &VFPRINTF_R_PAD_ZEROS_PREC)?;

    vfprintf_r_write_field(c)?;

    c.cycles += 3;
    c.g[A1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_LEFT));
    let left = c.g[A1][0] != 0;
    c.g[A2][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH));
    if left {
        c.cycles += 4;
        c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ));
        vfprintf_r_pad_gap(c, A2, V0, &VFPRINTF_R_PAD_BLANKS_AFTER)?;
    }

    vfprintf_r_count_field(c);
    Ok(())
}

/// `s0 = want - have`; pad `s0` characters when positive (`v0 = s0 < 17`).
pub(crate) fn vfprintf_r_pad_gap(
    c: &mut Cpu,
    want: usize,
    have: usize,
    pad: &VfprintfRPad,
) -> Flow {
    c.g[S0][0] = subu(c.g[want][0], c.g[have][0]);
    let none = (c.g[S0][0] as i64) <= 0;
    c.g[V0][0] = slt(c.g[S0][0], (VFPRINTF_R_PAD_CHUNK + 1) as u64);
    if none {
        return Ok(());
    }
    vfprintf_r_pad(c, pad)
}

/// A pad table addressed from `s2` (`lui 0x4a` in the loop's setup).
pub(crate) fn vfprintf_r_pad_table(c: &Cpu, table: u32) -> u64 {
    sx((c.g[S2][0] as u32).wrapping_sub(VFPRINTF_R_RODATA_HI - table))
}

/// Write `s0` (> 0) pad characters: 16 at a time while more than 16 are
/// left, then the rest.
pub(crate) fn vfprintf_r_pad(c: &mut Cpu, pad: &VfprintfRPad) -> Flow {
    c.cycles += 2;
    let short = c.g[V0][0] != 0;
    c.g[S2][0] = VFPRINTF_R_RODATA_HI as u64;
    if !short {
        c.cycles += pad.setup_cycles;
        if let Some(one) = pad.one {
            c.g[one][0] = 1;
        }
        c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
        loop {
            vfprintf_r_pad_chunk(c, pad)?;
            c.cycles += 4;
            c.g[S0][0] = subu(c.g[S0][0], VFPRINTF_R_PAD_CHUNK as u64);
            c.g[V0][0] = slt(c.g[S0][0], (VFPRINTF_R_PAD_CHUNK + 1) as u64);
            if c.g[V0][0] != 0 {
                break;
            }
            c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
            vfprintf_r_back_edge(c, pad.head);
        }
    }
    let table = vfprintf_r_pad_table(c, pad.table);
    vfprintf_r_write(c, table, S0, pad.rest)
}

/// One 16-character chunk (`v0` = the file flags): through
/// `vfprintf_BufferedWrite`, `memcpy` when it fills the buffer, else an
/// inline unaligned 16-byte copy.
pub(crate) fn vfprintf_r_pad_chunk(c: &mut Cpu, pad: &VfprintfRPad) -> Flow {
    c.cycles += 3;
    c.g[V0][0] &= VFPRINTF_R_SSTR;
    if c.g[V0][0] == 0 {
        c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
        match pad.one {
            None => {
                vfprintf_r_buffered_fd(c);
                c.cycles += 4;
            }
            Some(one) => {
                c.cycles += 2;
                if c.g[V0][0] == 0 {
                    c.sh(vfprintf_r_file(c, VFPRINTF_R_FILE_FD), c.g[one][0]);
                }
                c.cycles += 5;
                c.g[A0][0] = c.lh(vfprintf_r_file(c, VFPRINTF_R_FILE_FD));
            }
        }
        c.g[A1][0] = vfprintf_r_pad_table(c, pad.table);
        c.g[A2][0] = VFPRINTF_R_PAD_CHUNK as u64;
        c.g[A3][0] = 0;
        return callee::VFPRINTF_BUFFERED_WRITE.call(c, pad.chunk_buffered);
    }
    c.cycles += 4;
    c.g[A2][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    c.g[V0][0] = slt(c.g[A2][0], (VFPRINTF_R_PAD_CHUNK + 1) as u64);
    if c.g[V0][0] != 0 {
        c.g[A0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
        c.cycles += 8;
        c.g[A1][0] = vfprintf_r_pad_table(c, pad.table);
        callee::MEMCPY.call(c, pad.chunk_copy)?;
        vfprintf_r_fill(c);
        return Ok(());
    }
    c.cycles += 17;
    c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
    c.g[pad.chunk_base][0] = vfprintf_r_pad_table(c, pad.table);
    let src = c.g[pad.chunk_base][0] as u32;
    let dst = c.g[V0][0] as u32;
    let [lo, hi] = pad.chunk_regs;
    // Two unaligned doublewords (`ldl`/`ldr` at +7/+0 and +15/+8).
    c.ldl(lo, src.wrapping_add(7));
    c.ldr(lo, src);
    c.ldl(hi, src.wrapping_add(15));
    c.ldr(hi, src.wrapping_add(8));
    c.sdl(lo, dst.wrapping_add(7));
    c.sdr(lo, dst);
    c.sdl(hi, dst.wrapping_add(15));
    c.sdr(hi, dst.wrapping_add(8));
    vfprintf_r_advance(c, VFPRINTF_R_PAD_CHUNK);
    Ok(())
}

/// The sign (`v0` = it, sign-extended), or else the `0x`/`0X` prefix of a
/// `HASHX` field; leaves `v0 = ZEROPAD` for the zero-padding test.
pub(crate) fn vfprintf_r_sign_and_prefix(c: &mut Cpu) -> Flow {
    c.cycles += 2;
    let signed = c.g[V0][0] != 0;
    c.g[V1][0] = c.lbu(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
    if signed {
        c.cycles += 4;
        c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS)) & VFPRINTF_R_SSTR;
        if c.g[V0][0] == 0 {
            c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
            vfprintf_r_buffered_fd(c);
            c.cycles += 6;
            c.g[A1][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
            c.g[A2][0] = 1;
            c.g[A3][0] = 0;
            callee::VFPRINTF_BUFFERED_WRITE.call(c, 0x0041_c168)?;
            c.g[V0][0] = ZEROPAD;
            return Ok(());
        }
        c.cycles += 4;
        c.g[A2][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
        c.g[V0][0] = slt(c.g[A2][0], 2);
        if c.g[V0][0] != 0 {
            c.g[A0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
            c.cycles += 2;
            c.g[A1][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIGN));
            vfprintf_r_fill_prefix(c)?;
        } else {
            // The byte, then the shared 3-cycle store of `_p`/`_w`.
            c.cycles += 7 + 3;
            c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
            c.sb(c.g[V0][0] as u32, c.g[V1][0]);
            vfprintf_r_advance(c, 1);
        }
    } else {
        c.cycles += 3;
        c.g[V0][0] = c.g[S5][0] & HASHX;
        let prefix = c.g[V0][0] != 0;
        c.g[V0][0] = b'0' as u64;
        if prefix {
            c.cycles += 5;
            c.g[V1][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
            c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PREFIX), c.g[V0][0]);
            c.g[V1][0] &= VFPRINTF_R_SSTR;
            let buffered = c.g[V1][0] == 0;
            c.sb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PREFIX_X), c.g[S6][0]);
            if buffered {
                c.cycles += 1;
                c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
                vfprintf_r_buffered_fd(c);
                c.cycles += 4;
                c.g[A1][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PREFIX));
                c.g[A2][0] = 2;
                c.g[A3][0] = 0;
                callee::VFPRINTF_BUFFERED_WRITE.call(c, 0x0041_c21c)?;
            } else {
                c.cycles += 4;
                c.g[A2][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
                c.g[V0][0] = slt(c.g[A2][0], 3);
                if c.g[V0][0] != 0 {
                    c.g[A0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
                    c.cycles += 1;
                    c.g[A1][0] = sx(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PREFIX));
                    vfprintf_r_fill_prefix(c)?;
                } else {
                    // Two bytes, then the shared 3-cycle store of `_p`/`_w`.
                    c.cycles += 9 + 3;
                    c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
                    c.g[V1][0] = c.lb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PREFIX));
                    c.g[A0][0] = c.lb(vfprintf_r_slot(c, VFPRINTF_R_SLOT_PREFIX_X));
                    c.sb(c.g[V0][0] as u32, c.g[V1][0]);
                    c.sb((c.g[V0][0] as u32).wrapping_add(1), c.g[A0][0]);
                    vfprintf_r_advance(c, 2);
                }
            }
        }
    }
    c.cycles += 1;
    c.g[V0][0] = ZEROPAD;
    Ok(())
}

/// The sign or prefix fills the rest of a string buffer (`a0` = `_p`,
/// `a1` = the bytes, `a2` = `_w`).
pub(crate) fn vfprintf_r_fill_prefix(c: &mut Cpu) -> Flow {
    c.cycles += 8;
    callee::MEMCPY.call(c, 0x0041_c1dc)?;
    vfprintf_r_fill(c);
    Ok(())
}

/// Write the field's `size` characters from `s4`.
pub(crate) fn vfprintf_r_write_field(c: &mut Cpu) -> Flow {
    c.cycles += 4;
    c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS)) & VFPRINTF_R_SSTR;
    let buffered = c.g[V0][0] == 0;
    c.g[A2][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
    if buffered {
        c.cycles += 1;
        c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS));
        vfprintf_r_buffered_fd(c);
        c.cycles += 4;
        c.g[A1][0] = c.g[S4][0];
        c.g[A2][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
        c.g[A3][0] = 0;
        return callee::VFPRINTF_BUFFERED_WRITE.call(c, 0x0041_c580);
    }
    c.cycles += 4;
    c.g[V1][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    c.g[V0][0] = slt(c.g[A2][0], c.g[V1][0]);
    let fits = c.g[V0][0] != 0;
    c.g[A0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_P));
    if fits {
        c.cycles += 10;
        c.g[A1][0] = c.g[S4][0];
        callee::MEMCPY.call(c, 0x0041_c514)?;
        c.g[A0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_SIZE));
        let n = c.g[A0][0] as u32;
        vfprintf_r_advance(c, n);
    } else {
        c.cycles += 9;
        c.g[A2][0] = c.g[V1][0];
        c.g[A1][0] = c.g[S4][0];
        callee::MEMCPY.call(c, 0x0041_c540)?;
        vfprintf_r_fill(c);
    }
    Ok(())
}

/// Count the field: `ret += max(width, realsz)`, or `ret = _bf._size` once a
/// string buffer has no room left.
pub(crate) fn vfprintf_r_count_field(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_W));
    let room = (c.g[V0][0] as i64) > 0;
    c.g[V1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_REALSZ));
    if room {
        c.cycles += 1;
        c.g[A0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH));
    } else {
        c.cycles += 4;
        c.g[V0][0] = c.lhu(vfprintf_r_file(c, VFPRINTF_R_FILE_FLAGS)) & VFPRINTF_R_SSTR;
        let string = c.g[V0][0] != 0;
        c.g[A0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_WIDTH));
        if string {
            c.cycles += 3;
            c.g[V0][0] = c.lw(vfprintf_r_file(c, VFPRINTF_R_FILE_BF_SIZE));
            c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET), c.g[V0][0]);
            return;
        }
    }
    c.cycles += 6;
    c.g[A1][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    c.g[V0][0] = slt(c.g[V1][0], c.g[A0][0]);
    if c.g[V0][0] == 0 {
        c.g[A0][0] = c.g[V1][0];
    }
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    c.sw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET), c.g[A1][0]);
}

/// The end (`v0` = the file flags): flush a buffered file
/// (`vfprintf_BufferedWrite(_file, 0, 0, 1)`), return the count.
pub(crate) fn vfprintf_r_finish(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[V0][0] &= VFPRINTF_R_SSTR;
    let string = c.g[V0][0] != 0;
    c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    if !string {
        c.cycles += 6;
        c.g[A0][0] = c.lh(vfprintf_r_file(c, VFPRINTF_R_FILE_FD));
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 1;
        callee::VFPRINTF_BUFFERED_WRITE.call(c, 0x0041_c754)?;
        c.g[V0][0] = c.lw(vfprintf_r_slot(c, VFPRINTF_R_SLOT_RET));
    }
    vfprintf_r_epilogue(c);
    Ok(())
}

/// Restore the saved registers and return (`v0` = the count).
pub(crate) fn vfprintf_r_epilogue(c: &mut Cpu) {
    c.cycles += 12;
    let frame = Frame {
        size: VFPRINTF_R_FRAME,
    };
    for (reg, slot) in VFPRINTF_R_SAVED {
        frame.restore(c, reg, slot);
    }
    frame.restore_ra(c, VFPRINTF_R_SLOT_RA);
    frame.close(c);
}

// ---------------------------------------------------------------------------
// newlib's malloc state (`mallocr.c`, dlmalloc 2.6 with 16-byte alignment).

// ---------------------------------------------------------------------------
// `_malloc_r`'s own addresses and frame.

// ---------------------------------------------------------------------------
// 0x0041af88 vfprintf_FloatToStr

/// Entry of `vfprintf_FloatToStr`.
#[cfg(test)]
pub(crate) const FLOAT_TO_STR_ENTRY: u32 = 0x0041_af88;

/// Stack frame size, the callee-saved registers and their quadword slots,
/// and the saved `ra`.
pub(crate) const FLOAT_TO_STR_FRAME: u32 = 0xb0;

pub(crate) const FLOAT_TO_STR_SAVED: [(usize, u32); 9] = [
    (S0, 0xa0),
    (S1, 0x90),
    (S2, 0x80),
    (S3, 0x70),
    (S4, 0x60),
    (S5, 0x50),
    (S6, 0x40),
    (S7, 0x30),
    (FP, 0x20),
];

pub(crate) const FLOAT_TO_STR_SLOT_RA: u32 = 0x10;

// Frame slots holding the arguments (reloaded where the original reloads them).
/// `prec` (`a1`).
pub(crate) const FLOAT_TO_STR_SLOT_PREC: u32 = 0x0;

/// `style` (`a2`, sign-extended from its low byte).
pub(crate) const FLOAT_TO_STR_SLOT_STYLE: u32 = 0x4;

/// `trim` (`a3`): drop trailing zeros (and a bare point).
pub(crate) const FLOAT_TO_STR_SLOT_TRIM: u32 = 0x8;

/// The static result buffer (.bss) and the `lui` page it is addressed from.
pub(crate) const FLOAT_TO_STR_BUF_PAGE: u64 = 0x0053_0000;

pub(crate) const FLOAT_TO_STR_BUF: u32 = 0x0052_adf0;

/// `"-Inf"`, `"Inf"` and `"NaN"` (.rodata) and their `lui` page.
pub(crate) const FLOAT_TO_STR_STR_PAGE: u64 = 0x004a_0000;

pub(crate) const FLOAT_TO_STR_STR_NEG_INF: u32 = 0x0049_a300;

pub(crate) const FLOAT_TO_STR_STR_INF: u32 = 0x0049_a308;

pub(crate) const FLOAT_TO_STR_STR_NAN: u32 = 0x0049_a310;

/// `"-Inf"` is copied as a word and its NUL byte.
pub(crate) const FLOAT_TO_STR_WORD: u32 = 4;

// IEEE double fields, on the high word shifted right by 20.
pub(crate) const FLOAT_TO_STR_EXP_SHIFT: u32 = 20;

pub(crate) const FLOAT_TO_STR_SIGN_BIT: u64 = 0x800;

pub(crate) const FLOAT_TO_STR_EXP_FIELD: u64 = 0x7ff;

/// The fraction bits in the high word.
pub(crate) const FLOAT_TO_STR_FRAC_HI: u64 = 0x000f_ffff;

// Doubles the original builds in registers.
pub(crate) const FLOAT_TO_STR_HALF: u64 = 0x3fe0_0000_0000_0000;

pub(crate) const FLOAT_TO_STR_ONE: u64 = 0x3ff0_0000_0000_0000;

pub(crate) const FLOAT_TO_STR_TEN: u64 = 0x4024_0000_0000_0000;

/// 2^-54: the starting error bound of the fraction digits (times 10 per digit).
pub(crate) const FLOAT_TO_STR_EPS: u64 = 0x3c90_0000_0000_0000;

/// At most this many integer digits are produced.
pub(crate) const FLOAT_TO_STR_MAX_INT_DIGITS: u64 = 163;

/// Scaling a number below one by 10 stops below this exponent.
pub(crate) const FLOAT_TO_STR_MIN_EXP10: u64 = -1020i64 as u64;

/// Exponents from these on print without a padding zero.
pub(crate) const FLOAT_TO_STR_EXP_TWO_DIGITS: u64 = 10;

pub(crate) const FLOAT_TO_STR_NEG_EXP_TWO_DIGITS: u64 = -9i64 as u64;

pub(crate) const FLOAT_TO_STR_EXP_RADIX: u64 = 10;

/// The style that prints without an exponent.
pub(crate) const FLOAT_TO_STR_STYLE_FIXED: u64 = b'f' as u64;

pub(crate) const FLOAT_TO_STR_CHAR_0: u64 = b'0' as u64;

pub(crate) const FLOAT_TO_STR_CHAR_1: u64 = b'1' as u64;

pub(crate) const FLOAT_TO_STR_MINUS: u64 = b'-' as u64;

pub(crate) const FLOAT_TO_STR_PLUS: u64 = b'+' as u64;

pub(crate) const FLOAT_TO_STR_POINT: u64 = b'.' as u64;

/// Loop heads (back-edge event checks).
pub(crate) const FLOAT_TO_STR_HEAD_INT_DIGITS: u32 = 0x0041_b0f8;

pub(crate) const FLOAT_TO_STR_HEAD_REVERSE: u32 = 0x0041_b178;

pub(crate) const FLOAT_TO_STR_HEAD_SCALE: u32 = 0x0041_b1c8;

pub(crate) const FLOAT_TO_STR_HEAD_FRACTION: u32 = 0x0041_b280;

pub(crate) const FLOAT_TO_STR_HEAD_PAD: u32 = 0x0041_b350;

pub(crate) const FLOAT_TO_STR_HEAD_SHIFT: u32 = 0x0041_b3c8;

pub(crate) const FLOAT_TO_STR_HEAD_TRIM: u32 = 0x0041_b420;

/// `lw slot(sp)`.
pub(crate) fn float_to_str_slot(c: &mut Cpu, slot: u32) -> u64 {
    let at = sp(c).wrapping_add(slot);
    c.lw(at)
}

/// `char *vfprintf_FloatToStr(double x, int prec, char style, int trim,
/// char *sign)` (0x41af88): the digits of a `%e`/`%f`/`%g` conversion,
/// written into a static buffer that is returned. Infinities and NaNs copy
/// `"Inf"`, `"-Inf"` or `"NaN"`. Otherwise a negative `x` puts `'-'` in
/// `*sign` (or at the start of the buffer when `sign` is null) and the
/// magnitude is converted with soft-float arithmetic: integer digits by
/// `fmod(ip, 10)` (at most 163), then fraction digits by repeated `* 10`
/// until `prec` places (after the point for `'f'`, after the first digit
/// otherwise), the remainder is below an error bound growing from 2^-54,
/// or above one minus it; one more digit is rounded from the remainder and
/// `vfprintf_RoundDigits` carries it (a carry out of the first digit makes
/// it `'1'` and moves the point or exponent). The point is inserted unless
/// `prec` is 0, `trim` drops trailing zeros and a bare point, and styles
/// other than `'f'` append `style`, the exponent's sign and at least two
/// digits. A number below one in those styles is first scaled by 10 into
/// [1, 10) and then divided by 10, so its digits come from the fraction
/// loop. Not newlib's `cvt()`: no `_dtoa_r`.
///
/// Registers kept across the calls: `s2` the value still to convert
/// (after splitting, the fraction), `s6` the digit buffer, `s4` the digits
/// written, `s3` 10.0 and then the decimal exponent (the integer digit
/// count for numbers from one on), `s1` the integer part and then the
/// index of the last character, `s5` `prec` and then the error bound,
/// `s0` `sign` and then the current digit, `s7` 10.0, `fp` the length
/// handed to `vfprintf_RoundDigits`.
pub fn vfprintf_float_to_str(c: &mut Cpu) {
    guest(c, |c| {
        let frame = float_to_str_prologue(c);
        if float_to_str_unpack(c) {
            float_to_str_special(c);
            float_to_str_join(c);
        } else {
            float_to_str_sign(c)?;
            float_to_str_integer_digits(c)?;
            float_to_str_below_one(c)?;
            float_to_str_digit_count(c);
            float_to_str_fraction_digits(c)?;
            float_to_str_round(c)?;
            float_to_str_point(c);
            float_to_str_trim(c);
            float_to_str_finish(c)?;
        }
        float_to_str_epilogue(c, frame);
        Ok(())
    })
}

/// The frame, the saved registers and the argument slots; `s2 = x`.
pub(crate) fn float_to_str_prologue(c: &mut Cpu) -> Frame {
    c.cycles += 30;
    let frame = Frame::open(c, FLOAT_TO_STR_FRAME);
    for (reg, off) in FLOAT_TO_STR_SAVED {
        frame.save(c, reg, off);
    }
    frame.save_ra(c, FLOAT_TO_STR_SLOT_RA);
    c.g[A2][0] = sx(c.g[A2][0] as u8 as i8 as i32 as u32);
    c.sw(frame.at(c, FLOAT_TO_STR_SLOT_PREC), c.g[A1][0]);
    c.sw(frame.at(c, FLOAT_TO_STR_SLOT_TRIM), c.g[A3][0]);
    c.sw(frame.at(c, FLOAT_TO_STR_SLOT_STYLE), c.g[A2][0]);
    c.g[S2][0] = c.g[A0][0];
    frame
}

/// Splits `x` into its words and fields (`a2` the low word, `v1` the high
/// fraction bits, `a1` the sign bit, `a0` the exponent); `s0 = sign`.
/// True for an infinity or NaN.
pub(crate) fn float_to_str_unpack(c: &mut Cpu) -> bool {
    let x = c.g[S2][0];
    c.g[A2][0] = ((x << 32) as i64 >> 32) as u64;
    let high = ((x as i64) >> 32) as u64;
    let fields = sx((high as u32) >> FLOAT_TO_STR_EXP_SHIFT);
    c.g[A1][0] = fields & FLOAT_TO_STR_SIGN_BIT;
    c.g[V1][0] = high & FLOAT_TO_STR_FRAC_HI;
    c.g[A0][0] = fields & FLOAT_TO_STR_EXP_FIELD;
    c.g[V0][0] = FLOAT_TO_STR_EXP_FIELD;
    c.g[S0][0] = c.g[T0][0];
    c.g[A0][0] == c.g[V0][0]
}

/// Infinity or NaN: copies `"NaN"`, `"Inf"` or `"-Inf"` into the buffer.
pub(crate) fn float_to_str_special(c: &mut Cpu) {
    c.cycles += 2;
    let nan_high = c.g[V1][0] != 0;
    c.g[V0][0] = FLOAT_TO_STR_STR_PAGE;
    let text = if nan_high {
        c.cycles += 2;
        c.g[V1][0] = FLOAT_TO_STR_BUF_PAGE;
        FLOAT_TO_STR_STR_NAN
    } else {
        c.cycles += 2;
        let nan_low = c.g[A2][0] != 0;
        c.g[V1][0] = FLOAT_TO_STR_BUF_PAGE;
        if nan_low {
            c.cycles += 1;
            FLOAT_TO_STR_STR_NAN
        } else {
            c.cycles += 2;
            let negative = c.g[A1][0] != 0;
            c.g[V1][0] = FLOAT_TO_STR_STR_PAGE;
            if negative {
                c.cycles += 8;
                c.g[V0][0] = FLOAT_TO_STR_BUF_PAGE;
                c.g[A1][0] = c.lw(FLOAT_TO_STR_STR_NEG_INF);
                c.g[A0][0] = sx(FLOAT_TO_STR_STR_NEG_INF);
                c.g[A2][0] = c.lbu(FLOAT_TO_STR_STR_NEG_INF + FLOAT_TO_STR_WORD);
                c.g[V1][0] = sx(FLOAT_TO_STR_BUF);
                c.sw(FLOAT_TO_STR_BUF, c.g[A1][0]);
                c.sb(FLOAT_TO_STR_BUF + FLOAT_TO_STR_WORD, c.g[A2][0]);
                return;
            }
            c.cycles += 4;
            c.g[V0][0] = FLOAT_TO_STR_STR_PAGE;
            c.g[V1][0] = FLOAT_TO_STR_BUF_PAGE;
            FLOAT_TO_STR_STR_INF
        }
    };
    c.g[A0][0] = c.lw(text);
    c.cycles += 2;
    c.sw(FLOAT_TO_STR_BUF, c.g[A0][0]);
}

/// `x < 0`: the minus goes to `*sign` (digits at the buffer start) or, for
/// a null `sign`, into the buffer (digits after it); then `x = 0 - x`.
/// Sets `s6` (digits), `s5 = prec`, `s4 = 0`.
pub(crate) fn float_to_str_sign(c: &mut Cpu) -> Flow {
    c.cycles += 7;
    c.g[S5][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_PREC);
    c.g[S4][0] = 0;
    c.g[A0][0] = c.g[S2][0];
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0041_b06c)?;
    let negative = (c.g[V0][0] as i64) < 0;
    c.g[V0][0] = FLOAT_TO_STR_BUF_PAGE;
    if !negative {
        c.cycles += 1;
        c.g[S6][0] = sx(FLOAT_TO_STR_BUF);
        return Ok(());
    }
    c.cycles += 2;
    let sign = c.g[S0][0];
    c.g[V1][0] = FLOAT_TO_STR_BUF_PAGE;
    c.cycles += 4;
    if sign != 0 {
        c.g[V0][0] = FLOAT_TO_STR_MINUS;
        c.sb(sign as u32, FLOAT_TO_STR_MINUS);
        c.g[S6][0] = sx(FLOAT_TO_STR_BUF);
    } else {
        c.g[V1][0] = FLOAT_TO_STR_MINUS;
        c.g[A0][0] = sx(FLOAT_TO_STR_BUF);
        c.sb(FLOAT_TO_STR_BUF, FLOAT_TO_STR_MINUS);
        c.g[S6][0] = addu(c.g[A0][0], 1);
    }
    c.cycles += 5;
    c.g[A1][0] = c.g[S2][0];
    c.g[A0][0] = 0;
    callee::SUBDF3.call(c, 0x0041_b0a8)?;
    c.g[S2][0] = c.g[V0][0];
    Ok(())
}

/// `x >= 1`: `s1 = floor(x)`, `x -= s1`, then the integer digits, least
/// significant first (`digit = (int)fmod(s1, 10)`, `s1 = (s1 - digit) / 10`
/// while `s1 >= 1`, at most 163), reversed in place. `s3` = their count
/// (0 for `x < 1`).
pub(crate) fn float_to_str_integer_digits(c: &mut Cpu) -> Flow {
    c.cycles += 6;
    c.g[A1][0] = FLOAT_TO_STR_ONE;
    c.g[A0][0] = c.g[S2][0];
    callee::CMPDF2.call(c, 0x0041_b0c4)?;
    let below_one = (c.g[V0][0] as i64) < 0;
    c.g[S3][0] = c.g[S4][0];
    if below_one {
        return Ok(());
    }
    c.cycles += 11;
    c.g[S3][0] = FLOAT_TO_STR_TEN;
    c.g[A0][0] = c.g[S2][0];
    callee::FLOOR.call(c, 0x0041_b0dc)?;
    c.g[S1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S2][0];
    c.g[A1][0] = c.g[S1][0];
    callee::SUBDF3.call(c, 0x0041_b0ec)?;
    c.g[S2][0] = c.g[V0][0];
    c.g[V0][0] = slt(c.g[S4][0], FLOAT_TO_STR_MAX_INT_DIGITS);
    loop {
        c.cycles += 2;
        let room = c.g[V0][0] != 0;
        c.g[A1][0] = c.g[S3][0];
        if !room {
            break;
        }
        c.cycles += 24;
        c.g[A0][0] = c.g[S1][0];
        callee::IEEE754_FMOD.call(c, 0x0041_b108)?;
        c.g[A0][0] = c.g[V0][0];
        callee::FIXDFSI.call(c, 0x0041_b110)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[V1][0] = addu(c.g[S0][0], FLOAT_TO_STR_CHAR_0);
        c.g[V0][0] = addu(c.g[S6][0], c.g[S4][0]);
        c.sb(c.g[V0][0] as u32, c.g[V1][0]);
        c.g[A0][0] = c.g[S0][0];
        callee::FLOATSIDF.call(c, 0x0041_b128)?;
        c.g[S4][0] = addu(c.g[S4][0], 1);
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[V0][0];
        callee::SUBDF3.call(c, 0x0041_b138)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S3][0];
        callee::DIVDF3.call(c, 0x0041_b144)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[A1][0] = FLOAT_TO_STR_ONE;
        c.g[A0][0] = c.g[S1][0];
        callee::CMPDF2.call(c, 0x0041_b158)?;
        let more = (c.g[V0][0] as i64) >= 0;
        c.g[V0][0] = slt(c.g[S4][0], FLOAT_TO_STR_MAX_INT_DIGITS);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FLOAT_TO_STR_HEAD_INT_DIGITS);
        }
    }
    float_to_str_reverse_digits(c);
    c.cycles += 1;
    c.g[S3][0] = c.g[S4][0];
    Ok(())
}

/// Reverses the `s4` integer digits in place (an inlined `StrReverse`:
/// `a1` from the front, `a2` from the back, `s0` swaps done).
pub(crate) fn float_to_str_reverse_digits(c: &mut Cpu) {
    c.cycles += 3;
    c.g[A3][0] = subu(c.g[S4][0], 1);
    let single = (c.g[A3][0] as i64) <= 0;
    c.g[S0][0] = 0;
    if single {
        return;
    }
    c.cycles += 3;
    c.g[A2][0] = addu(c.g[A3][0], c.g[S6][0]);
    c.g[A1][0] = c.g[S6][0];
    loop {
        c.cycles += 10;
        let (front, back) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        c.g[V0][0] = c.lbu(back);
        c.g[S0][0] = addu(c.g[S0][0], 1);
        c.g[V1][0] = c.lb(front);
        c.g[A3][0] = subu(c.g[A3][0], 1);
        c.sb(front, c.g[V0][0]);
        c.g[A0][0] = slt(c.g[S0][0], c.g[A3][0]);
        c.sb(back, c.g[V1][0]);
        c.g[A1][0] = addu(c.g[A1][0], 1);
        let more = c.g[A0][0] != 0;
        c.g[A2][0] = subu(c.g[A2][0], 1);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FLOAT_TO_STR_HEAD_REVERSE);
        }
    }
}

/// No integer digits (`s3 == 0`): `'f'` writes the `'0'` before the point.
/// Other styles scale a non-zero `x` by 10 into [1, 10) (`s3` = minus the
/// multiplications, stopping below -1020), then, unless `x` stayed below
/// one, divide it by 10 and take one more digit (`s5 = prec + 1`).
pub(crate) fn float_to_str_below_one(c: &mut Cpu) -> Flow {
    c.cycles += 2;
    let has_integer = c.g[S3][0] != 0;
    c.g[V1][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_STYLE);
    if has_integer {
        return Ok(());
    }
    c.cycles += 3;
    c.g[V0][0] = FLOAT_TO_STR_STYLE_FIXED;
    let fixed = c.g[V1][0] == c.g[V0][0];
    c.g[A0][0] = c.g[S2][0];
    if fixed {
        c.cycles += 3;
        c.g[V0][0] = FLOAT_TO_STR_CHAR_0;
        c.g[S4][0] = 1;
        c.sb(c.g[S6][0] as u32, FLOAT_TO_STR_CHAR_0);
        return Ok(());
    }
    c.cycles += 4;
    c.g[A1][0] = 0;
    callee::CMPDF2.call(c, 0x0041_b1c0)?;
    if c.g[V0][0] != 0 {
        loop {
            c.cycles += 11;
            c.g[A1][0] = FLOAT_TO_STR_TEN;
            c.g[A0][0] = c.g[S2][0];
            callee::MULDF3.call(c, 0x0041_b1d8)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[A1][0] = FLOAT_TO_STR_ONE;
            c.g[A0][0] = c.g[S2][0];
            callee::CMPDF2.call(c, 0x0041_b1ec)?;
            let scaled = (c.g[V0][0] as i64) >= 0;
            c.g[V0][0] = slt(c.g[S3][0], FLOAT_TO_STR_MIN_EXP10);
            if scaled {
                break;
            }
            c.cycles += 2;
            if c.g[V0][0] != 0 {
                break;
            }
            c.g[S3][0] = subu(c.g[S3][0], 1);
            if event_due(c) {
                deliver_event_here(c, FLOAT_TO_STR_HEAD_SCALE);
            }
        }
        c.cycles += 1;
        c.g[S3][0] = subu(c.g[S3][0], 1);
    }
    c.cycles += 6;
    c.g[A1][0] = FLOAT_TO_STR_ONE;
    c.g[A0][0] = c.g[S2][0];
    callee::CMPDF2.call(c, 0x0041_b210)?;
    let below_one = (c.g[V0][0] as i64) < 0;
    c.g[V0][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_PREC);
    if !below_one {
        c.cycles += 7;
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = FLOAT_TO_STR_TEN;
        c.g[S5][0] = addu(c.g[V0][0], 1);
        callee::DIVDF3.call(c, 0x0041_b22c)?;
        c.g[S2][0] = c.g[V0][0];
    }
    Ok(())
}

/// `s1`, the index of the rounding digit: `s5` for a negative exponent,
/// `s5 + max(s3, 1)` for `'f'`, `s5 + 1` otherwise.
pub(crate) fn float_to_str_digit_count(c: &mut Cpu) {
    c.cycles += 2;
    let negative_exp = (c.g[S3][0] as i64) < 0;
    c.g[V1][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_STYLE);
    if negative_exp {
        c.cycles += 2;
        c.g[S1][0] = c.g[S5][0];
        return;
    }
    c.cycles += 3;
    c.g[V0][0] = FLOAT_TO_STR_STYLE_FIXED;
    let fixed = c.g[V1][0] == c.g[V0][0];
    c.g[S1][0] = addu(c.g[S5][0], 1);
    if fixed {
        c.cycles += 4;
        c.g[V0][0] = 1;
        c.g[V1][0] = slt(0, c.g[S3][0]);
        if c.g[V1][0] != 0 {
            c.g[V0][0] = c.g[S3][0];
        }
        c.g[S1][0] = addu(c.g[S5][0], c.g[V0][0]);
    }
}

/// Fraction digits: `x *= 10`, `digit = (int)x`, `x -= digit`, the bound
/// `s5 *= 10`; stops before storing when `s1` digits are written or the
/// remainder is below the bound or above one minus it. `fp = s1 + 1`.
pub(crate) fn float_to_str_fraction_digits(c: &mut Cpu) -> Flow {
    c.cycles += 5;
    c.g[S5][0] = FLOAT_TO_STR_EPS;
    c.g[FP][0] = addu(c.g[S1][0], 1);
    c.g[S7][0] = FLOAT_TO_STR_TEN;
    loop {
        c.cycles += 20;
        c.g[A1][0] = c.g[S7][0];
        c.g[A0][0] = c.g[S2][0];
        callee::MULDF3.call(c, 0x0041_b28c)?;
        c.g[S2][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S2][0];
        callee::FIXDFSI.call(c, 0x0041_b298)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        callee::FLOATSIDF.call(c, 0x0041_b2a4)?;
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = c.g[V0][0];
        callee::SUBDF3.call(c, 0x0041_b2b0)?;
        c.g[A0][0] = c.g[S5][0];
        c.g[S2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S7][0];
        callee::MULDF3.call(c, 0x0041_b2c0)?;
        c.g[S5][0] = c.g[V0][0];
        c.g[V0][0] = slt(c.g[S4][0], c.g[S1][0]);
        let room = c.g[V0][0] != 0;
        c.g[A0][0] = c.g[S2][0];
        if !room {
            break;
        }
        c.cycles += 4;
        c.g[A1][0] = c.g[S5][0];
        callee::CMPDF2.call(c, 0x0041_b2d8)?;
        if (c.g[V0][0] as i64) < 0 {
            break;
        }
        c.cycles += 9;
        c.g[A0][0] = FLOAT_TO_STR_ONE;
        c.g[A1][0] = c.g[S5][0];
        callee::SUBDF3.call(c, 0x0041_b2f0)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S2][0];
        callee::CMPDF2.call(c, 0x0041_b2fc)?;
        let near_one = (c.g[V0][0] as i64) > 0;
        c.g[V0][0] = addu(c.g[S6][0], c.g[S4][0]);
        if near_one {
            break;
        }
        c.cycles += 4;
        c.g[V1][0] = addu(c.g[S0][0], FLOAT_TO_STR_CHAR_0);
        c.sb(c.g[V0][0] as u32, c.g[V1][0]);
        c.g[S4][0] = addu(c.g[S4][0], 1);
        if event_due(c) {
            deliver_event_here(c, FLOAT_TO_STR_HEAD_FRACTION);
        }
    }
    Ok(())
}

/// The last digit, plus one when the remainder is at least 0.5 (a 10
/// prints as `':'`), zeros up to index `s1`, then
/// `vfprintf_RoundDigits(digits, fp)`; when its carry runs out of the first
/// digit, that digit becomes `'1'`, `s1 = fp` and `s3 += 1`.
pub(crate) fn float_to_str_round(c: &mut Cpu) -> Flow {
    c.cycles += 13;
    c.g[A1][0] = FLOAT_TO_STR_HALF;
    c.g[A0][0] = c.g[S2][0];
    callee::CMPDF2.call(c, 0x0041_b324)?;
    c.g[V0][0] = ((c.g[V0][0] as i64) < 0) as u64;
    c.g[V1][0] = addu(c.g[S0][0], 1);
    if c.g[V0][0] == 0 {
        c.g[S0][0] = c.g[V1][0];
    }
    c.g[A0][0] = addu(c.g[S6][0], c.g[S4][0]);
    c.g[V1][0] = addu(c.g[S0][0], FLOAT_TO_STR_CHAR_0);
    c.g[S4][0] = addu(c.g[S4][0], 1);
    c.g[V0][0] = slt(c.g[S1][0], c.g[S4][0]);
    let full = c.g[V0][0] != 0;
    c.sb(c.g[A0][0] as u32, c.g[V1][0]);
    if !full {
        c.cycles += 2;
        c.g[A0][0] = FLOAT_TO_STR_CHAR_0;
        loop {
            c.cycles += 7;
            c.g[V1][0] = addu(c.g[S6][0], c.g[S4][0]);
            c.g[S4][0] = addu(c.g[S4][0], 1);
            c.g[V0][0] = slt(c.g[S1][0], c.g[S4][0]);
            let more = c.g[V0][0] == 0;
            c.sb(c.g[V1][0] as u32, c.g[A0][0]);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FLOAT_TO_STR_HEAD_PAD);
            }
        }
    }
    c.cycles += 5;
    c.g[A0][0] = c.g[S6][0];
    c.g[A1][0] = c.g[FP][0];
    callee::VFPRINTF_ROUND_DIGITS.call(c, 0x0041_b378)?;
    let kept = c.g[V0][0] != 0;
    c.g[V0][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_PREC);
    if !kept {
        c.cycles += 5;
        c.g[V0][0] = FLOAT_TO_STR_CHAR_1;
        c.g[S1][0] = c.g[FP][0];
        c.sb(c.g[S6][0] as u32, FLOAT_TO_STR_CHAR_1);
        c.g[S3][0] = addu(c.g[S3][0], 1);
        c.g[V0][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_PREC);
    }
    Ok(())
}

/// The point (`v0 = prec`): none for `prec == 0` (the rounding digit is
/// dropped: `s1 -= 1`); else the digits from index `max(s3, 1)` (`'f'`) or 1
/// move up one over the rounding digit and `'.'` goes in.
pub(crate) fn float_to_str_point(c: &mut Cpu) {
    c.cycles += 2;
    let no_point = c.g[V0][0] == 0;
    c.g[V1][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_STYLE);
    if no_point {
        c.cycles += 1;
        c.g[S1][0] = subu(c.g[S1][0], 1);
        return;
    }
    c.cycles += 3;
    c.g[V0][0] = FLOAT_TO_STR_STYLE_FIXED;
    let fixed = c.g[V1][0] == c.g[V0][0];
    c.g[A1][0] = 1;
    if fixed {
        c.cycles += 2;
        c.g[V0][0] = slt(c.g[S3][0], 1);
        if c.g[V0][0] == 0 {
            c.g[A1][0] = c.g[S3][0];
        }
    }
    c.cycles += 4;
    c.g[S4][0] = c.g[S1][0];
    c.g[V0][0] = slt(c.g[A1][0], c.g[S1][0]);
    let shift = c.g[V0][0] != 0;
    c.g[A2][0] = addu(c.g[S6][0], c.g[A1][0]);
    if shift {
        c.cycles += 2;
        c.g[A0][0] = addu(c.g[S1][0], c.g[S6][0]);
        loop {
            c.cycles += 7;
            let to = c.g[A0][0] as u32;
            c.g[V0][0] = c.lbu(to.wrapping_sub(1));
            c.g[S4][0] = subu(c.g[S4][0], 1);
            c.g[V1][0] = slt(c.g[A1][0], c.g[S4][0]);
            c.sb(to, c.g[V0][0]);
            let more = c.g[V1][0] != 0;
            c.g[A0][0] = subu(c.g[A0][0], 1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FLOAT_TO_STR_HEAD_SHIFT);
            }
        }
    }
    c.cycles += 3;
    c.g[V0][0] = FLOAT_TO_STR_POINT;
    c.sb(c.g[A2][0] as u32, FLOAT_TO_STR_POINT);
}

/// `trim`: drops trailing `'0'`s (down to index 0), then a `'.'` left
/// last. Leaves `v1 = style`.
pub(crate) fn float_to_str_trim(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_TRIM);
    let keep = c.g[V0][0] == 0;
    c.g[V1][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_STYLE);
    if keep {
        return;
    }
    c.cycles += 2;
    let at_start = c.g[S1][0] == 0;
    c.g[V0][0] = addu(c.g[S6][0], c.g[S1][0]);
    // Whether the last character must be loaded again (`v1` = it and
    // `a0` = its index - 1 otherwise).
    let reload = at_start || {
        c.cycles += 4;
        c.g[A0][0] = FLOAT_TO_STR_CHAR_0;
        c.g[V1][0] = c.lb(c.g[V0][0] as u32);
        if c.g[V1][0] != c.g[A0][0] {
            c.g[A0][0] = subu(c.g[S1][0], 1);
            false
        } else {
            c.cycles += 2;
            c.g[S1][0] = subu(c.g[S1][0], 1);
            loop {
                c.cycles += 2;
                let at_start = c.g[S1][0] == 0;
                c.g[V0][0] = addu(c.g[S6][0], c.g[S1][0]);
                if at_start {
                    break;
                }
                c.cycles += 5;
                c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                if c.g[V1][0] != c.g[A0][0] {
                    break;
                }
                c.g[S1][0] = subu(c.g[S1][0], 1);
                if event_due(c) {
                    deliver_event_here(c, FLOAT_TO_STR_HEAD_TRIM);
                }
            }
            true
        }
    };
    if reload {
        c.cycles += 3;
        c.g[V0][0] = addu(c.g[S6][0], c.g[S1][0]);
        c.g[A0][0] = subu(c.g[S1][0], 1);
        c.g[V1][0] = c.lb(c.g[V0][0] as u32);
    }
    c.cycles += 3;
    c.g[V1][0] ^= FLOAT_TO_STR_POINT;
    if c.g[V1][0] == 0 {
        c.g[S1][0] = c.g[A0][0];
    }
    c.g[V1][0] = float_to_str_slot(c, FLOAT_TO_STR_SLOT_STYLE);
}

/// `'f'`: the NUL. Otherwise `style`, the exponent's sign (`s3 - 1` from
/// `s3 > 0`, 0 for `s3 == 0`, `-s3` below), a padding `'0'` below 10, and
/// `vfprintf_IntToStr(exponent, end, 10)` (which ends the string).
pub(crate) fn float_to_str_finish(c: &mut Cpu) -> Flow {
    c.cycles += 3;
    c.g[V0][0] = FLOAT_TO_STR_STYLE_FIXED;
    let fixed = c.g[V1][0] == c.g[V0][0];
    c.g[V0][0] = addu(c.g[S1][0], c.g[S6][0]);
    if fixed {
        c.cycles += 1;
        c.sb((c.g[V0][0] as u32).wrapping_add(1), 0);
        float_to_str_join(c);
        return Ok(());
    }
    c.cycles += 4;
    c.g[S1][0] = addu(c.g[S1][0], 1);
    c.g[V0][0] = addu(c.g[S6][0], c.g[S1][0]);
    let negative = (c.g[S3][0] as i64) < 0;
    c.sb(c.g[V0][0] as u32, c.g[V1][0]);
    if !negative {
        c.cycles += 8;
        c.g[V0][0] = subu(c.g[S3][0], 1);
        c.g[S1][0] = addu(c.g[S1][0], 1);
        if c.g[S3][0] != 0 {
            c.g[S3][0] = c.g[V0][0];
        }
        c.g[A0][0] = addu(c.g[S6][0], c.g[S1][0]);
        c.g[V0][0] = FLOAT_TO_STR_PLUS;
        c.g[V1][0] = slt(c.g[S3][0], FLOAT_TO_STR_EXP_TWO_DIGITS);
        let one_digit = c.g[V1][0] != 0;
        c.sb(c.g[A0][0] as u32, FLOAT_TO_STR_PLUS);
        if one_digit {
            c.cycles += 5;
            float_to_str_pad_zero(c);
        }
    } else {
        c.cycles += 6;
        c.g[S1][0] = addu(c.g[S1][0], 1);
        c.g[V0][0] = FLOAT_TO_STR_MINUS;
        c.g[V1][0] = addu(c.g[S6][0], c.g[S1][0]);
        c.g[A0][0] = slt(c.g[S3][0], FLOAT_TO_STR_NEG_EXP_TWO_DIGITS);
        let two_digits = c.g[A0][0] != 0;
        c.sb(c.g[V1][0] as u32, FLOAT_TO_STR_MINUS);
        if !two_digits {
            c.cycles += 4;
            float_to_str_pad_zero(c);
        }
        c.cycles += 1;
        c.g[S3][0] = subu(0, c.g[S3][0]);
    }
    c.cycles += 7;
    c.g[S1][0] = addu(c.g[S1][0], 1);
    c.g[A0][0] = c.g[S3][0];
    c.g[A1][0] = addu(c.g[S6][0], c.g[S1][0]);
    c.g[A2][0] = FLOAT_TO_STR_EXP_RADIX;
    callee::VFPRINTF_INT_TO_STR.call(c, 0x0041_b4e4)?;
    c.g[V1][0] = FLOAT_TO_STR_BUF_PAGE;
    Ok(())
}

/// The exponent's padding `'0'` at the next index.
pub(crate) fn float_to_str_pad_zero(c: &mut Cpu) {
    c.g[S1][0] = addu(c.g[S1][0], 1);
    c.g[V1][0] = FLOAT_TO_STR_CHAR_0;
    c.g[V0][0] = addu(c.g[S6][0], c.g[S1][0]);
    c.sb(c.g[V0][0] as u32, FLOAT_TO_STR_CHAR_0);
}

/// The join before the epilogue of the paths without an exponent.
pub(crate) fn float_to_str_join(c: &mut Cpu) {
    c.cycles += 1;
    c.g[V1][0] = FLOAT_TO_STR_BUF_PAGE;
}

/// Returns the buffer; restores the saved registers.
pub(crate) fn float_to_str_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 13;
    c.g[V0][0] = sx(FLOAT_TO_STR_BUF);
    for (reg, off) in FLOAT_TO_STR_SAVED {
        frame.restore(c, reg, off);
    }
    frame.restore_ra(c, FLOAT_TO_STR_SLOT_RA);
    frame.close(c);
}

// ---------------------------------------------------------------------------
// `_realloc_r`'s own addresses, frame and constants.

// ---------------------------------------------------------------------------
// newlib `mprec.c` Bignum helpers. Layouts checked against the generated loads.

/// `_Bigint::next`: free-list link.
pub(crate) const BIGINT_NEXT: u32 = 0x0;

/// `_Bigint::k`: size class (`maxwds == 1 << k`), the free-list bucket.
pub(crate) const BIGINT_K: u32 = 0x4;

/// `_Bigint::maxwds`: words allocated in `x`.
pub(crate) const BIGINT_MAXWDS: u32 = 0x8;

/// `_Bigint::sign`.
pub(crate) const BIGINT_SIGN: u32 = 0xc;

/// `_Bigint::wds`: words in use.
pub(crate) const BIGINT_WDS: u32 = 0x10;

/// `_Bigint::x[]`: the words, least significant first. Also the header size
/// that `_Balloc` adds to `4 * maxwds`.
pub(crate) const BIGINT_X: u32 = 0x14;

#[cfg(test)]
/// `struct _reent::_p5s`: cached `5^(4 * 2^i)` Bigints, linked by `next`.
pub(crate) const REENT_P5S: u32 = 0x48;

/// `struct _reent::_freelist`: 16 bucket heads, allocated on first use.
pub(crate) const REENT_FREELIST: u32 = 0x4c;

/// Bucket heads in `_freelist` (`_calloc_r(r, sizeof(Bigint *), 16)`).
pub(crate) const FREELIST_HEADS: u64 = 16;

/// Size of one bucket head.
pub(crate) const FREELIST_HEAD_SIZE: u64 = 4;

/// The high word of the double 1.0 (`Exp_1`).
pub(crate) const DOUBLE_EXP_1: u64 = 0x3ff0_0000;

/// Sign and exponent bits of a double's high word (`Ebits`).
pub(crate) const DOUBLE_EBITS: u32 = 11;

/// The low 32 bits of a 64-bit register.
pub(crate) const LOW_WORD: u64 = u64::MAX >> 32;

/// The high 32 bits of a 64-bit register.
pub(crate) const HIGH_WORD: u64 = u64::MAX << 32;

/// The value of the word at `reg + off` (`lw`).
#[inline]
pub(crate) fn mprec_lw(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(r32(c, reg).wrapping_add(off)).lw(c)
}

/// Store register `val` at `reg + off` (`sw`).
#[inline]
pub(crate) fn mprec_sw(c: &mut Cpu, reg: usize, off: u32, val: usize) {
    let v = c.g[val][0];
    Addr(r32(c, reg).wrapping_add(off)).sw(c, v);
}

/// The sign-extended 32-bit sum `reg + off` (`addiu`).
#[inline]
pub(crate) fn mprec_add(c: &Cpu, reg: usize, off: u32) -> u64 {
    sx(r32(c, reg).wrapping_add(off))
}

// ---------------------------------------------------------------------------
// _Balloc (0x420510)

/// `_Balloc` frame: s0 at +0x20, s1 at +0x10, ra at 0.
pub(crate) const BALLOC_FRAME: u32 = 0x30;

/// `_Bigint *_Balloc(struct _reent *r, int k)` (0x420510): a Bigint of
/// `1 << k` words, taken from the free list `r->_freelist[k]` or else
/// `_calloc_r`'d (the 16 bucket heads are themselves allocated on first
/// use). Clears `sign` and `wds`; returns NULL when an allocation fails.
pub fn balloc(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, BALLOC_FRAME);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0]; // r
        frame.save_ra(c, 0);
        c.g[V0][0] = mprec_lw(c, S0, REENT_FREELIST);
        let have_heads = c.g[V0][0] != 0;
        c.g[S1][0] = c.g[A1][0]; // k
        let allocated = 'take: {
            if !have_heads {
                c.cycles += 5;
                c.g[A1][0] = FREELIST_HEAD_SIZE;
                c.g[A2][0] = FREELIST_HEADS;
                callee::CALLOC_R.call(c, 0x0042_053c)?;
                let failed = c.g[V0][0] == 0;
                mprec_sw(c, S0, REENT_FREELIST, V0);
                if failed {
                    break 'take false;
                }
            }
            c.cycles += 6;
            c.g[V1][0] = mprec_lw(c, S0, REENT_FREELIST);
            c.g[V0][0] = sx(r32(c, S1) << 2);
            c.g[A0][0] = addu(c.g[V0][0], c.g[V1][0]); // &freelist[k]
            c.g[V1][0] = mprec_lw(c, A0, 0); // rv
            let bucket_empty = c.g[V1][0] == 0;
            c.g[V0][0] = 1;
            if !bucket_empty {
                // Unlink the first free Bigint.
                c.cycles += 3;
                c.g[V0][0] = mprec_lw(c, V1, BIGINT_NEXT);
                mprec_sw(c, A0, 0, V0);
            } else {
                c.cycles += 9;
                c.g[A0][0] = c.g[S0][0];
                c.g[S0][0] = sx(r32(c, V0) << (r32(c, S1) & 31)); // x = 1 << k
                c.g[A1][0] = 1;
                c.g[A2][0] = sx(r32(c, S0) << 2);
                c.g[A2][0] = mprec_add(c, A2, BIGINT_X);
                callee::CALLOC_R.call(c, 0x0042_0580)?;
                c.g[V1][0] = c.g[V0][0];
                if c.g[V1][0] == 0 {
                    break 'take false;
                }
                mprec_sw(c, V1, BIGINT_K, S1);
                c.cycles += 1;
                mprec_sw(c, V1, BIGINT_MAXWDS, S0);
            }
            c.cycles += 3;
            Addr(r32(c, V1).wrapping_add(BIGINT_WDS)).sw(c, 0);
            c.g[V0][0] = c.g[V1][0];
            Addr(r32(c, V1).wrapping_add(BIGINT_SIGN)).sw(c, 0);
            true
        };
        if !allocated {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// __multadd (0x4205f0)

/// `__multadd` frame: s0..s4 at 0x50, 0x40, 0x30, 0x20, 0x10; ra at 0.
pub(crate) const MULTADD_FRAME: u32 = 0x60;

/// Head of the word loop (event check).
pub(crate) const MULTADD_WORD_LOOP: u32 = 0x0042_0628;

/// `Bcopy` of a Bigint copies `sign` and `wds` (8 bytes) besides the words.
pub(crate) const MULTADD_COPY_HEADER: u32 = 8;

/// `_Bigint *__multadd(struct _reent *r, _Bigint *b, int m, int a)`
/// (0x4205f0): `b = b * m + a` in place, 16 bits at a time. A carry out of
/// the top word becomes a new word; a full `b` first moves to a Bigint of
/// the next size (`_Balloc(k + 1)`, copy, `_Bfree`). Returns `b`.
pub fn multadd(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, MULTADD_FRAME);
        c.g[T0][0] = c.g[A2][0]; // m
        frame.save(c, S1, 0x40);
        c.g[T1][0] = 0; // i
        frame.save(c, S3, 0x20);
        c.g[S1][0] = c.g[A1][0]; // b
        frame.save(c, S4, 0x10);
        c.g[S3][0] = c.g[A3][0]; // carry
        frame.save(c, S0, 0x50);
        c.g[S4][0] = c.g[A0][0]; // r
        frame.save_ra(c, 0);
        c.g[A3][0] = mprec_add(c, S1, BIGINT_X); // x
        frame.save(c, S2, 0x30);
        c.g[S2][0] = mprec_lw(c, S1, BIGINT_WDS); // wds
        loop {
            c.cycles += 17;
            c.g[V1][0] = mprec_lw(c, A3, 0); // xi
            c.g[T1][0] = mprec_add(c, T1, 1);
            c.g[A2][0] = slt(c.g[T1][0], c.g[S2][0]);
            c.g[A0][0] = c.g[V1][0] & 0xffff;
            c.mult(0, V0, A0, T0); // (xi & 0xffff) * m
            c.g[V1][0] = sx(r32(c, V1) >> 16);
            c.mult(0, V1, V1, T0); // (xi >> 16) * m
            c.g[A0][0] = addu(c.g[V0][0], c.g[S3][0]); // y
            c.g[A1][0] = sx(r32(c, A0) >> 16);
            c.g[V1][0] = addu(c.g[V1][0], c.g[A1][0]); // z
            c.g[A0][0] &= 0xffff;
            c.g[V0][0] = sx(r32(c, V1) << 16);
            c.g[S3][0] = sx(r32(c, V1) >> 16); // carry = z >> 16
            c.g[V0][0] = addu(c.g[V0][0], c.g[A0][0]);
            mprec_sw(c, A3, 0, V0);
            let more = c.g[A2][0] != 0;
            c.g[A3][0] = mprec_add(c, A3, 4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MULTADD_WORD_LOOP);
            }
        }
        c.cycles += 2;
        let no_carry = c.g[S3][0] == 0;
        c.g[V0][0] = c.g[S1][0];
        if !no_carry {
            c.cycles += 4;
            c.g[V0][0] = mprec_lw(c, S1, BIGINT_MAXWDS);
            c.g[V0][0] = slt(c.g[S2][0], c.g[V0][0]);
            let room = c.g[V0][0] != 0;
            c.g[V0][0] = sx(r32(c, S2) << 2);
            if !room {
                // Move `b` into a Bigint twice the size.
                c.cycles += 16;
                c.g[A1][0] = mprec_lw(c, S1, BIGINT_K);
                c.g[A0][0] = c.g[S4][0];
                c.g[A1][0] = mprec_add(c, A1, 1);
                callee::BALLOC.call(c, 0x0042_0694)?;
                c.g[A2][0] = mprec_lw(c, S1, BIGINT_WDS);
                c.g[S0][0] = c.g[V0][0]; // b1
                c.g[A1][0] = mprec_add(c, S1, BIGINT_SIGN);
                c.g[A0][0] = mprec_add(c, S0, BIGINT_SIGN);
                c.g[A2][0] = sx(r32(c, A2) << 2);
                c.g[A2][0] = mprec_add(c, A2, MULTADD_COPY_HEADER);
                callee::MEMCPY.call(c, 0x0042_06b0)?;
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = c.g[S4][0];
                callee::BFREE.call(c, 0x0042_06bc)?;
                c.g[S1][0] = c.g[S0][0];
                c.g[V0][0] = sx(r32(c, S2) << 2);
            }
            // b->x[wds++] = carry; b->wds = wds.
            c.cycles += 5;
            c.g[V0][0] = addu(c.g[S1][0], c.g[V0][0]);
            c.g[S2][0] = mprec_add(c, S2, 1);
            mprec_sw(c, V0, BIGINT_X, S3);
            mprec_sw(c, S1, BIGINT_WDS, S2);
            c.g[V0][0] = c.g[S1][0];
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// __s2b (0x4206f8)

// ---------------------------------------------------------------------------
// __multiply (0x4209b0)

/// `__multiply` frame: s0..s6 at 0x70 down to 0x10; ra at 0.
pub(crate) const MULTIPLY_FRAME: u32 = 0x80;

/// Head of the loop clearing the product's words (event check).
pub(crate) const MULTIPLY_CLEAR_LOOP: u32 = 0x0042_0a40;

/// Head of the loop over the shorter operand's words (event check).
pub(crate) const MULTIPLY_DIGIT_LOOP: u32 = 0x0042_0a88;

/// Head of the inner loop for a low half-word digit (event check).
pub(crate) const MULTIPLY_LOW_LOOP: u32 = 0x0042_0aa8;

/// Head of the inner loop for a high half-word digit (event check).
pub(crate) const MULTIPLY_HIGH_LOOP: u32 = 0x0042_0b18;

/// Head of the loop trimming zero top words (event check).
pub(crate) const MULTIPLY_TRIM_LOOP: u32 = 0x0042_0b78;

/// `__multiply` inner loop for the low half `y = *xb & 0xffff` (t4): adds
/// `xa[] * y` into the product from `xc0` (t7) on, 16 bits at a time,
/// storing the final carry after the last word.
pub(crate) fn multiply_low_half(c: &mut Cpu) {
    c.cycles += 4;
    c.g[T2][0] = c.g[T9][0]; // x = xa
    c.g[T0][0] = c.g[T7][0]; // xc = xc0
    c.g[T5][0] = 0; // carry
    loop {
        c.cycles += 20;
        c.g[V1][0] = mprec_lw(c, T2, 0);
        c.g[A0][0] = mprec_lw(c, T0, 0);
        c.g[T2][0] = mprec_add(c, T2, 4);
        c.g[V0][0] = c.g[V1][0] & 0xffff;
        c.g[A2][0] = sltu(c.g[T2][0], c.g[S0][0]);
        c.mult(0, V0, V0, T4);
        c.g[V1][0] = sx(r32(c, V1) >> 16);
        c.mult(0, V1, V1, T4);
        c.g[A1][0] = c.g[A0][0] & 0xffff;
        c.g[A0][0] = sx(r32(c, A0) >> 16);
        c.g[V0][0] = addu(c.g[V0][0], c.g[A1][0]);
        c.g[V0][0] = addu(c.g[V0][0], c.g[T5][0]); // z
        c.g[V1][0] = addu(c.g[V1][0], c.g[A0][0]);
        c.g[T5][0] = sx(r32(c, V0) >> 16);
        let z = c.g[V0][0];
        Addr(r32(c, T0)).sh(c, z);
        c.g[A1][0] = addu(c.g[V1][0], c.g[T5][0]); // z2
        let z2 = c.g[A1][0];
        Addr(r32(c, T0).wrapping_add(2)).sh(c, z2);
        c.g[T5][0] = sx(r32(c, A1) >> 16);
        let more = c.g[A2][0] != 0;
        c.g[T0][0] = mprec_add(c, T0, 4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, MULTIPLY_LOW_LOOP);
        }
    }
    c.cycles += 1;
    mprec_sw(c, T0, 0, T5);
}

/// `__multiply` inner loop for the high half `y = *xb >> 16` (t4), the
/// product words shifted by 16 bits; stores the last word after the loop.
pub(crate) fn multiply_high_half(c: &mut Cpu) {
    c.cycles += 4;
    c.g[T2][0] = c.g[T9][0]; // x = xa
    c.g[A1][0] = mprec_lw(c, T0, 0); // z2 = *xc
    c.g[T5][0] = 0; // carry
    loop {
        c.cycles += 18;
        c.g[V0][0] = Addr(r32(c, T2)).lhu(c);
        c.g[V1][0] = Addr(r32(c, T0).wrapping_add(2)).lhu(c);
        c.mult(0, V0, V0, T4);
        let z2 = c.g[A1][0];
        Addr(r32(c, T0)).sh(c, z2);
        c.g[V0][0] = addu(c.g[V0][0], c.g[V1][0]);
        c.g[V0][0] = addu(c.g[V0][0], c.g[T5][0]); // z
        let z = c.g[V0][0];
        Addr(r32(c, T0).wrapping_add(2)).sh(c, z);
        c.g[T5][0] = sx(r32(c, V0) >> 16);
        c.g[T0][0] = mprec_add(c, T0, 4);
        c.g[V0][0] = Addr(r32(c, T2).wrapping_add(2)).lhu(c);
        c.g[V1][0] = Addr(r32(c, T0)).lhu(c);
        c.g[T2][0] = mprec_add(c, T2, 4);
        c.mult(0, V0, V0, T4);
        c.g[A0][0] = sltu(c.g[T2][0], c.g[S0][0]);
        c.g[V0][0] = addu(c.g[V0][0], c.g[V1][0]);
        c.g[A1][0] = addu(c.g[V0][0], c.g[T5][0]); // z2
        let more = c.g[A0][0] != 0;
        c.g[T5][0] = sx(r32(c, A1) >> 16);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, MULTIPLY_HIGH_LOOP);
        }
    }
    c.cycles += 1;
    mprec_sw(c, T0, 0, A1);
}

/// `_Bigint *__multiply(struct _reent *r, _Bigint *a, _Bigint *b)`
/// (0x4209b0): the product `a * b` in a new Bigint (one size up when
/// `a->wds + b->wds` exceeds the longer operand's `maxwds`), schoolbook
/// multiplication by 16-bit digits of the shorter operand, then trimmed of
/// zero top words.
pub fn multiply(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, MULTIPLY_FRAME);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        c.g[S0][0] = c.g[A1][0]; // a
        frame.save(c, S2, 0x50);
        c.g[S1][0] = c.g[A2][0]; // b
        frame.save(c, S3, 0x40);
        frame.save(c, S4, 0x30);
        frame.save(c, S5, 0x20);
        frame.save(c, S6, 0x10);
        frame.save_ra(c, 0);
        c.g[V0][0] = mprec_lw(c, S0, BIGINT_WDS);
        c.g[V1][0] = mprec_lw(c, S1, BIGINT_WDS);
        c.g[V0][0] = slt(c.g[V0][0], c.g[V1][0]);
        let swap = c.g[V0][0] != 0;
        c.g[T8][0] = c.g[S0][0];
        if swap {
            // The longer operand goes first.
            c.cycles += 2;
            c.g[S0][0] = c.g[S1][0];
            c.g[S1][0] = c.g[T8][0];
        }
        c.cycles += 16;
        c.g[S5][0] = mprec_lw(c, S0, BIGINT_WDS); // wa
        c.g[S3][0] = mprec_lw(c, S1, BIGINT_WDS); // wb
        c.g[A1][0] = mprec_lw(c, S0, BIGINT_MAXWDS);
        c.g[V0][0] = mprec_lw(c, S0, BIGINT_K);
        c.g[S2][0] = addu(c.g[S5][0], c.g[S3][0]); // wc
        c.g[A1][0] = slt(c.g[A1][0], c.g[S2][0]);
        c.g[A1][0] = addu(c.g[V0][0], c.g[A1][0]); // k + (wc > maxwds)
        callee::BALLOC.call(c, 0x0042_0a18)?;
        c.g[T8][0] = c.g[V0][0]; // the product
        c.g[V1][0] = sx(r32(c, S2) << 2);
        c.g[T2][0] = mprec_add(c, T8, BIGINT_X);
        c.g[T9][0] = mprec_add(c, S0, BIGINT_X); // xa
        c.g[V1][0] = addu(c.g[T2][0], c.g[V1][0]); // product x + wc
        c.g[V0][0] = sltu(c.g[T2][0], c.g[V1][0]);
        let no_words = c.g[V0][0] == 0;
        c.g[A2][0] = mprec_add(c, S1, BIGINT_X); // xb
        if !no_words {
            c.cycles += 2;
            Addr(r32(c, T2)).sw(c, 0);
            loop {
                c.cycles += 7;
                c.g[T2][0] = mprec_add(c, T2, 4);
                c.g[V0][0] = sltu(c.g[T2][0], c.g[V1][0]);
                if c.g[V0][0] == 0 {
                    break;
                }
                Addr(r32(c, T2)).sw(c, 0);
                if event_due(c) {
                    deliver_event_here(c, MULTIPLY_CLEAR_LOOP);
                }
            }
        }
        c.cycles += 10;
        c.g[T6][0] = c.g[A2][0]; // xb
        c.g[V0][0] = sx(r32(c, S3) << 2);
        c.g[V1][0] = sx(r32(c, S5) << 2);
        c.g[S4][0] = addu(c.g[T6][0], c.g[V0][0]); // xbe
        c.g[T7][0] = mprec_add(c, T8, BIGINT_X); // xc0
        c.g[S0][0] = addu(c.g[T9][0], c.g[V1][0]); // xae
        c.g[S6][0] = c.g[T7][0];
        c.g[V0][0] = sltu(c.g[T6][0], c.g[S4][0]);
        let no_digits = c.g[V0][0] == 0;
        c.g[S5][0] = sx(r32(c, S2) << 2);
        if !no_digits {
            c.cycles += 1;
            loop {
                c.cycles += 4;
                c.g[T4][0] = Addr(r32(c, T6)).lhu(c);
                c.g[S3][0] = mprec_add(c, T6, 4);
                let low_zero = c.g[T4][0] == 0;
                c.g[S1][0] = mprec_add(c, T7, 4);
                if !low_zero {
                    multiply_low_half(c);
                }
                c.cycles += 3;
                c.g[T4][0] = Addr(r32(c, T6).wrapping_add(2)).lhu(c);
                let high_zero = c.g[T4][0] == 0;
                c.g[T0][0] = c.g[T7][0];
                if !high_zero {
                    multiply_high_half(c);
                }
                c.cycles += 4;
                c.g[T6][0] = c.g[S3][0];
                c.g[V0][0] = sltu(c.g[T6][0], c.g[S4][0]);
                let more = c.g[V0][0] != 0;
                c.g[T7][0] = c.g[S1][0];
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, MULTIPLY_DIGIT_LOOP);
                }
            }
        }
        // for (xc = c->x + wc; wc > 0 && !*--xc; --wc);
        c.cycles += 1;
        c.g[T0][0] = addu(c.g[S6][0], c.g[S5][0]);
        loop {
            c.cycles += 2;
            if (c.g[S2][0] as i64) <= 0 {
                mprec_sw(c, T8, BIGINT_WDS, S2);
                break;
            }
            c.cycles += 5;
            c.g[T0][0] = sx(r32(c, T0).wrapping_sub(4));
            c.g[V0][0] = mprec_lw(c, T0, 0);
            if c.g[V0][0] != 0 {
                c.cycles += 1;
                mprec_sw(c, T8, BIGINT_WDS, S2);
                break;
            }
            c.g[S2][0] = sx(r32(c, S2).wrapping_sub(1));
            if event_due(c) {
                deliver_event_here(c, MULTIPLY_TRIM_LOOP);
            }
        }
        c.cycles += 11;
        c.g[V0][0] = c.g[T8][0];
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore(c, S5, 0x20);
        frame.restore(c, S6, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// __pow5mult (0x420bc8)

/// Native body of `__pow5mult` (0x420bc8): the original dispatcher for every other entry, converted from the generated code (registers,
/// cycles and calls as the original).
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// __lshift (0x420cc8)

// ---------------------------------------------------------------------------
// __mdiff (0x420e90)

// ---------------------------------------------------------------------------
// __b2d (0x4210e8)

/// `__b2d` frame: s0..s4 at 0x50 down to 0x10; ra at 0.
pub(crate) const B2D_FRAME: u32 = 0x60;

/// `double __b2d(_Bigint *a, int *e)` (0x4210e8): the top 53 bits of `a`
/// as a double in [1, 2) (built in s1, high word `Exp_1 | ...`), with
/// `*e` = the bit length of the top word, so `a ~= d * 2^(32 * (wds - 1)
/// + *e - 1)`. Words below the top come from `x[]` while there are any,
/// else 0.
pub fn b2d(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 22;
        let frame = Frame::open(c, B2D_FRAME);
        frame.save(c, S0, 0x50);
        frame.save(c, S2, 0x30);
        c.g[S0][0] = c.g[A1][0]; // e
        frame.save(c, S4, 0x10);
        frame.save(c, S1, 0x40);
        c.g[S4][0] = mprec_add(c, A0, BIGINT_X); // xa0
        frame.save(c, S3, 0x20);
        frame.save_ra(c, 0);
        c.g[V0][0] = mprec_lw(c, A0, BIGINT_WDS);
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[S2][0] = addu(c.g[S4][0], c.g[V0][0]);
        c.g[S2][0] = sx(r32(c, S2).wrapping_sub(4)); // xa: the top word
        c.g[S3][0] = mprec_lw(c, S2, 0); // y
        c.g[A0][0] = c.g[S3][0];
        callee::HI0BITS.call(c, 0x0042_1128)?;
        c.g[A2][0] = c.g[V0][0]; // k
        c.g[V1][0] = ((c.g[A2][0] as i64) < DOUBLE_EBITS as i64) as u64;
        c.g[V0][0] = sx(32u32.wrapping_sub(r32(c, A2)));
        let wide_top = c.g[V1][0] == 0;
        mprec_sw(c, S0, 0, V0); // *e = 32 - k
        if !wide_top {
            // d0 = Exp_1 | y >> (Ebits - k); w = next word or 0;
            // d1 = y << (32 - Ebits + k) | w >> (Ebits - k).
            c.cycles += 13;
            c.g[A0][0] = DOUBLE_EXP_1;
            c.g[V0][0] = sx(DOUBLE_EBITS.wrapping_sub(r32(c, A2)));
            c.g[V1][0] = LOW_WORD;
            c.g[V0][0] = sx(r32(c, S3) >> (r32(c, V0) & 31));
            c.g[S1][0] &= c.g[V1][0];
            c.g[V0][0] |= c.g[A0][0];
            c.g[V1][0] = sltu(c.g[S4][0], c.g[S2][0]);
            c.g[V0][0] <<= 32;
            c.g[S1][0] |= c.g[V0][0];
            let more = c.g[V1][0] != 0;
            c.g[A0][0] = 0;
            if more {
                c.cycles += 1;
                c.g[A0][0] = mprec_lw(c, S2, 4u32.wrapping_neg());
            }
            c.cycles += 12;
            c.g[V1][0] = mprec_add(c, A2, 32 - DOUBLE_EBITS);
            c.g[V0][0] = sx(DOUBLE_EBITS.wrapping_sub(r32(c, A2)));
            c.g[V1][0] = sx(r32(c, S3) << (r32(c, V1) & 31));
            c.g[V0][0] = sx(r32(c, A0) >> (r32(c, V0) & 31));
            c.g[V1][0] |= c.g[V0][0];
            c.g[A0][0] = HIGH_WORD;
            c.g[V1][0] <<= 32;
            c.g[S1][0] &= c.g[A0][0];
            c.g[V1][0] >>= 32;
        } else {
            // z = next word or 0.
            c.cycles += 3;
            c.g[V0][0] = sltu(c.g[S4][0], c.g[S2][0]);
            let more = c.g[V0][0] != 0;
            c.g[A3][0] = 0;
            if more {
                c.cycles += 2;
                c.g[S2][0] = sx(r32(c, S2).wrapping_sub(4));
                c.g[A3][0] = mprec_lw(c, S2, 0);
            }
            c.cycles += 3;
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(DOUBLE_EBITS)); // k -= Ebits
            let aligned = c.g[A2][0] == 0;
            c.g[V0][0] = sx(0u32.wrapping_sub(r32(c, A2)));
            if !aligned {
                // d0 = Exp_1 | y << k | z >> (32 - k); y = next word or 0;
                // d1 = z << k | y >> (32 - k).
                c.cycles += 13;
                c.g[A1][0] = DOUBLE_EXP_1;
                c.g[V0][0] = sx(r32(c, A3) >> (r32(c, V0) & 31));
                c.g[V1][0] = sx(r32(c, S3) << (r32(c, A2) & 31));
                c.g[V0][0] |= c.g[A1][0];
                c.g[A0][0] = LOW_WORD;
                c.g[V1][0] |= c.g[V0][0];
                c.g[S1][0] &= c.g[A0][0];
                c.g[V1][0] <<= 32;
                c.g[V0][0] = sltu(c.g[S4][0], c.g[S2][0]);
                c.g[S1][0] |= c.g[V1][0];
                let more = c.g[V0][0] != 0;
                c.g[S3][0] = 0;
                if more {
                    c.cycles += 1;
                    c.g[S3][0] = mprec_lw(c, S2, 4u32.wrapping_neg());
                }
                c.cycles += 10;
                c.g[V0][0] = sx(0u32.wrapping_sub(r32(c, A2)));
                c.g[V1][0] = sx(r32(c, A3) << (r32(c, A2) & 31));
                c.g[V0][0] = sx(r32(c, S3) >> (r32(c, V0) & 31));
                c.g[A0][0] = HIGH_WORD;
                c.g[V1][0] |= c.g[V0][0];
                c.g[S1][0] &= c.g[A0][0];
                c.g[V1][0] <<= 32;
                c.g[V1][0] >>= 32;
            } else {
                // d0 = Exp_1 | y; d1 = z.
                c.cycles += 12;
                c.g[V0][0] = DOUBLE_EXP_1;
                c.g[V1][0] = LOW_WORD;
                c.g[V0][0] |= c.g[S3][0];
                c.g[S1][0] &= c.g[V1][0];
                c.g[V0][0] <<= 32;
                c.g[V1][0] = c.g[A3][0] << 32;
                c.g[S1][0] |= c.g[V0][0];
                c.g[A0][0] = HIGH_WORD;
                c.g[V1][0] >>= 32;
                c.g[S1][0] &= c.g[A0][0];
            }
        }
        c.cycles += 10;
        c.g[S1][0] |= c.g[V1][0];
        c.g[V0][0] = c.g[S1][0];
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// __d2b (0x421280)

// ---------------------------------------------------------------------------
// __ratio (0x421400)

/// `print_f(out, ...)` with the format words of 0x421eb0, then the tail call
/// into the epilogue at 0x421f0c (the generated `if t` is always true).
pub fn print_then_tail_421eb0(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        c.g[T1][0] = 0x1;
        c.g[A2][0] = c.g[A1][0];
        if c.g[A3][0] == 0 {
            c.g[T1][0] = c.g[T2][0];
        }
        c.g[A0][0] = c.g[T3][0];
        c.g[A1][0] = c.g[S0][0];
        c.g[T2][0] = 0x3;
        Callee {
            addr: 0x0042_1530,
            f: ee::s15::f_00421530,
        }
        .call(c, 0x0042_1ecc)?;
        c.g[V0][0] = c.g[S0][0];
        c.pc = 0x0042_1f0c;
        call_indirect(c, 0x0042_1f0c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::compare;
    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::check_paths;
    use crate::difftest::scramble;
    use crate::difftest::seed_count;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    pub(crate) use crate::game::lib::gcc::tests::correlate_b;
    pub(crate) use crate::game::lib::gcc::tests::plain;
    pub(crate) use crate::game::lib::gcc::tests::SEEDS;

    /// Working base for fixtures: `DATA` with a nonzero low byte, so
    /// off-by-N addressing slips show as different data.
    /// Same 16-alignment and LOG clearance as `DATA` (`+0x10`).
    pub(crate) const DB: u32 = DATA + 0x10;

    #[test]
    fn cleanup_r_matches() {
        plain(ssx3_ee::s15::f_00416fc0, cleanup_r, 0x162);
    }

    // ------------------------------------------------------------ leaves

    // ------------------------------------------------- reentrant wrappers

    /// Scrambled state with `reent` and the arguments the wrapper forwards.
    pub(crate) fn reent_args(c: &mut Cpu, seed: u32, salt: u64, n: usize) -> Rng {
        let mut r = machine(c, seed, salt, 0);
        c.g[A0][0] = (DATA + 0x400) as u64;
        for i in 0..n {
            c.g[[A1, A2, A3][i]][0] = (r.next_u32() % 0x2000) as u64;
        }
        r
    }

    #[test]
    fn close_r_matches() {
        check(ssx3_ee::s15::f_0041fb98, close_r, SEEDS, &|c, seed| {
            reent_args(c, seed, 20, 1);
        });
    }

    #[test]
    fn lseek_r_matches() {
        check(ssx3_ee::s15::f_0041fc50, lseek_r, SEEDS, &|c, seed| {
            reent_args(c, seed, 22, 3);
        });
    }

    #[test]
    fn open_r_matches() {
        check(ssx3_ee::s15::f_0041fcb0, open_r, SEEDS, &|c, seed| {
            reent_args(c, seed, 23, 3);
            c.g[A1][0] = (DATA + 0x100) as u64; // path
        });
    }

    #[test]
    fn read_r_matches() {
        check(ssx3_ee::s15::f_0041fd10, read_r, SEEDS, &|c, seed| {
            let mut r = reent_args(c, seed, 24, 3);
            // A non-zero fd keeps `_read` on its quick `-1` path.
            c.g[A1][0] = (1 + r.next_u32() % 8) as u64;
            c.g[A2][0] = (DATA + 0x1000) as u64; // buffer
        });
    }

    #[test]
    fn write_r_matches() {
        check(ssx3_ee::s15::f_0041fdd0, write_r, SEEDS, &|c, seed| {
            let mut r = reent_args(c, seed, 25, 3);
            // fd 0 or >= 3 keeps `_write` off the tty path.
            c.g[A1][0] = if seed % 2 == 0 {
                0
            } else {
                (3 + r.next_u32() % 8) as u64
            };
            c.g[A2][0] = (DATA + 0x1000) as u64; // buffer
        });
    }

    // ---------------------------------------------------------------- kill

    // --------------------------------------------------- bignum / bit helpers

    #[test]
    fn fstat_matches() {
        check(ssx3_ee::s15::f_00424558, fstat, SEEDS, &|c, seed| {
            let mut r = Rng(0x3333_4444 ^ seed as u64);
            scramble(c, &mut r);
            c.g[A0][0] = (r.next_u32() % 8) as u64;
            c.g[A1][0] = (DATA + (r.next_u32() & 0xfff0)) as u64;
        });
    }

    // -------------------------------------------------------------- vfprintf

    pub(crate) const SEEDS_3: u32 = 300;

    pub(crate) const REENT: u32 = DATA + 0x1000;

    pub(crate) const STATE: u32 = DATA + 0x1100;

    pub(crate) const STR: u32 = DATA + 0x1200;

    pub(crate) const PWC: u32 = DATA + 0x1300;

    /// `""` and `"XY"`: the short/unknown locale names.
    pub(crate) const SHORT: u32 = DATA + 0x1400;

    pub(crate) const OTHER: u32 = DATA + 0x1410;

    /// Hard, soft and LO/HI must all match: the original keeps every
    /// intermediate in guest registers (and runs one `mult`), so a caller
    /// could observe them.
    pub(crate) fn check_strict(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seed_count(seeds) {
            let r = compare(generated, hand, &|c| setup(c, seed));
            assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} (scratch): {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} (LO/HI): {:#?}", r.lohi);
        }
    }

    /// Bytes that land in every class of the three decoders: NUL, a plain
    /// ASCII letter, ESC, `$`, `(`, `)`, `@`, `B`, `J`, `]`, an SJIS lead, a
    /// high SJIS lead, an EUC lead/trail, and the ends of both trail ranges.
    pub(crate) const BYTES: [u8; 16] = [
        0x00, 0x41, 0x1b, 0x24, 0x28, 0x29, 0x40, 0x42, 0x4a, 0x5d, 0x81, 0x9f, 0xa1, 0xe0, 0xef,
        0xfc,
    ];

    pub(crate) fn setup(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x4189_58, 0);
        // The locale names and the two C-JIS tables are the game's own data.
        elf_image(c);
        c.bus.write8(SHORT, 0);
        c.bus.write8(OTHER, b'X');
        c.bus.write8(OTHER + 1, b'Y');
        c.bus.write8(OTHER + 2, 0);

        let case = seed % 7;
        let locale = match case {
            0 => 0,     // no locale name: single byte
            1 => SHORT, // strlen < 2: single byte
            2 => LOCALE_SJIS,
            3 => LOCALE_EUCJP,
            4 => LOCALE_JIS,
            5 => OTHER, // none of the three: single byte
            _ => LOCALE_SJIS,
        };
        c.bus.write32(REENT + 0x34, locale);

        // Input bytes: the two selected ones then zeros (so a two-byte pack
        // reads well-defined data). The strides 5 and 7 walk all of `BYTES`
        // for every case within the seed range.
        let b0 = BYTES[(seed as usize * 5 + case as usize) % BYTES.len()];
        let b1 = BYTES[(seed as usize * 7 + case as usize) % BYTES.len()];
        for i in 0..8u32 {
            c.bus.write8(STR + i, 0);
        }
        c.bus.write8(STR, b0);
        c.bus.write8(STR + 1, b1);

        // The mbstate rows: 0 (initial) and a state in progress.
        c.bus
            .write32(STATE, [0u32, 1, 0xff, 0][(seed as usize / 7) % 4]);

        c.g[A0][0] = REENT as u64;
        c.g[A1][0] = if seed % 5 == 0 { 0 } else { PWC as u64 };
        c.g[A2][0] = if seed % 3 == 0 { 0 } else { STR as u64 };
        c.g[A3][0] = (seed % 4) as u64;
        c.g[T0][0] = STATE as u64;
        c.pc = START;
    }

    #[test]
    fn mbtowc_r_matches() {
        check_strict(
            ssx3_ee::s15::f_00418958__generated,
            mbtowc_r,
            SEEDS_3,
            &|c, seed| setup(c, seed),
        );
    }

    /// The `__sFILE` the formatter writes through (`_p` at +0, `_w` at +8,
    /// `_flags`/`_file` at +0xc/+0xe, `_bf` at +0x10, `_data` at +0x54).
    pub(crate) const FILE: u32 = DATA;

    /// `struct _reent` handed in as the first argument (and at FILE + 0x54).
    pub(crate) const REENT_2: u32 = DATA + 0x400;

    /// The format string.
    pub(crate) const FMT: u32 = DATA + 0x100;

    /// The `va_list`: one 8-byte slot per argument.
    pub(crate) const ARGS: u32 = DATA + 0x200;

    /// `%s` source strings.
    pub(crate) const STR_2: u32 = DATA + 0x2000;

    /// `%n` target.
    pub(crate) const NVAL: u32 = DATA + 0x3000;

    /// `fp->_p`: the write buffer the inlined copy path fills.
    pub(crate) const OUT: u32 = DATA + 0x4000;

    /// What kind of argument a conversion takes (the value is made from the
    /// seed in [`printf_setup_2`]).
    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum Kind {
        /// `int` (`lw`/`lh`, zero-extended slot).
        Int,
        /// `long`/`long long` (the original reads the whole 8-byte slot).
        Long,
        /// `const char *`.
        Str,
        /// A writable pointer (`%p`, `%n`).
        Ptr,
        /// `*` width: a small (sometimes negative) int.
        Width,
        /// `.*` precision: `-2..9`.
        Prec,
    }

    pub(crate) struct Case {
        fmt: &'static [u8],
        args: &'static [Kind],
    }

    /// Formats that reach every handler of the specifier table, every flag,
    /// both padding writers and both write paths. `%e`/`%f`/`%g` cannot occur
    /// here (the dispatcher sends them to `_vfprintf_r`).
    #[rustfmt::skip]
    pub(crate) const CASES: &[Case] = &[
        Case { fmt: b"",            args: &[] },
        Case { fmt: b"a",           args: &[] },
        Case { fmt: b"%%",          args: &[] },
        Case { fmt: b"a%%b",        args: &[] },
        Case { fmt: b"y",           args: &[] },
        Case { fmt: b"%y",          args: &[] },
        Case { fmt: b"%d",          args: &[Kind::Int] },
        Case { fmt: b"%i",          args: &[Kind::Int] },
        Case { fmt: b"%u",          args: &[Kind::Int] },
        Case { fmt: b"%c",          args: &[Kind::Int] },
        Case { fmt: b"%s",          args: &[Kind::Str] },
        Case { fmt: b"%x",          args: &[Kind::Int] },
        Case { fmt: b"%X",          args: &[Kind::Int] },
        Case { fmt: b"%#x",         args: &[Kind::Int] },
        Case { fmt: b"%#X",         args: &[Kind::Int] },
        Case { fmt: b"%#o",         args: &[Kind::Int] },
        Case { fmt: b"%o",          args: &[Kind::Int] },
        Case { fmt: b"%O",          args: &[Kind::Int] },
        Case { fmt: b"%p",          args: &[Kind::Ptr] },
        Case { fmt: b"%n",          args: &[Kind::Ptr] },
        Case { fmt: b"%hhn",        args: &[Kind::Ptr] },
        Case { fmt: b"%ln",         args: &[Kind::Ptr] },
        Case { fmt: b"%hd",         args: &[Kind::Int] },
        Case { fmt: b"%ld",         args: &[Kind::Long] },
        Case { fmt: b"%lld",        args: &[Kind::Long] },
        Case { fmt: b"%llu",        args: &[Kind::Long] },
        Case { fmt: b"%llx",        args: &[Kind::Long] },
        Case { fmt: b"%qd",         args: &[Kind::Long] },
        Case { fmt: b"%D",          args: &[Kind::Int] },
        Case { fmt: b"%U",          args: &[Kind::Int] },
        Case { fmt: b"%5d",         args: &[Kind::Int] },
        Case { fmt: b"%-5d",        args: &[Kind::Int] },
        Case { fmt: b"%05d",        args: &[Kind::Int] },
        Case { fmt: b"%+d",         args: &[Kind::Int] },
        Case { fmt: b"% d",         args: &[Kind::Int] },
        Case { fmt: b"%.3d",        args: &[Kind::Int] },
        Case { fmt: b"%.0d",        args: &[Kind::Int] },
        Case { fmt: b"%*d",         args: &[Kind::Width, Kind::Int] },
        Case { fmt: b"%-*d",        args: &[Kind::Width, Kind::Int] },
        Case { fmt: b"%.*d",        args: &[Kind::Prec, Kind::Int] },
        Case { fmt: b"%.*s",        args: &[Kind::Prec, Kind::Str] },
        Case { fmt: b"%40d",        args: &[Kind::Int] },
        Case { fmt: b"%-40d",       args: &[Kind::Int] },
        Case { fmt: b"%030d",       args: &[Kind::Int] },
        Case { fmt: b"%'d",         args: &[Kind::Int] },
        Case { fmt: b"%'20d",       args: &[Kind::Int] },
        Case { fmt: b"%-'20d",      args: &[Kind::Int] },
        Case { fmt: b"%10.5s",      args: &[Kind::Str] },
        Case { fmt: b"%.2s",        args: &[Kind::Str] },
        Case { fmt: b"%5s",         args: &[Kind::Str] },
        Case { fmt: b"%-5s",        args: &[Kind::Str] },
        Case { fmt: b"%40s",        args: &[Kind::Str] },
        Case { fmt: b"%5c",         args: &[Kind::Int] },
        Case { fmt: b"%d%d%d",      args: &[Kind::Int, Kind::Int, Kind::Int] },
        Case { fmt: b"a %s b %d c", args: &[Kind::Str, Kind::Int] },
        Case { fmt: b"%08.3d",      args: &[Kind::Int] },
    ];

    /// The formatter's inputs: the game's own image (locale, `_mbtowc_r`,
    /// digit tables, the `vfiprintf_BufferedWrite` log buffer), a writeable
    /// `FILE` (alternating between the buffered fast path and the
    /// `vfiprintf_BufferedWrite` path, and occasionally a full buffer so the
    /// formatter gives up after the first run), and one case's format plus
    /// its varargs.
    pub(crate) fn printf_setup_2(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) * 0x0100_0001);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;

        // __sFILE: buffered for most seeds, "buffer full" for some.
        let (flags, w) = match seed % 5 {
            0 => (0u16, 0x400u32), // not __SWR: vfiprintf_BufferedWrite
            1 => (0x200, 0),       // __SWR with no room: stop after a run
            _ => (0x200, 0x400),   // __SWR with room: the inline copy
        };
        c.bus.write32(FILE, OUT); // _p
        c.bus.write32(FILE + 0x4, 0); // _r
        c.bus.write32(FILE + 0x8, w); // _w
        c.bus.write16(FILE + 0xc, flags); // _flags
        c.bus.write16(FILE + 0xe, (seed % 4) as u16); // _file
        c.bus.write32(FILE + 0x10, OUT); // _bf._base
        c.bus.write32(FILE + 0x14, 0x100); // _bf._size
        c.bus.write32(FILE + 0x54, REENT_2); // _data

        let case = &CASES[seed as usize % CASES.len()];
        for (i, b) in case.fmt.iter().enumerate() {
            c.bus.write8(FMT + i as u32, *b);
        }
        c.bus.write8(FMT + case.fmt.len() as u32, 0);

        for (i, kind) in case.args.iter().enumerate() {
            let (lo, hi) = match *kind {
                Kind::Int => {
                    let v = match seed % 11 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff, // -1
                        3 => 0x8000_0000, // INT_MIN
                        4 => 9,
                        _ => r.next_u32(),
                    };
                    (v, 0)
                }
                Kind::Long => {
                    let v = match seed % 13 {
                        0 => 0,
                        1 => 1,
                        2 => u64::MAX, // -1
                        3 => 0x8000_0000_0000_0000,
                        4 => 0x0000_0001_0000_0000,
                        5 => 0x7fff_ffff_ffff_ffff,
                        _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                    };
                    ((v & 0xffff_ffff) as u32, (v >> 32) as u32)
                }
                Kind::Str => {
                    if seed % 13 == 0 {
                        (0, 0) // the "(null)" default string
                    } else {
                        let len = seed % 24;
                        for j in 0..len {
                            c.bus.write8(STR_2 + j, b'a' + ((seed + j) % 26) as u8);
                        }
                        c.bus.write8(STR_2 + len, 0);
                        (STR_2, 0)
                    }
                }
                Kind::Ptr => (NVAL, 0),
                Kind::Width => (((seed as i32 % 60) - 20) as u32, 0),
                Kind::Prec => (((seed as i32 % 12) - 2) as u32, 0),
            };
            let slot = ARGS + 8 * i as u32;
            c.bus.write32(slot, lo);
            c.bus.write32(slot + 4, hi);
        }

        c.g[A0][0] = REENT_2 as u64;
        c.g[A1][0] = FILE as u64;
        c.g[A2][0] = FMT as u64;
        c.g[A3][0] = ARGS as u64;
        c.pc = 0x0041_ca70;
    }

    /// Strict comparison: hard state, caller-saved state *and* LO/HI (the
    /// decimal/octal/hex digit loops use `mult`, and `__udivdi3` leaves its
    /// own LO/HI).
    ///
    /// NOTE: once 0x41ca70 gets an override slot the generated body is
    /// `f_0041ca70__generated`; this must be switched to that name, otherwise
    /// the test would compare the replacement with itself.
    #[test]
    fn vfiprintf_r_matches() {
        for seed in 0..SEEDS {
            let r = compare(ssx3_ee::s15::f_0041ca70__generated, vfiprintf_r, &|c| {
                printf_setup_2(c, seed)
            });
            assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
            assert!(
                r.soft.is_empty(),
                "seed {seed} (caller-saved): {:#?}",
                r.soft
            );
            assert!(r.lohi.is_empty(), "seed {seed} (LO/HI): {:#?}", r.lohi);
        }
    }

    // -- 0x00411cd8 _fpadd_parts_d --------------------------------------------

    /// `_fpadd_parts_d` against the generated body: every class pair (NaNs,
    /// zeros, infinities of equal and opposite signs, numbers), exponents
    /// equal, close (alignment shifts both ways) and 64 or more apart,
    /// same and opposite signs (sums that carry past bit 60, differences
    /// that cancel partly or completely and normalise left).
    #[test]
    fn fpadd_parts_d_matches() {
        use crate::difftest::{check, scramble, Rng, DATA};
        const A: u32 = DATA;
        const B: u32 = DATA + 0x40;
        const TMP: u32 = DATA + 0x80;
        check(
            ee::s15::f_00411cd8__generated,
            fpadd_parts_d,
            400,
            &|c, seed| {
                let mut r = Rng(0x0041_1cd8 ^ (seed as u64) << 24 ^ 0x5bd1_e995);
                scramble(c, &mut r);
                c.pc = 0x0041_1cd8;
                let class = |r: &mut Rng| match r.next_u32() % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    _ => 3,
                };
                let frac = |r: &mut Rng| {
                    let f = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                    match r.next_u32() % 4 {
                        0 => f, // anything (NaN payloads, unnormalised)
                        _ => (f & ((1u64 << 60) - 1)) | (1u64 << 60),
                    }
                };
                let ea = (r.next_u32() % 200) as i32 - 100;
                let eb = match r.next_u32() % 4 {
                    0 => ea,
                    1 => ea + (r.next_u32() % 70) as i32 - 35,
                    2 => ea + 64 + (r.next_u32() % 10) as i32,
                    _ => ea - 64 - (r.next_u32() % 10) as i32,
                };
                let fa = frac(&mut r);
                // Near-cancellation: b's fraction close to a's.
                let fb = if seed % 5 == 0 {
                    fa ^ (r.next_u32() as u64 & 0xffff)
                } else {
                    frac(&mut r)
                };
                for (p, cl, e, fr) in [(A, class(&mut r), ea, fa), (B, class(&mut r), eb, fb)] {
                    c.bus.write32(p, cl);
                    c.bus.write32(p + 4, r.next_u32() % 2);
                    c.bus.write32(p + 8, e as u32);
                    c.bus.write64(p + 0x10, fr);
                }
                if seed % 7 == 0 {
                    // Equal operands of opposite sign: exact cancellation.
                    let (cl, sign, e) = (c.bus.read32(A), c.bus.read32(A + 4), c.bus.read32(A + 8));
                    let fr = c.bus.read64(A + 0x10);
                    c.bus.write32(B, cl);
                    c.bus.write32(B + 4, sign ^ 1);
                    c.bus.write32(B + 8, e);
                    c.bus.write64(B + 0x10, fr);
                }
                for k in 0..6 {
                    c.bus.write32(TMP + 4 * k, r.next_u32());
                }
                c.g[A0][0] = sx(A);
                c.g[A1][0] = sx(B);
                c.g[A2][0] = sx(TMP);
            },
        );
    }
    use crate::difftest::fill;
    pub(crate) use crate::game::lib::gcc::tests::unpacked_f;
    use ssx3_ee as ee;

    #[test]
    fn fpadd_parts_f_matches() {
        crate::difftest::check_paths(
            ee::s15::f_004130f8__generated,
            fpadd_parts_f,
            // 0-63 independent pairs, 64+ correlated (see correlate_b).
            128 + 2,
            // All 25 observed path totals (edge seed 128 takes the shared
            // 54-cycle path with boundary values; edge seed 129 reuses a
            // pinned path with the 0x3fffffff stored-fraction test).
            &[
                7, 10, 14, 18, 30, 43, 44, 51, 54, 55, 63, 104, 121, 122, 140, 241, 248, 262, 264,
                275, 284, 315, 330, 342, 493,
            ],
            &|c, seed| {
                let mut r = machine(c, seed, 0x0041_30f8, 0);
                // Independent class digits cross NaN/zero/inf/normal.
                unpacked_f(c, &mut r, seed, DB);
                unpacked_f(c, &mut r, seed / 6 + 1, DB + 0x20);
                correlate_b(c, seed);
                if seed == 128 {
                    // Boundary operands the digit tables never yield
                    // together: equal signs, exponents off by one (the
                    // -1 alignment gate), a fraction with bits 0 and 1
                    // set, and a low word of exactly 0x3fffffff (the
                    // 0x3ffffffe bound check).
                    c.bus.write32(DB, 3);
                    c.bus.write32(DB + 4, 0);
                    c.bus.write32(DB + 8, 5);
                    c.bus.write32(DB + 0xc, 0x43);
                    c.bus.write32(DB + 0x20, 3);
                    c.bus.write32(DB + 0x24, 0);
                    c.bus.write32(DB + 0x28, 6);
                    c.bus.write32(DB + 0x2c, 0x3fff_ffff);
                }
                if seed == 129 {
                    // Seed-81 shape (class 3, signs 1/0, exps 0/32) with
                    // the low word at exactly 0x3fffffff: the stored
                    // fraction then reads back as 0x3fffffff, so the
                    // `V0 < V1` test sees `V1 == 0x3ffffffe`, its
                    // boundary.
                    c.bus.write32(DB, 3);
                    c.bus.write32(DB + 4, 1);
                    c.bus.write32(DB + 8, 0);
                    c.bus.write32(DB + 0xc, 0);
                    c.bus.write32(DB + 0x20, 3);
                    c.bus.write32(DB + 0x24, 0);
                    c.bus.write32(DB + 0x28, 32);
                    c.bus.write32(DB + 0x2c, 0x3fff_ffff);
                }
                // Result buffer: pre-filled, so a missing store shows.
                fill(c, &mut r, DB + 0x40, 4);
                c.bus.write32(DB + 0x40, 0xaaaa_aaaa);
                c.bus.write32(DB + 0x44, 0xaaaa_aaaa);
                c.bus.write32(DB + 0x48, 0xaaaa_aaaa);
                c.bus.write32(DB + 0x4c, 0xaaaa_aaaa);
                c.g[A0][0] = DB as u64;
                c.g[A1][0] = (DB + 0x20) as u64;
                c.g[A2][0] = (DB + 0x40) as u64;
            },
        );
    }

    pub(crate) use crate::game::misc::tests::FILE as FILE_2;
    pub(crate) use crate::game::misc::tests::OUT as OUT_2;

    /// Gate block for the override-slot fakes below: a magic word plus
    /// the values the fakes report. The real `_open_r` and `_fstat_r`
    /// always fail in the harness (no host files), so the success arms
    /// need gated replacements. Each fake is hooked once per process
    /// into its generated override slot; with the gate word clear (fresh
    /// RAM) the fake runs whatever the slot held, i.e. the generated
    /// body, so the other tests are unaffected.
    pub(crate) const FAKE_GATE: u32 = DATA + 0x5000;
    pub(crate) const FAKE_MAGIC: u32 = 0x4641_4b45;
    /// Gate offsets: the fd the `_open_r` fake reports; the mode halfword
    /// and size doubleword the `_fstat_r` fake stores at `A2 + 4` /
    /// `A2 + 0x10`.
    pub(crate) const FAKE_FD_OFF: u32 = 4;
    pub(crate) const FAKE_MODE_OFF: u32 = 8;
    pub(crate) const FAKE_SIZE_OFF: u32 = 16;
    /// Gate offset: the word the `_fstat_r` fake returns (0 unless a
    /// fixture asks for a failure; the game's own `_fstat` never fails).
    pub(crate) const FAKE_RESULT_OFF: u32 = 0x18;

    /// Gated `_open_r` (slot `0x41fcb0`): report the fixture's fd.
    fn libc_fake_open_r(c: &mut Cpu) {
        if c.bus.read32(FAKE_GATE) != FAKE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(libc_fake_open_r),
                ee::s15::f_0041fcb0__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(FAKE_GATE + FAKE_FD_OFF) as u64;
        c.cycles += 3;
        crate::abi::ret(c);
    }

    /// Gated `_fstat_r` (slot `0x41fbf0`): store the fixture's mode and
    /// size at the stat buffer, return the fixture's result word.
    fn libc_fake_fstat_r(c: &mut Cpu) {
        if c.bus.read32(FAKE_GATE) != FAKE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(libc_fake_fstat_r),
                ee::s15::f_0041fbf0__generated,
            );
        }
        let at = c.g[A2][0] as u32;
        let mode = c.bus.read32(FAKE_GATE + FAKE_MODE_OFF);
        let size = c.bus.read64(FAKE_GATE + FAKE_SIZE_OFF);
        c.bus.write32(at.wrapping_add(4), mode);
        c.bus.write64(at.wrapping_add(0x10), size);
        c.g[V0][0] = sx(c.bus.read32(FAKE_GATE + FAKE_RESULT_OFF));
        c.cycles += 3;
        crate::abi::ret(c);
    }

    /// Hook the two fakes into their override slots (once per process;
    /// the gate word stays per-Cpu, so unarmed tests still run the
    /// generated bodies).
    #[allow(unused_unsafe)]
    pub(crate) fn libc_install_fakes() {
        unsafe {
            crate::difftest::fakes::hook(
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_0041FCB0),
                libc_fake_open_r,
                crate::difftest::fakes::prev_cell(libc_fake_open_r),
            );
            crate::difftest::fakes::hook(
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_0041FBF0),
                libc_fake_fstat_r,
                crate::difftest::fakes::prev_cell(libc_fake_fstat_r),
            );
        }
    }

    /// Arm the gate with the fd, mode and size the fakes report.
    pub(crate) fn libc_arm_fakes(c: &mut Cpu, fd: u32, mode: u32, size: u64) {
        libc_install_fakes();
        c.bus.write32(FAKE_GATE, FAKE_MAGIC);
        c.bus.write32(FAKE_GATE + FAKE_FD_OFF, fd);
        c.bus.write32(FAKE_GATE + FAKE_MODE_OFF, mode);
        c.bus.write64(FAKE_GATE + FAKE_SIZE_OFF, size);
        c.bus.write32(FAKE_GATE + FAKE_RESULT_OFF, 0);
    }

    #[test]
    fn sprintf_r_matches() {
        check(
            ee::s15::f_004177b0__generated,
            sprintf_r,
            120,
            &|c, seed| {
                let (s, _) = printf_case(c, seed, 0x77b0);
                c.g[A0][0] = REENT_3 as u64;
                c.g[A1][0] = OUT_2 as u64;
                c.g[A2][0] = FMT as u64;
                c.g[A3][0] = s[0] as u64;
                c.g[T0][0] = s[1] as u64;
                c.g[T1][0] = s[2] as u64;
            },
        );
    }

    #[test]
    fn strtoul_r_matches() {
        check(
            ee::s15::f_0041a840__generated,
            strtoul_r,
            200,
            &|c, seed| {
                let mut r = Rng(0xa840 ^ seed as u64);
                // Real ctype table from the image: digit classification
                // drives the conversion loop.
                wire_reent(c, &mut r);
                c.pc = 0x0041_a840;
                let s: &[u8] = match seed % 10 {
                    0 => b"123",
                    1 => b"  -45",
                    2 => b"0x1F",
                    3 => b"010",
                    4 => b"zz",
                    5 => b"",
                    6 => b"18446744073709551615", // ULONG_MAX.
                    7 => b"18446744073709551616", // overflow.
                    8 => b"101",
                    _ => b"  +0Xab",
                };
                place_str(c, SRC, s);
                c.g[A0][0] = REENT_3 as u64;
                c.g[A1][0] = SRC as u64;
                c.g[A2][0] = if seed % 2 == 0 { 0 } else { SCR as u64 };
                c.g[A3][0] = [0, 0, 8, 10, 16, 2, 36][seed as usize % 7] as u64;
            },
        );
    }

    #[test]
    fn strtoul_r_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xa840 ^ seed as u64);
            // Real ctype table from the image (see above).
            wire_reent(c, &mut r);
            // A long digit run so the conversion loop passes event checks.
            for i in 0..128 {
                c.bus.write8(SRC + i as u32, b'9' - (i % 3) as u8);
            }
            c.bus.write8(SRC + 128, 0);
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 10;
            schedule(c, &mut r, seed, 0x0041_a840)
        };
        check_events(ee::s15::f_0041a840__generated, strtoul_r, 60, &setup);
    }

    #[test]
    fn str_reverse_matches() {
        check(
            ee::s15::f_0041ae70__generated,
            vfprintf_str_reverse,
            200,
            &|c, seed| {
                let mut r = Rng(0xae70 ^ seed as u64);
                scramble(c, &mut r);
                let s: &[u8] = match seed % 7 {
                    0 => b"",
                    1 => b"a",
                    2 => b"ab",
                    3 => b"abc",
                    4 => b"1234567",
                    5 => b"0123456789abcdef",
                    _ => &[b'w'; 64],
                };
                place_str(c, SRC, s);
                c.g[A0][0] = SRC as u64;
            },
        );
    }

    #[test]
    fn str_reverse_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xae70 ^ seed as u64);
            scramble(c, &mut r);
            for i in 0..256 {
                c.bus.write8(SRC + i as u32, b'r' + (i % 10) as u8);
            }
            c.bus.write8(SRC + 256, 0);
            c.g[A0][0] = SRC as u64;
            schedule(c, &mut r, seed, 0x0041_ae70)
        };
        check_events(
            ee::s15::f_0041ae70__generated,
            vfprintf_str_reverse,
            60,
            &setup,
        );
    }

    #[test]
    fn int_to_str_matches() {
        check(
            ee::s15::f_0041aee8__generated,
            vfprintf_int_to_str,
            200,
            &|c, seed| {
                let mut r = Rng(0xaee8 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = [
                    0u64,
                    1,
                    9,
                    10,
                    99,
                    255,
                    1000,
                    65535,
                    123456789,
                    0xffff_ffff,
                    0x8000_0001,
                    0x7fff_ffff,
                ][seed as usize % 12];
                c.g[A1][0] = DST as u64;
                c.g[A2][0] = [8, 10, 10, 16][seed as usize % 4] as u64;
                for i in 0..0x40 {
                    c.bus.write8(DST + i as u32, 0xcc);
                }
            },
        );
    }

    #[test]
    fn int_to_str_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xaee8 ^ seed as u64);
            scramble(c, &mut r);
            c.g[A0][0] = 0xffff_ffff;
            c.g[A1][0] = DST as u64;
            c.g[A2][0] = 8; // octal: eleven digits of loop.
            for i in 0..0x40 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            schedule(c, &mut r, seed, 0x0041_aee8)
        };
        check_events(
            ee::s15::f_0041aee8__generated,
            vfprintf_int_to_str,
            60,
            &setup,
        );
    }

    #[test]
    fn flush_file_matches() {
        check(
            ee::s15::f_0041b528__generated,
            vfprintf_flush_file,
            120,
            &|c, seed| {
                let mut r = Rng(0xb528 ^ seed as u64);
                wire_reent(c, &mut r);
                // `_file` descriptor; the flush writes through the scratch
                // `FILE`'s own write slot.
                c.bus.write16(SRC + 0xe, [3, 1, 2][seed as usize % 3]);
                c.g[A0][0] = SRC as u64;
                let _ = &mut r;
            },
        );
    }

    #[test]
    fn buffered_write_matches() {
        check(
            ee::s15::f_0041b550__generated,
            vfprintf_buffered_write,
            200,
            &|c, seed| {
                let mut r = Rng(0xb550 ^ seed as u64);
                wire_reent(c, &mut r);
                c.pc = 0x0041_b550;
                // Static buffer state: count + write cursor.
                c.bus
                    .write32(0x0045_4cd8, [0, 5, 126, 127][seed as usize % 4]);
                c.bus.write32(0x0045_4cdc, DST);
                for i in 0..0x200 {
                    c.bus.write8(DST + i as u32, 0xcc);
                    c.bus.write8(SRC + i as u32, b'k' + (i % 7) as u8);
                }
                c.g[A0][0] = 3; // fd with no host side effects.
                c.g[A1][0] = SRC as u64;
                c.g[A2][0] = [0, 1, 10, 64, 130][seed as usize % 5] as u64;
                c.g[A3][0] = [0, 1, 2][seed as usize % 3] as u64;
            },
        );
    }

    #[test]
    fn buffered_write_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xb550 ^ seed as u64);
            wire_reent(c, &mut r);
            c.bus.write32(0x0045_4cd8, 0);
            c.bus.write32(0x0045_4cdc, DST);
            for i in 0..0x400 {
                c.bus.write8(DST + i as u32, 0xcc);
                c.bus.write8(SRC + i as u32, b'q');
            }
            c.g[A0][0] = 3;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = 200;
            c.g[A3][0] = 0;
            schedule(c, &mut r, seed, 0x0041_b550)
        };
        check_events(
            ee::s15::f_0041b550__generated,
            vfprintf_buffered_write,
            60,
            &setup,
        );
    }

    #[test]
    fn insert_thousands_sep_matches() {
        check(
            ee::s15::f_0041c788__generated,
            vfprintf_insert_thousands_sep,
            200,
            &|c, seed| {
                let mut r = Rng(0xc788 ^ seed as u64);
                scramble(c, &mut r);
                let s: &[u8] = match seed % 12 {
                    0 => b"12345",
                    1 => b"1234567",
                    2 => b"12.5",
                    3 => b"1e10",
                    4 => b"1E5",
                    5 => b"123",
                    6 => b"12",
                    7 => b"1",
                    8 => b"123456789012",
                    9 => b"0.5",
                    10 => b"",
                    _ => b"12F34",
                };
                place_str(c, SRC, s);
                for i in 0..0x80 {
                    c.bus.write8(DST + i as u32, 0xcc);
                }
                c.g[A0][0] = DST as u64;
                c.g[A1][0] = SRC as u64;
                c.g[A2][0] = (SRC + s.len() as u32) as u64;
                c.g[A3][0] = SCR as u64;
                c.bus.write32(SCR, 0);
            },
        );
    }

    #[test]
    fn insert_thousands_sep_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xc788 ^ seed as u64);
            scramble(c, &mut r);
            for i in 0..200 {
                c.bus.write8(SRC + i as u32, b'0' + (i % 10) as u8);
            }
            c.bus.write8(SRC + 200, 0);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = (SRC + 200) as u64;
            c.g[A3][0] = SCR as u64;
            c.bus.write32(SCR, 0);
            schedule(c, &mut r, seed, 0x0041_c788)
        };
        check_events(
            ee::s15::f_0041c788__generated,
            vfprintf_insert_thousands_sep,
            60,
            &setup,
        );
    }

    #[test]
    fn strtol_r_matches() {
        check(ee::s15::f_0041e7a8__generated, strtol_r, 200, &|c, seed| {
            let mut r = Rng(0xe7a8 ^ seed as u64);
            // Real ctype table from the image: without it the digit
            // loop classifies everything as NUL and breaks immediately.
            wire_reent(c, &mut r);
            c.pc = 0x0041_e7a8;
            let s: &[u8] = match seed % 14 {
                0 => b"123",
                1 => b"  -45",
                2 => b"0x1F",
                3 => b"010",
                4 => b"zz",
                5 => b"",
                6 => b"9223372036854775807",     // LONG_MAX.
                7 => b"-9223372036854775808",    // LONG_MIN.
                8 => b"9999999999999999999999",  // overflow.
                9 => b"-9999999999999999999999", // negative overflow.
                10 => b"101",
                11 => b"  +0Xab",
                12 => b"9223372036854775808", // LONG_MAX + 1: acc == cutoff,
                13 => b"-9223372036854775809", // LONG_MIN - 1: digit != cutlim.
                _ => b"  +0Xab",
            };
            place_str(c, SRC, s);
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = if seed % 2 == 0 { 0 } else { SCR as u64 };
            // Letter strings need digit-valid bases: `zz` in base 36,
            // `0Xab` in base 16 (exercises the hex-adjust parity arm).
            // The base is its own seed digit, so every string meets
            // base 0 (`010` as octal) and base 10 (`LONG_MAX` exactly
            // at cutoff and cutlim).
            c.g[A3][0] = match seed % 14 {
                4 => 36,
                11 => 16,
                12 | 13 => 10,
                _ => [0, 0, 8, 10, 16, 2, 36][(seed / 14) as usize % 7] as u64,
            };
        });
    }

    #[test]
    fn strtol_r_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xe7a8 ^ seed as u64);
            wire_reent(c, &mut r);
            for i in 0..128 {
                c.bus.write8(SRC + i as u32, b'7');
            }
            c.bus.write8(SRC + 128, 0);
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 10;
            schedule(c, &mut r, seed, 0x0041_e7a8)
        };
        check_events(ee::s15::f_0041e7a8__generated, strtol_r, 60, &setup);
    }

    #[test]
    fn setlocale_r_matches() {
        check_paths(
            ee::s15::f_0041ea38__generated,
            setlocale_r,
            200,
            // (category, locale, query): the query arm splits on cat 2,
            // cat 0 splits "C"/"" off the default, cat 2 has its own table.
            &[
                23,  // query (A2 == 0), cat != 2
                25,  // query, cat == 2
                79,  // "C", cat 1/3/6
                109, // "", cat 1/3/6
                112, // POSIX/xx, cat 0/1/3/6
                122, // C.UTF-8, cat 0/1/3/6
                183, // "C", cat 0
                206, // "", cat 0
                279, // "C", cat 2
                281, // POSIX/xx, cat 2
                285, // "", cat 2
                331, // C.UTF-8, cat 2
            ],
            &|c, seed| {
                let mut r = Rng(0xea38 ^ seed as u64);
                wire_reent(c, &mut r);
                c.g[A0][0] = REENT_3 as u64;
                c.g[A1][0] = [0, 1, 2, 3, 6][seed as usize % 5] as u64;
                let loc: &[u8] = match seed % 6 {
                    0 => b"C",
                    1 => b"",
                    2 => b"POSIX",
                    3 => b"xx", // unknown: NULL out.
                    4 => b"C.UTF-8",
                    _ => b"C",
                };
                if seed % 7 == 0 {
                    c.g[A2][0] = 0; // query the current setting.
                } else {
                    place_str(c, SRC, loc);
                    c.g[A2][0] = SRC as u64;
                }
            },
        );
    }

    #[test]
    fn _gcvt_matches() {
        check(ee::s15::f_00421b98__generated, _gcvt, 256, &|c, seed| {
            let mut r = Rng(0x1b98 ^ seed as u64);
            heap_init(c, &mut r);
            c.pc = 0x0042_1b98;
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            // Stale words in the frame's `dtoa` out-slots (decpt, sign,
            // end) at `sp - 0xa0`: a store to the wrong slot leaves one.
            let sp = c.g[SP][0] as u32;
            for i in 0..0x10 {
                c.bus.write8(sp.wrapping_sub(0xa0) + i, 0x5a);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = dbl_2(seed, &mut r);
            c.g[A2][0] = [1, 2, 3, 6, 10, 15, 17][seed as usize % 7] as u64;
            if seed % 8 == 6 {
                // Long digit string, tiny precision: the fraction
                // loop re-checks with `S1 == 0` and digits remaining.
                c.g[A1][0] = 123.456f64.to_bits();
                c.g[A2][0] = 3;
            } else if seed % 8 == 7 {
                c.g[A1][0] = 0.001f64.to_bits();
                c.g[A2][0] = 2;
            } else if seed % 16 == 8 {
                // The pre-batch pair this seed class displaced:
                // `FIXED[6]` (100.0) with ndigits 3 reaches the
                // zero-fill guard with `S1 > 0` (covers the guard
                // at seed 8).
                c.g[A1][0] = 100.0f64.to_bits();
                c.g[A2][0] = 3;
            } else if seed % 16 == 9 {
                // One digit with the point still ahead: the zero-fill
                // loop is skipped when `S1 <= 0`.
                c.g[A1][0] = 9.5f64.to_bits();
                c.g[A2][0] = 1;
            } else if seed % 16 == 10 {
                c.g[A1][0] = 99.5f64.to_bits();
                c.g[A2][0] = 2;
            } else if seed % 16 == 11 || seed % 16 == 12 {
                // Below 1 with a negative decpt and digits (mode 3): the
                // zero fill reaches the point with `S1 > 0` left, then
                // the digit loop copies (both alternate-form settings).
                let v = [0.00123f64, 0.0123, 0.000987, 0.0096][seed as usize / 16 % 4];
                c.g[A1][0] = v.to_bits();
                c.g[A2][0] = [5, 4, 6, 2][seed as usize / 64 % 4];
            } else if seed % 16 == 13 {
                // `ndigits` whose high word is not the sign extension:
                // dtoa and `_mprec_log10` use the low word, the raw
                // `S1 > 0` test at 0x421dac fails, so a negative decpt
                // skips the zero fill into the digit loop at 0x421dec.
                let v = [0.00123f64, 0.0123, 0.000987, 0.0096][seed as usize / 16 % 4];
                c.g[A1][0] = v.to_bits();
                c.g[A2][0] = 0xffff_ffff_0000_0000 | [5u64, 4, 6, 2][seed as usize / 64 % 4];
            }
            c.g[A3][0] = DST as u64;
            c.g[T0][0] = [0, 1][seed as usize % 2] as u64;
            c.g[T1][0] = [0, 1][seed as usize % 2] as u64;
        });
    }

    #[test]
    fn _gcvt_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x1b98 ^ seed as u64);
            heap_init(c, &mut r);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = 0.3333333333333333f64.to_bits();
            c.g[A2][0] = 17;
            c.g[A3][0] = DST as u64;
            c.g[T0][0] = 1;
            c.g[T1][0] = 1;
            heap_schedule(c, &mut r, seed, 0x0042_1b98)
        };
        check_events(ee::s15::f_00421b98__generated, _gcvt, 60, &setup);
    }

    #[test]
    fn ecvt_matches() {
        check(ee::s15::f_00418df8__generated, ecvt, 200, &|c, seed| {
            let mut r = Rng(0x8df8 ^ seed as u64);
            heap_init(c, &mut r);
            c.g[A0][0] = dbl(seed, &mut r);
            c.g[A1][0] = [0, 1, 3, 6, 10, 17][seed as usize % 6] as u64;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
        });
    }

    #[test]
    fn ecvtbuf_events() {
        // Long digit string: the digit loops pass the `0x421b18` /
        // `0x421b48` edges with a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x1a50 ^ seed as u64);
            heap_init(c, &mut r);
            c.g[A0][0] = 0.3333333333333333f64.to_bits();
            c.g[A1][0] = 17;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
            c.g[T0][0] = DST as u64;
            c.bus.write32(SCR, 0);
            c.bus.write32(SCR + 4, 0);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            heap_schedule(c, &mut r, seed, 0x0042_1a50)
        };
        check_events(ee::s15::f_00421a50__generated, ecvtbuf, 60, &setup);
    }

    #[test]
    fn ecvtbuf_matches() {
        check_paths(
            ee::s15::f_00421a50__generated,
            ecvtbuf,
            200,
            &[
                191, 240, 604, 4870, 6589, 6624, 6632, 6644, 6649, 6654, 6662, 6664, 6669, 6672,
                6710, 6726, 6913, 7207, 7270, 7283, 7293, 7304, 7312, 7317, 7318, 7521, 7526, 7565,
                7589, 7601, 7626, 7649, 7741, 7766, 8094, 8177, 8247, 8273, 8289, 8292, 8312, 8324,
                8329, 8760, 8933, 9918, 9921, 10938, 11072, 11769, 11773, 11778, 11789, 11791,
                11803, 11836, 12123, 12133, 12252, 12265, 12371, 12562, 12603, 12653, 12657, 12678,
            ],
            &|c, seed| {
                let mut r = Rng(0x1a50 ^ seed as u64);
                heap_init(c, &mut r);
                c.g[A0][0] = dbl_2(seed, &mut r);
                c.g[A1][0] = [0, 1, 3, 6, 10, 17][seed as usize % 6] as u64;
                c.g[A2][0] = SCR as u64;
                c.g[A3][0] = (SCR + 4) as u64;
                c.g[T0][0] = if seed % 3 == 0 { 0 } else { DST as u64 };
                c.bus.write32(SCR, 0);
                c.bus.write32(SCR + 4, 0);
                for i in 0..0x200 {
                    c.bus.write8(DST + i as u32, 0xcc);
                }
            },
        );
    }

    #[test]
    fn ecvtf_matches() {
        check(ee::s15::f_00418e18__generated, ecvtf, 200, &|c, seed| {
            let mut r = Rng(0x8e18 ^ seed as u64);
            heap_init(c, &mut r);
            c.f[12] = flt(seed, &mut r);
            c.g[A0][0] = [0, 1, 3, 6, 10][seed as usize % 5] as u64;
            c.g[A1][0] = SCR as u64;
            c.g[A2][0] = (SCR + 4) as u64;
        });
    }

    #[test]
    fn fcvt_matches() {
        check(ee::s15::f_00418d48__generated, fcvt, 200, &|c, seed| {
            let mut r = Rng(0x8d48 ^ seed as u64);
            heap_init(c, &mut r);
            c.g[A0][0] = dbl(seed, &mut r);
            c.g[A1][0] = [0, 1, 3, 6, 10, 17][seed as usize % 6] as u64;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
        });
    }

    #[test]
    fn fcvtbuf_events() {
        // Long digit string: the digit loops pass the `0x4219d0` /
        // `0x421a00` edges with a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x18d8 ^ seed as u64);
            heap_init(c, &mut r);
            c.pc = 0x0042_18d8;
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = 0.3333333333333333f64.to_bits();
            c.g[A1][0] = 17;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
            c.g[T0][0] = DST as u64;
            c.bus.write32(SCR, 0);
            c.bus.write32(SCR + 4, 0);
            heap_schedule(c, &mut r, seed, 0x0042_18d8)
        };
        check_events(ee::s15::f_004218d8__generated, fcvtbuf, 60, &setup);
    }

    #[test]
    fn fcvtbuf_matches() {
        check(ee::s15::f_004218d8__generated, fcvtbuf, 200, &|c, seed| {
            let mut r = Rng(0x18d8 ^ seed as u64);
            heap_init(c, &mut r);
            c.pc = 0x0042_18d8;
            c.g[A0][0] = dbl_2(seed, &mut r);
            c.g[A1][0] = [0, 1, 3, 6, 10, 17][seed as usize % 6] as u64;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
            c.g[T0][0] = if seed % 3 == 0 { 0 } else { DST as u64 };
            c.bus.write32(SCR, 0);
            c.bus.write32(SCR + 4, 0);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
        });
    }

    #[test]
    fn fflush_matches() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        check(ee::s15::f_0041fe30__generated, fflush, 200, &|c, seed| {
            let mut r = file_fixture_2(c, seed, 0xfe30, 3);
            c.pc = 0x0041_fe30;
            match seed % 7 {
                0 => {
                    // Flush every file.
                    c.g[A0][0] = 0;
                }
                1 => {
                    // Reading: nothing buffered for writing.
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.g[A0][0] = FILE_4 as u64;
                }
                2 => {
                    // Buffered but `_bf` base zero: short epilogue.
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4 + 0x10, 0);
                    c.g[A0][0] = FILE_4 as u64;
                }
                3 => {
                    // Nothing pending (`_p == base`): no write call.
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.g[A0][0] = FILE_4 as u64;
                }
                4 => {
                    // Eight bytes pending: one write call.
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4, OUT_3 + 8);
                    for i in 0..8 {
                        c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
                    }
                    c.g[A0][0] = FILE_4 as u64;
                }
                5 => {
                    // FAKE write returning a partial count: the loop
                    // writes again (`S0 > 0` after the first write).
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4, OUT_3 + 8);
                    for i in 0..8 {
                        c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
                    }
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x24, FAKE);
                    c.bus.write32(LOG_RESULTS, 3);
                    c.g[A0][0] = FILE_4 as u64;
                }
                _ => {
                    // FAKE write returning the full count.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4, OUT_3 + 8);
                    for i in 0..8 {
                        c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
                    }
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x24, FAKE);
                    c.bus.write32(LOG_RESULTS, 8);
                    c.g[A0][0] = FILE_4 as u64;
                }
            }
            let _ = &mut r;
        });
    }

    #[test]
    fn fflush_events() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        // A FAKE cookie returning a partial count keeps `S0 > 0`, so the
        // partial-write back edge (`0x41fef8`) sees a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = file_fixture_2(c, seed, 0xfe30, 3);
            c.pc = 0x0041_fe30;
            c.hooks.miss = fake_call;
            c.hooks.jump_out = fake_jump_out;
            c.hooks.syscall = fake_syscall;
            c.bus.write32(LOG_UNWIND_AT, u32::MAX);
            c.bus.write16(FILE_4 + 0xc, 0x208);
            c.bus.write32(FILE_4, OUT_3 + 8);
            for i in 0..8 {
                c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
            }
            c.bus.write32(FILE_4 + 0x1c, 3);
            c.bus.write32(FILE_4 + 0x24, FAKE);
            c.bus.write32(LOG_RESULTS, 3);
            c.g[A0][0] = FILE_4 as u64;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0041_fe30)
        };
        check_events(ee::s15::f_0041fe30__generated, fflush, 60, &setup);
    }

    #[test]
    fn fread_bcopy_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x0228 ^ seed as u64);
            scramble(c, &mut r);
            for i in 0..0x200 {
                c.bus.write8(SRC + i as u32, b'c');
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = 200;
            schedule(c, &mut r, seed, 0x0042_0228)
        };
        check_events(ee::s15::f_00420228__generated, fread_bcopy, 60, &setup);
    }

    #[test]
    fn fread_bcopy_matches() {
        check(
            ee::s15::f_00420228__generated,
            fread_bcopy,
            200,
            &|c, seed| {
                let mut r = Rng(0x0228 ^ seed as u64);
                scramble(c, &mut r);
                for i in 0..0x100 {
                    c.bus.write8(SRC + i as u32, b'b' + (i % 11) as u8);
                    c.bus.write8(DST + i as u32, 0xcc);
                }
                c.g[A0][0] = DST as u64;
                c.g[A1][0] = (SRC + seed as u32 % 3) as u64;
                c.g[A2][0] = [0u64, 1, 7, 16, 33, 100][seed as usize % 6];
            },
        );
    }

    #[test]
    fn fread_events() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        // Buffered partial with a FAKE cookie refilling the remainder:
        // the refill loop passes the `0x4202e0` edge with a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = file_fixture_2(c, seed, 0x0260, 3);
            c.pc = 0x0042_0260;
            for i in 0..0x100 {
                c.bus.write8(SRC + i as u32, b'r' + (i % 7) as u8);
            }
            c.hooks.miss = fake_call;
            c.hooks.jump_out = fake_jump_out;
            c.hooks.syscall = fake_syscall;
            c.bus.write32(LOG_UNWIND_AT, u32::MAX);
            c.bus.write32(FILE_4, SRC);
            c.bus.write32(FILE_4 + 0x4, 8);
            c.bus.write16(FILE_4 + 0xc, 0x10);
            c.bus.write32(FILE_4 + 0x1c, 3);
            c.bus.write32(FILE_4 + 0x20, FAKE);
            c.bus.write32(FILE_4 + 0x28, 0x0014_06c0);
            c.bus.write32(FILE_4 + 0x10, OUT_3);
            c.bus.write32(FILE_4 + 0x14, 0x100);
            c.bus.write32(LOG_RESULTS, 24);
            c.bus.write32(LOG_RESULTS + 4, 24);
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = 4;
            c.g[A2][0] = 8;
            c.g[A3][0] = FILE_4 as u64;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0042_0260)
        };
        check_events(ee::s15::f_00420260__generated, fread, 60, &setup);
    }

    #[test]
    fn fread_matches() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        check(ee::s15::f_00420260__generated, fread, 200, &|c, seed| {
            let mut r = file_fixture_2(c, seed, 0x0260, 3);
            c.pc = 0x0042_0260;
            for i in 0..0x100 {
                c.bus.write8(SRC + i as u32, b'r' + (i % 7) as u8);
            }
            match seed % 8 {
                0 => {
                    // Empty read: zero items.
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 0;
                    c.g[A3][0] = FILE_4 as u64;
                }
                7 => {
                    // Buffered partial with a FAKE cookie refilling
                    // exactly the remainder: the inner check sees
                    // `remaining == wanted`.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_4, SRC);
                    c.bus.write32(FILE_4 + 0x4, 8);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x20, FAKE);
                    c.bus.write32(FILE_4 + 0x28, 0x0014_06c0);
                    c.bus.write32(FILE_4 + 0x10, OUT_3);
                    c.bus.write32(FILE_4 + 0x14, 0x100);
                    c.bus.write32(LOG_RESULTS, 24);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 8;
                    c.g[A3][0] = FILE_4 as u64;
                }
                6 => {
                    // Exactly buffered: remaining == wanted, no refill.
                    c.bus.write32(FILE_4, SRC);
                    c.bus.write32(FILE_4 + 0x4, 32);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 8;
                    c.g[A3][0] = FILE_4 as u64;
                }
                1 => {
                    // Fully buffered: no refill.
                    c.bus.write32(FILE_4, SRC);
                    c.bus.write32(FILE_4 + 0x4, 64);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 8;
                    c.g[A3][0] = FILE_4 as u64;
                }
                2 => {
                    // Partially buffered, refill hits EOF.
                    c.bus.write32(FILE_4, SRC);
                    c.bus.write32(FILE_4 + 0x4, 8);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.bus.write32(FILE_4 + 0x10, OUT_3);
                    c.bus.write32(FILE_4 + 0x14, 0x100);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 8;
                    c.g[A3][0] = FILE_4 as u64;
                }
                3 => {
                    // Unbuffered read with an EOF cookie; on odd rounds
                    // a negative `_r` (left by a `getc` that went to
                    // `__srget`), which `fread` clears first.
                    c.bus.write32(FILE_4, SRC);
                    let left = if seed / 8 % 2 == 1 { 0xffff_fffe } else { 0 };
                    c.bus.write32(FILE_4 + 0x4, left);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.bus.write32(FILE_4 + 0x28, 0x0014_06c0);
                    c.bus.write32(FILE_4 + 0x10, OUT_3);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 1;
                    c.g[A2][0] = 16;
                    c.g[A3][0] = FILE_4 as u64;
                }
                4 => {
                    // Unbuffered read with a FAKE cookie reporting a full
                    // transfer: the success path.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_4, SRC);
                    c.bus.write32(FILE_4 + 0x4, 0);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x20, FAKE);
                    c.bus.write32(FILE_4 + 0x28, 0x0014_06c0);
                    c.bus.write32(FILE_4 + 0x10, OUT_3);
                    c.bus.write32(LOG_RESULTS, 0x40);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 8;
                    c.g[A3][0] = FILE_4 as u64;
                }
                _ => {
                    // Unbuffered read with a FAKE cookie reporting a short
                    // transfer, then EOF.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_4, SRC);
                    c.bus.write32(FILE_4 + 0x4, 0);
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x20, FAKE);
                    c.bus.write32(FILE_4 + 0x28, 0x0014_06c0);
                    c.bus.write32(FILE_4 + 0x10, OUT_3);
                    c.bus.write32(LOG_RESULTS, 2);
                    c.bus.write32(LOG_RESULTS + 4, 0);
                    c.g[A0][0] = DST as u64;
                    c.g[A1][0] = 4;
                    c.g[A2][0] = 8;
                    c.g[A3][0] = FILE_4 as u64;
                }
            }
            let _ = &mut r;
        });
    }

    // NOTE (checklist 9): no `check_events` for `fseek` — its single
    // 0x417100 check uses `back_edge_unwinds` like the generated body, but
    // the check point never coincides with a deliverable event in this
    // harness (0 of 80 seeds reschedule), so the test would assert nothing
    // beyond `fseek_matches`. The unwind-early-return shape matches the
    // generated `if c.event() { return; }` by construction.
    #[test]
    fn fseek_events() {
        // `SEEK_SET` with the real (failing) cookie: the positioned tail
        // runs the failing cookie seek, whose retry-fail edge (`0x417100`)
        // sees a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = file_fixture(c, seed, 0x7008, 3);
            c.pc = 0x0041_7008;
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x28, 0x0041_7a30);
            c.g[A0][0] = FILE_2 as u64;
            c.g[A1][0] = 20;
            c.g[A2][0] = 0;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0041_7008)
        };
        check_events(ee::s15::f_00417008__generated, fseek, 60, &setup);
    }
    #[test]
    fn fseek_matches() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        check(ee::s15::f_00417008__generated, fseek, 200, &|c, seed| {
            let mut r = file_fixture(c, seed, 0x7008, 3);
            c.pc = 0x0041_7008;
            // Seek cookie: the real `__sseek` except the null-cookie fail
            // case. The invalid fd fails every real seek deterministically,
            // and the scratch cookie word is pinned (never a valid host fd).
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x28, 0x0041_7a30);
            match seed % 14 {
                0 => {
                    // No seek cookie: `EINVAL`.
                    c.bus.write32(FILE_2 + 0x28, 0);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 0;
                    c.g[A2][0] = 0;
                }
                1 => {
                    // `whence` above `SEEK_END`: `EINVAL`.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 10;
                    c.g[A2][0] = 3;
                }
                2 => {
                    // Negative `whence`: `EINVAL`.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 10;
                    c.g[A2][0] = 0xffff_ffff;
                }
                3 => {
                    // `SEEK_SET` with buffered data: entry flush is skipped
                    // (write-only), the positioned tail runs the failing
                    // cookie seek.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 20;
                    c.g[A2][0] = 0;
                }
                4 => {
                    // `SEEK_END`: the positioned tail from the other entry.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 0;
                    c.g[A2][0] = 2;
                }
                5 => {
                    // `SEEK_CUR`: flush, then the failing cookie seek.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                6 => {
                    // `SEEK_SET` with no buffer base: the positioned tail
                    // runs `__smakebuf` first.
                    c.bus.write32(FILE_2 + 0x10, 0);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 8;
                    c.g[A2][0] = 0;
                }
                7 => {
                    // Entry flush: flags carry the flush bits.
                    c.bus.write16(FILE_2 + 0xc, 0x108);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 20;
                    c.g[A2][0] = 0;
                }
                8 => {
                    // `SEEK_SET` with a FAKE cookie reporting success: the
                    // positioned tail completes.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 100);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 50;
                    c.g[A2][0] = 0;
                }
                9 => {
                    // `SEEK_CUR` with a FAKE cookie reporting success.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 60);
                    c.bus.write16(
                        FILE_2 + 0xc,
                        [0x200, 0x204, 0x208, 0x210][(seed / 10) as usize % 4],
                    );
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                10 => {
                    // `SEEK_CUR` with `__SOFF` set: the short-seek arm
                    // reloads the full flags.
                    c.bus.write16(FILE_2 + 0xc, 0x1004);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                11 => {
                    // `SEEK_SET` with `0x400` flags and a FAKE cookie:
                    // straight to the positioned join, no unget word.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 100);
                    c.bus.write32(LOG_RESULTS + 4, 100);
                    c.bus.write16(FILE_2 + 0xc, 0x400);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 20;
                    c.g[A2][0] = 0;
                }
                12 => {
                    // `SEEK_CUR` with `0x400` flags and a FAKE cookie: the
                    // positioned join with a known target (`S7 != 0`).
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 60);
                    c.bus.write32(LOG_RESULTS + 4, 100);
                    c.bus.write16(FILE_2 + 0xc, 0x400);
                    c.bus.write32(FILE_2 + 0x30, 0);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                _ => {
                    // `SEEK_END` with `0x400` flags: the positioned join
                    // takes the `_fstat_r` branch, where the real
                    // `_fstat_r` reports a character device, so the
                    // size comes from the stack slot.
                    c.bus.write16(FILE_2 + 0xc, 0x400);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 0;
                    c.g[A2][0] = 2;
                }
            }
            let _ = &mut r;
        });
    }

    #[test]
    fn fseek_regular_file_matches() {
        // `SEEK_END` on a stream whose cookie is the real `__sseek` and
        // whose flags lack `0x400`: the gated `_fstat_r` reports a
        // regular file, so the positioned tail takes the regular-file
        // arm (sets `0x400`) and the second `_fstat_r` adds the file
        // size to the target.
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = file_fixture(c, seed, 0x7008, 3);
            c.pc = 0x0041_7008;
            libc_arm_fakes(c, 3, 0x8000, 0x1000 + (seed % 2) as u64 * 0x100);
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x28, 0x0041_7a30);
            c.bus.write16(FILE_2 + 0xc, 0);
            c.g[A0][0] = FILE_2 as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 2;
            let _ = &mut r;
        };
        check_paths(ee::s15::f_00417008__generated, fseek, 60, &[230], &setup);
    }

    #[test]
    fn gcvt_matches() {
        check(ee::s15::f_00418e68__generated, gcvt, 200, &|c, seed| {
            let mut r = Rng(0x8e68 ^ seed as u64);
            heap_init(c, &mut r);
            c.g[A0][0] = dbl(seed, &mut r);
            // Mod 7 (vs the mod-10 fixed table) so exact digit-count
            // combos occur: `S1 == 0` at the loop guards.
            c.g[A1][0] = [1, 2, 3, 6, 10, 15, 17][seed as usize % 7] as u64;
            c.g[A2][0] = DST as u64;
            for i in 0..0x40 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
        });
    }

    #[test]
    fn gcvtf_matches() {
        check(ee::s15::f_00418db8__generated, gcvtf, 200, &|c, seed| {
            let mut r = Rng(0x8db8 ^ seed as u64);
            heap_init(c, &mut r);
            c.f[12] = flt(seed, &mut r);
            c.g[A0][0] = [1, 3, 6, 10, 15][seed as usize % 5] as u64;
            c.g[A1][0] = DST as u64;
            for i in 0..0x40 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
        });
    }

    #[test]
    fn lflush_matches() {
        check(ee::s15::f_00417628__generated, lflush, 120, &|c, seed| {
            let mut r = file_fixture(c, seed, 0x7628, 3);
            c.g[A0][0] = FILE_2 as u64;
            let _ = &mut r;
        });
    }

    #[test]
    fn print_e_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x16e8 ^ seed as u64);
            heap_init(c, &mut r);
            for i in 0..0x300 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = DST as u64;
            c.g[A2][0] = 0.3333333333333333f64.to_bits();
            c.g[A3][0] = 30;
            c.g[T0][0] = 1;
            c.g[T1][0] = 0;
            c.g[T2][0] = 2;
            heap_schedule(c, &mut r, seed, 0x0042_16e8)
        };
        check_events(ee::s15::f_004216e8__generated, print_e, 60, &setup);
    }

    #[test]
    fn print_e_matches() {
        // Per precision class (T0/T1 ride seed % 2, T2 only splits prec 3):
        // the five totals in each class are the five random doubles.
        check_paths(
            ee::s15::f_004216e8__generated,
            print_e,
            120,
            &[
                194, 6652, 7157, 7163, 7304, // prec 0
                6685, 7491, 7823, 8381, 8673, // prec 1
                9933, // prec 2, 123.456/prec 3: the S1 == 0 re-check arm
                7652, 8268, 8674, 9253, 9274, // prec 3, T2 = 0
                8156, 8165, 8648, 9236, 9248, // prec 3, T2 = 1
                8649, 8662, 8667, 8674, 8724, // prec 3, T2 = 2
                241, 8237, 9016, 9022, 13516, // prec 6
                9479, 10284, 11467, 15702, 17062, // prec 10
                13275, // prec 17, 1e100: three-digit exponent path
                20846, // prec 30, 1e-100
            ],
            &|c, seed| {
                let mut r = Rng(0x16e8 ^ seed as u64);
                heap_init(c, &mut r);
                for i in 0..0x200 {
                    c.bus.write8(DST + i as u32, 0xcc);
                }
                c.g[A0][0] = REENT_3 as u64;
                c.g[A1][0] = DST as u64;
                c.g[A2][0] = dbl(seed, &mut r);
                c.g[A3][0] = [0, 1, 2, 3, 6, 10, 17, 30][seed as usize % 8] as u64;
                if seed % 8 == 6 {
                    // Three-digit exponents engage the exponent-digit path.
                    c.g[A2][0] = 1e100f64.to_bits();
                } else if seed % 8 == 7 {
                    c.g[A2][0] = 1e-100f64.to_bits();
                }
                if seed % 8 == 2 {
                    // More digits than precision: the copy loop re-checks
                    // with `S1 == 0` and digits remaining.
                    c.g[A2][0] = 123.456f64.to_bits();
                    c.g[A3][0] = 3;
                }
                c.g[T0][0] = [0, 1][seed as usize % 2] as u64;
                c.g[T1][0] = [0, 1][seed as usize % 2] as u64;
                c.g[T2][0] = [0, 2, 3][seed as usize % 3] as u64;
            },
        );
    }

    #[test]
    fn print_f_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x1530 ^ seed as u64);
            heap_init(c, &mut r);
            for i in 0..0x300 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = DST as u64;
            c.g[A2][0] = 0.3333333333333333f64.to_bits();
            c.g[A3][0] = 30;
            c.g[T0][0] = 0;
            c.g[T1][0] = 10;
            c.g[T2][0] = 2;
            heap_schedule(c, &mut r, seed, 0x0042_1530)
        };
        check_events(ee::s15::f_00421530__generated, print_f, 60, &setup);
    }

    #[test]
    fn print_f_matches() {
        check(ee::s15::f_00421530__generated, print_f, 120, &|c, seed| {
            let mut r = Rng(0x1530 ^ seed as u64);
            heap_init(c, &mut r);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = DST as u64;
            // `dbl` (not `dbl_2`): big values like 1e10 leave
            // `decpt - int_digits > 0` and engage the zero-fill loop.
            c.g[A2][0] = dbl(seed, &mut r);
            c.g[A3][0] = [0, 1, 2, 3, 6, 10, 17, 30][seed as usize % 8] as u64;
            c.g[T0][0] = 0;
            c.g[T1][0] = [0, 6, 10][seed as usize % 3] as u64;
            c.g[T2][0] = [0, 2, 3][seed as usize % 3] as u64;
        });
    }

    #[test]
    fn printf_matches() {
        check(ee::s15::f_004175c8__generated, printf, 120, &|c, seed| {
            use crate::difftest::elf_image;
            let (s, _) = printf_case(c, seed, 0x75c8);
            // Global reent + its stdout `FILE_2`.
            elf_image(c);
            c.bus.write32(0x0045_4944, REENT_3);
            c.bus.write32(REENT_3 + 0x8, FILE_2);
            c.bus.write32(FILE_2 + 0x54, REENT_3);
            c.g[A0][0] = FMT as u64;
            c.g[A1][0] = s[0] as u64;
            c.g[A2][0] = s[1] as u64;
            c.g[A3][0] = s[2] as u64;
        });
    }

    #[test]
    fn quorem_events() {
        // Denormalized limbs: a zero top limb engages the trim entries,
        // whose checks see a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x2560 ^ seed as u64);
            heap_init(c, &mut r);
            c.bus.write32(SRC, 0);
            c.bus.write32(SRC + 4, 0);
            c.bus.write32(SRC + 8, 8);
            c.bus.write32(SRC + 0xc, 0);
            c.bus.write32(SRC + 0x10, 2);
            c.bus.write32(SRC + 0x14, 0);
            c.bus.write32(SRC + 0x18, 0);
            c.bus.write32(DST, 0);
            c.bus.write32(DST + 4, 0);
            c.bus.write32(DST + 8, 8);
            c.bus.write32(DST + 0xc, 0);
            c.bus.write32(DST + 0x10, 2);
            c.bus.write32(DST + 0x14, 1 + (r.next_u32() % 0xffff));
            c.bus.write32(DST + 0x18, 0);
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = SRC as u64;
            heap_schedule(c, &mut r, seed, 0x0042_2560)
        };
        check_events(ee::s15::f_00422560__generated, quorem, 60, &setup);
    }

    #[test]
    fn quorem_matches() {
        check(ee::s15::f_00422560__generated, quorem, 136, &|c, seed| {
            let mut r = Rng(0x2560 ^ seed as u64);
            heap_init(c, &mut r);
            // Divisor `S`: 1-2 limbs.
            let swds = 1 + (seed % 2) as u32;
            c.bus.write32(SRC, 0);
            c.bus.write32(SRC + 4, 0);
            c.bus.write32(SRC + 8, 8);
            c.bus.write32(SRC + 0xc, 0);
            c.bus.write32(SRC + 0x10, swds);
            for i in 0..swds {
                let mut w = r.next_u32() & 0xffff;
                if i == swds - 1 && w == 0 {
                    w = 1; // top limb nonzero.
                }
                c.bus.write32(SRC + 0x14 + i * 4, w);
            }
            // Dividend `b`: at least as wide as `S` (or narrower for the
            // early-0 path every fourth seed).
            let narrow = seed % 4 == 3;
            let bwds = if narrow { 1 } else { swds + (r.next_u32() % 3) };
            c.bus.write32(DST, 0);
            c.bus.write32(DST + 4, 0);
            c.bus.write32(DST + 8, 8);
            c.bus.write32(DST + 0xc, 0);
            c.bus.write32(DST + 0x10, bwds.max(swds));
            for i in 0..8 {
                c.bus.write32(DST + 0x14 + i * 4, r.next_u32() & 0xffff);
            }
            if narrow {
                c.bus.write32(DST + 0x10, 1);
                c.bus.write32(SRC + 0x10, 2);
                c.bus.write32(SRC + 0x14, 5);
                c.bus.write32(SRC + 0x18, 7);
                c.bus.write32(DST + 0x14, 3);
            }
            // Boundary arms: exact-equality hits the `mcmp == 0`
            // correction path; all-zero low limbs drive the trim loop
            // down to exactly `T0 == S1`.
            if seed % 8 == 6 {
                c.bus.write32(DST + 0x10, swds);
                for i in 0..swds {
                    let w = c.bus.read32(SRC + 0x14 + i * 4);
                    c.bus.write32(DST + 0x14 + i * 4, w);
                }
            } else if seed % 8 == 7 {
                // Denormalized limbs (widths unchanged): a zero top
                // limb engages the trim entries; an all-zero divisor
                // walks the entry check down to exactly `T0 == S1`.
                c.bus.write32(SRC + 0x10, 2);
                c.bus.write32(SRC + 0x14, 0);
                c.bus.write32(SRC + 0x18, 0);
                c.bus.write32(DST + 0x10, 2);
                c.bus.write32(DST + 0x18, 0);
            } else if seed % 16 == 13 {
                // Borrow-chain regression arm: S = [FFFF,FFFF,FFFF,5]
                // w4, b = S+1. The estimate is 1, the subtract borrows
                // through to the top limb, and the head trim must store
                // the trimmed width when it stops on nonzero.
                c.bus.write32(SRC + 0x10, 4);
                c.bus.write32(SRC + 0x14, 0xffff);
                c.bus.write32(SRC + 0x18, 0xffff);
                c.bus.write32(SRC + 0x1c, 0xffff);
                c.bus.write32(SRC + 0x20, 5);
                c.bus.write32(DST + 0x10, 4);
                c.bus.write32(DST + 0x14, 0);
                c.bus.write32(DST + 0x18, 0);
                c.bus.write32(DST + 0x1c, 0);
                c.bus.write32(DST + 0x20, 6);
            } else if seed % 16 == 9 {
                // Narrow borrow: S = [FFFF, 5] w2, b = S+1. The head
                // trim stops immediately at the base (`T0 == S1`),
                // taking the trim loop's zero-trip arm.
                c.bus.write32(SRC + 0x10, 2);
                c.bus.write32(SRC + 0x14, 0xffff);
                c.bus.write32(SRC + 0x18, 5);
                c.bus.write32(DST + 0x10, 2);
                c.bus.write32(DST + 0x14, 0);
                c.bus.write32(DST + 0x18, 6);
            }
            // Full-width trim arms (seeds 120..135). R = [r0, r1 or 0, 0..]
            // leaves k-1 or k-2 zero top limbs, so the trim loops re-enter
            // and stop on the base or on r1. Head (j even): S = [FFFFFFFF;
            // k-1] ++ [5], b = S + R: estimate 1, subtract leaves R. Tail
            // (j odd): S limbs with high halves set (nonzero add-back T1),
            // b = S + R without a top carry: estimate 0, mcmp > 0, the
            // add-back leaves R and the tail trim runs.
            if seed >= 120 {
                let j = seed - 120;
                let k = 3 + (j / 2) % 3;
                let head = j % 2 == 0;
                let r0 = (r.next_u32() & 0x7fff_ffff) | 1;
                let r1 = if (j / 6) % 2 == 1 {
                    (r.next_u32() & 0x7fff_ffff) | 1
                } else {
                    0
                };
                c.bus.write32(SRC + 0x10, k);
                c.bus.write32(DST + 0x10, k);
                for i in 0..k {
                    let (s, b) = if i == k - 1 {
                        (5, if head { 6 } else { 5 })
                    } else if head {
                        (0xffff_ffff, [r0 - 1, r1, 0][i.min(2) as usize])
                    } else {
                        let s = (r.next_u32() & 0x7fff_ffff) | 0x1_0000;
                        (s, s + [r0, r1, 0][i.min(2) as usize])
                    };
                    c.bus.write32(SRC + 0x14 + i * 4, s);
                    c.bus.write32(DST + 0x14 + i * 4, b);
                }
            }
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = SRC as u64;
            c.pc = 0x0042_2560;
        });
    }

    #[test]
    fn sscanf_matches() {
        check(ee::s15::f_004178b0__generated, sscanf, 120, &|c, seed| {
            let mut r = file_fixture(c, seed, 0x78b0, 1);
            let (input, fmt) = match seed % 4 {
                0 => (&b"123 abc"[..], &b"%d %s"[..]),
                1 => (&b"  -45 67"[..], &b"%d %d"[..]),
                2 => (&b"0x1f!"[..], &b"%x %c"[..]),
                _ => (&b"9 8 7"[..], &b"%d %d %d"[..]),
            };
            for (i, b) in input.iter().enumerate() {
                c.bus.write8(SRC + i as u32, *b);
            }
            c.bus.write8(SRC + input.len() as u32, 0);
            for (i, b) in fmt.iter().enumerate() {
                c.bus.write8(FMT + i as u32, *b);
            }
            c.bus.write8(FMT + fmt.len() as u32, 0);
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = FMT as u64;
            c.g[A2][0] = (ARGS) as u64;
            c.g[A3][0] = (ARGS + 4) as u64;
            c.g[T0][0] = (ARGS + 8) as u64;
            let _ = &mut r;
        });
    }

    #[test]
    fn std_matches() {
        check(ee::s15::f_0041ff40__generated, std, 60, &|c, seed| {
            let mut r = Rng(0xff40 ^ seed as u64);
            scramble(c, &mut r);
            for i in 0..0x60 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = [0x200, 0x208, 0x200 | 0x40][seed as usize % 3] as u64;
            c.g[A2][0] = seed as u64 & 0xffff;
            c.g[A3][0] = c.g[A0][0];
        });
    }

    #[test]
    fn strtod_matches() {
        check(ee::s15::f_0041a7e8__generated, strtod, 200, &|c, seed| {
            let mut r = Rng(0xa7e8 ^ seed as u64);
            wire_reent(c, &mut r);
            let s: &[u8] = match seed % 10 {
                0 => b"123.45",
                1 => b"-0.5",
                2 => b"  +3.14xyz",
                3 => b"1e10",
                4 => b"abc",
                5 => b"",
                6 => b"0x10",
                7 => b"12.5e-3",
                8 => b".5",
                _ => b"1e999", // overflow: HUGE_VAL + ERANGE.
            };
            place_str(c, SRC, s);
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = if seed % 2 == 0 { 0 } else { SCR as u64 };
        });
    }

    #[test]
    fn strtof_matches() {
        check(ee::s15::f_0041a818__generated, strtof, 200, &|c, seed| {
            let mut r = Rng(0xa818 ^ seed as u64);
            wire_reent(c, &mut r);
            let s: &[u8] = match seed % 10 {
                0 => b"123.45",
                1 => b"-0.5",
                2 => b"  +3.14xyz",
                3 => b"1e10",
                4 => b"abc",
                5 => b"",
                6 => b"0x10",
                7 => b"12.5e-3",
                8 => b".5",
                // NOTE: huge exponents (e.g. `1e99`) drive the shared
                // `_dtoa_r` Bignum path, which needs boot-initialized reent
                // state and spins on a scratch reent; both sides loop
                // identically there, so it is out of differential scope.
                _ => b"99.99",
            };
            place_str(c, SRC, s);
            c.g[A0][0] = SRC as u64;
            c.g[A1][0] = if seed % 2 == 0 { 0 } else { SCR as u64 };
        });
    }

    #[test]
    fn ungetc_matches() {
        check_paths(
            ee::s15::f_00420378__generated,
            ungetc,
            200,
            &[13, 28, 49, 53, 56, 81, 111, 119],
            &|c, seed| {
                let mut r = file_fixture_3(c, seed, 0x0378, 3);
                match seed % 11 {
                    0 => {
                        // `EOF`: nothing pushed back.
                        c.g[A0][0] = 0xffffffffffffffff;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    1 => {
                        // Push back onto a buffered read stream.
                        c.bus.write32(FILE_3 + 0x4, 8);
                        c.g[A0][0] = b'A' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    2 => {
                        // Empty read buffer: the `_ubuf` path.
                        c.bus.write32(FILE_3 + 0x4, 0);
                        c.g[A0][0] = b'B' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    3 => {
                        // Write mode: flush first.
                        c.bus.write16(FILE_3 + 0xc, 0x208);
                        c.bus.write32(FILE_3 + 0x10, SRC);
                        c.bus.write32(FILE_3, SRC + 4);
                        c.g[A0][0] = b'C' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    4 => {
                        // Unfiltered character (>255 masked to a byte).
                        c.bus.write32(FILE_3 + 0x4, 3);
                        c.g[A0][0] = 0x141;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    5 => {
                        // Write mode with the 0x10 bit: the flush path runs.
                        c.bus.write16(FILE_3 + 0xc, 0x218);
                        c.bus.write32(FILE_3 + 0x10, SRC);
                        c.bus.write32(FILE_3, SRC + 4);
                        c.g[A0][0] = b'D' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    6 => {
                        // Read count at the `_ubuf` limit.
                        c.bus.write32(FILE_3 + 0x4, 5);
                        c.bus.write32(FILE_3 + 0x34, 5);
                        c.bus.write32(FILE_3 + 0x30, DST);
                        c.g[A0][0] = b'E' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    7 => {
                        // Read count past it.
                        c.bus.write32(FILE_3 + 0x4, 8);
                        c.bus.write32(FILE_3 + 0x34, 3);
                        c.bus.write32(FILE_3 + 0x30, DST);
                        c.g[A0][0] = b'F' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    8 => {
                        // No buffer base: the null-base path.
                        c.bus.write32(FILE_3 + 0x10, 0);
                        c.bus.write32(FILE_3 + 0x4, 8);
                        c.g[A0][0] = b'G' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    9 => {
                        // Write mode with a FAKE cookie the flush can call:
                        // the flush succeeds, reaching the `& ~0x8` clear
                        // (covers the flag-clear store).
                        use crate::difftest::fakes::{
                            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS,
                            LOG_UNWIND_AT,
                        };
                        c.hooks.miss = fake_call;
                        c.hooks.jump_out = fake_jump_out;
                        c.hooks.syscall = fake_syscall;
                        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                        c.bus.write16(FILE_3 + 0xc, 0x218);
                        c.bus.write32(FILE_3 + 0x10, SRC);
                        c.bus.write32(FILE_3, SRC + 4);
                        c.bus.write32(FILE_3 + 0x1c, 3);
                        c.bus.write32(FILE_3 + 0x24, FAKE);
                        c.bus.write32(LOG_RESULTS, 4);
                        c.g[A0][0] = b'G' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                    _ => {
                        // Advanced position: `_p` past the buffer base.
                        c.bus.write32(FILE_3 + 0x10, SRC);
                        c.bus.write32(FILE_3, SRC + 10);
                        c.bus.write32(FILE_3 + 0x4, 8);
                        c.g[A0][0] = b'H' as u64;
                        c.g[A1][0] = FILE_3 as u64;
                    }
                }
                let _ = &mut r;
            },
        );
    }

    #[test]
    fn vfiprintf_buffered_write_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0xc938 ^ seed as u64);
            wire_reent(c, &mut r);
            c.bus.write32(0x0045_4ce0, 0);
            c.bus.write32(0x0045_4ce4, DST);
            for i in 0..0x400 {
                c.bus.write8(DST + i as u32, 0xcc);
                c.bus.write8(SRC + i as u32, b'e');
            }
            c.g[A0][0] = 3;
            c.g[A1][0] = SRC as u64;
            c.g[A2][0] = 200;
            c.g[A3][0] = 0;
            schedule(c, &mut r, seed, 0x0041_c938)
        };
        check_events(
            ee::s15::f_0041c938__generated,
            vfiprintf_buffered_write,
            60,
            &setup,
        );
    }

    #[test]
    fn vfiprintf_buffered_write_matches() {
        check(
            ee::s15::f_0041c938__generated,
            vfiprintf_buffered_write,
            200,
            &|c, seed| {
                let mut r = Rng(0xc938 ^ seed as u64);
                wire_reent(c, &mut r);
                c.pc = 0x0041_c938;
                c.bus
                    .write32(0x0045_4ce0, [0, 5, 126, 127][seed as usize % 4]);
                c.bus.write32(0x0045_4ce4, DST);
                for i in 0..0x200 {
                    c.bus.write8(DST + i as u32, 0xcc);
                    c.bus.write8(SRC + i as u32, b'w' + (i % 5) as u8);
                }
                c.g[A0][0] = 3;
                c.g[A1][0] = SRC as u64;
                c.g[A2][0] = [0, 1, 10, 64, 130][seed as usize % 5] as u64;
                c.g[A3][0] = [0, 1, 2][seed as usize % 3] as u64;
            },
        );
    }

    #[test]
    fn vfiprintf_matches() {
        check(
            ee::s15::f_0041ca40__generated,
            vfiprintf,
            200,
            &|c, seed| {
                let mut r = file_fixture_2(c, seed, 0xca40, 3);
                let fmt: &[u8] = match seed % 6 {
                    0 => b"hi",
                    1 => b"%d",
                    2 => b"%s|%x",
                    3 => b"%c%c%c",
                    4 => b"%u %o",
                    _ => b"a%db",
                };
                place_str(c, FMT_2, fmt);
                place_str(c, SRC, b"hi");
                c.bus.write32(ARGS_2, 0x1234);
                c.bus.write32(ARGS_2 + 4, SRC);
                c.bus.write32(ARGS_2 + 8, 0x41);
                c.g[A0][0] = FILE_4 as u64;
                c.g[A1][0] = FMT_2 as u64;
                c.g[A2][0] = ARGS_2 as u64;
                let _ = &mut r;
            },
        );
    }

    #[test]
    fn vsnprintf_matches() {
        check(
            ee::s15::f_00418720__generated,
            vsnprintf,
            120,
            &|c, seed| {
                let _ = printf_case(c, seed, 0x8720);
                c.g[A0][0] = OUT_2 as u64;
                // Small bound for some seeds (bounded store), huge for others.
                c.g[A1][0] = (match seed % 3 {
                    0 => 0u32,
                    1 => 8u32,
                    _ => 0x7fff_ffffu32,
                }) as u64;
                c.g[A2][0] = FMT as u64;
                c.g[A3][0] = ARGS as u64;
            },
        );
    }

    #[test]
    fn vsprintf_matches() {
        check(ee::s15::f_004186c8__generated, vsprintf, 120, &|c, seed| {
            let _ = printf_case(c, seed, 0x86c8);
            c.g[A0][0] = OUT_2 as u64;
            c.g[A1][0] = FMT as u64;
            c.g[A2][0] = ARGS as u64;
        });
    }

    #[test]
    fn i2b_matches() {
        check(ee::s15::f_00420978__generated, i2b, 120, &|c, seed| {
            let mut r = Rng(0x0978 ^ seed as u64);
            heap_init(c, &mut r);
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = [0, 1, 0x12345, 0x7fffffff, 2, 9][seed as usize % 6] as u64;
        });
    }

    #[test]
    fn sccl_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x85d0 ^ seed as u64);
            scramble(c, &mut r);
            // A long class so the member loop passes event checks.
            for i in 0..64 {
                c.bus.write8(FMT + i as u32, b'a' + (i % 26) as u8);
            }
            c.bus.write8(FMT + 64, b']');
            c.g[A0][0] = OUT_2 as u64;
            c.g[A1][0] = FMT as u64;
            schedule(c, &mut r, seed, 0x0041_85d0)
        };
        check_events(ee::s15::f_004185d0__generated, sccl, 60, &setup);
    }

    #[test]
    fn sccl_matches() {
        check(ee::s15::f_004185d0__generated, sccl, 200, &|c, seed| {
            let mut r = Rng(0x85d0 ^ seed as u64);
            scramble(c, &mut r);
            let fmt: &[u8] = match seed % 11 {
                0 => b"abc]",
                1 => b"^a-z]",
                2 => b"a-z]",
                3 => b"a-]",
                4 => b"-az]",
                5 => b"a-c-e]",
                6 => b"]",
                7 => b"z-a]",
                8 => b"x.]",
                9 => b"a-a]",
                _ => b"a!]",
            };
            for (i, b) in fmt.iter().enumerate() {
                c.bus.write8(FMT + i as u32, *b);
            }
            c.g[A0][0] = OUT_2 as u64;
            c.g[A1][0] = FMT as u64;
            let _ = &mut r;
        });
    }

    #[test]
    fn sfmoreglue_matches() {
        check(
            ee::s15::f_0041ff98__generated,
            sfmoreglue,
            120,
            &|c, seed| {
                let mut r = Rng(0xff98 ^ seed as u64);
                heap_init(c, &mut r);
                c.g[A0][0] = REENT_3 as u64;
                c.g[A1][0] = [1, 2, 4, 8][seed as usize % 4] as u64;
            },
        );
    }

    #[test]
    fn sfp_events() {
        // Every slot busy: the glue walk extends past the `0x420038` /
        // `0x420048` edges with a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x0010 ^ seed as u64);
            heap_init(c, &mut r);
            c.bus.write32(REENT_3 + 0x38, 1);
            c.bus.write32(REENT_3 + 0x1d8, GLUE_2);
            c.bus.write32(GLUE_2, 0);
            c.bus.write32(GLUE_2 + 0x4, 1);
            c.bus.write32(GLUE_2 + 0x8, FILE_4);
            c.bus.write16(FILE_4 + 0xc, 1); // busy
            c.bus.write32(FILE_4 + 0x54, REENT_3);
            c.g[A0][0] = REENT_3 as u64;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0042_0010)
        };
        check_events(ee::s15::f_00420010__generated, sfp, 60, &setup);
    }

    #[test]
    fn sfp_matches() {
        check(ee::s15::f_00420010__generated, sfp, 200, &|c, seed| {
            let mut r = Rng(0x0010 ^ seed as u64);
            heap_init(c, &mut r);
            match seed % 3 {
                0 => {
                    // Never initialised: `__sinit` runs first.
                    c.bus.write32(REENT_3 + 0x38, 0);
                }
                1 => {
                    // One free slot in this block.
                    c.bus.write32(REENT_3 + 0x38, 1);
                    c.bus.write32(REENT_3 + 0x1d8, GLUE_2);
                    c.bus.write32(GLUE_2, 0);
                    c.bus.write32(GLUE_2 + 0x4, 2);
                    c.bus.write32(GLUE_2 + 0x8, FILE_4);
                    c.bus.write16(FILE_4 + 0xc, 1); // busy
                    c.bus.write16(FILE_4 + 0x58 + 0xc, 0); // free
                    c.bus.write32(FILE_4 + 0x54, REENT_3);
                    c.bus.write32(FILE_4 + 0x58 + 0x54, 0);
                }
                _ => {
                    // Every slot busy: extend the glue.
                    c.bus.write32(REENT_3 + 0x38, 1);
                    c.bus.write32(REENT_3 + 0x1d8, GLUE_2);
                    c.bus.write32(GLUE_2, 0);
                    c.bus.write32(GLUE_2 + 0x4, 1);
                    c.bus.write32(GLUE_2 + 0x8, FILE_4);
                    c.bus.write16(FILE_4 + 0xc, 1); // busy
                    c.bus.write32(FILE_4 + 0x54, REENT_3);
                }
            }
            c.g[A0][0] = REENT_3 as u64;
            let _ = &mut r;
        });
    }

    #[test]
    fn sinit_matches() {
        check(ee::s15::f_004200f0__generated, sinit, 60, &|c, seed| {
            let mut r = Rng(0x00f0 ^ seed as u64);
            wire_reent(c, &mut r);
            c.bus.write32(REENT_3 + 0x38, 0);
            c.g[A0][0] = REENT_3 as u64;
            let _ = seed;
        });
    }

    #[test]
    fn smakebuf_matches() {
        check(ee::s15::f_004174b0__generated, smakebuf, 200, &|c, seed| {
            let mut r = file_fixture(c, seed, 0x74b0, 3);
            match seed % 5 {
                0 => c.bus.write16(FILE_2 + 0xc, 0x22), // unbuffered
                1 => {
                    // No `fstat` info: character device + tty buffer word.
                    c.bus.write16(FILE_2 + 0xe, 0xffff);
                }
                2 => {
                    // `fstat` path: regular file shape via the stack stat.
                    c.bus.write16(FILE_2 + 0xe, 3);
                }
                3 => {
                    // fd 0 is a real descriptor: `fstat` still runs.
                    c.bus.write16(FILE_2 + 0xe, 0);
                }
                _ => {
                    c.bus.write16(FILE_2 + 0xe, 3);
                    c.bus.write16(FILE_2 + 0xc, 0x208);
                }
            }
            c.g[A0][0] = FILE_2 as u64;
            let _ = &mut r;
        });
    }

    #[test]
    fn smakebuf_fstat_success_matches() {
        // The gated `_fstat_r` reports a regular file: the tty cookie
        // takes the non-tty device tail, any other cookie the shared
        // flush tail.
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = file_fixture(c, seed, 0x74b0, 3);
            libc_arm_fakes(c, 3, 0x8000, 0);
            if seed / 2 % 3 == 2 {
                // A failing `fstat` (-1) takes the only arm that runs
                // the block tail; the game's `_fstat` never fails.
                c.bus.write32(FAKE_GATE + FAKE_RESULT_OFF, 0xffff_ffff);
            }
            c.bus.write16(FILE_2 + 0xe, 3);
            c.bus.write32(
                FILE_2 + 0x28,
                if seed % 2 == 0 {
                    0x0041_7a30
                } else {
                    0x0014_06c0
                },
            );
            c.g[A0][0] = FILE_2 as u64;
            let _ = &mut r;
        };
        check_paths(
            ee::s15::f_004174b0__generated,
            smakebuf,
            60,
            &[42, 45, 34],
            &setup,
        );
    }

    #[test]
    fn srefill_matches() {
        check(ee::s15::f_00417648__generated, srefill, 120, &|c, seed| {
            let mut r = file_fixture(c, seed, 0x7648, 3);
            c.pc = 0x0041_7648;
            match seed % 8 {
                0 => c.bus.write16(FILE_2 + 0xc, 0x20), // unbuffered-ish: EOF
                1 => {
                    // `__SRD` with a short read pending.
                    c.bus.write16(FILE_2 + 0xc, 0x14);
                    c.bus.write32(FILE_2 + 0x30, SRC);
                }
                2 => {
                    // `__SWR` + `__SRD`: flush path.
                    c.bus.write16(FILE_2 + 0xc, 0x218);
                }
                3 => {
                    // Plain read with a cookie that reports EOF.
                    c.bus.write16(FILE_2 + 0xc, 0x10);
                    c.bus.write32(FILE_2 + 0x28, 0x0014_06c0);
                }
                4 => {
                    // `__SWR` without `__SRD`: EOF, no flush
                    // (covers the no-bit-4 case).
                    c.bus.write16(FILE_2 + 0xc, 0x8);
                }
                5 => {
                    c.bus.write16(FILE_2 + 0xc, 0x10);
                    c.bus.write32(FILE_2 + 0x28, 0x0014_06c0);
                    c.bus.write32(FILE_2 + 0x10, OUT_2);
                }
                6 => {
                    // Unget buffer restored and present: the refill
                    // returns 0 straight from `0x41770c`.
                    c.bus.write16(FILE_2 + 0xc, 0x14);
                    c.bus.write32(FILE_2 + 0x30, SRC);
                    c.bus.write32(FILE_2 + 0x3c, SRC + 4);
                }
                _ => {
                    // No buffer base: the refill runs `__smakebuf`.
                    c.bus.write16(FILE_2 + 0xc, 0x10);
                    c.bus.write32(FILE_2 + 0x28, 0x0014_06c0);
                    c.bus.write32(FILE_2 + 0x10, 0);
                }
            }
            c.g[A0][0] = FILE_2 as u64;
            let _ = &mut r;
        });
    }

    #[test]
    fn srefill_success_matches() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        // The read-cookie half of `__srefill`: the fixture stream reports
        // `__SRD`, and the cookie at `FILE_2 + 0x20` decides the outcome.
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = file_fixture(c, seed, 0x7648, 3);
            c.pc = 0x0041_7648;
            c.bus.write16(FILE_2 + 0xc, 0x10);
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x10, OUT_2);
            c.g[A0][0] = FILE_2 as u64;
            match seed % 4 {
                // A fake cookie reporting a full/short transfer: success (0).
                0 | 1 => {
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    // Fresh RAM leaves `LOG_UNWIND_AT` at 0, which would
                    // unwind the first fake call; never unwind here.
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x20, FAKE);
                    c.bus
                        .write32(LOG_RESULTS, if seed % 4 == 0 { 0x100 } else { 2 });
                }
                // The real `_close_r` as the cookie: the close fails.
                2 => {
                    c.bus.write32(FILE_2 + 0x1c, REENT_3);
                    c.bus.write32(FILE_2 + 0x20, 0x0041_fb98);
                }
                // Flags needing the `_fwalk` settle, then a cookie at EOF.
                _ => {
                    c.bus.write16(FILE_2 + 0xc, 0x11);
                    c.bus.write32(FILE_2 + 0x20, 0x0014_06c0);
                }
            }
            let _ = &mut r;
        };
        check(ee::s15::f_00417648__generated, srefill, 120, &setup);
        // The success path returns 0.
        let mut a = crate::difftest::fresh();
        let mut b = crate::difftest::fresh();
        setup(&mut a, 0);
        setup(&mut b, 0);
        ee::s15::f_00417648__generated(&mut a);
        srefill(&mut b);
        assert_eq!(a.g[V0][0], 0);
        assert_eq!(b.g[V0][0], 0);
    }

    #[test]
    fn srefill_events() {
        // The EOF exit checks for an event at the `0x417794` edge, so a
        // cookie at EOF plus a due VBlank exercises it.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = file_fixture(c, seed, 0x7648, 3);
            c.pc = 0x0041_7648;
            c.bus.write16(FILE_2 + 0xc, 0x10);
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x10, OUT_2);
            c.bus.write32(FILE_2 + 0x20, 0x0014_06c0);
            c.g[A0][0] = FILE_2 as u64;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0041_7648)
        };
        check_events(ee::s15::f_00417648__generated, srefill, 60, &setup);
    }

    /// A closed `FILE_2` (flags 0) with a 0x400-byte output buffer and the
    /// given `_file` descriptor; reent wired, glue with one slot.
    pub(crate) fn file_fixture(c: &mut Cpu, seed: u32, salt: u64, fd: u16) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        scramble(c, &mut r);
        for j in 0..0x400 {
            c.bus.write8(OUT_2 + j as u32, 0xcc);
        }
        c.bus.write32(REENT_3 + 0x38, 1); // skip `__sinit`
        c.bus.write32(GLUE + 0x4, 1);
        c.bus.write32(GLUE + 0x8, FILE_2);
        c.bus.write32(GLUE, 0);
        c.bus.write32(REENT_3 + 0x1d8, GLUE);
        c.bus.write32(FILE_2, OUT_2); // _p
        c.bus.write32(FILE_2 + 0x4, 0); // _r
        c.bus.write32(FILE_2 + 0x8, 0x400); // _w
        c.bus.write16(FILE_2 + 0xc, 0x200); // __SWR
        c.bus.write16(FILE_2 + 0xe, fd); // _file
        c.bus.write32(FILE_2 + 0x10, OUT_2); // _bf
        c.bus.write32(FILE_2 + 0x14, 0x100);
        c.bus.write32(FILE_2 + 0x54, REENT_3); // _data
        r
    }

    /// A closed `FILE_2` (write mode) with a 0x400-byte output buffer and
    /// the given `_file` descriptor; reent wired, glue with one slot.
    pub(crate) fn file_fixture_2(c: &mut Cpu, seed: u32, salt: u64, fd: u16) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        wire_reent(c, &mut r);
        for j in 0..0x400 {
            c.bus.write8(OUT_3 + j as u32, 0xcc);
        }
        c.bus.write32(REENT_3 + 0x38, 1); // skip `__sinit`
        c.bus.write32(GLUE_2 + 0x4, 1);
        c.bus.write32(GLUE_2 + 0x8, FILE_4);
        c.bus.write32(GLUE_2, 0);
        c.bus.write32(REENT_3 + 0x1d8, GLUE_2);
        c.bus.write32(FILE_4, OUT_3); // _p
        c.bus.write32(FILE_4 + 0x4, 0); // _r
        c.bus.write32(FILE_4 + 0x8, 0x400); // _w
        c.bus.write16(FILE_4 + 0xc, 0x200); // __SWR
        c.bus.write16(FILE_4 + 0xe, fd); // _file
        c.bus.write32(FILE_4 + 0x10, OUT_3); // _bf base
        c.bus.write32(FILE_4 + 0x14, 0x100);
        c.bus.write32(FILE_4 + 0x1c, 0); // cookie
        c.bus.write32(FILE_4 + 0x24, 0x0014_06c0); // write fn
        c.bus.write32(FILE_4 + 0x28, 0x0014_06c0); // read fn
        c.bus.write32(FILE_4 + 0x54, REENT_3); // _data
        r
    }

    /// A closed `FILE_2` (read mode) with scratch read/write areas.
    pub(crate) fn file_fixture_3(c: &mut Cpu, seed: u32, salt: u64, fd: u16) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        wire_reent(c, &mut r);
        for j in 0..0x400 {
            c.bus.write8(DST + j as u32, 0xcc);
            c.bus.write8(SRC + j as u32, b'r' + (j % 7) as u8);
        }
        c.bus.write32(REENT_3 + 0x38, 1); // skip `__sinit`
        c.bus.write32(FILE_3 + 0x0, SRC); // _p
        c.bus.write32(FILE_3 + 0x4, 0); // _r
        c.bus.write32(FILE_3 + 0x8, 0x400); // _w
        c.bus.write16(FILE_3 + 0xc, 0x10); // __SRD
        c.bus.write16(FILE_3 + 0xe, fd); // _file
        c.bus.write32(FILE_3 + 0x10, SRC); // _bf base
        c.bus.write32(FILE_3 + 0x14, 0x100);
        c.bus.write32(FILE_3 + 0x1c, 0); // cookie
        c.bus.write32(FILE_3 + 0x24, 0x0014_06c0); // write fn
        c.bus.write32(FILE_3 + 0x28, 0x0014_06c0); // read fn
        c.bus.write32(FILE_3 + 0x30, 0); // _ubuf base
        c.bus.write32(FILE_3 + 0x34, 0);
        c.bus.write32(FILE_3 + 0x38, 0);
        c.bus.write32(FILE_3 + 0x3c, 0);
        c.bus.write32(FILE_3 + 0x54, REENT_3); // _data
        r
    }

    /// Boot-equivalent heap for the malloc family: the `_sbrk` start
    /// pointer plus the kernel `EndOfHeap` ceiling on a main thread.
    /// Without it every allocation returns NULL (and the test would pass
    /// vacuously). Call before setting up `A0`/regs.
    pub(crate) fn heap_init(c: &mut Cpu, r: &mut Rng) {
        wire_reent(c, r);
        c.bus.write32(0x0045_516c, 0x0090_0000);
        ssx3_ps2::kernel::start_main_thread(c, 0x0041_88c0, 0, 0);
        ssx3_ps2::platform::machine_of(&mut c.bus.plat).kernel.heap = 0x00a0_0000;
    }

    /// `schedule` replaces thread 1 (resetting its `EndOfHeap` ceiling to
    /// zero), so dtoa/malloc events setups must restore the ceiling after
    /// scheduling or every allocation fails and `_dtoa_r` spins.
    pub(crate) fn heap_schedule(c: &mut Cpu, r: &mut Rng, seed: u32, entry: u32) -> Events {
        let mode = schedule(c, r, seed, entry);
        ssx3_ps2::platform::machine_of(&mut c.bus.plat).kernel.heap = 0x00a0_0000;
        mode
    }

    /// Loads the game image and wires the global reent to scratch.
    pub(crate) fn wire_reent(c: &mut Cpu, r: &mut Rng) {
        elf_image(c);
        scramble(c, r);
        for i in 0..16 {
            c.bus.write32(REENT_3 + i * 4, 0);
        }
        c.bus.write32(0x0045_4944, REENT_3);
    }

    /// Shared `printf`-family fixture: format at `FMT`, `%s` source at
    /// `SRC`, output `FILE_2`, the three conversion slots in `ARGS`.
    /// Returns the slots (for register varargs) and the rng.
    pub(crate) fn printf_case(c: &mut Cpu, seed: u32, salt: u64) -> ([u32; 3], Rng) {
        let r = file_fixture(c, seed, salt, 1);
        let (fmt, slots): (&[u8], [u32; 3]) = match seed % 6 {
            0 => (&b"a%db"[..], [1, 0, 0]),
            1 => (&b"%s|%x|%c"[..], [SRC, 0x1234, 0x41]),
            2 => (&b"%u %o %i"[..], [0xffff_ffff, 0o17, (-7i32) as u32]),
            3 => (&b"%%n%%"[..], [0, 0, 0]),
            4 => (&b"%ld %hd"[..], [0x1234_5678, 0x9abc_def0, 0]),
            _ => (&b"%p %d"[..], [0x40, 7, 0]),
        };
        for (i, b) in fmt.iter().enumerate() {
            c.bus.write8(FMT + i as u32, *b);
        }
        c.bus.write8(FMT + fmt.len() as u32, 0);
        // `%s` source.
        c.bus.write8(SRC, b'h');
        c.bus.write8(SRC + 1, b'i');
        c.bus.write8(SRC + 2, 0);
        c.g[A1][0] = slots[0] as u64;
        c.g[A2][0] = slots[1] as u64;
        c.g[A3][0] = slots[2] as u64;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        c.g[T2][0] = 0;
        c.g[T3][0] = 0;
        for (i, v) in slots.iter().enumerate() {
            c.bus.write32(ARGS + (i * 4) as u32, *v);
        }
        (slots, r)
    }

    /// Writes `bytes` + NUL at `at` (no fill).
    pub(crate) fn place_str(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    /// A double's bits, biased toward short decimals and edge magnitudes.
    /// Random cases are masked to finite values: NaN/Inf drive the shared
    /// `_dtoa_r` Bignum path, which needs boot-initialized reent state and
    /// spins on a scratch reent (both sides loop identically, so those are
    /// out of differential scope).
    pub(crate) fn dbl(seed: u32, r: &mut Rng) -> u64 {
        let fixed: [f64; 10] = [
            0.0,
            1.5,
            -1.5,
            123.456,
            -123.456,
            std::f64::consts::PI,
            10.0,
            0.1,
            1e10,
            -2.5e-3,
        ];
        if seed % 4 == 3 {
            // Random sign + mantissa, exponent forced normal ±(1.x).
            ((((r.next_u32() as u64) << 32) | r.next_u32() as u64) & 0x800f_ffff_ffff_ffff)
                | 0x3ff0_0000_0000_0000
        } else {
            fixed[seed as usize % fixed.len()].to_bits()
        }
    }

    /// A finite test double as bits (no NaN/Inf: those spin `_dtoa_r`).
    pub(crate) fn dbl_2(seed: u32, r: &mut Rng) -> u64 {
        const FIXED: [f64; 8] = [0.0, 1.5, -2.25, 123.456, -0.5, 3.14, 100.0, 0.001];
        if seed % 4 == 3 {
            // Random finite magnitude, `ndigits`-friendly.
            let neg = r.next_u32() & 1 == 0;
            let v = (r.next_u32() % 100000) as f64 / 1000.0 + 0.001;
            (if neg { -v } else { v }).to_bits()
        } else {
            FIXED[seed as usize % FIXED.len()].to_bits()
        }
    }

    /// A float's bits, biased toward short decimals. Random cases are
    /// masked to normal ±(1.x-2.x) values (see `dbl`).
    pub(crate) fn flt(seed: u32, r: &mut Rng) -> u32 {
        let fixed: [f32; 8] = [0.0, 1.5, -2.25, 123.456, -0.5, 3.14, 100.0, 0.001];
        if seed % 4 == 3 {
            (r.next_u32() & 0x807f_ffff) | 0x3f80_0000
        } else {
            fixed[seed as usize % fixed.len()].to_bits()
        }
    }

    /// `struct _reent` handed to the stdio functions.
    pub(crate) const REENT_3: u32 = DATA + 0x800;

    /// One glue link: count + one `FILE`.
    pub(crate) const GLUE: u32 = DATA + 0x900;

    /// Glue chain head for `FILE` tests.
    pub(crate) const GLUE_2: u32 = DATA + 0x1400;

    /// Scratch `dst` / `src` buffers for the string tests.
    pub(crate) const DST: u32 = DATA;

    pub(crate) const SRC: u32 = DATA + 0x400;

    /// Scratch for `decpt`/`sign`/`endptr` outputs.
    pub(crate) const SCR: u32 = DATA + 0x1000;

    /// The scratch `FILE`.
    pub(crate) const FILE_4: u32 = DATA + 0x1500;

    /// Output buffer for the `printf` family.
    pub(crate) const OUT_3: u32 = DATA + 0x1800;

    /// The scratch `FILE`.
    pub(crate) const FILE_3: u32 = DATA + 0x1800;

    /// Format strings for the `printf` family.
    pub(crate) const FMT_2: u32 = DATA + 0x1200;

    /// `va_list` slots for the `v*` wrappers.
    pub(crate) const ARGS_2: u32 = DATA + 0x1c00;
    use crate::difftest::check_paths_lohi;
    use crate::difftest::events::driven;
    use crate::difftest::events::UNWIND;
    use crate::difftest::fakes;
    use crate::difftest::fresh;

    use crate::difftest::run_generated;
    use crate::difftest::CYCLE_BUDGET;
    use crate::game::misc::tests::event_at;
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use VfprintfRArg::Count;
    use VfprintfRArg::Double;
    use VfprintfRArg::Int;
    use VfprintfRArg::Null;
    use VfprintfRArg::Str;

    /// The generated body.
    pub(crate) const DTOA_R_GENERATED: GuestFn = ee::s15::f_00422780__generated;

    /// Every loop head (resume point) of the original.
    pub(crate) const DTOA_R_HEADS: [u32; 12] = [
        DTOA_R_HEAD_RESULT_K,
        DTOA_R_HEAD_QUICK_DIVISOR,
        DTOA_R_HEAD_QUICK_SCALE,
        DTOA_R_HEAD_QUICK_SHORTEST,
        DTOA_R_HEAD_QUICK_FIXED,
        DTOA_R_HEAD_QUICK_TRIM,
        DTOA_R_HEAD_SMALL_INT,
        DTOA_R_HEAD_BUMP_UP,
        DTOA_R_HEAD_SHORTEST,
        DTOA_R_HEAD_FIXED,
        DTOA_R_HEAD_ROUND_OFF,
        DTOA_R_HEAD_TRIM_ZEROS,
    ];

    /// `struct _reent` fields the mprec helpers use: `_p5s`, `_freelist`.
    pub(crate) const DTOA_R_TEST_REENT_P5S: u32 = 0x48;

    pub(crate) const DTOA_R_TEST_REENT_FREELIST: u32 = 0x4c;

    /// Outputs (`*decpt`, `*sign`, `*rve`), pre-filled.
    pub(crate) const DTOA_R_TEST_DECPT: u32 = DATA + 0x1004;

    pub(crate) const DTOA_R_TEST_SIGN: u32 = DATA + 0x1008;

    pub(crate) const DTOA_R_TEST_RVE: u32 = DATA + 0x100c;

    pub(crate) const DTOA_R_TEST_FILL: u32 = 0x5a5a_5a5a;

    /// `_freelist[16]` and the Bigints on it: `DEPTH` per size class
    /// `k < KS` (`Balloc` pops them; larger ones come from the real heap).
    pub(crate) const DTOA_R_TEST_FREELIST: u32 = DATA + 0x3004;

    pub(crate) const DTOA_R_TEST_POOL: u32 = DATA + 0x4004;

    pub(crate) const DTOA_R_TEST_POOL_KS: u32 = 8;

    pub(crate) const DTOA_R_TEST_POOL_DEPTH: u32 = 12;

    pub(crate) const DTOA_R_TEST_WORD_FILL: u32 = 0xa5a5_a5a5;

    /// Gate word for `dtoa_r_fake_cmpdf2` in the machine's RAM.
    pub(crate) const DTOA_R_TEST_CMP_GATE: u32 = DATA + 0x2004;

    pub(crate) const DTOA_R_TEST_CMP_MAGIC: u32 = 0xd70a_c3f2;

    pub(crate) static DTOA_R_PREV_CMPDF2: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    /// `__cmpdf2` comparing denormals as IEEE doubles do, for fixtures that
    /// set the gate word. This build's soft-float reads a zero exponent field
    /// as zero, so `_dtoa_r` takes every denormal for `!d` and its denormal
    /// arm (`floatdidf`, `denorm = 1`, `i = be + 1075`) is dead in the game;
    /// with the fake the arm runs on the real `d2b` and Bignum helpers.
    pub(crate) fn dtoa_r_fake_cmpdf2(c: &mut Cpu) {
        if c.bus.read32(DTOA_R_TEST_CMP_GATE) != DTOA_R_TEST_CMP_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                &DTOA_R_PREV_CMPDF2,
                ee::s15::f_00412500__generated,
            );
        }
        let (a, b) = (f64::from_bits(c.g[A0][0]), f64::from_bits(c.g[A1][0]));
        let order: i32 = if a < b {
            -1
        } else if a == b {
            0
        } else {
            1
        };
        c.cycles += 10;
        c.g[V0][0] = sx(order as u32);
        c.pc = c.g[RA][0] as u32;
    }

    /// A denormal double (zero exponent field, non-zero fraction).
    pub(crate) fn dtoa_r_test_is_denormal(bits: u64) -> bool {
        bits & 0x7ff0_0000_0000_0000 == 0 && bits & DTOA_R_MANTISSA != 0
    }

    /// A previous result for `_result` (freed first), and its size class.
    pub(crate) const DTOA_R_TEST_OLD: u32 = DATA + 0x3804;

    pub(crate) const DTOA_R_TEST_OLD_K: u32 = 3;

    /// The machine's poll interval after a delivered event (`service_events`).
    pub(crate) const DTOA_R_TEST_POLL: u64 = 20_000;

    /// (value, mode, ndigits) for `dtoa_r_matches`, by the arms they reach.
    pub(crate) const DTOA_R_CASES: [(f64, u64, u64); 93] = [
        // Infinity, NaN, zero.
        (f64::INFINITY, 0, 0),
        (f64::NAN, 3, 2),
        (0.0, 0, 0),
        (0.0, 3, 5),
        // Shortest digits (modes 0, 1): the Bignum loop with mlo/mhi.
        (0.1, 0, 0),
        (0.12, 0, 0),
        (123.456, 0, 0),
        (0.3333333333333333, 0, 0),
        (0.6666666666666666, 1, 0),
        (3.141592653589793, 0, 0),
        (2.718281828459045, 1, 0),
        (1e22, 0, 0),
        (1e23, 0, 0),
        (0.3, 0, 0),
        (0.5, 2, 100),
        (1.7976931348623157e308, 2, 30),
        (7.0e-10, 0, 0),
        (6.02214076e23, 0, 0),
        (1.602176634e-19, 1, 0),
        (33.3, 0, 0),
        (0.007, 0, 0),
        (1e-5, 0, 0),
        (5e-5, 1, 0),
        (98765.4321, 1, 0),
        (1.5e300, 0, 0),
        (1.2345678901234567e-300, 0, 0),
        (123456789012345680.0, 0, 0),
        // Denormals (x in one word, x over a word; the denormal-aware
        // `__cmpdf2` fake lets them past the zero test) and the extremes.
        (5e-324, 0, 0),
        (1e-323, 0, 0),
        (2.2250738585072009e-308, 0, 0),
        (4.35e-310, 1, 0),
        (1.7976931348623157e308, 0, 0),
        // Powers of two (spec_case); integers above Int_max.
        (0.5, 0, 0),
        (2.2250738585072014e-308, 1, 0),
        (1.152921504606847e18, 0, 0),
        (9007199254740992.0, 0, 0),
        (9.5, 0, 0),
        // Modes outside 0..9, and a mode with junk in the high word.
        (123.456, u64::MAX, 0),
        (123.456, 10, 3),
        (0.1, 0x7fff_ffff, 0),
        (123.456, 0xffff_ffff_0000_0003, 2),
        // The quick path: ilim digits, Steele & White, scaling, failures.
        (123.456, 2, 5),
        (123.456, 3, 2),
        (123.456, 4, 5),
        (123.456, 5, 3),
        (1.996, 2, 3),
        (9.9996, 2, 4),
        (1.5, 2, 4),
        (1.2345, 4, 5),
        (0.999999, 4, 3),
        (2.5, 2, 1),
        (3.5, 2, 1),
        (0.25, 4, 1),
        (1e300, 2, 5),
        (1e35, 2, 3),
        (1e-35, 2, 3),
        (1.234e-5, 2, 4),
        (0.09999999999999999, 3, 1),
        (0.09999999999999999, 2, 3),
        (0.6, 3, 0),
        (0.4, 3, 0),
        (0.5, 3, 0),
        (0.5000000000000001, 3, 0),
        (0.001, 3, 0),
        // Small integers.
        (1.0, 0, 0),
        (123.0, 7, (-3i64) as u64),
        (623.0, 7, (-3i64) as u64),
        (123.0, 7, (-4i64) as u64),
        (123.0, 7, (-1i64) as u64),
        (135.0, 6, 2),
        (999.0, 6, 2),
        // Bignum digits for modes 2..5.
        (0.1996, 6, 3),
        (0.5, 6, 4),
        (1.234e-10, 8, 5),
        (123.456, 9, (-5i64) as u64),
        // Boundaries no earlier row hits: the result_k loop at i == 24
        // and i == 20 + j, the quick path at ilim == 15.
        (0.1, 2, 24),
        (0.1, 2, 15),
        (0.1, 2, 28),
        // The quick path with k estimated as -1, d < 1 and ilim == 0.
        (0.09999999999999999, 3, 0),
        // The shortest/fast-fail ties: r == eps, 1 - r == eps, r == 0.5 + eps.
        (1.4999999999999978, 4, 1),
        (1.5000000000000022, 4, 1),
        (1.5000000000000022, 2, 1),
        // The small-int tie with an even last digit.
        (125.0, 6, 2),
        // The fives step with m5 == 0 (b5 == ilim - 1, no runaway).
        (0.0123, 8, 3),
        (123.456, 9, (-3i64) as u64),
        // The normalise shift with i == 4, b2 == 0, s2 == 0, m2 == 0.
        (0.003, 0, 0),
        (1e53, 6, 3),
        (16.000000059604645, 6, 3),
        // The shortest loop with j == 0, and the low arm with j1 == 0.
        (18014398509481992.0, 0, 0),
        (18014398509481992.0, 1, 0),
        (9007199254740994.0, 0, 0),
        // The `lshift` tie-break (even, then odd).
        (1125899906842624.25, 0, 0),
        (1125899906842624.75, 0, 0),
    ];

    /// The pool of free Bigints: size classes `k < KS`, `DEPTH` each, their
    /// words filled so a missing store or terminator shows.
    pub(crate) fn dtoa_r_test_pool(c: &mut Cpu) {
        let mut at = DTOA_R_TEST_POOL;
        for k in 0..DTOA_R_TEST_POOL_KS {
            let maxwds = 1u32 << k;
            let mut head = 0;
            for _ in 0..DTOA_R_TEST_POOL_DEPTH {
                c.bus.write32(at, head);
                c.bus.write32(at + DTOA_R_BIGINT_K, k);
                c.bus.write32(at + DTOA_R_BIGINT_MAXWDS, maxwds);
                c.bus.write32(at + DTOA_R_BIGINT_SIGN, DTOA_R_TEST_FILL);
                c.bus.write32(at + DTOA_R_BIGINT_WDS, DTOA_R_TEST_FILL);
                for w in 0..maxwds {
                    c.bus
                        .write32(at + DTOA_R_BIGINT_X + 4 * w, DTOA_R_TEST_WORD_FILL);
                }
                head = at;
                at += DTOA_R_BIGINT_X + 4 * maxwds;
            }
            c.bus.write32(DTOA_R_TEST_FREELIST + 4 * k, head);
        }
    }

    /// One `_dtoa_r(REENT_3, value, mode, ndigits, decpt, sign, rve)` call on
    /// a real heap with a primed Bigint free list; `old` puts a previous
    /// result in `_result`, `rve` passes the end pointer. The frame's
    /// unwritten slots (`spec_case` for modes 2..5) hold non-zero junk.
    pub(crate) fn dtoa_r_setup(
        c: &mut Cpu,
        salt: u32,
        value: u64,
        mode: u64,
        ndigits: u64,
        negative: bool,
        old: bool,
        rve: bool,
    ) -> Rng {
        let mut r = Rng(0x0042_2780 ^ (salt as u64) << 20);
        heap_init(c, &mut r);
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00412500),
            dtoa_r_fake_cmpdf2,
            &DTOA_R_PREV_CMPDF2,
        );
        if dtoa_r_test_is_denormal(value) {
            c.bus.write32(DTOA_R_TEST_CMP_GATE, DTOA_R_TEST_CMP_MAGIC);
        }
        c.pc = DTOA_R_ENTRY;
        c.g[RA][0] = crate::difftest::RA as u64;
        dtoa_r_test_pool(c);
        c.bus.write32(
            REENT_3 + DTOA_R_REENT_RESULT,
            if old { DTOA_R_TEST_OLD } else { 0 },
        );
        c.bus
            .write32(REENT_3 + DTOA_R_REENT_RESULT_K, DTOA_R_TEST_OLD_K);
        c.bus.write32(REENT_3 + DTOA_R_TEST_REENT_P5S, 0);
        c.bus
            .write32(REENT_3 + DTOA_R_TEST_REENT_FREELIST, DTOA_R_TEST_FREELIST);
        for w in 0..8 {
            c.bus.write32(DTOA_R_TEST_OLD + 4 * w, DTOA_R_TEST_FILL);
        }
        for out in [DTOA_R_TEST_DECPT, DTOA_R_TEST_SIGN, DTOA_R_TEST_RVE] {
            c.bus.write32(out, DTOA_R_TEST_FILL);
        }
        let sp = c.g[SP][0] as u32;
        for w in 0..DTOA_R_FRAME / 4 {
            c.bus
                .write32(sp - DTOA_R_FRAME + 4 * w, DTOA_R_TEST_FILL ^ w);
        }
        c.g[A0][0] = REENT_3 as u64;
        c.g[A1][0] = value | (negative as u64) << 63;
        c.g[A2][0] = mode;
        c.g[A3][0] = ndigits;
        c.g[T0][0] = DTOA_R_TEST_DECPT as u64;
        c.g[T1][0] = DTOA_R_TEST_SIGN as u64;
        c.g[T2][0] = if rve { DTOA_R_TEST_RVE as u64 } else { 0 };
        r
    }

    /// The main fixture: case `seed / 4`, sign `seed % 2`, and on `seed / 2
    /// % 2` an old result with no end pointer.
    pub(crate) fn dtoa_r_case(c: &mut Cpu, seed: u32) {
        let (value, mode, ndigits) = DTOA_R_CASES[(seed / 4) as usize % DTOA_R_CASES.len()];
        let old = seed / 2 % 2 == 1;
        dtoa_r_setup(
            c,
            seed,
            value.to_bits(),
            mode,
            ndigits,
            seed % 2 == 1,
            old,
            !old,
        );
    }

    /// `_dtoa_r` against the generated body over values, modes and digit
    /// counts that take every phase (special values, quick path, small
    /// integers, Bignum digits, rounding), signs and an old result.
    #[test]
    fn dtoa_r_matches() {
        check(
            DTOA_R_GENERATED,
            dtoa_r,
            4 * DTOA_R_CASES.len() as u32,
            &|c, seed| dtoa_r_case(c, seed),
        );
    }

    /// Infinity and NaN make no call but the old result's `Bfree`: each
    /// combination of kind, sign, old result and end pointer is one total
    /// (Infinity 55 cycles, NaN 54; +6 with `rve`, +10 negative, +23 for the
    /// old result).
    #[test]
    fn dtoa_r_special_paths() {
        const PATHS: [u64; 16] = [
            55, 61, 65, 71, 78, 84, 88, 94, 54, 60, 64, 70, 77, 83, 87, 93,
        ];
        let kinds: [u64; 4] = [
            f64::INFINITY.to_bits(),
            f64::NAN.to_bits(),
            0x7ff0_0000_0000_0001,
            0x7ff8_0000_0000_0000 | 0x0004_0000_0000,
        ];
        // Modes (in range, folded, out of range) never change these paths.
        let modes: [u64; 4] = [0, 3, 9, u64::MAX];
        check_paths(DTOA_R_GENERATED, dtoa_r, 128, &PATHS, &|c, seed| {
            let value = kinds[(seed / 8) as usize % kinds.len()];
            dtoa_r_setup(
                c,
                seed,
                value,
                modes[(seed / 32) as usize % modes.len()],
                3,
                seed % 2 == 1,
                seed / 2 % 2 == 1,
                seed / 4 % 2 == 0,
            );
        });
    }

    /// The boundary rows, pinned with the generated body's cycle totals:
    /// one (value, mode, ndigits) per result_k, quick-path, tie, fives,
    /// normalise and shortest-digit arm the main fixture misses. (`ds == 0`
    /// is unreachable: the k-estimate walk is monotonic and skips the
    /// exact value, so no fixture kills it.)
    #[test]
    fn dtoa_r_boundary_paths() {
        #[rustfmt::skip]
        let cases: &[(f64, u64, u64, u64)] = &[
            (0.1, 2, 24, 6454),
            (0.1, 2, 15, 4864),
            (0.1, 2, 28, 7257),
            (0.09999999999999999, 3, 0, 4482),
            (1.4999999999999978, 4, 1, 6929),
            (1.5000000000000022, 4, 1, 6915),
            (1.5000000000000022, 2, 1, 6457),
            (125.0, 6, 2, 6323),
            (123.456, 9, (-3i64) as u64, 3025),
            (0.0123, 8, 3, 5612),
            (0.003, 0, 0, 4061),
            (1e53, 6, 3, 5250),
            (16.000000059604645, 6, 3, 3276),
            (18014398509481992.0, 0, 0, 10600),
            (18014398509481992.0, 1, 0, 11228),
            (9007199254740994.0, 0, 0, 10621),
            (1125899906842624.25, 0, 0, 11265),
            (1125899906842624.75, 0, 0, 11271),
        ];
        let totals: Vec<u64> = cases.iter().map(|&(_, _, _, t)| t).collect();
        check_paths(
            DTOA_R_GENERATED,
            dtoa_r,
            cases.len() as u32,
            &totals,
            &|c, seed| {
                let (value, mode, ndigits, _) = cases[seed as usize];
                dtoa_r_setup(c, seed, value.to_bits(), mode, ndigits, false, false, true);
            },
        );
    }

    thread_local! {
        /// (pc, cycles) of each event check of a dry run.
        static DTOA_R_CHECKS: RefCell<Vec<(u32, u64)>> = const { RefCell::new(Vec::new()) };
    }

    /// Event hook of a dry run: record the check, never deliver.
    pub(crate) fn dtoa_r_record_check(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < CYCLE_BUDGET,
            "dry run past the cycle budget at {:#x}",
            c.pc
        );
        DTOA_R_CHECKS.with(|v| v.borrow_mut().push((c.pc, c.cycles)));
        false
    }

    /// Run the generated body with every event check (its own and its
    /// callees') recorded as (pc, cycles), in order.
    pub(crate) fn dtoa_r_check_sites(c: &mut Cpu) -> Vec<(u32, u64)> {
        DTOA_R_CHECKS.with(|v| v.borrow_mut().clear());
        c.next_event = 0;
        c.hooks.event = dtoa_r_record_check;
        DTOA_R_GENERATED(c);
        DTOA_R_CHECKS.with(|v| std::mem::take(&mut *v.borrow_mut()))
    }

    /// The main fixture reaches every loop head's back edge and the arms
    /// visible in the calls: the old result freed, a denormal (`floatdidf`),
    /// the 1e256 pre-division, `S *= 5` (`ilim == 0`, mode 3), the
    /// `spec_case` copy (`memcpy` then `lshift(mhi, 1)`), `mdiff` (shortest
    /// Bignum digits) and `quorem`.
    #[test]
    fn dtoa_r_reaches_arms() {
        let mut heads = BTreeSet::new();
        let mut arms = BTreeSet::new();
        for seed in 0..4 * DTOA_R_CASES.len() as u32 {
            let mut c = fresh();
            dtoa_r_case(&mut c, seed);
            ssx3_ee_rt::prof::trace::start();
            let sites = dtoa_r_check_sites(&mut c);
            let calls = ssx3_ee_rt::prof::trace::take();
            heads.extend(
                sites
                    .iter()
                    .map(|s| s.0)
                    .filter(|pc| DTOA_R_HEADS.contains(pc)),
            );
            for (i, k) in calls.iter().enumerate() {
                let (target, a1, a2) = (k[0] as u32, k[2], k[3]);
                let next = calls.get(i + 1).map(|n| (n[0] as u32, n[3]));
                if target == callee::BFREE.addr && a1 == DTOA_R_TEST_OLD as u64 {
                    arms.insert("old result");
                }
                if target == callee::FLOATDIDF.addr {
                    arms.insert("denormal");
                }
                if target == callee::DIVDF3.addr && a1 == 1e256f64.to_bits() {
                    arms.insert("bletch");
                }
                if target == callee::MULTADD.addr && a2 == 5 {
                    arms.insert("S times 5");
                }
                if target == callee::MEMCPY.addr && next == Some((callee::LSHIFT.addr, 1)) {
                    arms.insert("spec_case copy");
                }
                if target == callee::MDIFF.addr {
                    arms.insert("mdiff");
                }
                if target == callee::QUOREM.addr {
                    arms.insert("quorem");
                }
            }
        }
        for head in DTOA_R_HEADS {
            assert!(heads.contains(&head), "loop head {head:#x} never looped");
        }
        for arm in [
            "old result",
            "denormal",
            "bletch",
            "S times 5",
            "spec_case copy",
            "mdiff",
            "quorem",
        ] {
            assert!(arms.contains(arm), "arm `{arm}` never reached");
        }
    }

    /// Inputs that loop at one head each (the head the first event is aimed
    /// at): (value, mode, ndigits, head).
    pub(crate) const DTOA_R_EVENT_CASES: [(f64, u64, u64, u32); 12] = [
        (2.0, 2, 30, DTOA_R_HEAD_RESULT_K),
        (1e35, 2, 3, DTOA_R_HEAD_QUICK_DIVISOR),
        (1e-35, 2, 3, DTOA_R_HEAD_QUICK_SCALE),
        (1.2345, 4, 5, DTOA_R_HEAD_QUICK_SHORTEST),
        (1.25, 2, 3, DTOA_R_HEAD_QUICK_FIXED),
        (1.5, 2, 4, DTOA_R_HEAD_QUICK_TRIM),
        (123.0, 0, 0, DTOA_R_HEAD_SMALL_INT),
        (1.996, 2, 3, DTOA_R_HEAD_BUMP_UP),
        (0.12, 0, 0, DTOA_R_HEAD_SHORTEST),
        (0.1, 6, 3, DTOA_R_HEAD_FIXED),
        (0.1996, 6, 3, DTOA_R_HEAD_ROUND_OFF),
        (0.5, 6, 4, DTOA_R_HEAD_TRIM_ZEROS),
    ];

    /// The event fixture before the event is aimed: case `seed / 3 % 12`,
    /// sign `seed / 36 % 2`, the schedule by `seed % 3`.
    pub(crate) fn dtoa_r_event_base(c: &mut Cpu, seed: u32) -> (Events, u32) {
        let (value, mode, ndigits, head) = DTOA_R_EVENT_CASES[(seed / 3) as usize % 12];
        let negative = seed / 36 % 2 == 1;
        let mut r = dtoa_r_setup(
            c,
            seed,
            value.to_bits(),
            mode,
            ndigits,
            negative,
            false,
            true,
        );
        (heap_schedule(c, &mut r, seed, DTOA_R_ENTRY), head)
    }

    /// After an unwind at check `first`, the machine polls again
    /// `DTOA_R_TEST_POLL` cycles later, and with a frame ready every later
    /// delivery unwinds: true when each of those lands on one of the
    /// function's own heads (a callee unwinding mid-call cannot be resumed
    /// by the test driver).
    pub(crate) fn dtoa_r_unwinds_at_heads(sites: &[(u32, u64)], first: usize) -> bool {
        let (mut i, mut at) = (first, sites[first].1);
        loop {
            match sites[i + 1..]
                .iter()
                .position(|s| s.1 >= at + DTOA_R_TEST_POLL)
            {
                None => return true,
                Some(j) => {
                    i += 1 + j;
                    if !DTOA_R_HEADS.contains(&sites[i].0) {
                        return false;
                    }
                    at = sites[i].1;
                }
            }
        }
    }

    /// The event fixture: a dry run finds the case's head's first check and
    /// the check before it, and the event is made due in between, so it is
    /// delivered at that head (an unwind there when the schedule asks for
    /// one, unless a later poll would land in a callee: then delivered
    /// without unwinding).
    pub(crate) fn dtoa_r_event_setup(c: &mut Cpu, seed: u32) -> Events {
        let (mode, head) = dtoa_r_event_base(c, seed);
        if mode == Events::Off {
            return mode;
        }
        let mut dry = fresh();
        dtoa_r_event_base(&mut dry, seed);
        let sites = dtoa_r_check_sites(&mut dry);
        let first = sites
            .iter()
            .position(|s| s.0 == head)
            .unwrap_or_else(|| panic!("seed {seed}: head {head:#x} not reached"));
        c.next_event = if first == 0 {
            c.cycles
        } else {
            sites[first - 1].1 + 1
        };
        if mode == Events::Unwind && !dtoa_r_unwinds_at_heads(&sites, first) {
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = 1 << 40;
            return Events::Deliver;
        }
        mode
    }

    crate::difftest::events::driven!(dtoa_r_gen_driven, ee::s15::f_00422780__generated);

    thread_local! {
        /// Heads the hand side was re-entered at (this test thread).
        static DTOA_R_RESUMED: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
    }

    /// `dtoa_r`, noting every re-entry (`drive` calls it again at the head
    /// after an unwind).
    pub(crate) fn dtoa_r_noting_resumes(c: &mut Cpu) {
        if c.pc != DTOA_R_ENTRY {
            let head = c.pc;
            DTOA_R_RESUMED.with(|r| r.borrow_mut().insert(head));
        }
        dtoa_r(c);
    }

    crate::difftest::events::driven!(dtoa_r_hand_driven, dtoa_r_noting_resumes);

    /// Events due at each loop head in turn: off, delivered, and unwinding.
    /// Each seed aims its first event at its head; a seed whose later polls
    /// would land in a callee is downgraded to delivered, so a head's
    /// observed resume may come from another row's later unwind. The test
    /// requires every head resumed at least once across the rows.
    #[test]
    fn dtoa_r_events() {
        DTOA_R_RESUMED.with(|r| r.borrow_mut().clear());
        check_events(
            dtoa_r_gen_driven,
            dtoa_r_hand_driven,
            72,
            &dtoa_r_event_setup,
        );
        let resumed = DTOA_R_RESUMED.with(|r| std::mem::take(&mut *r.borrow_mut()));
        for head in DTOA_R_HEADS {
            assert!(
                resumed.contains(&head),
                "no resume at {head:#x} (resumed at {resumed:x?})"
            );
        }
    }

    /// The `FILE` written through.
    pub(crate) const VFPRINTF_R_TEST_FILE: u32 = DATA + 0x40;

    /// The format string (odd address: it is read bytewise).
    pub(crate) const VFPRINTF_R_TEST_FMT: u32 = DATA + 0x103;

    /// The `va_list`: one 8-byte slot per argument.
    pub(crate) const VFPRINTF_R_TEST_ARGS: u32 = DATA + 0x408;

    /// `%s` strings, 0x40 apart (odd addresses).
    pub(crate) const VFPRINTF_R_TEST_STRS: u32 = DATA + 0x801;

    /// The `%n` target.
    pub(crate) const VFPRINTF_R_TEST_COUNT: u32 = DATA + 0xa08;

    /// `_p`: the string buffer (odd address).
    pub(crate) const VFPRINTF_R_TEST_OUT: u32 = DATA + 0x1003;

    /// The reent in `a0` (unused by the body).
    pub(crate) const VFPRINTF_R_TEST_REENT: u32 = DATA + 0x2010;

    /// `vfprintf_BufferedWrite`'s static state: the count, the cursor and
    /// the buffer it resets the cursor to.
    pub(crate) const VFPRINTF_R_TEST_BW_COUNT: u32 = 0x0045_4cd8;

    pub(crate) const VFPRINTF_R_TEST_BW_CURSOR: u32 = 0x0045_4cdc;

    pub(crate) const VFPRINTF_R_TEST_BW_BUFFER: u32 = 0x0052_ae98;

    /// One argument slot.
    #[derive(Clone, Copy)]
    pub(crate) enum VfprintfRArg {
        /// An integer (the whole 8-byte slot).
        Int(i64),
        /// A NUL-terminated string.
        Str(&'static [u8]),
        /// A null `%s` pointer.
        Null,
        /// A pointer to the `%n` target.
        Count,
        /// A double, as its bit pattern.
        Double(u64),
    }

    pub(crate) struct VfprintfRCase {
        pub(crate) fmt: &'static [u8],
        pub(crate) args: &'static [VfprintfRArg],
    }

    macro_rules! vfprintf_r_cases {
        ($($fmt:literal => [$($arg:expr),*]),* $(,)?) => {
            &[$(VfprintfRCase { fmt: $fmt, args: &[$($arg),*] }),*]
        };
    }

    /// Integer, character, string, `%n`, `%%` and unknown conversions with
    /// every flag, width/precision form and length modifier.
    #[rustfmt::skip]
    pub(crate) const VFPRINTF_R_CASES: &[VfprintfRCase] = vfprintf_r_cases![
        b"" => [],
        b"plain text" => [],
        b"%%" => [],
        b"a%%b" => [],
        b"%" => [],
        b"%y" => [],
        b"ab%yc" => [],
        b"%\x80" => [],
        b"%5y" => [],
        b"%-3%" => [],
        b"%d" => [Int(0)],
        b"%d" => [Int(1)],
        b"%d" => [Int(-1)],
        b"%d" => [Int(i32::MIN as i64)],
        b"%d" => [Int(1234567)],
        b"%i" => [Int(9)],
        b"%d" => [Int(10)],
        b"%u" => [Int(0xffff_ffff)],
        b"%u" => [Int(-7)],
        b"%5d" => [Int(42)],
        b"%-5d|" => [Int(42)],
        b"%05d" => [Int(-42)],
        b"%+d" => [Int(42)],
        b"%+d" => [Int(-42)],
        b"% d" => [Int(42)],
        b"%+ d" => [Int(7)],
        b"% +d" => [Int(7)],
        b"%  d" => [Int(7)],
        b"%.3d" => [Int(42)],
        b"%.:d" => [Int(42)],
        b"%.0d" => [Int(0)],
        b"%.0x" => [Int(0)],
        b"%.0o" => [Int(0)],
        b"%#.0o" => [Int(0)],
        b"%8.3d" => [Int(-42)],
        b"%08.3d" => [Int(42)],
        b"%-08d|" => [Int(42)],
        b"%'d" => [Int(1234567)],
        b"%'d" => [Int(-1234567)],
        b"%'20d" => [Int(1234567)],
        b"%-'20u|" => [Int(1000)],
        b"%'.10d" => [Int(12345)],
        b"%*d" => [Int(6), Int(42)],
        b"%*d|" => [Int(-6), Int(42)],
        b"%-*d|" => [Int(3), Int(42)],
        b"%.*d" => [Int(5), Int(42)],
        b"%.*d" => [Int(-3), Int(42)],
        b"%.*s" => [Int(2), Str(b"hello")],
        b"%.*s" => [Int(-1), Str(b"hi")],
        b"%ld" => [Int(0x1234_5678_9abc)],
        b"%lld" => [Int(-1)],
        b"%lld" => [Int(i64::MIN)],
        b"%llu" => [Int(-1)],
        b"%qd" => [Int(-99_999_999_999)],
        b"%llx" => [Int(0x0123_4567_89ab_cdef)],
        b"%llo" => [Int(-1)],
        b"%hd" => [Int(0x1_8123)],
        b"%hu" => [Int(0xffff_8000)],
        b"%hx" => [Int(0xabcd_1234)],
        b"%hhd" => [Int(-300)],
        b"%Ld" => [Int(5)],
        b"%D" => [Int(-5)],
        b"%U" => [Int(5)],
        b"%O" => [Int(8)],
        b"%o" => [Int(0)],
        b"%o" => [Int(8)],
        b"%#o" => [Int(8)],
        b"%#o" => [Int(0)],
        b"%#5o" => [Int(1)],
        b"%o" => [Int(0xffff_ffff)],
        b"%x" => [Int(0)],
        b"%x" => [Int(255)],
        b"%X" => [Int(0xdead_beef)],
        b"%#x" => [Int(255)],
        b"%#x" => [Int(0)],
        b"%#X" => [Int(1)],
        b"%#10x" => [Int(255)],
        b"%#010x" => [Int(255)],
        b"%-#10x|" => [Int(255)],
        b"%#.4x" => [Int(5)],
        b"%+x" => [Int(5)],
        b"%p" => [Int(0x0080_1234)],
        b"%p" => [Int(0)],
        b"%20p" => [Int(0x8000_0010)],
        b"%c" => [Int(b'A' as i64)],
        b"%5c" => [Int(b'z' as i64)],
        b"%-3c|" => [Int(b'q' as i64)],
        b"%c" => [Int(0x100)],
        b"%+c" => [Int(b'k' as i64)],
        b"%s" => [Str(b"hello")],
        b"%s" => [Null],
        b"%s" => [Str(b"")],
        b"%10s" => [Str(b"hi")],
        b"%-10s|" => [Str(b"hi")],
        b"%.2s" => [Str(b"hello")],
        b"%.10s" => [Str(b"hi")],
        b"%10.3s" => [Str(b"abcdef")],
        b"%40s" => [Str(b"x")],
        b"%-40s|" => [Str(b"x")],
        b"%.0s" => [Str(b"abc")],
        b"% s" => [Str(b"sp")],
        b"%n" => [Count],
        b"abc%n" => [Count],
        b"abcd%hn" => [Count],
        b"ab%ln" => [Count],
        b"a%lln" => [Count],
        b"%40d" => [Int(1)],
        b"%17d" => [Int(1)],
        b"%33d" => [Int(1)],
        b"%-40d|" => [Int(1)],
        b"%040d" => [Int(-1)],
        b"%.40d" => [Int(7)],
        b"%50.40d" => [Int(-7)],
        b"%-#40x|" => [Int(0x10)],
        b"%d %s %c" => [Int(-12), Str(b"mid"), Int(b'!' as i64)],
        b"x=%5.2d|%-3s|%%|%c\n" => [Int(3), Str(b"ab"), Int(b'Z' as i64)],
    ];

    /// Float conversions: zero, halves, tiny and huge exponents, denormal,
    /// infinities and NaN, every style choice of `%g`, `'#'`, widths and
    /// grouping.
    #[rustfmt::skip]
    pub(crate) const VFPRINTF_R_FLOAT_CASES: &[VfprintfRCase] = vfprintf_r_cases![
        b"%e" => [Double(0)],
        b"%f" => [Double(0x3ff8_0000_0000_0000)],          // 1.5
        b"%E" => [Double(0xc002_0000_0000_0000)],          // -2.25
        b"%.0f" => [Double(0x4004_0000_0000_0000)],        // 2.5
        b"%.3e" => [Double(0x40fe_2406_c8b4_3958)],        // 123456.424
        b"%g" => [Double(0)],
        b"%g" => [Double(0x3ee4_f8b5_88e3_68f1)],          // 1e-5
        b"%g" => [Double(0x3f1a_36e2_eb1c_432d)],          // 1e-4
        b"%g" => [Double(0x40fe_2400_0000_0000)],          // 123456
        b"%g" => [Double(0x4130_c6a5_c000_0000)],          // 1099429.75
        b"%G" => [Double(0x4415_af1d_78b5_8c40)],          // 1e20
        b"%G" => [Double(0xbf1a_36e2_eb1c_432d)],          // -1e-4
        b"%g" => [Double(0xc004_0000_0000_0000)],          // -2.5
        b"%.0g" => [Double(0x4024_0000_0000_0000)],        // 10
        b"%.1g" => [Double(0x4059_0000_0000_0000)],        // 100
        b"%#g" => [Double(0x3ff8_0000_0000_0000)],
        b"%#.0f" => [Double(0x4008_0000_0000_0000)],       // 3
        b"%#.0e" => [Double(0x4008_0000_0000_0000)],
        b"%10.2f" => [Double(0x400921fb_54442d18)],        // pi
        b"%-10.2f|" => [Double(0x400921fb_54442d18)],
        b"%010.2f" => [Double(0xc00921fb_54442d18)],
        b"%+f" => [Double(0x3fe0_0000_0000_0000)],         // 0.5
        b"% e" => [Double(0x3fe0_0000_0000_0000)],
        b"%'f" => [Double(0x4132_d687_4000_0000)],         // 1234567.25
        b"%'g" => [Double(0x4132_d687_4000_0000)],
        b"%e" => [Double(0x7ff0_0000_0000_0000)],          // inf
        b"%f" => [Double(0xfff0_0000_0000_0000)],          // -inf
        b"%g" => [Double(0x7ff8_0000_0000_0001)],          // nan
        b"%g" => [Double(0x0000_0000_0000_0001)],          // denormal
        b"%e" => [Double(0x7e37_e43c_8800_759c)],          // 1e300
        b"%Lf" => [Double(0x4000_0000_0000_0000)],         // 2
        b"%.12e" => [Double(0x3fd5_5555_5555_5555)],       // 1/3
        b"%20.10g" => [Double(0x4197_d784_0000_0000)],     // 1e8
        b"%e|%f" => [Double(0x3ff0_0000_0000_0000), Double(0xbff0_0000_0000_0000)],
        b"%F" => [Double(0x3ff0_0000_0000_0000)],
        b"%.*f" => [Int(3), Double(0x3ff8_0000_0000_0000)],
        b"%*.1e" => [Int(-12), Double(0x3ff8_0000_0000_0000)],
        b"%#x %g" => [Int(26), Double(0x4024_0000_0000_0000)],
        b"%-+012.3f|" => [Double(0x3ff8_0000_0000_0000)],
        b"% 08.3g" => [Double(0x3ff8_0000_0000_0000)],
    ];

    /// How the output `FILE` is set up (a seed digit).
    pub(crate) const VFPRINTF_R_FILE_MODES: u32 = 5;

    /// Write the format, the arguments and a `FILE` for `mode`:
    /// 0. a real file whose flags/file word is 0 (`_file` becomes 1);
    /// 1. a real file on descriptor 3 with `_w` 0, its buffered-write
    ///    buffer nearly full (a flush runs mid-format);
    /// 2. a string buffer with room;
    /// 3. a string buffer that fills partway (`room` bytes);
    /// 4. a full string buffer.
    pub(crate) fn vfprintf_r_setup(
        c: &mut Cpu,
        seed: u32,
        case: &VfprintfRCase,
        mode: u32,
        room: u32,
    ) {
        let mut r = Rng(0x0041_b728 ^ (seed as u64) << 16);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        // Junk over the frame, the output and the %n target: every store shows.
        fill(c, &mut r, crate::difftest::SP - 0x300, 0xc0);
        for i in 0..0x200 {
            c.bus.write8(VFPRINTF_R_TEST_OUT + i, 0xee);
        }
        c.bus.write64(VFPRINTF_R_TEST_COUNT, 0xdddd_dddd_dddd_dddd);

        let (flags, fd, w) = match mode {
            0 => (0u16, 0u16, 0x400u32),
            1 => (0x0008, 3, 0),
            2 => (0x0208, 0, 0x400),
            3 => (0x0208, 0, room),
            _ => (0x0208, 0, 0),
        };
        let file = VFPRINTF_R_TEST_FILE;
        c.bus.write32(file + VFPRINTF_R_FILE_P, VFPRINTF_R_TEST_OUT);
        c.bus.write32(file + 0x4, 0); // _r
        c.bus.write32(file + VFPRINTF_R_FILE_W, w);
        c.bus.write16(file + VFPRINTF_R_FILE_FLAGS, flags);
        c.bus.write16(file + VFPRINTF_R_FILE_FD, fd);
        c.bus.write32(file + 0x10, VFPRINTF_R_TEST_OUT); // _bf._base
        c.bus.write32(file + VFPRINTF_R_FILE_BF_SIZE, 0x123 + room);
        c.bus.write32(file + 0x54, VFPRINTF_R_TEST_REENT); // _data
        c.bus
            .write32(VFPRINTF_R_TEST_BW_COUNT, if mode == 1 { 120 } else { 0 });
        c.bus
            .write32(VFPRINTF_R_TEST_BW_CURSOR, VFPRINTF_R_TEST_BW_BUFFER);

        for (i, b) in case.fmt.iter().enumerate() {
            c.bus.write8(VFPRINTF_R_TEST_FMT + i as u32, *b);
        }
        c.bus.write8(VFPRINTF_R_TEST_FMT + case.fmt.len() as u32, 0);
        for (i, arg) in case.args.iter().enumerate() {
            let value = match *arg {
                Int(v) => v as u64,
                Double(bits) => bits,
                Null => 0,
                Count => VFPRINTF_R_TEST_COUNT as u64,
                Str(s) => {
                    let at = VFPRINTF_R_TEST_STRS + 0x40 * i as u32;
                    for (j, b) in s.iter().enumerate() {
                        c.bus.write8(at + j as u32, *b);
                    }
                    c.bus.write8(at + s.len() as u32, 0);
                    at as u64
                }
            };
            c.bus.write64(VFPRINTF_R_TEST_ARGS + 8 * i as u32, value);
        }

        c.g[A0][0] = sx(VFPRINTF_R_TEST_REENT);
        c.g[A1][0] = sx(VFPRINTF_R_TEST_FILE);
        c.g[A2][0] = sx(VFPRINTF_R_TEST_FMT);
        c.g[A3][0] = sx(VFPRINTF_R_TEST_ARGS);
        c.pc = VFPRINTF_R_ENTRY;
    }

    /// Room left in a partly filled string buffer (mode 3): less than the
    /// sign (2), the prefix (3) or a pad chunk (17) needs, exactly a pad
    /// chunk (16), or just enough.
    pub(crate) const VFPRINTF_R_TEST_ROOMS: [u32; 8] = [1, 2, 3, 5, 9, 16, 17, 20];

    /// The seed's case (digit 1), file mode (digit 2) and partial room
    /// (digit 3) from `cases`, each independent of the others.
    pub(crate) fn vfprintf_r_seeded(c: &mut Cpu, seed: u32, cases: &[VfprintfRCase]) {
        let n = cases.len() as u32;
        let index = seed % n;
        let mode = seed / n % VFPRINTF_R_FILE_MODES;
        let room = VFPRINTF_R_TEST_ROOMS
            [(seed / (n * VFPRINTF_R_FILE_MODES)) as usize % VFPRINTF_R_TEST_ROOMS.len()];
        vfprintf_r_setup(c, seed, &cases[index as usize], mode, room);
    }

    /// `_vfprintf_r` on every integer, character and string case through
    /// every file mode (buffered with and without `_file` fix-up and a
    /// mid-format flush, string buffer with room, filling partway, full)
    /// and every partial room.
    #[test]
    fn vfprintf_r_matches() {
        let seeds = VFPRINTF_R_CASES.len() as u32
            * VFPRINTF_R_FILE_MODES
            * VFPRINTF_R_TEST_ROOMS.len() as u32;
        check(
            ee::s15::f_0041b728__generated,
            vfprintf_r,
            seeds,
            &|c, seed| vfprintf_r_seeded(c, seed, VFPRINTF_R_CASES),
        );
    }

    /// `_vfprintf_r` on the float cases through every file mode and every
    /// partial room.
    #[test]
    fn vfprintf_r_float_matches() {
        let seeds = VFPRINTF_R_FLOAT_CASES.len() as u32
            * VFPRINTF_R_FILE_MODES
            * VFPRINTF_R_TEST_ROOMS.len() as u32;
        check(
            ee::s15::f_0041b728__generated,
            vfprintf_r,
            seeds,
            &|c, seed| vfprintf_r_seeded(c, seed, VFPRINTF_R_FLOAT_CASES),
        );
    }

    /// `_vfprintf_r` entered at a call return instead of the entry: the
    /// hand body resumes in the generated body, as generated does from any
    /// resume point (its own loop checks never unwind).
    #[test]
    fn vfprintf_r_resume_matches() {
        check(ee::s15::f_0041b728__entries, vfprintf_r, 32, &|c, seed| {
            vfprintf_r_seeded(c, seed, VFPRINTF_R_CASES);
            c.pc = 0x0041_b764;
        });
    }

    /// The float arms, pinned with the generated body's cycle totals (one
    /// per case through a string buffer): the exponent and fixed styles,
    /// precision, `%g` choice, `#`, widths, grouping, infinities and NaN.
    #[test]
    fn vfprintf_r_float_paths() {
        // Indices into `VFPRINTF_R_FLOAT_CASES`.
        let cases: &[(usize, u64)] = &[
            (0, 1976),
            (1, 3920),
            (4, 12047),
            (5, 2408),
            (9, 23128),
            (14, 15794),
            (17, 2929),
            (19, 8456),
            (22, 3679),
            (24, 23649),
            (25, 509),
            (26, 525),
            (27, 1420),
            (28, 2408),
            (30, 2912),
            (31, 30535),
            (34, 360),
            (37, 13717),
        ];
        let totals: Vec<u64> = cases.iter().map(|&(_, t)| t).collect();
        check_paths(
            ee::s15::f_0041b728__generated,
            vfprintf_r,
            cases.len() as u32,
            &totals,
            &|c, seed| {
                let (index, _) = cases[seed as usize];
                vfprintf_r_setup(c, seed, &VFPRINTF_R_FLOAT_CASES[index], 2, 0);
            },
        );
    }

    /// The names of `vfprintf_r_arm` are the game's table words.
    #[test]
    fn vfprintf_r_arms_match_the_table() {
        use vfprintf_r_arm as arm;
        let mut c = fresh();
        elf_image(&mut c);
        let named: &[(&[u8], u32)] = &[
            (b" ", arm::SPACE),
            (b"#", arm::ALT),
            (b"'", arm::GROUP),
            (b"*", arm::STAR),
            (b"-", arm::MINUS),
            (b"+", arm::PLUS),
            (b".", arm::DOT),
            (b"0", arm::ZERO),
            (b"123456789", arm::DIGIT),
            (b"L", arm::LONG_DOUBLE),
            (b"h", arm::SHORT),
            (b"l", arm::LONG),
            (b"q", arm::QUAD),
            (b"c", arm::CHAR),
            (b"D", arm::LONG_DECIMAL),
            (b"di", arm::DECIMAL),
            (b"eEfgG", arm::FLOAT),
            (b"n", arm::COUNT),
            (b"O", arm::LONG_OCTAL),
            (b"o", arm::OCTAL),
            (b"p", arm::POINTER),
            (b"s", arm::STRING),
            (b"U", arm::LONG_UNSIGNED),
            (b"u", arm::UNSIGNED),
            (b"X", arm::HEX_UPPER),
            (b"x", arm::HEX_LOWER),
        ];
        for i in 0..VFPRINTF_R_SPEC_COUNT as u32 {
            let ch = (VFPRINTF_R_SPEC_FIRST + i) as u8;
            let want = named
                .iter()
                .find(|(chars, _)| chars.contains(&ch))
                .map_or(arm::OTHER, |&(_, target)| target);
            let word = c.bus.read32(VFPRINTF_R_SPEC_TABLE + 4 * i);
            assert_eq!(word, want, "table word for {:?}", ch as char);
        }
    }

    /// Run the generated body on `case` into a string buffer with room;
    /// returns (cycles, return value, output).
    pub(crate) fn vfprintf_r_generated_run(case: &VfprintfRCase) -> (u64, u32, Vec<u8>) {
        let mut c = fresh();
        vfprintf_r_setup(&mut c, 0, case, 2, 0);
        let before = c.cycles;
        run_generated(&mut c, ee::s15::f_0041b728__generated);
        let n = c.g[V0][0] as u32;
        let out = (0..n.min(0x200))
            .map(|i| c.bus.read8(VFPRINTF_R_TEST_OUT + i))
            .collect();
        (c.cycles - before, n, out)
    }

    /// The fixtures reach the arms they claim: the generated body prints
    /// what C's printf prints for formats that go through the sign, both
    /// blank pads, the zero pads (more than 16 wide), the precision, octal,
    /// hex with and without prefix, `%c`, `%s` (null, clipped), `%p`, long
    /// long and an unknown conversion.
    #[test]
    fn vfprintf_r_fixtures_print() {
        #[rustfmt::skip]
        let cases: &[(VfprintfRCase, &[u8])] = &[
            (VfprintfRCase { fmt: b"plain text", args: &[] }, b"plain text"),
            (VfprintfRCase { fmt: b"a%%b", args: &[] }, b"a%b"),
            (VfprintfRCase { fmt: b"ab%yc", args: &[] }, b"abyc"),
            (VfprintfRCase { fmt: b"%d", args: &[Int(i32::MIN as i64)] }, b"-2147483648"),
            (VfprintfRCase { fmt: b"%5d", args: &[Int(42)] }, b"   42"),
            (VfprintfRCase { fmt: b"%-5d|", args: &[Int(42)] }, b"42   |"),
            (VfprintfRCase { fmt: b"%05d", args: &[Int(-42)] }, b"-0042"),
            (VfprintfRCase { fmt: b"%+d", args: &[Int(42)] }, b"+42"),
            (VfprintfRCase { fmt: b"% d", args: &[Int(42)] }, b" 42"),
            (VfprintfRCase { fmt: b"%.3d", args: &[Int(42)] }, b"042"),
            (VfprintfRCase { fmt: b"[%.0d]", args: &[Int(0)] }, b"[]"),
            (VfprintfRCase { fmt: b"%o", args: &[Int(8)] }, b"10"),
            (VfprintfRCase { fmt: b"%#o", args: &[Int(8)] }, b"010"),
            (VfprintfRCase { fmt: b"%x", args: &[Int(255)] }, b"ff"),
            (VfprintfRCase { fmt: b"%#X", args: &[Int(0xdead_beef)] }, b"0XDEADBEEF"),
            (VfprintfRCase { fmt: b"%#x", args: &[Int(0)] }, b"0"),
            (VfprintfRCase { fmt: b"%p", args: &[Int(0x0080_1234)] }, b"0x801234"),
            (VfprintfRCase { fmt: b"%llx", args: &[Int(-1)] }, b"ffffffffffffffff"),
            (VfprintfRCase { fmt: b"%lld", args: &[Int(i64::MIN)] }, b"-9223372036854775808"),
            (VfprintfRCase { fmt: b"%c", args: &[Int(b'A' as i64)] }, b"A"),
            (VfprintfRCase { fmt: b"%s", args: &[Null] }, b"(null)"),
            (VfprintfRCase { fmt: b"%.2s", args: &[Str(b"hello")] }, b"he"),
            (VfprintfRCase { fmt: b"%10s", args: &[Str(b"hi")] }, b"        hi"),
            (VfprintfRCase { fmt: b"%20s", args: &[Str(b"x")] }, b"                   x"),
            (VfprintfRCase { fmt: b"%-20s|", args: &[Str(b"x")] }, b"x                   |"),
            (VfprintfRCase { fmt: b"%020d", args: &[Int(-1)] }, b"-0000000000000000001"),
            (VfprintfRCase { fmt: b"%.20d", args: &[Int(7)] }, b"00000000000000000007"),
        ];
        for (case, want) in cases {
            let (_, n, out) = vfprintf_r_generated_run(case);
            assert_eq!(
                out,
                want.to_vec(),
                "{:?} printed {:?}",
                String::from_utf8_lossy(case.fmt),
                String::from_utf8_lossy(&out)
            );
            assert_eq!(n as usize, want.len());
        }
    }

    /// The arms the print fixtures claim, pinned with the generated
    /// body's cycle totals (one per case through a string buffer): the
    /// sign, both blank pads, the zero pads (more than 16 wide), the
    /// precision, octal, hex with and without prefix, `%c`, `%s` (null,
    /// clipped), `%p`, long long and an unknown conversion.
    #[test]
    fn vfprintf_r_fixture_paths() {
        #[rustfmt::skip]
        let cases: &[(VfprintfRCase, u64)] = &[
            (VfprintfRCase { fmt: b"plain text", args: &[] }, 1200),
            (VfprintfRCase { fmt: b"ab%yc", args: &[] }, 722),
            (VfprintfRCase { fmt: b"%d", args: &[Int(i32::MIN as i64)] }, 1965),
            (VfprintfRCase { fmt: b"%5d", args: &[Int(42)] }, 637),
            (VfprintfRCase { fmt: b"%-5d|", args: &[Int(42)] }, 782),
            (VfprintfRCase { fmt: b"%020d", args: &[Int(-1)] }, 526),
            (VfprintfRCase { fmt: b"%.3d", args: &[Int(42)] }, 634),
            (VfprintfRCase { fmt: b"%o", args: &[Int(8)] }, 405),
            (VfprintfRCase { fmt: b"%#o", args: &[Int(8)] }, 430),
            (VfprintfRCase { fmt: b"%#x", args: &[Int(0)] }, 420),
            (VfprintfRCase { fmt: b"%#X", args: &[Int(0xdead_beef)] }, 556),
            (VfprintfRCase { fmt: b"%c", args: &[Int(b'A' as i64)] }, 362),
            (VfprintfRCase { fmt: b"%s", args: &[Null] }, 479),
            (VfprintfRCase { fmt: b"%.2s", args: &[Str(b"hello")] }, 434),
            (VfprintfRCase { fmt: b"%p", args: &[Int(0x0080_1234)] }, 499),
            (VfprintfRCase { fmt: b"%lld", args: &[Int(i64::MIN)] }, 4176),
        ];
        let totals: Vec<u64> = cases.iter().map(|&(_, t)| t).collect();
        check_paths(
            ee::s15::f_0041b728__generated,
            vfprintf_r,
            cases.len() as u32,
            &totals,
            &|c, seed| {
                let (case, _) = &cases[seed as usize];
                vfprintf_r_setup(c, seed, case, 2, 0);
            },
        );
    }

    /// Flag and modifier arms, by their cost in the generated body: each
    /// pair differs only in that arm, so the difference is the arm's own
    /// block charges plus the parse steps around it (read 1, advance 1,
    /// range check 4, table jump 6). The base of each pair is the same
    /// conversion without the flag.
    #[test]
    fn vfprintf_r_flag_arm_costs() {
        // (format, args, base format, base args, extra cycles)
        #[rustfmt::skip]
        let pairs: &[(&[u8], &[VfprintfRArg], &[u8], &[VfprintfRArg], u64)] = &[
            // '#' 2 (ALT is unused by %d).
            (b"%#d", &[Int(5)], b"%d", &[Int(5)], 12 + 2),
            // '\'' 2, 'h' 2, 'L' 2, 'q' 2 (unused by %s).
            (b"%'s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            (b"%hs", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            (b"%Ls", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            (b"%qs", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            // ' ' with no sign yet 3+3 (%s clears the sign).
            (b"% s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 6),
            // A second ' ' 3, reading the next character itself.
            (b"%  s", &[Str(b"ab")], b"% s", &[Str(b"ab")], 11 + 3),
            // '+' 3.
            (b"%+s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 3),
            // 'l' 4 not followed by 'l'.
            (b"%ls", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 4),
            // "ll": 'l' 4, 1, then 'q' 2.
            (b"%lld", &[Int(5)], b"%qd", &[Int(5)], 4 + 1),
            // '-' 2: no blank-pad test before (5+1), one after (4).
            (b"%-s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2 - 6 + 4),
            // '0' 2: the zero-pad test (5+1) replaces the blank-pad one.
            (b"%0s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            // '*' 4 with a width of 0.
            (b"%*s", &[Int(0), Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 4),
            // A width digit: 3, one digit 8, store 2, then a second
            // dispatch of the conversion character (range check 4, jump 6;
            // no read or advance: the digit loop already did both).
            (b"%1s", &[Str(b"abc")], b"%s", &[Str(b"abc")], 3 + 8 + 2 + 10),
            // Two width digits (a back edge through the digit loop).
            (b"%12s", &[Str(b"abcdefghijkl")], b"%s", &[Str(b"abcdefghijkl")], 3 + 16 + 2 + 10),
            // ".0": 4, digit test 4, 1, one digit 8, 5, the second dispatch
            // (10); then the number clears ZEROPAD (2).
            (b"%.0d", &[Int(5)], b"%d", &[Int(5)], 22 + 10 + 2),
            // ".*" with 0: 4+7, then ZEROPAD cleared (2).
            (b"%.*d", &[Int(0), Int(5)], b"%d", &[Int(5)], 12 + 11 + 2),
            // ".*" with a negative precision (none): 4+7.
            (b"%.*d", &[Int(-5), Int(5)], b"%d", &[Int(5)], 12 + 11),
            // 'D' 1 then 'd', against "ld" ('l' 4 plus a parse step).
            (b"%ld", &[Int(5)], b"%D", &[Int(5)], 12 + 4 - 1),
            (b"%lo", &[Int(5)], b"%O", &[Int(5)], 12 + 4 - 1),
            (b"%lu", &[Int(5)], b"%U", &[Int(5)], 12 + 4 - 1),
            // 'h' 2 plus the halfword fetch (2 against 1).
            (b"%hd", &[Int(5)], b"%d", &[Int(5)], 12 + 2 + 1),
            // '#' on a zero hex value: 2, and the 2-cycle prefix test.
            (b"%#x", &[Int(0)], b"%x", &[Int(0)], 12 + 2 + 2),
        ];
        for &(fmt, args, base_fmt, base_args, extra) in pairs {
            let (cost, ..) = vfprintf_r_generated_run(&VfprintfRCase { fmt, args });
            let (base, ..) = vfprintf_r_generated_run(&VfprintfRCase {
                fmt: base_fmt,
                args: base_args,
            });
            assert_eq!(
                cost.wrapping_sub(base),
                extra,
                "{:?} against {:?}",
                String::from_utf8_lossy(fmt),
                String::from_utf8_lossy(base_fmt)
            );
        }
    }

    /// Formats whose loops run many back edges: a long literal, a run of
    /// flags, width and precision digits, octal, decimal and hex digits,
    /// every pad loop (more than 16 wide) and a `%g`.
    #[rustfmt::skip]
    pub(crate) const VFPRINTF_R_EVENT_CASES: &[VfprintfRCase] = vfprintf_r_cases![
        b"abcdefghijklmnopqrstuvwxyz %d" => [Int(-3)],
        b"%+ #-'0hL12.34d|" => [Int(123)],
        b"%llo|%llu" => [Int(-1), Int(-1)],
        b"%llx %#X" => [Int(-2), Int(0xabc)],
        b"%40s|%-40s|" => [Str(b"x"), Str(b"y")],
        b"%050.40d" => [Int(-7)],
        b"%040d" => [Int(-7)],
        b"% 40.20u" => [Int(77)],
        b"%g %e" => [Double(0x3f1a_36e2_eb1c_432d), Double(0x40fe_2400_0000_0000)],
    ];

    driven!(vfprintf_r_gen_driven, ee::s15::f_0041b728__generated);

    driven!(vfprintf_r_hand_driven, vfprintf_r);

    /// Events at the back edges: the first event lands early (literal scan,
    /// flag parse), in the middle (digit loops) or late (pads), on a
    /// buffered file or a string buffer. Events are off or delivered without
    /// unwinding: this body's checks ignore an unwind request, so the next
    /// check in a dispatcher-shaped callee (memcpy, `vfprintf_BufferedWrite`)
    /// would honour it mid-call, and `drive` cannot resume a callee there
    /// (the re-entry jumps out to the callee, which returns into this
    /// function with no unwind tag), on either side. Off seeds keep
    /// `schedule`'s deadline: an earlier one would deliver the VBlank still
    /// due on a fresh machine, which requests an unwind.
    #[test]
    fn vfprintf_r_events() {
        let n = VFPRINTF_R_EVENT_CASES.len() as u32;
        check_events(
            vfprintf_r_gen_driven,
            vfprintf_r_hand_driven,
            3 * n * 2 * 3,
            &|c, seed| {
                let case = &VFPRINTF_R_EVENT_CASES[(seed / 3 % n) as usize];
                let mode = [1, 2][(seed / (3 * n) % 2) as usize];
                vfprintf_r_setup(c, seed, case, mode, 0);
                let mut r = Rng(0x0041_b788 ^ seed as u64);
                // `schedule` picks the mode by `seed % 3`: turn its unwind seeds
                // (1) into delivering ones (2).
                let mode_seed = if seed % 3 == 1 { seed + 1 } else { seed };
                let events = schedule(c, &mut r, mode_seed, VFPRINTF_R_ENTRY);
                let delay = [25u64, 900, 2600][(seed / (6 * n) % 3) as usize];
                if events == Events::Deliver {
                    c.next_event = c.cycles + delay + (r.next_u32() % 64) as u64;
                }
                events
            },
        );
    }

    thread_local! {
        /// Where `vfprintf_r_record_event` was called (this test thread).
        static VFPRINTF_R_EVENT_PCS: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// An event hook that is always due and never unwinds: records the
    /// `pc` of every check that fires.
    pub(crate) fn vfprintf_r_record_event(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < crate::difftest::CYCLE_BUDGET,
            "runaway at pc {:#x}",
            c.pc
        );
        VFPRINTF_R_EVENT_PCS.with(|v| v.borrow_mut().push(c.pc));
        c.next_event = c.cycles;
        false
    }

    /// Run `f` on `case` with an event due at every check; the `pc`s of the
    /// checks, in order.
    pub(crate) fn vfprintf_r_event_pcs(f: GuestFn, case: &VfprintfRCase, mode: u32) -> Vec<u32> {
        let mut c = fresh();
        vfprintf_r_setup(&mut c, 0, case, mode, 0);
        c.hooks.event = vfprintf_r_record_event;
        c.next_event = c.cycles;
        VFPRINTF_R_EVENT_PCS.with(|v| v.borrow_mut().clear());
        f(&mut c);
        assert_eq!(c.pc, crate::difftest::RA, "did not return");
        VFPRINTF_R_EVENT_PCS.with(|v| std::mem::take(&mut *v.borrow_mut()))
    }

    /// With an event due at every check, both bodies check at the same
    /// `pc`s in the same order, and the event formats reach every back-edge
    /// head of this function.
    #[test]
    fn vfprintf_r_event_heads() {
        let mut seen = std::collections::BTreeSet::new();
        for case in VFPRINTF_R_EVENT_CASES {
            for mode in [1, 2] {
                let generated = vfprintf_r_event_pcs(ee::s15::f_0041b728__generated, case, mode);
                let hand = vfprintf_r_event_pcs(vfprintf_r, case, mode);
                assert_eq!(
                    generated,
                    hand,
                    "{:?} mode {mode}",
                    String::from_utf8_lossy(case.fmt)
                );
                seen.extend(
                    hand.into_iter()
                        .filter(|pc| (VFPRINTF_R_ENTRY..VFPRINTF_R_END).contains(pc)),
                );
            }
        }
        let heads = [
            VFPRINTF_R_HEAD_FORMAT,
            VFPRINTF_R_HEAD_SCAN,
            VFPRINTF_R_HEAD_READ,
            VFPRINTF_R_HEAD_ADVANCE,
            VFPRINTF_R_HEAD_DISPATCH,
            VFPRINTF_R_HEAD_PREC_DIGITS,
            VFPRINTF_R_HEAD_WIDTH_DIGITS,
            VFPRINTF_R_HEAD_OCT,
            VFPRINTF_R_HEAD_DEC,
            VFPRINTF_R_HEAD_HEX,
            VFPRINTF_R_PAD_BLANKS_BEFORE.head,
            VFPRINTF_R_PAD_ZEROS_WIDTH.head,
            VFPRINTF_R_PAD_ZEROS_PREC.head,
            VFPRINTF_R_PAD_BLANKS_AFTER.head,
        ];
        for head in heads {
            assert!(
                seen.contains(&head),
                "no event check at {head:#x} (seen {seen:x?})"
            );
        }
    }

    /// The generated body (`f_0041af88__generated` once installed).
    pub(crate) const FLOAT_TO_STR_GENERATED: GuestFn = ee::s15::f_0041af88__generated;

    /// Seeds of the main fixture (31 values x 2 signs, crossed with the
    /// coprime precision, style, trim and sign-pointer digits).
    pub(crate) const FLOAT_TO_STR_SEEDS: u32 = 320;

    /// `*sign` (odd address) and its fill; the result buffer's fill length.
    pub(crate) const FLOAT_TO_STR_TEST_SIGN: u32 = DATA + 0x2a3;

    pub(crate) const FLOAT_TO_STR_TEST_SIGN_FILL: u8 = 0x5a;

    pub(crate) const FLOAT_TO_STR_TEST_BUF_LEN: u32 = 0x400;

    /// Precisions: none, small, the double's 17 digits, large, and -1
    /// (the point goes in without a shift).
    pub(crate) const FLOAT_TO_STR_TEST_PRECS: [u32; 8] = [0, 1, 2, 3, 6, 17, 40, u32::MAX];

    /// Styles: `'f'`, `'e'`, `'E'`, `'f'` with junk above its byte, and a
    /// negative char (sign-extended, printed as the exponent letter).
    pub(crate) const FLOAT_TO_STR_TEST_STYLES: [u32; 5] = [0x66, 0x65, 0x45, 0x7a66, 0x12e5];

    pub(crate) const FLOAT_TO_STR_TEST_TRIMS: [u32; 3] = [0, 1, 0x8000_0000];

    /// Cycle totals of the arms without calls: NaN (high fraction bits),
    /// NaN (low word only), +Inf, -Inf.
    pub(crate) const FLOAT_TO_STR_SPECIAL_PATHS: [u64; 4] = [50, 51, 56, 58];

    pub(crate) const FLOAT_TO_STR_TEST_VALUE_COUNT: u32 = 34;

    /// The doubles converted: zero, integers of 1..4 digits, exact halves
    /// (rounding), values just below a carry (9.99.., 0.0999..), small and
    /// large magnitudes at the exponent widths (1e9/1e10, 1e-9/1e-10), 1e300
    /// (the 163-digit limit), the smallest denormal (soft-float reads it as
    /// zero), +Inf and the two NaN shapes, the exact-boundary fraction
    /// remainders (2^-54, a remainder of 1 minus the bound, 0.25).
    pub(crate) fn float_to_str_test_value(i: u32) -> u64 {
        let v = match i {
            0 => 0.0,
            1 => 1.0,
            2 => 10.0,
            3 => 100.0,
            4 => 1234.5,
            5 => 0.5,
            6 => 1.5,
            7 => 2.5,
            8 => 0.125,
            9 => 9.5,
            10 => 0.95,
            11 => 9.999_999_9,
            12 => 0.999_999_999,
            13 => 0.099_999_999_9,
            14 => 999_999.999_999_9,
            15 => 1e-5,
            16 => 3.14159e-10,
            17 => 1e20,
            18 => 1e9,
            19 => 1e10,
            20 => 1e-9,
            21 => 1e-10,
            22 => 1e300,
            23 => return 1,
            24 => 0.1,
            25 => std::f64::consts::PI,
            26 => 2.0 / 3.0,
            27 => return 0x7ff0_0000_0000_0000,
            28 => return 0x7ff8_0000_0000_0001,
            29 => return 0x7ff0_0000_0000_0001,
            30 => 0.009999999999999945,
            31 => 0.25,
            32 => return 0x3c90_0000_0000_0000,
            _ => 123.456,
        };
        f64::to_bits(v)
    }

    /// One call's arguments.
    #[derive(Clone, Copy)]
    pub(crate) struct FloatToStrCase {
        pub(crate) x: u64,
        pub(crate) prec: u32,
        pub(crate) style: u32,
        pub(crate) trim: u32,
        pub(crate) sign: u32,
    }

    /// The main fixture's case for `seed` (independent digits: value and
    /// its sign, precision, style, trim, null `sign`).
    pub(crate) fn float_to_str_case(seed: u32) -> FloatToStrCase {
        let n = FLOAT_TO_STR_TEST_VALUE_COUNT;
        let negative = (seed / n % 2) as u64;
        FloatToStrCase {
            x: float_to_str_test_value(seed % n) | negative << 63,
            prec: FLOAT_TO_STR_TEST_PRECS[(seed % 8) as usize],
            style: FLOAT_TO_STR_TEST_STYLES[(seed % 5) as usize],
            trim: FLOAT_TO_STR_TEST_TRIMS[(seed % 3) as usize],
            sign: if seed % 7 == 3 {
                0
            } else {
                FLOAT_TO_STR_TEST_SIGN
            },
        }
    }

    /// Scrambled registers, the game image (the special strings,
    /// `IntToStr`'s digit table, the soft-float constants), the result
    /// buffer and `*sign` pre-filled with non-zero bytes, and the arguments
    /// (junk above the 32 bits the function stores). Plain RAM the game
    /// leaves mapped (read on the `-Inf` path) is non-zero too, so a wrong
    /// address shows.
    pub(crate) fn float_to_str_setup(c: &mut Cpu, seed: u32, case: FloatToStrCase) {
        let mut r = machine(c, seed, FLOAT_TO_STR_ENTRY as u64, 0);
        elf_image(c);
        c.bus.write32(0x0126_8c00, 0xa5a5_a5a5);
        for i in 0..FLOAT_TO_STR_TEST_BUF_LEN {
            c.bus
                .write8(FLOAT_TO_STR_BUF + i, r.next_u32() as u8 | 0x80);
        }
        c.bus
            .write8(FLOAT_TO_STR_TEST_SIGN, FLOAT_TO_STR_TEST_SIGN_FILL);
        c.pc = FLOAT_TO_STR_ENTRY;
        let junk = |r: &mut Rng| (r.next_u32() as u64) << 32;
        c.g[A0][0] = case.x;
        c.g[A1][0] = junk(&mut r) | case.prec as u64;
        c.g[A2][0] = junk(&mut r) | case.style as u64;
        c.g[A3][0] = junk(&mut r) | case.trim as u64;
        c.g[T0][0] = sx(case.sign);
    }

    /// Every value class with every precision, style, trim and sign
    /// pointer; the four call-free special arms by their cycle totals.
    #[test]
    fn vfprintf_float_to_str_matches() {
        check_paths(
            FLOAT_TO_STR_GENERATED,
            vfprintf_float_to_str,
            FLOAT_TO_STR_SEEDS,
            &FLOAT_TO_STR_SPECIAL_PATHS,
            &|c, seed| float_to_str_setup(c, seed, float_to_str_case(seed)),
        );
    }

    thread_local! {
        /// (pc, cycles) of each event check of a dry run.
        static FLOAT_TO_STR_CHECKS: RefCell<Vec<(u32, u64)>> = const { RefCell::new(Vec::new()) };
    }

    /// Event hook of a dry run: record the check, never deliver.
    pub(crate) fn float_to_str_record_check(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < CYCLE_BUDGET,
            "dry run past the cycle budget at {:#x}",
            c.pc
        );
        FLOAT_TO_STR_CHECKS.with(|v| v.borrow_mut().push((c.pc, c.cycles)));
        false
    }

    /// Runs the generated body with every event check (its own and its
    /// callees') recorded as (pc, cycles), in order.
    pub(crate) fn float_to_str_check_sites(c: &mut Cpu) -> Vec<(u32, u64)> {
        FLOAT_TO_STR_CHECKS.with(|v| v.borrow_mut().clear());
        c.next_event = 0;
        c.hooks.event = float_to_str_record_check;
        FLOAT_TO_STR_GENERATED(c);
        FLOAT_TO_STR_CHECKS.with(|v| std::mem::take(&mut *v.borrow_mut()))
    }

    /// The result string (up to its NUL).
    pub(crate) fn float_to_str_text(c: &mut Cpu) -> Vec<u8> {
        (0..FLOAT_TO_STR_TEST_BUF_LEN)
            .map(|i| c.bus.read8(FLOAT_TO_STR_BUF + i))
            .take_while(|&b| b != 0)
            .collect()
    }

    /// The loop heads of the function itself.
    pub(crate) const FLOAT_TO_STR_HEADS: [u32; 7] = [
        FLOAT_TO_STR_HEAD_INT_DIGITS,
        FLOAT_TO_STR_HEAD_REVERSE,
        FLOAT_TO_STR_HEAD_SCALE,
        FLOAT_TO_STR_HEAD_FRACTION,
        FLOAT_TO_STR_HEAD_PAD,
        FLOAT_TO_STR_HEAD_SHIFT,
        FLOAT_TO_STR_HEAD_TRIM,
    ];

    /// The main fixture loops at every head and reaches the arms visible
    /// in the generated body's output: the minus in `*sign` and in the
    /// buffer, the 163-digit limit, a carry out of a leading 9, no point
    /// (`prec == 0`), a point dropped by the trim, and the five exponent
    /// shapes.
    #[test]
    fn vfprintf_float_to_str_reaches_arms() {
        let mut heads = BTreeSet::new();
        let mut arms = BTreeSet::new();
        for seed in 0..FLOAT_TO_STR_SEEDS {
            let case = float_to_str_case(seed);
            let mut c = fresh();
            float_to_str_setup(&mut c, seed, case);
            heads.extend(float_to_str_check_sites(&mut c).into_iter().map(|s| s.0));
            assert_eq!(c.pc, crate::difftest::RA, "seed {seed}: no return");
            let x = f64::from_bits(case.x);
            if !x.is_finite() {
                continue;
            }
            if case.sign != 0 && c.bus.read8(case.sign) == b'-' {
                arms.insert("minus in *sign");
            }
            let text = float_to_str_text(&mut c);
            let body = match text.split_first() {
                Some((&b'-', rest)) => {
                    arms.insert("minus in the buffer");
                    rest
                }
                _ => &text[..],
            };
            let fixed = case.style as u8 == b'f';
            let (mantissa, exponent) = if fixed {
                (body, &[][..])
            } else {
                let at = body
                    .iter()
                    .rposition(|&b| b == case.style as u8)
                    .unwrap_or_else(|| panic!("seed {seed}: no exponent in {text:?}"));
                (&body[..at], &body[at + 1..])
            };
            let point = mantissa.iter().position(|&b| b == b'.');
            if fixed && point.unwrap_or(mantissa.len()) >= 163 {
                arms.insert("163 integer digits");
            }
            if point.is_none() && case.prec == 0 {
                arms.insert("no point");
            }
            if point.is_none() && case.trim != 0 && (case.prec as i32) > 0 {
                arms.insert("point trimmed");
            }
            let leading_nine = x.is_normal() && format!("{:e}", x.abs()).starts_with('9');
            if leading_nine && (!fixed || x.abs() >= 1.0) && mantissa.first() == Some(&b'1') {
                arms.insert("carry out of the first digit");
            }
            match exponent {
                [] => {}
                [b'+', b'0', b'0'] => {
                    arms.insert("exponent +00");
                }
                [b'+', b'0', _] => {
                    arms.insert("exponent +0d");
                }
                [b'+', ..] => {
                    arms.insert("exponent +dd");
                }
                [b'-', b'0', _] => {
                    arms.insert("exponent -0d");
                }
                [b'-', ..] => {
                    arms.insert("exponent -dd");
                }
                _ => panic!("seed {seed}: exponent {exponent:?}"),
            }
        }
        for head in FLOAT_TO_STR_HEADS {
            assert!(heads.contains(&head), "loop head {head:#x} never looped");
        }
        for arm in [
            "minus in *sign",
            "minus in the buffer",
            "163 integer digits",
            "no point",
            "point trimmed",
            "carry out of the first digit",
            "exponent +00",
            "exponent +0d",
            "exponent +dd",
            "exponent -0d",
            "exponent -dd",
        ] {
            assert!(
                arms.contains(arm),
                "arm never reached: {arm} (seen {arms:?})"
            );
        }
    }

    /// Each head, and whether an unwinding event may land there: only
    /// event checks that carry on (`RoundDigits`, `IntToStr`) follow the last
    /// three, while after the others `__fixdfsi`, `__divdf3` or `fmod`
    /// would unwind mid-call (this function has no resume entries).
    pub(crate) const FLOAT_TO_STR_EVENT_HEADS: [(u32, bool); 7] = [
        (FLOAT_TO_STR_HEAD_INT_DIGITS, false),
        (FLOAT_TO_STR_HEAD_REVERSE, false),
        (FLOAT_TO_STR_HEAD_SCALE, false),
        (FLOAT_TO_STR_HEAD_FRACTION, false),
        (FLOAT_TO_STR_HEAD_PAD, true),
        (FLOAT_TO_STR_HEAD_SHIFT, true),
        (FLOAT_TO_STR_HEAD_TRIM, true),
    ];

    /// 0.00314159 as `%.4e` loops at the scaling and fraction heads;
    /// 1234.5 as a trimmed `%.6f` at the others.
    pub(crate) fn float_to_str_event_case(head: u32) -> FloatToStrCase {
        let scaled = matches!(head, FLOAT_TO_STR_HEAD_SCALE | FLOAT_TO_STR_HEAD_FRACTION);
        FloatToStrCase {
            x: (if scaled { 0.003_141_59f64 } else { 1234.5 }).to_bits(),
            prec: if scaled { 4 } else { 6 },
            style: if scaled { 0x65 } else { 0x66 },
            trim: if scaled { 0 } else { 1 },
            sign: FLOAT_TO_STR_TEST_SIGN,
        }
    }

    /// The first event due exactly at the first back-edge check of head
    /// `seed % 7` (found by a dry run of the generated body): unwinding,
    /// delivered or off by `seed / 7`, never unwinding where a resumable
    /// callee would come next.
    pub(crate) fn float_to_str_event_setup(c: &mut Cpu, seed: u32) -> Events {
        let (head, unwind_ok) = FLOAT_TO_STR_EVENT_HEADS[(seed % 7) as usize];
        let case = float_to_str_event_case(head);
        let mut dry = fresh();
        float_to_str_setup(&mut dry, seed, case);
        event_at(&mut dry, FLOAT_TO_STR_ENTRY, 0, 2);
        let start = dry.cycles;
        let at = float_to_str_check_sites(&mut dry)
            .into_iter()
            .find(|s| s.0 == head)
            .unwrap_or_else(|| panic!("head {head:#x} never checked"))
            .1
            - start;
        float_to_str_setup(c, seed, case);
        let mode = if unwind_ok {
            seed / 7 % 3
        } else {
            1 + seed / 7 % 2
        };
        event_at(c, FLOAT_TO_STR_ENTRY, at, mode)
    }

    driven!(float_to_str_gen_driven, FLOAT_TO_STR_GENERATED);

    driven!(float_to_str_hand_driven, vfprintf_float_to_str);

    /// Events at each of the seven loop heads in turn.
    #[test]
    fn vfprintf_float_to_str_events() {
        check_events(
            float_to_str_gen_driven,
            float_to_str_hand_driven,
            84,
            &float_to_str_event_setup,
        );
    }

    // Cycle totals, from the generated block charges: prologue 15; lock 30
    // and the last unlock 20 (`__malloc_lock`/`__malloc_unlock` with their
    // syscall stubs); nested in the fallback malloc the lock is 24 and its
    // unlock 10, so `_malloc_r` costs its own case's total less 16 (top
    // split 139 -> 123, exact small bin 101 -> 85, extend then split
    // 164 -> 148, extend still short 153 -> 137); the `_free_r` fake 3;
    // `memcpy`'s byte loop 13 + 7 n. Common parts: entry to the grow test
    // 64 (61 with the short `request2size` arm), split join 1, split
    // without remainder 33 and with one 44 (incl. the free and the unlock),
    // return 12. Inline copies: 9 / 17 / 25 / 25 + last pair + 9 cycles for
    // 3 / 5 / 7 / 9 words.

    // ------------------------------------------------------------ fixtures

    /// The reent the Bignum tests pass: the libc tests' reent, which
    /// `heap_init` wires for the real heap.
    pub(crate) const MPREC_T_REENT: u32 = REENT_3;

    /// The 16 bucket heads of `_freelist`.
    pub(crate) const MPREC_T_HEADS: u32 = DATA + 0x508;

    /// Free Bigints, MPREC_T_POOL_PER_K of each k < MPREC_T_POOL_KS, at
    /// addresses 8 mod 16 (so a `memcpy` from `sign` on is bytewise).
    pub(crate) const MPREC_T_POOL: u32 = DATA + 0x1008;

    pub(crate) const MPREC_T_POOL_KS: u32 = 8;

    pub(crate) const MPREC_T_POOL_PER_K: u32 = 4;

    /// Operand Bigints.
    pub(crate) const MPREC_T_A: u32 = DATA + 0x8008;

    pub(crate) const MPREC_T_B: u32 = DATA + 0x8408;

    /// `int` outputs (`*e` here, `*bits` at +0x14).
    pub(crate) const MPREC_T_OUT: u32 = DATA + 0x9008;

    /// The fake `_calloc_r`'s arena and its control words: the gate, the
    /// next block, the allocations left before it returns NULL.
    pub(crate) const MPREC_T_ARENA: u32 = DATA + 0x2_0008;

    pub(crate) const MPREC_T_CALLOC: u32 = DATA + 0xf_f000;

    pub(crate) const MPREC_T_CALLOC_NEXT: u32 = MPREC_T_CALLOC + 4;

    pub(crate) const MPREC_T_CALLOC_LEFT: u32 = MPREC_T_CALLOC + 8;

    pub(crate) const MPREC_T_CALLOC_MAGIC: u32 = 0x6d70_7263;

    /// Cycles the fake `_calloc_r` charges.
    pub(crate) const MPREC_T_CALLOC_COST: u64 = 9;

    /// `_Balloc` from a populated bucket (8 + 6 + 3 + 3 + 5).
    pub(crate) const MPREC_T_BALLOC_HIT: u64 = 25;

    /// `_Bfree` of a Bigint (2 + 9 + 2).
    pub(crate) const MPREC_T_BFREE: u64 = 13;

    /// Gated `_calloc_r` (slot 0x4224a0): zeroed blocks from the arena at a
    /// fixed cost, NULL once the fixture's allocation count is used up.
    pub(crate) fn mprec_t_fake_calloc_r(c: &mut Cpu) {
        if c.bus.read32(MPREC_T_CALLOC) != MPREC_T_CALLOC_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(mprec_t_fake_calloc_r),
                ee::s15::f_004224a0__generated,
            );
        }
        let size = (c.g[A1][0] as u32).wrapping_mul(c.g[A2][0] as u32);
        let left = c.bus.read32(MPREC_T_CALLOC_LEFT);
        let block = if left == 0 {
            0
        } else {
            c.bus.write32(MPREC_T_CALLOC_LEFT, left - 1);
            let block = c.bus.read32(MPREC_T_CALLOC_NEXT);
            for i in 0..size {
                c.bus.write8(block + i, 0);
            }
            c.bus
                .write32(MPREC_T_CALLOC_NEXT, ((block + size + 0x1f) & !0xf) | 8);
            block
        };
        c.g[V0][0] = block as u64;
        c.cycles += MPREC_T_CALLOC_COST;
        ret(c);
    }

    /// Arms the fake `_calloc_r` on this machine for `successes` blocks.
    pub(crate) fn mprec_t_arm_calloc(c: &mut Cpu, successes: u32) {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_004224A0),
            mprec_t_fake_calloc_r,
            fakes::prev_cell(mprec_t_fake_calloc_r),
        );
        c.bus.write32(MPREC_T_CALLOC, MPREC_T_CALLOC_MAGIC);
        c.bus.write32(MPREC_T_CALLOC_NEXT, MPREC_T_ARENA);
        c.bus.write32(MPREC_T_CALLOC_LEFT, successes);
    }

    /// The bucket heads, each filled from the pool unless its bit is set in
    /// `empty`. Pool Bigints carry junk in `sign`, `wds` and `x[]`.
    pub(crate) fn mprec_t_pool(c: &mut Cpu, r: &mut Rng, empty: u32) {
        for k in 0..FREELIST_HEADS as u32 {
            c.bus.write32(MPREC_T_HEADS + 4 * k, 0);
        }
        let mut at = MPREC_T_POOL;
        for k in 0..MPREC_T_POOL_KS {
            let maxwds = 1u32 << k;
            let stride = (BIGINT_X + 4 * maxwds + 0xf) & !0xf;
            let mut head = 0;
            for _ in 0..MPREC_T_POOL_PER_K {
                c.bus.write32(at + BIGINT_NEXT, head);
                c.bus.write32(at + BIGINT_K, k);
                c.bus.write32(at + BIGINT_MAXWDS, maxwds);
                c.bus.write32(at + BIGINT_SIGN, r.next_u32() | 1);
                c.bus.write32(at + BIGINT_WDS, r.next_u32() | 1);
                for i in 0..maxwds {
                    c.bus
                        .write32(at + BIGINT_X + 4 * i, r.next_u32() | 0x0101_0101);
                }
                head = at;
                at += stride;
            }
            if empty & (1 << k) == 0 {
                c.bus.write32(MPREC_T_HEADS + 4 * k, head);
            }
        }
    }

    /// The Bignum test machine: scrambled registers; `_calloc_r` the fake
    /// with `Some(successes)`, else the real one on the libc tests' heap;
    /// `r->_p5s = 0`; the bucket heads (when `heads`) filled from the pool
    /// except the buckets in `empty`. Sets `a0 = r`.
    pub(crate) fn mprec_t_machine(
        c: &mut Cpu,
        r: &mut Rng,
        calloc: Option<u32>,
        heads: bool,
        empty: u32,
    ) {
        match calloc {
            Some(successes) => {
                scramble(c, r);
                mprec_t_arm_calloc(c, successes);
            }
            None => heap_init(c, r),
        }
        c.bus.write32(MPREC_T_REENT + REENT_P5S, 0);
        let list = if heads { MPREC_T_HEADS } else { 0 };
        c.bus.write32(MPREC_T_REENT + REENT_FREELIST, list);
        if heads {
            mprec_t_pool(c, r, empty);
        }
        c.g[A0][0] = MPREC_T_REENT as u64;
    }

    /// A Bigint at `at`: size class `k`, `sign`, the words `x`; junk in
    /// `next` and in the two words past `wds`.
    pub(crate) fn mprec_t_bigint(c: &mut Cpu, r: &mut Rng, at: u32, k: u32, sign: u32, x: &[u32]) {
        c.bus.write32(at + BIGINT_NEXT, r.next_u32());
        c.bus.write32(at + BIGINT_K, k);
        c.bus.write32(at + BIGINT_MAXWDS, 1 << k);
        c.bus.write32(at + BIGINT_SIGN, sign);
        c.bus.write32(at + BIGINT_WDS, x.len() as u32);
        for (i, w) in x.iter().enumerate() {
            c.bus.write32(at + BIGINT_X + 4 * i as u32, *w);
        }
        for i in x.len()..x.len() + 2 {
            c.bus
                .write32(at + BIGINT_X + 4 * i as u32, r.next_u32() | 1);
        }
    }

    /// A data word: 0, 1, 0xffff, 0x1_0000, all ones, the top bit, the bits
    /// below it, or random.
    pub(crate) fn mprec_t_word(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => 0xffff,
            3 => 0x1_0000,
            4 => u32::MAX,
            5 => 0x8000_0000,
            6 => 0x7fff_ffff,
            _ => r.next_u32(),
        }
    }

    /// `n` data words with a non-zero top word.
    pub(crate) fn mprec_t_words(r: &mut Rng, n: usize) -> Vec<u32> {
        let mut x: Vec<u32> = (0..n).map(|_| mprec_t_word(r)).collect();
        if x[n - 1] == 0 {
            x[n - 1] = r.next_u32() | 1;
        }
        x
    }

    /// `schedule`, with the first event due `offset` cycles after the entry
    /// (event modes only).
    pub(crate) fn mprec_t_schedule(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        entry: u32,
        offset: u64,
    ) -> Events {
        let mode = schedule(c, r, seed, entry);
        if mode != Events::Off {
            c.next_event = c.cycles + offset;
        }
        mode
    }

    thread_local! {
        /// The `pc` of each event delivered on this test thread, in order.
        static MPREC_T_DELIVERED: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Event hook: note where the event is delivered, then deliver it.
    pub(crate) fn mprec_t_record_event(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < crate::difftest::CYCLE_BUDGET,
            "cycle budget exceeded at {:#x}: runaway on test data",
            c.pc
        );
        MPREC_T_DELIVERED.with(|v| v.borrow_mut().push(c.pc));
        (ssx3_ps2::platform::HOOKS.event)(c)
    }

    /// `f` run as the trampoline runs it (`difftest::events::drive`),
    /// returning the `pc`s it was re-entered at after unwinds.
    pub(crate) fn mprec_t_drive(c: &mut Cpu, f: GuestFn) -> Vec<u32> {
        let mut resumes = Vec::new();
        f(c);
        for _ in 0..10_000 {
            if c.pc == crate::difftest::RA {
                return resumes;
            }
            assert!(
                c.pc & UNWIND != 0,
                "stopped at {:#x} without an unwind",
                c.pc
            );
            c.pc &= !UNWIND;
            if event_due(c) && c.event() {
                continue;
            }
            resumes.push(c.pc);
            f(c);
        }
        panic!("no return after 10000 re-entries (pc {:#x})", c.pc);
    }

    /// For every event seed of `setup`: the generated and hand bodies
    /// deliver their first event at the same `pc`, which is `expected(seed)`
    /// when that is `Some`, and are re-entered at the same `pc`s. Returns
    /// the re-entry `pc`s over all seeds.
    pub(crate) fn mprec_t_event_reach(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
        expected: &dyn Fn(u32) -> Option<u32>,
    ) -> Vec<u32> {
        let mut all = Vec::new();
        for seed in 0..seeds {
            let mut runs = Vec::new();
            for f in [generated, hand] {
                let mut c = fresh();
                if setup(&mut c, seed) == Events::Off {
                    break;
                }
                c.hooks.event = mprec_t_record_event;
                MPREC_T_DELIVERED.with(|v| v.borrow_mut().clear());
                let resumes = mprec_t_drive(&mut c, f);
                let first = MPREC_T_DELIVERED.with(|v| v.borrow().first().copied());
                runs.push((first, resumes));
            }
            if runs.is_empty() {
                continue;
            }
            assert_eq!(
                runs[0], runs[1],
                "seed {seed}: (first event, re-entries), generated vs hand"
            );
            if let Some(head) = expected(seed) {
                assert_eq!(
                    runs[1].0,
                    Some(head),
                    "seed {seed}: first event not at {head:#x}"
                );
            }
            all.extend(runs[1].1.iter().copied());
        }
        all
    }

    // ------------------------------------------------------------ _Balloc

    /// `_Balloc(r, k)`: the bucket populated, empty, or no heads yet;
    /// every fake allocation succeeding, the first or the second failing,
    /// or the real heap; k from 0 to 7.
    pub(crate) fn balloc_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x0510 ^ (seed as u64) << 20);
        let list = seed % 3;
        let alloc = seed / 3 % 4;
        let k = seed / 12 % MPREC_T_POOL_KS;
        let calloc = match alloc {
            0 => Some(u32::MAX),
            1 => Some(0),
            2 => Some(1),
            _ => None,
        };
        let empty = if list == 1 { 1 << k } else { 0 };
        mprec_t_machine(c, &mut r, calloc, list != 2, empty);
        c.g[A1][0] = k as u64;
        c.pc = 0x0042_0510;
    }

    #[test]
    fn balloc_matches() {
        let f = MPREC_T_CALLOC_COST;
        let paths = [
            25,         // bucket hit: 8 + 6 + 3 + 3 + 5
            32 + f,     // bucket empty, new Bigint: 8 + 6 + 9 + F + 1 + 3 + 5
            30 + f,     // bucket empty, its calloc fails: 8 + 6 + 9 + F + 2 + 5
            20 + f,     // no heads, their calloc fails: 8 + 5 + F + 2 + 5
            37 + 2 * f, // no heads: heads, new Bigint: 8 + 5 + F + 6 + 9 + F + 1 + 3 + 5
            35 + 2 * f, // no heads: heads, its calloc fails: 8 + 5 + F + 6 + 9 + F + 2 + 5
        ];
        check_paths(
            ee::s15::f_00420510__generated,
            balloc,
            288,
            &paths,
            &balloc_setup,
        );
    }

    // ----------------------------------------------------------- __multadd

    /// `__multadd(r, b, m, a)` on a Bigint at MPREC_T_A. `case`: 0 no carry
    /// out of the top word, 1 a carry into a spare word, 2 a carry with
    /// `wds == maxwds`, 3 a carry with `wds > maxwds` (both move `b`).
    pub(crate) fn multadd_case(c: &mut Cpu, r: &mut Rng, case: u32, w: u32, m: u32, a: u32) {
        mprec_t_machine(c, r, Some(u32::MAX), true, 0);
        let (k, wds) = match case {
            0 | 1 => (3, 1 + w % 4),
            2 => ([0, 1, 2, 2][w as usize % 4], [1, 2, 4, 4][w as usize % 4]),
            _ => (w % 2, (1 << (w % 2)) + 1),
        };
        let mut x: Vec<u32> = (0..wds).map(|_| mprec_t_word(r)).collect();
        // A small top word never carries out (m <= 125, a <= 0xff); all
        // ones always does (m >= 2).
        x[wds as usize - 1] = if case == 0 {
            r.next_u32() % 0x100
        } else {
            u32::MAX
        };
        let sign = r.next_u32() & 1;
        mprec_t_bigint(c, r, MPREC_T_A, k, sign, &x);
        c.g[A1][0] = MPREC_T_A as u64;
        c.g[A2][0] = sx(m);
        c.g[A3][0] = sx(a);
        c.pc = 0x0042_05f0;
    }

    pub(crate) fn multadd_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x05f0 ^ (seed as u64) << 20);
        let case = seed % 4;
        let w = seed / 4 % 4;
        let (m, a) = if case == 0 {
            (
                [10, 5, 125, 1][(seed / 16 % 4) as usize],
                [0, 9, 0xff][(seed / 64 % 3) as usize],
            )
        } else {
            (
                [10, 0xffff, 2, 25][(seed / 16 % 4) as usize],
                [0, 9, 0x7fff_ffff][(seed / 64 % 3) as usize],
            )
        };
        multadd_case(c, &mut r, case, w, m, a);
    }

    #[test]
    fn multadd_matches() {
        // Prologue 14, 17 per word, carry test 2, epilogue 8; a carry adds
        // 4 + 5; a move adds 16 + `_Balloc` + bytewise `memcpy` of
        // 4 * wds + 8 bytes (10 + 7 per byte) + `_Bfree`.
        let mut paths = Vec::new();
        for w in 1..=4u64 {
            paths.push(24 + 17 * w);
            paths.push(33 + 17 * w);
            let copy = 10 + 7 * (4 * w + 8);
            paths
                .push(14 + 17 * w + 2 + 4 + 16 + MPREC_T_BALLOC_HIT + copy + MPREC_T_BFREE + 5 + 8);
        }
        check_paths_lohi(
            ee::s15::f_004205f0__generated,
            multadd,
            192,
            &paths,
            &multadd_setup,
        );
    }

    driven!(multadd_gen_driven, ee::s15::f_004205f0__generated);

    driven!(multadd_hand_driven, multadd);

    /// Events due at the word loop's first (check at 31) or second (48)
    /// back edge; every case has at least three words.
    #[test]
    fn multadd_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x05f0_e000 ^ (seed as u64) << 20);
            multadd_case(c, &mut r, seed / 3 % 4, 3, 0xffff, 9);
            let offset = [20, 45][(seed / 12 % 2) as usize];
            mprec_t_schedule(c, &mut r, seed, 0x0042_05f0, offset)
        };
        check_events(multadd_gen_driven, multadd_hand_driven, 90, &setup);
        let resumes =
            mprec_t_event_reach(ee::s15::f_004205f0__generated, multadd, 90, &setup, &|_| {
                Some(MULTADD_WORD_LOOP)
            });
        assert!(
            resumes.is_empty(),
            "the checks only deliver; re-entered at {resumes:x?}"
        );
    }

    // --------------------------------------------------------------- __s2b

    // ---------------------------------------------------------- __multiply

    /// `__multiply(r, a, b)` with `wa`/`wb`-word operands. `class`: 0
    /// random words, 1 `b` words with a zero low half, 2 with a zero high
    /// half, 3 all ones, 4 `b` zero. `tight`: each operand in the smallest
    /// size class (so the product needs the next one).
    pub(crate) fn multiply_case(
        c: &mut Cpu,
        r: &mut Rng,
        wa: usize,
        wb: usize,
        class: u32,
        tight: bool,
    ) {
        mprec_t_machine(c, r, Some(u32::MAX), true, 0);
        let (xa, xb): (Vec<u32>, Vec<u32>) = match class {
            0 => (mprec_t_words(r, wa), mprec_t_words(r, wb)),
            1 => (
                mprec_t_words(r, wa),
                (0..wb)
                    .map(|_| r.next_u32() & 0xffff_0000 | 0x1_0000)
                    .collect(),
            ),
            2 => (
                mprec_t_words(r, wa),
                (0..wb).map(|_| r.next_u32() & 0xffff | 1).collect(),
            ),
            3 => (vec![u32::MAX; wa], vec![u32::MAX; wb]),
            _ => (mprec_t_words(r, wa), vec![0; wb]),
        };
        let class_of = |w: usize| {
            if tight {
                (w as u32).next_power_of_two().trailing_zeros()
            } else {
                3
            }
        };
        mprec_t_bigint(c, r, MPREC_T_A, class_of(wa), 0, &xa);
        mprec_t_bigint(c, r, MPREC_T_B, class_of(wb), 0, &xb);
        c.g[A1][0] = MPREC_T_A as u64;
        c.g[A2][0] = MPREC_T_B as u64;
        c.pc = 0x0042_09b0;
    }

    pub(crate) fn multiply_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x09b0 ^ (seed as u64) << 20);
        let wa = 1 + (seed % 4) as usize;
        let wb = 1 + (seed / 4 % 4) as usize;
        multiply_case(c, &mut r, wa, wb, seed / 16 % 5, seed / 80 % 2 == 1);
    }

    /// `__multiply` of all-ones operands (every half digit non-zero, the
    /// top product word non-zero), from the generated block charges.
    pub(crate) fn multiply_ones_cycles(wa: u64, wb: u64) -> u64 {
        let (long, short) = (wa.max(wb), wa.min(wb));
        let swap = if wa < wb { 2 } else { 0 };
        let clear = 2 + 7 * (wa + wb);
        let low = 4 + 4 + 20 * long + 1;
        let high = 3 + 4 + 18 * long + 1;
        let digit = low + high + 4;
        16 + swap + 16 + MPREC_T_BALLOC_HIT + clear + 10 + 1 + short * digit + 1 + (2 + 5 + 1) + 11
    }

    #[test]
    fn multiply_matches() {
        // One-word operands, `b` zero: both halves skipped (4 + 3 + 4),
        // trimmed to zero words (7 + 7 + 2).
        let mut paths = vec![16 + 16 + MPREC_T_BALLOC_HIT + 16 + 10 + 1 + 11 + 1 + 16 + 11];
        for wa in 1..=4 {
            for wb in 1..=4 {
                paths.push(multiply_ones_cycles(wa, wb));
            }
        }
        check_paths_lohi(
            ee::s15::f_004209b0__generated,
            multiply,
            320,
            &paths,
            &multiply_setup,
        );
    }

    driven!(multiply_gen_driven, ee::s15::f_004209b0__generated);

    driven!(multiply_hand_driven, multiply);

    /// 4 x 4 words. All ones: the first event due in the clearing loop
    /// (check at 66), the low-half loop (154; the clearing loop's last at
    /// 108) or the high-half loop (240; the low loop's last at 194). `b`
    /// zero: at the digit loop (137) or the trim loop (178).
    #[test]
    fn multiply_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x09b0_e000 ^ (seed as u64) << 20);
            let (class, offset) =
                [(3, 60), (3, 130), (3, 220), (4, 120), (4, 165)][(seed / 3 % 5) as usize];
            multiply_case(c, &mut r, 4, 4, class, false);
            mprec_t_schedule(c, &mut r, seed, 0x0042_09b0, offset)
        };
        check_events(multiply_gen_driven, multiply_hand_driven, 90, &setup);
        let resumes = mprec_t_event_reach(
            ee::s15::f_004209b0__generated,
            multiply,
            90,
            &setup,
            &|seed| {
                Some(
                    [
                        MULTIPLY_CLEAR_LOOP,
                        MULTIPLY_LOW_LOOP,
                        MULTIPLY_HIGH_LOOP,
                        MULTIPLY_DIGIT_LOOP,
                        MULTIPLY_TRIM_LOOP,
                    ][(seed / 3 % 5) as usize],
                )
            },
        );
        assert!(
            resumes.is_empty(),
            "the checks only deliver; re-entered at {resumes:x?}"
        );
    }

    // ---------------------------------------------------------- __pow5mult

    // ------------------------------------------------------------ __lshift

    // ------------------------------------------------------------- __mdiff

    // --------------------------------------------------------------- __b2d

    /// Top words with known `__hi0bits` costs: 0x8000_0000 (k 0: 21),
    /// 0x0010_0000 (k 11: 29), 1 (k 31: 33).
    pub(crate) const B2D_T_FIXED_TOPS: [u32; 3] = [0x8000_0000, 0x0010_0000, 1];

    /// `__b2d(a, e)` with a `wds`-word Bigint whose top word is `top`.
    pub(crate) fn b2d_case(c: &mut Cpu, r: &mut Rng, top: u32, wds: usize) {
        scramble(c, r);
        let mut x: Vec<u32> = (0..wds).map(|_| mprec_t_word(r)).collect();
        x[wds - 1] = top;
        mprec_t_bigint(c, r, MPREC_T_A, 2, 0, &x);
        c.bus.write32(MPREC_T_OUT, r.next_u32());
        c.g[A0][0] = MPREC_T_A as u64;
        c.g[A1][0] = MPREC_T_OUT as u64;
        c.pc = 0x0042_10e8;
    }

    pub(crate) fn b2d_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x10e8 ^ (seed as u64) << 20);
        let pick = seed % 36;
        // Every leading-zero count 0..=32 (k < 11, k == 11, k > 11), then
        // the fixed tops.
        let top = match pick {
            32 => 0,
            0..=31 => {
                let bit = 1u32 << (31 - pick);
                bit | (r.next_u32() & (bit - 1))
            }
            _ => B2D_T_FIXED_TOPS[(pick - 33) as usize],
        };
        b2d_case(c, &mut r, top, 1 + (seed / 36 % 3) as usize);
    }

    #[test]
    fn b2d_matches() {
        let paths = [
            // k 0: 22 + 21 + 13 (+1 with a word below) + 12 + 10.
            78, 79, //
            // k 11: 22 + 29 + 3 (+2 with a word below) + 3 + 12 + 10.
            79, 81, //
            // k 31: 22 + 33 + 3 (+2) + 3 + 13 (+1 with a second word
            // below) + 10 + 10.
            94, 96, 97,
        ];
        check_paths(ee::s15::f_004210e8__generated, b2d, 216, &paths, &b2d_setup);
    }

    // --------------------------------------------------------------- __d2b

    // ------------------------------------------------------------- __ratio

    /// Seeds for the syscall-glue fixtures (independent digits).
    pub(crate) const SEEDS_4: u32 = 96;

    pub(crate) const TTY_WORD: u32 = TTY_FLAG + TTY_FLAG_OFF;

    /// Fixture base: scrambled machine, cop0 Status from the seed (bit
    /// `0x10000` steers the `sbrk` wait; the low bit steers its `ei`).
    pub(crate) fn glue_machine(c: &mut Cpu, seed: u32, status: u32) -> Rng {
        let mut r = machine(c, seed, 0x4342, 0);
        c.g[T0][0] = status as u64;
        c.mtc0(T0, 12);
        c.g[A0][0] = (r.next_u32() % 0x2000) as u64;
        c.g[A1][0] = (DATA + 0x1000) as u64;
        c.g[A2][0] = (1 + r.next_u32() % 16) as u64;
        for i in 0..16 {
            c.bus.write8((DATA + 0x1000) + i, 0xa0 + (i as u8));
        }
        r
    }

    #[test]
    fn write_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            glue_machine(c, seed, 0);
            let mut r = Rng(0x4368 ^ seed as u64);
            // fd: 0 and 3+ take the `-1` path; 1-2 reach the tty.
            c.g[A0][0] = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3 + r.next_u32() as u64 % 8,
                _ => 1 + r.next_u32() as u64 % 2,
            };
            // Tty already open on odd seeds; even seeds run `TtyInit`.
            let init_path = seed % 2 == 0;
            c.bus.write32(TTY_WORD, (!init_path) as u32);
            // A busy tty makes `TtyWrite` report `-1` at once (its send
            // and poll loops need live Deci2 state).
            c.bus.write32(0x0052_b8dc, (seed % 3 == 0) as u32);
            // Fail the open on every fourth init seed: force the
            // `Deci2Call` inside `sceDeci2Open` (fake call 1; call 0 is
            // `FlushCache`) negative, so `TtyInit` reports failure.
            if init_path && seed % 8 < 4 {
                c.bus.write32(LOG_RESULTS + 4, 0xffff_ffff);
            }
        };
        check_paths(
            ee::s15::f_00424368__generated,
            write,
            SEEDS_4,
            &[17, 49, 84, 1101522],
            &setup,
        );
    }

    #[test]
    fn read_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            glue_machine(c, seed, 0);
            let mut r = Rng(0x43e8 ^ seed as u64);
            // Only fd 0 reaches the tty.
            c.g[A0][0] = match seed % 4 {
                0 => 0,
                1 => 0,
                _ => 1 + r.next_u32() as u64 % 8,
            };
            c.bus.write32(TTY_WORD, (seed % 2) as u32);
            // A zero count makes `TtyRead` return 0 at once (its ring
            // loops need live Deci2 state, which no fixture builds).
            c.g[A2][0] = 0;
            c.bus.write32(0x0052_b8dc, 0);
            // Fail the open on every fourth init seed (same forcing as
            // `write_matches`: the `Deci2Call` result goes negative).
            if seed % 2 == 0 && seed % 8 < 4 {
                c.bus.write32(LOG_RESULTS + 4, 0xffff_ffff);
            }
        };
        check_paths(
            ee::s15::f_004243e8__generated,
            read,
            SEEDS_4,
            &[15, 41, 84, 138],
            &setup,
        );
    }

    #[test]
    fn open_matches() {
        check_paths(
            ee::s15::f_00424460__generated,
            open,
            SEEDS_4,
            &[13],
            &|c, seed| {
                glue_machine(c, seed, 0);
            },
        );
    }

    #[test]
    fn close_matches() {
        check_paths(
            ee::s15::f_00424488__generated,
            close,
            SEEDS_4,
            &[2],
            &|c, seed| {
                glue_machine(c, seed, 0);
            },
        );
    }

    #[test]
    fn lseek_matches() {
        check_paths(
            ee::s15::f_00424498__generated,
            lseek,
            SEEDS_4,
            &[2],
            &|c, seed| {
                glue_machine(c, seed, 0);
            },
        );
    }

    pub(crate) use crate::game::lib::gcc::tests::oc1593_arm;

    pub(crate) use crate::game::lib::gcc::tests::oc1593_hook_all;

    /// `print_f` returns or unwinds; the tail call reaches the 0x421f0c epilogue
    /// with the saved return address. A3 zero and nonzero take both paths.
    #[test]
    fn print_then_tail_421eb0_matches() {
        oc1593_hook_all();
        check(
            ee::s15::f_00421eb0__generated,
            print_then_tail_421eb0,
            200,
            &|c, seed| {
                let _ = machine(c, seed, 0x0042_1eb0, 0);
                c.pc = 0x0042_1eb0;
                oc1593_arm(c, seed % 4 == 0);
                if seed % 2 == 0 {
                    c.g[A3][0] = 0;
                }
                c.bus
                    .write64(crate::difftest::SP, crate::difftest::RA as u64);
            },
        );
    }
}
