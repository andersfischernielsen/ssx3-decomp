//! `src/fe/festatebuyattrib.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x001f_5da0,
        cfe_state_career_stats_show_highlights_page,
        "cFEStateCareerStats_ShowHighlightsPage",
    ),
    (
        0x001f_60e0,
        cfe_state_career_stats_show_race_page,
        "cFEStateCareerStats_ShowRacePage",
    ),
    (
        0x001f_6490,
        cfe_state_career_stats_show_freestyle_page,
        "cFEStateCareerStats_ShowFreestylePage",
    ),
    (
        0x001f_6890,
        c_fe_state_career_stats_show_records_page,
        "cFEStateCareerStats_ShowRecordsPage",
    ),
];

// ---------------------------------------------------------------------------
// Callees (same-shard direct calls; cross-shard ones stay `call_ptr`s).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// UI widget event handlers.

// ---------------------------------------------------------------------------
// `cFEStateBuyAttrib_OnWidgetCreated` (0x001f4910).
//
// `int cFEStateBuyAttrib::OnWidgetCreated(self, UIWidget* w)`: install the
// created widget into the state's slots by its id.

// ---------------------------------------------------------------------------
// Buy attributes screen.

// Format strings and callees of the buy-attrib screens (the generated bodies'
// addresses): sprintf 0x417828, StrHash 0x317670, UIScreen_FindObject 0x39d860,
// UIText_SetAsciiString 0x3a0c50, int to string 0x198af0.

// Offsets of the 0x54-byte riders-best record copied to `sp + 0x70`.
pub(crate) const SC_REC: u32 = 0x70;

/// `sprintf(buf, fmt, ...)` (0x417828) returning to `ret`.
pub(crate) fn sc_sprintf(c: &mut Cpu, ret: u32) -> crate::call::Flow {
    call_ptr(c, 0x0041_7828, ret)
}

/// `cFEStateCareerStats_SetText(self, name, text)` (0x1f6840).
pub(crate) fn sc_set_text(c: &mut Cpu, ret: u32) -> crate::call::Flow {
    call_ptr(c, 0x001f_6840, ret)
}

pub(crate) fn sc_add(c: &Cpu, reg: usize, off: u32) -> u64 {
    sx((c.g[reg][0] as u32).wrapping_add(off))
}

pub(crate) fn sc_sub(c: &Cpu, reg: usize, off: u32) -> u64 {
    sx((c.g[reg][0] as u32).wrapping_sub(off))
}

/// One text row, the record at `sp + 0x70 + ..` has `n > 0`: format `n`
/// with `fmt`, set the value text, look up the rider name (`s3`, id in `s1`)
/// and set the name text. `name_a`/`name_b` set the label address registers.
pub(crate) fn sc_row_positive(
    c: &mut Cpu,
    cycles: u64,
    fmt: u32,
    rets: [u32; 5],
    name_a: &dyn Fn(&mut Cpu),
    name_b: &dyn Fn(&mut Cpu),
) -> crate::call::Flow {
    c.cycles += cycles;
    c.g[A1][0] = 0x4a0000;
    c.g[A0][0] = c.g[SP][0];
    c.g[A1][0] = sc_add(c, A1, fmt);
    sc_sprintf(c, rets[0])?;
    name_a(c);
    c.g[A2][0] = c.g[SP][0];
    c.g[A0][0] = c.g[S2][0];
    sc_set_text(c, rets[1])?;
    sc_name_and_set(c, rets[2], rets[3], rets[4], name_b)
}

/// The shared tail of a positive row: rider name lookup, format, set text.
pub(crate) fn sc_name_and_set(
    c: &mut Cpu,
    ret_name: u32,
    ret_fmt: u32,
    ret_set: u32,
    name_b: &dyn Fn(&mut Cpu),
) -> crate::call::Flow {
    c.g[S0][0] = 0x4a0000;
    c.g[A1][0] = c.g[S1][0];
    c.g[S0][0] = sc_add(c, S0, 0x23c0);
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, 0x0014_4c60, ret_name)?;
    c.g[A1][0] = c.g[S0][0];
    c.g[A2][0] = c.g[V0][0];
    c.g[A0][0] = c.g[SP][0];
    sc_sprintf(c, ret_fmt)?;
    name_b(c);
    c.g[A0][0] = c.g[S2][0];
    c.g[A2][0] = c.g[SP][0];
    sc_set_text(c, ret_set)
}

/// One text row with `n <= 0`: "none" placeholders for both texts.
pub(crate) fn sc_row_empty(
    c: &mut Cpu,
    cycles: u64,
    rets: [u32; 2],
    name_a: &dyn Fn(&mut Cpu),
    name_b: &dyn Fn(&mut Cpu),
) -> crate::call::Flow {
    c.cycles += cycles;
    c.g[A2][0] = 0x4a0000;
    name_a(c);
    c.g[A2][0] = sc_add(c, A2, 0x2108);
    c.g[A0][0] = c.g[S2][0];
    sc_set_text(c, rets[0])?;
    c.g[A2][0] = 0x4a0000;
    name_b(c);
    c.g[A2][0] = sc_add(c, A2, 0x2168);
    c.g[A0][0] = c.g[S2][0];
    sc_set_text(c, rets[1])
}

/// Row prologue: `a2` holds `n`; load the rider id into `s1` and branch.
pub(crate) fn sc_row(
    c: &mut Cpu,
    pre_cycles: u64,
    id_off: u32,
    positive: &dyn Fn(&mut Cpu) -> crate::call::Flow,
    empty: &dyn Fn(&mut Cpu) -> crate::call::Flow,
) -> crate::call::Flow {
    c.cycles += pre_cycles;
    let none = (c.g[A2][0] as i64) <= 0;
    c.g[S1][0] = c.lw(sp(c).wrapping_add(id_off));
    if none {
        empty(c)
    } else {
        positive(c)
    }
}

/// `void cFEStateCareerStats_ShowRecordsPage(cFEStateCareerStats* self)`
/// (0x1f6890): copy the riders-best record of the current character (BE
/// interface 8) to the stack and fill the records page: for each of seven
/// records (and the last "-"/count one) the value text and the name of the
/// rider that holds it ("none" placeholders when the count is 0).
pub fn c_fe_state_career_stats_show_records_page(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 32;
        let frame = Frame::open(c, 0x170);
        frame.save(c, 18, 0x140);
        frame.save(c, 16, 0x160);
        frame.save(c, 19, 0x130);
        frame.save(c, 17, 0x150);
        frame.save(c, 20, 0x120);
        frame.save(c, 21, 0x110);
        frame.save(c, 22, 0x100);
        frame.save(c, 23, 0xf0);
        frame.save(c, 30, 0xe0);
        frame.save_ra(c, 0xd0);
        c.g[S2][0] = c.g[A0][0];
        call_ptr(c, 0x0014_dc80, 0x001f_68c4)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x0014_dd58, 0x001f_68d0)?;
        c.g[S3][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dc80, 0x001f_68d8)?;
        c.g[A1][0] = 8;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dd58, 0x001f_68e4)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = 0;
        call_ptr(c, 0x0014_a080, 0x001f_68f0)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x0015_5288, 0x001f_6900)?;
        c.g[V1][0] = c.g[V0][0];
        c.g[V0][0] = c.g[V1][0] & 7;
        let aligned = c.g[V0][0] == 0;
        c.g[A0][0] = sc_add(c, SP, SC_REC);
        // Copy the first 0x40 bytes of the record.
        c.cycles += 7;
        c.g[V0][0] = sc_add(c, V1, 0x40);
        c.g[S0][0] = 0x4a0000;
        c.g[S4][0] = 0x470000;
        c.g[S5][0] = 0x470000;
        c.g[S6][0] = 0x470000;
        c.g[S7][0] = 0x4a0000;
        c.g[FP][0] = 0x470000;
        if !aligned {
            loop {
                c.cycles += 19;
                let (src, dst) = (c.g[V1][0] as u32, c.g[A0][0] as u32);
                for (k, reg) in [5usize, 6, 7, 8].into_iter().enumerate() {
                    let o = 8 * k as u32;
                    c.ldl(reg, src.wrapping_add(o + 7));
                    c.ldr(reg, src.wrapping_add(o));
                }
                for (k, reg) in [5usize, 6, 7, 8].into_iter().enumerate() {
                    let o = 8 * k as u32;
                    c.sdl(reg, dst.wrapping_add(o + 7));
                    c.sdr(reg, dst.wrapping_add(o));
                }
                c.g[V1][0] = sc_add(c, V1, 0x20);
                let again = c.g[V1][0] != c.g[V0][0];
                c.g[A0][0] = sc_add(c, A0, 0x20);
                if !again {
                    c.cycles += 2;
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x001f_692c);
                }
            }
        } else {
            loop {
                c.cycles += 11;
                let (src, dst) = (c.g[V1][0] as u32, c.g[A0][0] as u32);
                c.g[A1][0] = c.ld(src);
                c.g[A2][0] = c.ld(src.wrapping_add(8));
                c.g[A3][0] = c.ld(src.wrapping_add(0x10));
                c.g[T0][0] = c.ld(src.wrapping_add(0x18));
                c.sd(dst, c.g[A1][0]);
                c.sd(dst.wrapping_add(8), c.g[A2][0]);
                c.sd(dst.wrapping_add(0x10), c.g[A3][0]);
                c.sd(dst.wrapping_add(0x18), c.g[T0][0]);
                c.g[V1][0] = sc_add(c, V1, 0x20);
                let again = c.g[V1][0] != c.g[V0][0];
                c.g[A0][0] = sc_add(c, A0, 0x20);
                if !again {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x001f_699c);
                }
            }
        }
        // The last 0x14 bytes.
        c.cycles += 13;
        let (src, dst) = (c.g[V1][0] as u32, c.g[A0][0] as u32);
        c.ldl(2, src.wrapping_add(7));
        c.ldr(2, src);
        c.ldl(5, src.wrapping_add(0xf));
        c.ldr(5, src.wrapping_add(8));
        c.g[A2][0] = c.lw(src.wrapping_add(0x10));
        c.sdl(2, dst.wrapping_add(7));
        c.sdr(2, dst);
        c.sdl(5, dst.wrapping_add(0xf));
        c.sdr(5, dst.wrapping_add(8));
        c.sw(dst.wrapping_add(0x10), c.g[A2][0]);
        c.g[A2][0] = c.lw(sp(c).wrapping_add(SC_REC));

        // Row 1 (n at +0x70, id +0x74).
        sc_row(
            c,
            0,
            0x74,
            &|c| {
                sc_row_positive(
                    c,
                    23,
                    0x2138,
                    [
                        0x001f_6a0c,
                        0x001f_6a1c,
                        0x001f_6a30,
                        0x001f_6a40,
                        0x001f_6a50,
                    ],
                    &|c| c.g[A1][0] = sc_add(c, S0, 0x23b8),
                    &|c| c.g[A1][0] = sc_sub(c, S4, 0xc48),
                )
            },
            &|c| {
                sc_row_empty(
                    c,
                    11,
                    [0x001f_6a6c, 0x001f_6a80],
                    &|c| c.g[A1][0] = sc_add(c, S0, 0x23b8),
                    &|c| c.g[A1][0] = sc_sub(c, S4, 0xc48),
                )
            },
        )?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0x98));
        // Row 2 (n +0x98, id +0x9c).
        sc_row(
            c,
            2,
            0x9c,
            &|c| {
                sc_row_positive(
                    c,
                    23,
                    0x23c8,
                    [
                        0x001f_6a9c,
                        0x001f_6aac,
                        0x001f_6ac0,
                        0x001f_6ad0,
                        0x001f_6ae0,
                    ],
                    &|c| c.g[A1][0] = sc_sub(c, S5, 0xc38),
                    &|c| c.g[A1][0] = sc_sub(c, S6, 0xc28),
                )
            },
            &|c| {
                sc_row_empty(
                    c,
                    11,
                    [0x001f_6afc, 0x001f_6b10],
                    &|c| c.g[A1][0] = sc_sub(c, S5, 0xc38),
                    &|c| c.g[A1][0] = sc_sub(c, S6, 0xc28),
                )
            },
        )?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0x78));
        // Row 3 (n +0x78, id +0x7c).
        sc_row(
            c,
            2,
            0x7c,
            &|c| {
                sc_row_positive(
                    c,
                    23,
                    0x2138,
                    [
                        0x001f_6b2c,
                        0x001f_6b3c,
                        0x001f_6b50,
                        0x001f_6b60,
                        0x001f_6b70,
                    ],
                    &|c| c.g[A1][0] = sc_add(c, S7, 0x23d0),
                    &|c| c.g[A1][0] = sc_sub(c, FP, 0xc10),
                )
            },
            &|c| {
                sc_row_empty(
                    c,
                    11,
                    [0x001f_6b8c, 0x001f_6ba0],
                    &|c| c.g[A1][0] = sc_add(c, S7, 0x23d0),
                    &|c| c.g[A1][0] = sc_sub(c, FP, 0xc10),
                )
            },
        )?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0x80));
        // Row 4 (n +0x80, id +0x84).
        sc_row(
            c,
            2,
            0x84,
            &|c| {
                sc_row_positive(
                    c,
                    25,
                    0x2138,
                    [
                        0x001f_6bbc,
                        0x001f_6bd0,
                        0x001f_6be4,
                        0x001f_6bf4,
                        0x001f_6c08,
                    ],
                    &|c| {
                        c.g[T0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, T0, 0xc00);
                    },
                    &|c| {
                        c.g[V0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, V0, 0xbf0);
                    },
                )
            },
            &|c| {
                sc_row_empty(
                    c,
                    13,
                    [0x001f_6c28, 0x001f_6c40],
                    &|c| {
                        c.g[A3][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, A3, 0xc00);
                    },
                    &|c| {
                        c.g[T0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, T0, 0xbf0);
                    },
                )
            },
        )?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0x88));
        // Row 5 (n +0x88, id +0x8c).
        sc_row(
            c,
            2,
            0x8c,
            &|c| {
                sc_row_positive(
                    c,
                    25,
                    0x2138,
                    [
                        0x001f_6c5c,
                        0x001f_6c70,
                        0x001f_6c84,
                        0x001f_6c94,
                        0x001f_6ca8,
                    ],
                    &|c| {
                        c.g[V0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, V0, 0xbd8);
                    },
                    &|c| {
                        c.g[A2][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, A2, 0xbc8);
                    },
                )
            },
            &|c| {
                sc_row_empty(
                    c,
                    13,
                    [0x001f_6cc8, 0x001f_6ce0],
                    &|c| {
                        c.g[A3][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, A3, 0xbd8);
                    },
                    &|c| {
                        c.g[T0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, T0, 0xbc8);
                    },
                )
            },
        )?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0xa0));
        // Row 6 (n +0xa0, id +0xa4): a percentage, n * 0.01 through 0x413af8.
        sc_row(
            c,
            2,
            0xa4,
            &|c| {
                c.cycles += 32;
                c.mtc1(6, 0);
                c.cvt_s_w(0, 0);
                c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5548));
                c.g[S0][0] = 0x470000;
                c.g[S0][0] = sc_sub(c, S0, 0xbb0);
                c.mul_s(12, 0, 12);
                call_ptr(c, 0x0041_3af8, 0x001f_6d08)?;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = c.g[V0][0];
                sc_sprintf(c, 0x001f_6d18)?;
                c.g[V0][0] = 0x470000;
                c.g[A2][0] = c.g[SP][0];
                c.g[A1][0] = sc_sub(c, V0, 0xba0);
                c.g[A0][0] = c.g[S2][0];
                sc_set_text(c, 0x001f_6d2c)?;
                sc_name_and_set(c, 0x001f_6d40, 0x001f_6d50, 0x001f_6d64, &|c| {
                    c.g[A2][0] = 0x470000;
                    c.g[A1][0] = sc_sub(c, A2, 0xb90);
                })
            },
            &|c| {
                sc_row_empty(
                    c,
                    13,
                    [0x001f_6d84, 0x001f_6d9c],
                    &|c| {
                        c.g[A3][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, A3, 0xba0);
                    },
                    &|c| {
                        c.g[T0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, T0, 0xb90);
                    },
                )
            },
        )?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0xa8));
        // Row 7 (n +0xa8, id +0xac).
        sc_row(
            c,
            2,
            0xac,
            &|c| {
                c.cycles += 25;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sc_add(c, A1, 0x23c8);
                sc_sprintf(c, 0x001f_6db8)?;
                c.g[V0][0] = 0x4a0000;
                c.g[A2][0] = c.g[SP][0];
                c.g[A1][0] = sc_add(c, V0, 0x23d8);
                c.g[A0][0] = c.g[S2][0];
                sc_set_text(c, 0x001f_6dcc)?;
                c.g[S0][0] = 0x4a0000;
                c.g[A0][0] = c.g[S3][0];
                c.g[S0][0] = sc_add(c, S0, 0x23c0);
                c.g[A1][0] = c.g[S1][0];
                call_ptr(c, 0x0014_4c60, 0x001f_6de0)?;
                c.g[A2][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[SP][0];
                sc_sprintf(c, 0x001f_6df0)?;
                c.g[A2][0] = 0x470000;
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = sc_sub(c, A2, 0xb80);
                c.g[A2][0] = c.g[SP][0];
                sc_set_text(c, 0x001f_6e04)
            },
            &|c| {
                sc_row_empty(
                    c,
                    13,
                    [0x001f_6e24, 0x001f_6e3c],
                    &|c| {
                        c.g[A3][0] = 0x4a0000;
                        c.g[A1][0] = sc_add(c, A3, 0x23d8);
                    },
                    &|c| {
                        c.g[T0][0] = 0x470000;
                        c.g[A1][0] = sc_sub(c, T0, 0xb80);
                    },
                )
            },
        )?;
        c.g[V0][0] = 0x470000;
        // Last row: set the title text, then the "n" / "-" text.
        c.cycles += 15;
        c.g[A0][0] = sc_sub(c, V0, 0xb70);
        call_ptr(c, 0x0031_7670, 0x001f_6e48)?;
        c.g[A0][0] = c.lw(p_off(c.g[S2][0], 0x40));
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x001f_6e54)?;
        c.g[A1][0] = 0x470000;
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = sc_sub(c, A1, 0xb58);
        call_ptr(c, 0x0031_7670, 0x001f_6e64)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x003a_1000, 0x001f_6e70)?;
        c.g[A2][0] = c.lw(sp(c).wrapping_add(0x90));
        let none = (c.g[A2][0] as i64) <= 0;
        c.g[A1][0] = 0x4a0000;
        if none {
            c.cycles += 4;
            c.g[V0][0] = 0x4a0000;
            c.g[V1][0] = c.lhu(sc_add(c, V0, 0x2108) as u32);
            let buf = sp(c);
            c.sh(buf, c.g[V1][0]);
        } else {
            c.cycles += 5;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = sc_add(c, A1, 0x2138);
            sc_sprintf(c, 0x001f_6e88)?;
        }
        c.g[A2][0] = 0x470000;
        c.cycles += 16;
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = sc_sub(c, A2, 0xb40);
        c.g[A2][0] = c.g[SP][0];
        sc_set_text(c, 0x001f_6eb0)?;
        frame.restore(c, 16, 0x160);
        frame.restore(c, 17, 0x150);
        frame.restore(c, 18, 0x140);
        frame.restore(c, 19, 0x130);
        frame.restore(c, 20, 0x120);
        frame.restore(c, 21, 0x110);
        frame.restore(c, 22, 0x100);
        frame.restore(c, 23, 0xf0);
        frame.restore(c, 30, 0xe0);
        frame.restore_ra(c, 0xd0);
        frame.close(c);
        Ok(())
    })
}

pub(crate) fn p_off(a: u64, off: u32) -> u32 {
    (a as u32).wrapping_add(off)
}

/// `void cFEStateCareerStats_ShowHighlightsPage(self)` (0x1f5da0, `setupHighlightsList`):
/// shows or hides the scroll arrows (`self+0x4c` > 0, `+3 < 24`) and fills the three
/// visible rows (`i + scroll`, level = row / 3, step = row % 3): the step's name, the
/// on/off marker from the score interface's current highlight level, the trick name and
/// the required-trick text (or the locked text).
#[allow(unreachable_code, unused_labels, unused_assignments, unused_variables)]
pub fn cfe_state_career_stats_show_highlights_page(c: &mut Cpu) {
    guest(c, |c| {
        'b_1f5e14: {
            'b_1f5e04: {
                c.cycles += 20;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x210));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x200));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x190));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x170), c.g[RA][0]);
                c.g[RA][0] = sx(0x001f5dd4);
                c.g[S2][0] = c.g[A0][0];
                call_ptr(c, 0x0014dc80, 0x001f5dd4)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001f5de0);
                c.g[A1][0] = 0x8;
                call_ptr(c, 0x0014dd58, 0x001f5de0)?;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x160), c.g[V0][0]);
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A0][0] = c.g[S2][0];
                if t {
                    break 'b_1f5e04;
                } else {
                    c.cycles += 5;
                    c.g[A1][0] = 0x470000;
                    c.g[RA][0] = sx(0x001f5dfc);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd98));
                    call_ptr(c, 0x0039e948, 0x001f5dfc)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                    if t {
                        break 'b_1f5e14;
                    } else {
                        break 'b_1f5e04;
                    }
                }
            }
            c.cycles += 4;
            c.g[A1][0] = 0x470000;
            c.g[RA][0] = sx(0x001f5e10);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd98));
            call_ptr(c, 0x0039e8b8, 0x001f5e10)?;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
            break 'b_1f5e14;
        }
        'b_1f5e48: {
            'b_1f5e38: {
                c.cycles += 4;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3));
                c.g[V0][0] = ((c.g[V0][0] as i64) < 24i64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = c.g[S2][0];
                if t {
                    break 'b_1f5e38;
                } else {
                    c.cycles += 5;
                    c.g[A1][0] = 0x470000;
                    c.g[RA][0] = sx(0x001f5e30);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd88));
                    call_ptr(c, 0x0039e948, 0x001f5e30)?;
                    let t = true;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    if t {
                        break 'b_1f5e48;
                    } else {
                        break 'b_1f5e38;
                    }
                }
            }
            c.cycles += 4;
            c.g[A1][0] = 0x470000;
            c.g[RA][0] = sx(0x001f5e44);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd88));
            call_ptr(c, 0x0039e8b8, 0x001f5e44)?;
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
            break 'b_1f5e48;
        }
        c.cycles += 8;
        c.g[V1][0] = 0u64;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x168), c.g[V0][0]);
        c.g[FP][0] = 0x3;
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x16c), c.g[V0][0]);
        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
        'l_1f5e68: loop {
            'b_1f5e74: {
                c.cycles += 3;
                c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                if c.g[FP][0] == 0u64 {
                    break 'b_1f5e74;
                } else {
                    break 'b_1f5e74;
                }
            }
            'b_1f5f7c: {
                'b_1f5f78: {
                    c.cycles += 19;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[S7][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S5][0] = c.g[A2][0];
                    c.div(0, 23, 30);
                    c.g[V0][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2380));
                    c.g[S3][0] = c.lo[0];
                    c.g[S4][0] = c.hi[0];
                    c.g[RA][0] = sx(0x001f5e9c);
                    call_ptr(c, 0x00417828, 0x001f5e9c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x001f5ea8);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x164), 0u64);
                    call_ptr(c, 0x00317670, 0x001f5ea8)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f5eb4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f5eb4)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V1][0] = 0x440000;
                    if t {
                        break 'b_1f5f78;
                    } else {
                        'b_1f5f64: {
                            c.cycles += 32;
                            c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1ba0));
                            c.g[A3][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                            c.g[A0][0] = c.g[S6][0];
                            c.g[V1][0] = 0x4a0000;
                            c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                            c.g[RA][0] = sx(0x001f5ee4);
                            c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2388));
                            call_ptr(c, 0x00417828, 0x001f5ee4)?;
                            c.g[RA][0] = sx(0x001f5eec);
                            c.g[A0][0] = c.g[S6][0];
                            call_ptr(c, 0x00317670, 0x001f5eec)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001f5ef8);
                            c.g[A0][0] = c.g[S0][0];
                            call_ptr(c, 0x003a1000, 0x001f5ef8)?;
                            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                            c.g[V0][0] = 0x470000;
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xd78));
                            c.g[A0][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001f5f10);
                            c.g[A2][0] = c.g[S5][0];
                            call_ptr(c, 0x00417828, 0x001f5f10)?;
                            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                            c.g[V1][0] = 0x470000;
                            c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xd68));
                            c.g[A0][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x001f5f28);
                            c.g[A2][0] = c.g[S5][0];
                            call_ptr(c, 0x00417828, 0x001f5f28)?;
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                            c.g[RA][0] = sx(0x001f5f34);
                            c.g[A1][0] = c.g[S3][0];
                            call_ptr(c, 0x001552b0, 0x001f5f34)?;
                            c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[A1][0] = c.g[S0][0];
                            if t {
                                break 'b_1f5f64;
                            } else {
                                c.cycles += 9;
                                c.g[RA][0] = sx(0x001f5f48);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x0039e948, 0x001f5f48)?;
                                c.g[V0][0] = 0x1;
                                c.g[A1][0] = c.g[S1][0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x164), c.g[V0][0]);
                                c.g[RA][0] = sx(0x001f5f5c);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x0039e8b8, 0x001f5f5c)?;
                                let t = true;
                                c.g[V1][0] = 0x4a0000;
                                if t {
                                    break 'b_1f5f7c;
                                } else {
                                    break 'b_1f5f64;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[RA][0] = sx(0x001f5f6c);
                        c.g[A0][0] = c.g[S2][0];
                        call_ptr(c, 0x0039e8b8, 0x001f5f6c)?;
                        c.g[A1][0] = c.g[S1][0];
                        c.g[RA][0] = sx(0x001f5f78);
                        c.g[A0][0] = c.g[S2][0];
                        call_ptr(c, 0x0039e948, 0x001f5f78)?;
                        break 'b_1f5f78;
                    }
                }
                c.cycles += 1;
                c.g[V1][0] = 0x4a0000;
                break 'b_1f5f7c;
            }
            'b_1f6020: {
                c.cycles += 12;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2390));
                c.g[RA][0] = sx(0x001f5f8c);
                c.g[A2][0] = c.g[S5][0];
                call_ptr(c, 0x00417828, 0x001f5f8c)?;
                c.g[RA][0] = sx(0x001f5f94);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x00317670, 0x001f5f94)?;
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                c.g[RA][0] = sx(0x001f5fa0);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039d860, 0x001f5fa0)?;
                c.g[S0][0] = c.g[V0][0];
                let t = c.g[S0][0] == 0u64;
                c.g[V1][0] = 0x470000;
                if t {
                    break 'b_1f6020;
                } else {
                    c.cycles += 29;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001f5fbc);
                    c.g[A2][0] = 0x8;
                    call_ptr(c, 0x003e6448, 0x001f5fbc)?;
                    c.g[V1][0] = 0x440000;
                    c.g[V0][0] = sx((c.g[S7][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1b40));
                    c.g[T0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x168));
                    c.g[A3][0] = c.lwu(c.g[V0][0] as u32);
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = c.g[V1][0] >> 5;
                    c.g[T0][0] = c.g[T0][0] & c.g[V1][0];
                    c.g[A1][0] = c.g[S6][0];
                    c.g[A3][0] = c.g[A3][0] << 59;
                    c.g[A2][0] = 0x64;
                    c.g[T0][0] = c.g[T0][0] | c.g[A3][0];
                    c.g[RA][0] = sx(0x001f5ffc);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[T0][0]);
                    call_ptr(c, 0x00116950, 0x001f5ffc)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x16c));
                    c.g[V0][0] = 0x470000;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x168));
                    c.g[RA][0] = sx(0x001f6010);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xd58));
                    call_ptr(c, 0x00417828, 0x001f6010)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x16c));
                    c.g[RA][0] = sx(0x001f601c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003a0c50, 0x001f601c)?;
                    c.g[V1][0] = 0x470000;
                    break 'b_1f6020;
                }
            }
            'b_1f60a4: {
                'b_1f60a0: {
                    c.cycles += 12;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xd40));
                    c.g[RA][0] = sx(0x001f6030);
                    c.g[A2][0] = c.g[S5][0];
                    call_ptr(c, 0x00417828, 0x001f6030)?;
                    c.g[RA][0] = sx(0x001f6038);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001f6038)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001f6044);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001f6044)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x164));
                    if t {
                        break 'b_1f60a0;
                    } else {
                        'b_1f6088: {
                            c.cycles += 2;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V1][0] = 0x440000;
                            if t {
                                break 'b_1f6088;
                            } else {
                                c.cycles += 12;
                                c.g[V0][0] = sx((c.g[S7][0] as u32) << 2);
                                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1b40));
                                c.g[A0][0] = c.g[S6][0];
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                c.g[A2][0] = 0x64;
                                c.g[RA][0] = sx(0x001f6074);
                                c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                                call_ptr(c, 0x00116e08, 0x001f6074)?;
                                c.g[A0][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x001f6080);
                                c.g[A1][0] = c.g[S6][0];
                                call_ptr(c, 0x003a0c50, 0x001f6080)?;
                                let t = true;
                                c.g[V1][0] = c.g[S5][0];
                                if t {
                                    break 'b_1f60a4;
                                } else {
                                    break 'b_1f6088;
                                }
                            }
                        }
                        c.cycles += 6;
                        c.g[A0][0] = 0x470000;
                        c.g[RA][0] = sx(0x001f6094);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xd30));
                        call_ptr(c, 0x00317670, 0x001f6094)?;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x001f60a0);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x003a1000, 0x001f60a0)?;
                        break 'b_1f60a0;
                    }
                }
                c.cycles += 1;
                c.g[V1][0] = c.g[S5][0];
                break 'b_1f60a4;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[V1][0] as i64) < 3i64) as u64;
            if c.g[V0][0] != 0u64 {
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                if event_due(c) {
                    deliver_event_here(c, 0x001f5e68);
                }
                continue 'l_1f5e68;
            } else {
                c.cycles += 12;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x200));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x190));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x170));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x210));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

/// `void cFEStateCareerStats_ShowRacePage(self)` (0x1f60e0, `setupRacePlatinumMedalsList`):
/// shows or hides the scroll arrows (`self+0x50`, `+5 < count (+0x58)`), prints the medal
/// count, and fills five rows (peak name, track, time, medal marker from the done mask at
/// +0x60) for the events in range; rows past the end are hidden.
#[allow(unreachable_code, unused_labels, unused_assignments, unused_variables)]
pub fn cfe_state_career_stats_show_race_page(c: &mut Cpu) {
    guest(c, |c| {
        'b_1f6154: {
            'b_1f6144: {
                c.cycles += 20;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x190));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.sd((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[RA][0]);
                c.g[RA][0] = sx(0x001f6114);
                c.g[S2][0] = c.g[A0][0];
                call_ptr(c, 0x0014dc80, 0x001f6114)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001f6120);
                c.g[A1][0] = 0u64;
                call_ptr(c, 0x0014dd58, 0x001f6120)?;
                c.g[FP][0] = c.g[V0][0];
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x50));
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A0][0] = c.g[S2][0];
                if t {
                    break 'b_1f6144;
                } else {
                    c.cycles += 5;
                    c.g[A1][0] = 0x470000;
                    c.g[RA][0] = sx(0x001f613c);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd18));
                    call_ptr(c, 0x0039e948, 0x001f613c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x50));
                    if t {
                        break 'b_1f6154;
                    } else {
                        break 'b_1f6144;
                    }
                }
            }
            c.cycles += 4;
            c.g[A1][0] = 0x470000;
            c.g[RA][0] = sx(0x001f6150);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd18));
            call_ptr(c, 0x0039e8b8, 0x001f6150)?;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x50));
            break 'b_1f6154;
        }
        'b_1f618c: {
            'b_1f617c: {
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x58));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5));
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = 0x470000;
                if t {
                    break 'b_1f617c;
                } else {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f6174);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd08));
                    call_ptr(c, 0x0039e948, 0x001f6174)?;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        break 'b_1f618c;
                    } else {
                        break 'b_1f617c;
                    }
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f6188);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xd08));
            call_ptr(c, 0x0039e8b8, 0x001f6188)?;
            c.g[A0][0] = 0x470000;
            break 'b_1f618c;
        }
        c.cycles += 27;
        c.g[S5][0] = 0u64;
        c.g[RA][0] = sx(0x001f6198);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xcf8));
        call_ptr(c, 0x00317670, 0x001f6198)?;
        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x001f61a4);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x001f61a4)?;
        c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x58));
        c.g[A1][0] = 0x4a0000;
        c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x5c));
        c.g[A0][0] = c.g[SP][0];
        c.g[S1][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x001f61c0);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2398));
        call_ptr(c, 0x00417828, 0x001f61c0)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x001f61cc);
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, 0x003a0c50, 0x001f61cc)?;
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[V0][0]);
        c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xe4), c.g[A0][0]);
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xe8), c.g[V0][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0xec), c.g[A0][0]);
        c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x50));
        'l_1f61f8: loop {
            'b_1f6450: {
                'b_1f63d0: {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x58));
                    c.g[S4][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x470000;
                    if t {
                        break 'b_1f63d0;
                    } else {
                        'b_1f62a4: {
                            c.cycles += 38;
                            c.g[A2][0] = c.g[S5][0];
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xce8));
                            c.g[RA][0] = sx(0x001f621c);
                            c.g[A0][0] = c.g[S7][0];
                            call_ptr(c, 0x00417828, 0x001f621c)?;
                            c.g[S0][0] = sx((c.g[S4][0] as u32) << 2);
                            c.g[RA][0] = sx(0x001f6228);
                            c.g[A0][0] = c.g[S7][0];
                            call_ptr(c, 0x00317670, 0x001f6228)?;
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x001f6234);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x001f6234)?;
                            c.g[A0][0] = 0x480000;
                            c.g[S1][0] = c.g[V0][0];
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x7f10));
                            c.g[V0][0] = 0x4a0000;
                            c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2138));
                            c.g[A2][0] = c.lw(c.g[V1][0] as u32);
                            c.g[A0][0] = c.g[S6][0];
                            c.g[RA][0] = sx(0x001f625c);
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                            call_ptr(c, 0x00417828, 0x001f625c)?;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x001f6268);
                            c.g[A1][0] = c.g[S6][0];
                            call_ptr(c, 0x003a0c50, 0x001f6268)?;
                            c.g[A0][0] = 0x470000;
                            c.g[A2][0] = c.g[S5][0];
                            c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xcd8));
                            c.g[RA][0] = sx(0x001f627c);
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                            call_ptr(c, 0x00417828, 0x001f627c)?;
                            c.g[RA][0] = sx(0x001f6284);
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                            call_ptr(c, 0x00317670, 0x001f6284)?;
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x001f6290);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x001f6290)?;
                            c.g[A0][0] = 0x3;
                            c.g[S1][0] = c.g[V0][0];
                            c.div(0, 20, 4);
                            if c.g[A0][0] == 0u64 {
                                break 'b_1f62a4;
                            } else {
                                break 'b_1f62a4;
                            }
                        }
                        'b_1f6344: {
                            'b_1f6308: {
                                c.cycles += 3;
                                c.g[V1][0] = c.hi[0];
                                if c.g[V1][0] != 0u64 {
                                    c.g[A0][0] = 0x480000;
                                    break 'b_1f6308;
                                } else {
                                    c.cycles += 22;
                                    c.g[V0][0] = 0x480000;
                                    c.g[S3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7f30));
                                    c.g[A0][0] = c.g[FP][0];
                                    c.g[S0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[RA][0] = sx(0x001f62cc);
                                    c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                                    call_ptr(c, 0x00144c60, 0x001f62cc)?;
                                    c.g[A2][0] = c.g[V0][0];
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.g[V0][0] = 0x4a0000;
                                    c.g[RA][0] = sx(0x001f62e0);
                                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x23a0));
                                    call_ptr(c, 0x00417828, 0x001f62e0)?;
                                    c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                                    c.g[A0][0] = c.g[FP][0];
                                    c.g[RA][0] = sx(0x001f62f0);
                                    c.g[A2][0] = 0x4;
                                    call_ptr(c, 0x001456a0, 0x001f62f0)?;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                                    c.g[S0][0] = c.g[V0][0];
                                    c.g[RA][0] = sx(0x001f6300);
                                    c.g[A0][0] = c.g[S1][0];
                                    call_ptr(c, 0x003a0c50, 0x001f6300)?;
                                    let t = true;
                                    c.g[V0][0] = 0x4a0000;
                                    if t {
                                        break 'b_1f6344;
                                    } else {
                                        break 'b_1f6308;
                                    }
                                }
                            }
                            c.cycles += 15;
                            c.g[A2][0] = 0u64;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x7f30));
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                            c.g[RA][0] = sx(0x001f6320);
                            c.g[A0][0] = c.g[FP][0];
                            call_ptr(c, 0x001456a0, 0x001f6320)?;
                            c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                            c.g[A0][0] = c.g[FP][0];
                            c.g[RA][0] = sx(0x001f6330);
                            c.g[S0][0] = c.g[V0][0];
                            call_ptr(c, 0x00144c60, 0x001f6330)?;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x001f633c);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x003a0c50, 0x001f633c)?;
                            c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                            c.g[V0][0] = 0x4a0000;
                            break 'b_1f6344;
                        }
                        'b_1f63c0: {
                            c.cycles += 27;
                            c.g[A2][0] = c.g[S5][0];
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x23a8));
                            c.g[RA][0] = sx(0x001f6354);
                            c.g[A0][0] = c.g[S3][0];
                            call_ptr(c, 0x00417828, 0x001f6354)?;
                            c.g[RA][0] = sx(0x001f635c);
                            c.g[A0][0] = c.g[S3][0];
                            call_ptr(c, 0x00317670, 0x001f635c)?;
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x001f6368);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x001f6368)?;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001f6374);
                            c.g[S1][0] = c.g[V0][0];
                            call_ptr(c, 0x0020a1a8, 0x001f6374)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001f6380);
                            c.g[A0][0] = c.g[S1][0];
                            call_ptr(c, 0x003a0c50, 0x001f6380)?;
                            c.g[A0][0] = 0x470000;
                            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                            c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xcc8));
                            c.g[A2][0] = c.g[S5][0];
                            c.g[RA][0] = sx(0x001f6398);
                            c.g[A0][0] = c.g[S0][0];
                            call_ptr(c, 0x00417828, 0x001f6398)?;
                            c.g[V1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x60));
                            c.g[V1][0] = sx((c.g[V1][0] as u32) << ((c.g[S4][0] as u32) & 31));
                            c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                            let t = c.g[V0][0] == 0u64;
                            c.g[A1][0] = c.g[S0][0];
                            if t {
                                break 'b_1f63c0;
                            } else {
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x001f63b8);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x0039e948, 0x001f63b8)?;
                                let t = true;
                                c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_1f6450;
                                } else {
                                    break 'b_1f63c0;
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x001f63c8);
                        c.g[A0][0] = c.g[S2][0];
                        call_ptr(c, 0x0039e8b8, 0x001f63c8)?;
                        let t = true;
                        c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_1f6450;
                        } else {
                            break 'b_1f63d0;
                        }
                    }
                }
                c.cycles += 32;
                c.g[A2][0] = c.g[S5][0];
                c.g[A0][0] = c.g[S7][0];
                c.g[RA][0] = sx(0x001f63e0);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xce8));
                call_ptr(c, 0x00417828, 0x001f63e0)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f63ec);
                c.g[A1][0] = c.g[S7][0];
                call_ptr(c, 0x0039e8b8, 0x001f63ec)?;
                c.g[V0][0] = 0x470000;
                c.g[A2][0] = c.g[S5][0];
                c.g[A0][0] = c.g[S6][0];
                c.g[RA][0] = sx(0x001f6400);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xcd8));
                call_ptr(c, 0x00417828, 0x001f6400)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f640c);
                c.g[A1][0] = c.g[S6][0];
                call_ptr(c, 0x0039e8b8, 0x001f640c)?;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe8));
                c.g[V0][0] = 0x4a0000;
                c.g[A2][0] = c.g[S5][0];
                c.g[RA][0] = sx(0x001f6420);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x23a8));
                call_ptr(c, 0x00417828, 0x001f6420)?;
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe8));
                c.g[RA][0] = sx(0x001f642c);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x0039e8b8, 0x001f642c)?;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xec));
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xcc8));
                c.g[RA][0] = sx(0x001f6440);
                c.g[A2][0] = c.g[S5][0];
                call_ptr(c, 0x00417828, 0x001f6440)?;
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xec));
                c.g[RA][0] = sx(0x001f644c);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x0039e8b8, 0x001f644c)?;
                c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                break 'b_1f6450;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S5][0] as i64) < 5i64) as u64;
            if c.g[V0][0] != 0u64 {
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x50));
                if event_due(c) {
                    deliver_event_here(c, 0x001f61f8);
                }
                continue 'l_1f61f8;
            } else {
                c.cycles += 12;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xf0));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

/// `void cFEStateCareerStats_ShowFreestylePage(self)` (0x1f6490, `setupFSPlatinumMedalsList`):
/// like the race page for the freestyle events (`self+0x54` scroll, `count` +0x68, medals
/// +0x6c, done mask +0x70).
#[allow(unreachable_code, unused_labels, unused_assignments, unused_variables)]
pub fn cfe_state_career_stats_show_freestyle_page(c: &mut Cpu) {
    guest(c, |c| {
        'b_1f6504: {
            'b_1f64f4: {
                c.cycles += 20;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x190));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.sd((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[RA][0]);
                c.g[RA][0] = sx(0x001f64c4);
                c.g[S2][0] = c.g[A0][0];
                call_ptr(c, 0x0014dc80, 0x001f64c4)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001f64d0);
                c.g[A1][0] = 0u64;
                call_ptr(c, 0x0014dd58, 0x001f64d0)?;
                c.sw((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[V0][0]);
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A0][0] = c.g[S2][0];
                if t {
                    break 'b_1f64f4;
                } else {
                    c.cycles += 5;
                    c.g[A1][0] = 0x470000;
                    c.g[RA][0] = sx(0x001f64ec);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xcb8));
                    call_ptr(c, 0x0039e948, 0x001f64ec)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    if t {
                        break 'b_1f6504;
                    } else {
                        break 'b_1f64f4;
                    }
                }
            }
            c.cycles += 4;
            c.g[A1][0] = 0x470000;
            c.g[RA][0] = sx(0x001f6500);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xcb8));
            call_ptr(c, 0x0039e8b8, 0x001f6500)?;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
            break 'b_1f6504;
        }
        'b_1f653c: {
            'b_1f652c: {
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x68));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5));
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = 0x470000;
                if t {
                    break 'b_1f652c;
                } else {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001f6524);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xca8));
                    call_ptr(c, 0x0039e948, 0x001f6524)?;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        break 'b_1f653c;
                    } else {
                        break 'b_1f652c;
                    }
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001f6538);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xca8));
            call_ptr(c, 0x0039e8b8, 0x001f6538)?;
            c.g[A0][0] = 0x470000;
            break 'b_1f653c;
        }
        c.cycles += 27;
        c.g[S5][0] = 0u64;
        c.g[RA][0] = sx(0x001f6548);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0xc98));
        call_ptr(c, 0x00317670, 0x001f6548)?;
        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x001f6554);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x001f6554)?;
        c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x68));
        c.g[A1][0] = 0x4a0000;
        c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6c));
        c.g[A0][0] = c.g[SP][0];
        c.g[S0][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x001f6570);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2398));
        call_ptr(c, 0x00417828, 0x001f6570)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x001f657c);
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, 0x003a0c50, 0x001f657c)?;
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xe4), c.g[V0][0]);
        c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xe8), c.g[V1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0xec), c.g[V0][0]);
        c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
        'l_1f65a8: loop {
            'b_1f6804: {
                'b_1f6780: {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x68));
                    c.g[S3][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0xffffffffffffffff;
                    if t {
                        break 'b_1f6780;
                    } else {
                        'b_1f66ec: {
                            'b_1f66a4: {
                                c.cycles += 37;
                                c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x3));
                                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;
                                c.g[V1][0] = 0x470000;
                                if c.g[V0][0] != 0 {
                                    c.g[S0][0] = c.g[S3][0];
                                }
                                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xc88));
                                c.g[A2][0] = c.g[S5][0];
                                c.g[S0][0] = sx(((c.g[S0][0] as u32) as i32 >> 2) as u32);
                                c.g[RA][0] = sx(0x001f65e0);
                                c.g[A0][0] = c.g[FP][0];
                                call_ptr(c, 0x00417828, 0x001f65e0)?;
                                c.g[RA][0] = sx(0x001f65e8);
                                c.g[A0][0] = c.g[FP][0];
                                call_ptr(c, 0x00317670, 0x001f65e8)?;
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x001f65f4);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x001f65f4)?;
                                c.g[S1][0] = c.g[V0][0];
                                c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] = 0x4a0000;
                                c.g[A0][0] = c.g[S7][0];
                                c.g[RA][0] = sx(0x001f660c);
                                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2138));
                                call_ptr(c, 0x00417828, 0x001f660c)?;
                                c.g[A0][0] = c.g[S1][0];
                                c.g[RA][0] = sx(0x001f6618);
                                c.g[A1][0] = c.g[S7][0];
                                call_ptr(c, 0x003a0c50, 0x001f6618)?;
                                c.g[V1][0] = 0x470000;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xc78));
                                c.g[RA][0] = sx(0x001f662c);
                                c.g[A2][0] = c.g[S5][0];
                                call_ptr(c, 0x00417828, 0x001f662c)?;
                                c.g[RA][0] = sx(0x001f6634);
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                                call_ptr(c, 0x00317670, 0x001f6634)?;
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x001f6640);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x001f6640)?;
                                c.g[S1][0] = c.g[V0][0];
                                c.g[V0][0] = c.g[S3][0] & 0x3;
                                let t = c.g[V0][0] != 0u64;
                                c.g[V0][0] = 0x480000;
                                if t {
                                    break 'b_1f66a4;
                                } else {
                                    c.cycles += 21;
                                    c.g[S0][0] = sx((c.g[S3][0] as u32) << 2);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7ef0));
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                                    c.g[S0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[S4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.g[RA][0] = sx(0x001f666c);
                                    c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                                    call_ptr(c, 0x00144c60, 0x001f666c)?;
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.g[V1][0] = 0x4a0000;
                                    c.g[A2][0] = c.g[V0][0];
                                    c.g[RA][0] = sx(0x001f6680);
                                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x23b0));
                                    call_ptr(c, 0x00417828, 0x001f6680)?;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe8));
                                    c.g[RA][0] = sx(0x001f668c);
                                    c.g[A0][0] = c.g[S1][0];
                                    call_ptr(c, 0x003a0c50, 0x001f668c)?;
                                    c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                                    c.g[A2][0] = 0x5;
                                    c.g[RA][0] = sx(0x001f669c);
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                                    call_ptr(c, 0x001456a0, 0x001f669c)?;
                                    let t = true;
                                    c.g[V1][0] = 0x4a0000;
                                    if t {
                                        break 'b_1f66ec;
                                    } else {
                                        break 'b_1f66a4;
                                    }
                                }
                            }
                            c.cycles += 18;
                            c.g[S0][0] = sx((c.g[S3][0] as u32) << 2);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7ef0));
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.g[RA][0] = sx(0x001f66bc);
                            c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                            call_ptr(c, 0x00144c60, 0x001f66bc)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001f66c8);
                            c.g[A0][0] = c.g[S1][0];
                            call_ptr(c, 0x003a0c50, 0x001f66c8)?;
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                            c.g[RA][0] = sx(0x001f66d4);
                            c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                            call_ptr(c, 0x00145870, 0x001f66d4)?;
                            c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                            c.g[A2][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001f66e4);
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                            call_ptr(c, 0x001456a0, 0x001f66e4)?;
                            c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                            c.g[V1][0] = 0x4a0000;
                            break 'b_1f66ec;
                        }
                        'b_1f6770: {
                            c.cycles += 29;
                            c.g[A2][0] = c.g[V0][0];
                            c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2138));
                            c.g[RA][0] = sx(0x001f66fc);
                            c.g[A0][0] = c.g[S4][0];
                            call_ptr(c, 0x00417828, 0x001f66fc)?;
                            c.g[V0][0] = 0x470000;
                            c.g[A2][0] = c.g[S5][0];
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xc68));
                            c.g[RA][0] = sx(0x001f6710);
                            c.g[A0][0] = c.g[S6][0];
                            call_ptr(c, 0x00417828, 0x001f6710)?;
                            c.g[RA][0] = sx(0x001f6718);
                            c.g[A0][0] = c.g[S6][0];
                            call_ptr(c, 0x00317670, 0x001f6718)?;
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x001f6724);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x001f6724)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001f6730);
                            c.g[A1][0] = c.g[S4][0];
                            call_ptr(c, 0x003a0c50, 0x001f6730)?;
                            c.g[V1][0] = 0x470000;
                            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                            c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xc58));
                            c.g[A0][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001f6748);
                            c.g[A2][0] = c.g[S5][0];
                            call_ptr(c, 0x00417828, 0x001f6748)?;
                            c.g[V1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x70));
                            c.g[V1][0] = sx((c.g[V1][0] as u32) << ((c.g[S3][0] as u32) & 31));
                            c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                            let t = c.g[V0][0] == 0u64;
                            c.g[A1][0] = c.g[S0][0];
                            if t {
                                break 'b_1f6770;
                            } else {
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x001f6768);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x0039e948, 0x001f6768)?;
                                let t = true;
                                c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_1f6804;
                                } else {
                                    break 'b_1f6770;
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x001f6778);
                        c.g[A0][0] = c.g[S2][0];
                        call_ptr(c, 0x0039e8b8, 0x001f6778)?;
                        let t = true;
                        c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                        if t {
                            break 'b_1f6804;
                        } else {
                            break 'b_1f6780;
                        }
                    }
                }
                c.cycles += 33;
                c.g[V0][0] = 0x470000;
                c.g[A2][0] = c.g[S5][0];
                c.g[A0][0] = c.g[FP][0];
                c.g[RA][0] = sx(0x001f6794);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xc88));
                call_ptr(c, 0x00417828, 0x001f6794)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f67a0);
                c.g[A1][0] = c.g[FP][0];
                call_ptr(c, 0x0039e8b8, 0x001f67a0)?;
                c.g[V1][0] = 0x470000;
                c.g[A2][0] = c.g[S5][0];
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xc78));
                c.g[RA][0] = sx(0x001f67b4);
                c.g[A0][0] = c.g[S7][0];
                call_ptr(c, 0x00417828, 0x001f67b4)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f67c0);
                c.g[A1][0] = c.g[S7][0];
                call_ptr(c, 0x0039e8b8, 0x001f67c0)?;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xec));
                c.g[V0][0] = 0x470000;
                c.g[A2][0] = c.g[S5][0];
                c.g[RA][0] = sx(0x001f67d4);
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xc68));
                call_ptr(c, 0x00417828, 0x001f67d4)?;
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xec));
                c.g[RA][0] = sx(0x001f67e0);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x0039e8b8, 0x001f67e0)?;
                c.g[V1][0] = 0x470000;
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xc58));
                c.g[RA][0] = sx(0x001f67f4);
                c.g[A2][0] = c.g[S5][0];
                call_ptr(c, 0x00417828, 0x001f67f4)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001f6800);
                c.g[A1][0] = c.g[S6][0];
                call_ptr(c, 0x0039e8b8, 0x001f6800)?;
                c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                break 'b_1f6804;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S5][0] as i64) < 5i64) as u64;
            if c.g[V0][0] != 0u64 {
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                if event_due(c) {
                    deliver_event_here(c, 0x001f65a8);
                }
                continue 'l_1f65a8;
            } else {
                c.cycles += 12;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xf0));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod cfe_state_career_stats_field {
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const STATS_STATE: u32 = 0x48;
    pub const TOP_HIGHLIGHT: u32 = 0x4c;
    pub const TOP_RACE: u32 = 0x50;
    pub const TOP_FREESTYLE: u32 = 0x54;
    pub const TOTAL_RACE: u32 = 0x58;
    pub const RACE_MEDALS: u32 = 0x5c;
    pub const RACE_DONE: u32 = 0x60;
    pub const TOTAL_FREESTYLE: u32 = 0x68;
    pub const FREESTYLE_MEDALS: u32 = 0x6c;
    pub const FREESTYLE_DONE: u32 = 0x70;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    use crate::difftest::fakes;

    use std::sync::atomic::AtomicUsize;

    // Gated fakes for the callees that allocate or walk game data on zeroed
    // test memory: each has its own gate word, magic and forced-result word in
    // the machine's RAM (DATA+0x270000..), past the other fixture regions. The
    // result word is read as is, so a forced 0 is possible.

    use super::cfe_state_career_stats_field as field;

    use crate::difftest::fakes::check_reaching;
    use crate::difftest::fakes::machine_rt as machine_m2;
    use crate::difftest::fakes::LOG_RESULTS;

    /// `ShowRecordsPage` against the generated body: aligned and unaligned
    /// record copies, every row with n > 0, n == 0 and n < 0, and call
    /// unwinds (all callees are faked; the SetText and sprintf calls are
    /// compared through the call log).
    #[test]
    fn c_fe_state_career_stats_show_records_page_matches() {
        check(
            ee::s04::f_001f6890__generated,
            c_fe_state_career_stats_show_records_page,
            400,
            &|c, seed| {
                let mut r: Rng = machine_m2(c, seed, 0x1f6890, 40);
                let this = DATA + 0x100;
                let screen = DATA + 0x400;
                // The record the 6th call (0x155288) returns, 8-aligned or not.
                let rec = DATA + 0x2000 + if seed % 2 == 0 { 0 } else { 1 + (seed / 2) % 7 };
                c.bus.write32(LOG_RESULTS + 4 * 5, rec);
                c.bus.write32(this + 0x40, screen);
                c.g[A0][0] = sx(this);
                // Counts at the row offsets: > 0, 0 or < 0 by seed bits.
                for (k, off) in [0u32, 0x28, 8, 0x10, 0x18, 0x30, 0x38, 0x20]
                    .into_iter()
                    .enumerate()
                {
                    let kind = (seed >> k) as u64 ^ r.next_u32() as u64;
                    let n: u32 = match kind % 3 {
                        0 => 0,
                        1 => 1 + r.next_u32() % 5000,
                        _ => (seed >> 3) | 0x8000_0000,
                    };
                    let n = if seed % 5 == 0 && k == 0 { 0 } else { n };
                    c.bus.write32(rec + off, n);
                    c.bus.write32(rec + off + 4, r.next_u32() % 40);
                }
                // 0.01f for the percentage row.
                c.bus
                    .write32(crate::difftest::GAME_GP.wrapping_sub(0x5548), 0x3c23_d70a);
            },
        );
    }

    /// Gate word of this module's fakes in the machine's RAM (both sides of a
    /// diff get their own machine); the fakes fall back when it is not set.
    pub(crate) const OC985_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC985_MAGIC: u32 = 0x0985_f56c;

    /// Bit n set: the n-th `UIScreen_FindObject` call finds a widget.
    pub(crate) const OC985_FIND_MASK: u32 = OC985_CTRL + 4;

    pub(crate) const OC985_FIND_N: u32 = OC985_CTRL + 8;

    /// Forced results (result + 1; 0 = the fake's default) per mailbox.
    pub(crate) const OC985_MAIL: u32 = OC985_CTRL + 0x10;

    pub(crate) const OC985_MAIL_LOOKUP: u32 = 0;

    pub(crate) const OC985_MAIL_LEVEL: u32 = 1;

    pub(crate) const OC985_NO_MAIL: u32 = u32::MAX;

    /// Eight widgets (0x100 apart) sharing one vtable whose `+0x38/+0x3c`
    /// slot (`setFocus`) is a fake call.
    pub(crate) const OC985_OBJ: u32 = DATA + 0x20_1000;

    pub(crate) const OC985_OBJ_VT: u32 = DATA + 0x20_2000;

    pub(crate) const OC985_THIS: u32 = DATA + 0x1000;

    pub(crate) const OC985_SCREEN: u32 = DATA + 0x2000;

    pub(crate) const OC985_ENG: u32 = DATA + 0x3000;

    /// The fake callee: logs the call like `fakes::fake_call`, then applies the
    /// forced result of its mailbox, or (for `UIScreen_FindObject`) finds a
    /// widget or nothing according to the mask.
    pub(crate) fn oc985_fake_call(c: &mut Cpu, addr: u32, mail: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        if mail != OC985_NO_MAIL {
            let m = c.bus.read32(OC985_MAIL + 4 * mail);
            if m != 0 {
                c.g[V0][0] = (m - 1) as u64;
            }
        }
        if addr == 0x0039_d860 {
            let n = c.bus.read32(OC985_FIND_N);
            c.bus.write32(OC985_FIND_N, n.wrapping_add(1));
            let mask = c.bus.read32(OC985_FIND_MASK);
            c.g[V0][0] = if (mask >> (n % 32)) & 1 != 0 {
                sx(OC985_OBJ + 0x100 * (n % 8))
            } else {
                0
            };
        }
    }

    macro_rules! oc985_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $mail:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC985_CTRL) != OC985_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc985_fake_call(c, $addr, $mail);
                }
            )*
            fn oc985_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc985_fakes!(
        (
            oc985_fake_317670,
            OC985_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_39d860,
            OC985_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_39e8b8,
            OC985_PREV_39E8B8,
            ee::s13::OVERRIDE_0039E8B8,
            ee::s13::f_0039e8b8__generated,
            0x0039_e8b8,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_39e948,
            OC985_PREV_39E948,
            ee::s13::OVERRIDE_0039E948,
            ee::s13::f_0039e948__generated,
            0x0039_e948,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_3a0c50,
            OC985_PREV_3A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_3a1000,
            OC985_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_39c778,
            OC985_PREV_39C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778,
            OC985_MAIL_LOOKUP
        ),
        (
            oc985_fake_39c870,
            OC985_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_417828,
            OC985_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_3e6448,
            OC985_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_14dc80,
            OC985_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_14dd58,
            OC985_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1552b0,
            OC985_PREV_1552B0,
            ee::s01::OVERRIDE_001552B0,
            ee::s01::f_001552b0__generated,
            0x0015_52b0,
            OC985_MAIL_LEVEL
        ),
        (
            oc985_fake_144c60,
            OC985_PREV_144C60,
            ee::s01::OVERRIDE_00144C60,
            ee::s01::f_00144c60__generated,
            0x0014_4c60,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1456a0,
            OC985_PREV_1456A0,
            ee::s01::OVERRIDE_001456A0,
            ee::s01::f_001456a0__generated,
            0x0014_56a0,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_145870,
            OC985_PREV_145870,
            ee::s01::OVERRIDE_00145870,
            ee::s01::f_00145870__generated,
            0x0014_5870,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_116950,
            OC985_PREV_116950,
            ee::s00::OVERRIDE_00116950,
            ee::s00::f_00116950__generated,
            0x0011_6950,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_116e08,
            OC985_PREV_116E08,
            ee::s00::OVERRIDE_00116E08,
            ee::s00::f_00116e08__generated,
            0x0011_6e08,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_20a1a8,
            OC985_PREV_20A1A8,
            ee::s05::OVERRIDE_0020A1A8,
            ee::s05::f_0020a1a8__generated,
            0x0020_a1a8,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1f5a38,
            OC985_PREV_1F5A38,
            ee::s04::OVERRIDE_001F5A38,
            ee::s04::f_001f5a38__generated,
            0x001f_5a38,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1f5ba8,
            OC985_PREV_1F5BA8,
            ee::s04::OVERRIDE_001F5BA8,
            ee::s04::f_001f5ba8__generated,
            0x001f_5ba8,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1f5da0,
            OC985_PREV_1F5DA0,
            ee::s04::OVERRIDE_001F5DA0,
            ee::s04::f_001f5da0__generated,
            0x001f_5da0,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1f60e0,
            OC985_PREV_1F60E0,
            ee::s04::OVERRIDE_001F60E0,
            ee::s04::f_001f60e0__generated,
            0x001f_60e0,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1f6490,
            OC985_PREV_1F6490,
            ee::s04::OVERRIDE_001F6490,
            ee::s04::f_001f6490__generated,
            0x001f_6490,
            OC985_NO_MAIL
        ),
        (
            oc985_fake_1f6890,
            OC985_PREV_1F6890,
            ee::s04::OVERRIDE_001F6890,
            ee::s04::f_001f6890__generated,
            0x001f_6890,
            OC985_NO_MAIL
        ),
    );

    /// A scrambled machine with the fakes' gate open, widgets for the finder
    /// (found per the mask), and a career stats object with random list
    /// positions at `OC985_THIS`: the highlights scroll (0..23), the race and
    /// freestyle scrolls with a total around `scroll + 5`, medal counts and
    /// done masks.
    pub(crate) fn oc985_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc985_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(OC985_CTRL, OC985_MAGIC);
        c.bus.write32(OC985_FIND_N, 0);
        let mask = r.next_u32() | r.next_u32();
        c.bus.write32(OC985_FIND_MASK, mask);
        for k in 0..8 {
            c.bus.write32(OC985_OBJ + 0x100 * k + 8, OC985_OBJ_VT);
        }
        c.bus
            .write16(OC985_OBJ_VT + 0x38, (r.next_u32() & 0x30) as u16);
        c.bus.write32(OC985_OBJ_VT + 0x3c, FAKE);
        // 0x39c778 finds the frame (5) or not (0xffff); the highlight level 0..5.
        let lookup = if r.next_u32() % 2 == 0 { 0x1_0000 } else { 6 };
        c.bus.write32(OC985_MAIL + 4 * OC985_MAIL_LOOKUP, lookup);
        c.bus
            .write32(OC985_MAIL + 4 * OC985_MAIL_LEVEL, 1 + r.next_u32() % 6);

        let this = OC985_THIS;
        c.bus.write32(this + field::ENGINE, OC985_ENG);
        c.bus.write32(this + field::SCREEN, OC985_SCREEN);
        c.bus.write32(this + field::STATS_STATE, r.next_u32() % 4);
        const HIGHLIGHT_SCROLLS: [u32; 7] = [0, 0, 1, 5, 20, 21, 23];
        let hl = HIGHLIGHT_SCROLLS[(r.next_u32() % 7) as usize];
        c.bus.write32(this + field::TOP_HIGHLIGHT, hl);
        for (top, total, medals, done) in [
            (
                field::TOP_RACE,
                field::TOTAL_RACE,
                field::RACE_MEDALS,
                field::RACE_DONE,
            ),
            (
                field::TOP_FREESTYLE,
                field::TOTAL_FREESTYLE,
                field::FREESTYLE_MEDALS,
                field::FREESTYLE_DONE,
            ),
        ] {
            let scroll = if r.next_u32() % 4 == 0 {
                0
            } else {
                r.next_u32() % 12
            };
            let count = if r.next_u32() % 6 == 0 {
                r.next_u32() % 4
            } else {
                scroll + 3 + r.next_u32() % 5
            };
            c.bus.write32(this + top, scroll);
            c.bus.write32(this + total, count);
            c.bus.write32(this + medals, r.next_u32() % 20);
            c.bus.write32(this + done, r.next_u32());
        }
        r
    }

    /// `ShowHighlightsPage`: scroll arrows, three rows of step name, on/off
    /// marker (level 0..5 against the step), trick name and required-trick or
    /// locked text, with widgets found or missing.
    #[test]
    fn cfe_state_career_stats_show_highlights_page_matches() {
        oc985_install_fakes();
        check_reaching(
            ee::s04::f_001f5da0__generated,
            cfe_state_career_stats_show_highlights_page,
            300,
            &[
                0x001f_5f5c,
                0x001f_5f6c,
                0x001f_601c,
                0x001f_6074,
                0x001f_60a0,
            ],
            &|c, seed| {
                oc985_fixture(c, seed, 0x001f_5da0, 40);
                c.g[A0][0] = sx(OC985_THIS);
            },
        );
    }

    /// `ShowRacePage`: scroll arrows, medal count and five rows (events in
    /// range with the two track-name variants and the done marker, rows past
    /// the end hidden).
    #[test]
    fn cfe_state_career_stats_show_race_page_matches() {
        oc985_install_fakes();
        check_reaching(
            ee::s04::f_001f60e0__generated,
            cfe_state_career_stats_show_race_page,
            300,
            &[
                0x001f_62cc,
                0x001f_6320,
                0x001f_63b8,
                0x001f_63c8,
                0x001f_63e0,
            ],
            &|c, seed| {
                oc985_fixture(c, seed, 0x001f_60e0, 40);
                c.g[A0][0] = sx(OC985_THIS);
            },
        );
    }

    /// `ShowFreestylePage`: the same for the freestyle events.
    #[test]
    fn cfe_state_career_stats_show_freestyle_page_matches() {
        oc985_install_fakes();
        check_reaching(
            ee::s04::f_001f6490__generated,
            cfe_state_career_stats_show_freestyle_page,
            300,
            &[
                0x001f_666c,
                0x001f_66bc,
                0x001f_6768,
                0x001f_6778,
                0x001f_67a0,
            ],
            &|c, seed| {
                oc985_fixture(c, seed, 0x001f_6490, 40);
                c.g[A0][0] = sx(OC985_THIS);
            },
        );
    }
}
