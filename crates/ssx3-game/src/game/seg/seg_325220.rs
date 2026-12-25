//! `src/seg/seg_325220.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::guest;

use crate::call::Callee;

use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0042_6b48,
        crate::game::lib::sifrpc::sce_sif_bind_rpc,
        "sceSifBindRpc",
    ),
    (
        0x0042_6d18,
        crate::game::lib::sifrpc::sce_sif_call_rpc,
        "sceSifCallRpc",
    ),
    (
        0x0042_6f08,
        crate::game::lib::sifrpc::sce_sif_check_stat_rpc,
        "sceSifCheckStatRpc",
    ),
];

/// Direct-call targets of this module (address, generated function).
pub(crate) mod oc698_callee {
    use super::Callee;
    use super::ee;

    /// `sceSifInitCmd` (`0x00425d38`).
    #[allow(dead_code)]
    pub(crate) const OC698_SCE_SIF_INIT_CMD: Callee = Callee {
        addr: 0x00425d38,
        f: ee::s15::f_00425d38,
    };

    /// `sceSifAddCmdHandler` (`0x00426020`).
    #[allow(dead_code)]
    pub(crate) const OC698_SCE_SIF_ADD_CMD_HANDLER: Callee = Callee {
        addr: 0x00426020,
        f: ee::s15::f_00426020,
    };

    /// `sceSifGetReg` (`0x004241b0`).
    #[allow(dead_code)]
    pub(crate) const OC698_SCE_SIF_GET_REG: Callee = Callee {
        addr: 0x004241b0,
        f: ee::s15::f_004241b0,
    };

    /// `sceSifSendCmd` (`0x004261b0`).
    pub(crate) const OC698_SCE_SIF_SEND_CMD: Callee = Callee {
        addr: 0x004261b0,
        f: ee::s15::f_004261b0,
    };

    /// `sceSifGetSreg` (`0x00425cf0`).
    #[allow(dead_code)]
    pub(crate) const OC698_SCE_SIF_GET_SREG: Callee = Callee {
        addr: 0x00425cf0,
        f: ee::s15::f_00425cf0,
    };

    /// `sceSifSetReg` (`0x004241a0`).
    #[allow(dead_code)]
    pub(crate) const OC698_SCE_SIF_SET_REG: Callee = Callee {
        addr: 0x004241a0,
        f: ee::s15::f_004241a0,
    };

    /// `sceSifRpc_FreePacket` (`0x00426678`).
    pub(crate) const OC698_SCE_SIF_RPC_FREE_PACKET: Callee = Callee {
        addr: 0x00426678,
        f: ee::s15::f_00426678,
    };

    /// `sceSifRpc_GetPacket` (`0x004265d0`).
    pub(crate) const OC698_SCE_SIF_RPC_GET_PACKET: Callee = Callee {
        addr: 0x004265d0,
        f: ee::s15::f_004265d0,
    };

    /// `CreateSema` (`0x00423da0`).
    pub(crate) const OC698_CREATE_SEMA: Callee = Callee {
        addr: 0x00423da0,
        f: ee::s15::f_00423da0,
    };

    /// `DeleteSema` (`0x00423db0`).
    pub(crate) const OC698_DELETE_SEMA: Callee = Callee {
        addr: 0x00423db0,
        f: ee::s15::f_00423db0,
    };

    /// `WaitSema` (`0x00423de0`).
    pub(crate) const OC698_WAIT_SEMA: Callee = Callee {
        addr: 0x00423de0,
        f: ee::s15::f_00423de0,
    };

    /// `sceSifWriteBackDCache` (`0x00426358`).
    pub(crate) const OC698_SCE_SIF_WRITE_BACK_DCACHE: Callee = Callee {
        addr: 0x00426358,
        f: ee::s15::f_00426358,
    };
}

/// `int sceSifBindRpc(client *cd, int sid, int mode)` (0x426b48): bind a client to
/// a server. Takes a packet from the pool (0x52d680; -1 when none), fills it with
/// the bind request (cid 0x80000009), and sends it. Synchronous mode (bit 0
/// clear) makes a completion sema, waits for the reply and deletes the sema
/// (-3: CreateSema failed, packet freed; -2: send failed). Returns 0 on success.
pub fn sce_sif_bind_rpc(c: &mut Cpu) {
    guest(c, |c| {
        'b_426c6c: {
            c.cycles += 17;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[S1][0]);
            c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[S3][0]);
            c.g[S1][0] = c.g[A0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[S2][0]);
            c.g[A0][0] = 0x530000;
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S0][0]);
            c.g[S3][0] = c.g[A1][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            c.g[S2][0] = c.g[A2][0];
            c.sw((c.g[S1][0] as u32).wrapping_add(0x10), 0u64);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2980));
            c.g[RA][0] = sx(0x00426b80);
            c.sw((c.g[S1][0] as u32).wrapping_add(0x24), 0u64);
            oc698_callee::OC698_SCE_SIF_RPC_GET_PACKET.call(c, 0x00426b80)?;
            c.g[S0][0] = c.g[V0][0];
            let t = c.g[S0][0] == 0u64;
            c.g[V0][0] = 0xffffffffffffffff;
            if t {
                break 'b_426c6c;
            } else {
                'b_426c30: {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = c.g[S2][0] & 0x1;
                    c.sw(c.g[S1][0] as u32, c.g[S0][0]);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x20), c.g[S3][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[S0][0]);
                    let t = c.g[V1][0] != 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[S1][0]);
                    if t {
                        break 'b_426c30;
                    } else {
                        'b_426bd8: {
                            c.cycles += 7;
                            c.g[V0][0] = 0x1;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                            c.g[RA][0] = sx(0x00426bc0);
                            c.g[A0][0] = c.g[SP][0];
                            oc698_callee::OC698_CREATE_SEMA.call(c, 0x00426bc0)?;
                            let t = (c.g[V0][0] as i64) >= 0;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                            if t {
                                break 'b_426bd8;
                            } else {
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x00426bd0);
                                c.g[A0][0] = c.g[S0][0];
                                oc698_callee::OC698_SCE_SIF_RPC_FREE_PACKET.call(c, 0x00426bd0)?;
                                let t = true;
                                c.g[V0][0] = 0xfffffffffffffffd;
                                if t {
                                    break 'b_426c6c;
                                } else {
                                    break 'b_426bd8;
                                }
                            }
                        }
                        'b_426c18: {
                            c.cycles += 10;
                            c.g[A0][0] = 0xffffffff80000000;
                            c.g[A1][0] = c.g[S0][0];
                            c.g[A0][0] |= 0x9;
                            c.g[A2][0] = 0x40;
                            c.g[A3][0] = 0u64;
                            c.g[T0][0] = 0u64;
                            c.g[RA][0] = sx(0x00426bf8);
                            c.g[T1][0] = 0u64;
                            oc698_callee::OC698_SCE_SIF_SEND_CMD.call(c, 0x00426bf8)?;
                            let t = c.g[V0][0] != 0u64;
                            if t {
                                break 'b_426c18;
                            } else {
                                c.cycles += 6;
                                c.g[RA][0] = sx(0x00426c08);
                                c.g[A0][0] = c.g[S0][0];
                                oc698_callee::OC698_SCE_SIF_RPC_FREE_PACKET.call(c, 0x00426c08)?;
                                c.g[RA][0] = sx(0x00426c10);
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                oc698_callee::OC698_DELETE_SEMA.call(c, 0x00426c10)?;
                                let t = true;
                                c.g[V0][0] = 0xfffffffffffffffe;
                                if t {
                                    break 'b_426c6c;
                                } else {
                                    break 'b_426c18;
                                }
                            }
                        }
                        c.cycles += 6;
                        c.g[RA][0] = sx(0x00426c20);
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        oc698_callee::OC698_WAIT_SEMA.call(c, 0x00426c20)?;
                        c.g[RA][0] = sx(0x00426c28);
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        oc698_callee::OC698_DELETE_SEMA.call(c, 0x00426c28)?;
                        let t = true;
                        c.g[V0][0] = 0u64;
                        if t {
                            break 'b_426c6c;
                        } else {
                            break 'b_426c30;
                        }
                    }
                }
                c.cycles += 12;
                c.g[V0][0] = 0xffffffffffffffff;
                c.g[A0][0] = 0xffffffff80000000;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[A0][0] |= 0x9;
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0x40;
                c.g[A3][0] = 0u64;
                c.g[T0][0] = 0u64;
                c.g[RA][0] = sx(0x00426c58);
                c.g[T1][0] = 0u64;
                oc698_callee::OC698_SCE_SIF_SEND_CMD.call(c, 0x00426c58)?;
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    break 'b_426c6c;
                } else {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x00426c68);
                    c.g[A0][0] = c.g[S0][0];
                    oc698_callee::OC698_SCE_SIF_RPC_FREE_PACKET.call(c, 0x00426c68)?;
                    c.g[V0][0] = 0xfffffffffffffffe;
                    break 'b_426c6c;
                }
            }
        }
        c.cycles += 7;
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = t;
        Ok(())
    })
}

/// `int sceSifCallRpc(client *cd, int fno, int mode, void *send, int ssize,
/// void *recv, int rsize, void (*end)(void *), void *end_param)` (0x426d18): call
/// a bound RPC server function. Fills a packet (cid 0x8000000a), writes back the
/// data cache for the send/receive buffers unless mode bit 1 (no write-back), and
/// sends it. Synchronous mode (bit 0 clear) makes a completion sema, waits and
/// deletes it. Returns 0, -1 (no packet), -2 (send failed) or -3 (no sema).
pub fn sce_sif_call_rpc(c: &mut Cpu) {
    guest(c, |c| {
        'b_426ed4: {
            c.cycles += 25;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[S1][0]);
            c.g[S1][0] = c.g[A0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[FP][0]);
            c.sd((c.g[SP][0] as u32).wrapping_add(0x90), c.g[S7][0]);
            c.g[A0][0] = 0x530000;
            c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[S6][0]);
            c.g[FP][0] = c.g[A2][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[S5][0]);
            c.g[S6][0] = c.g[A1][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[S4][0]);
            c.g[S5][0] = c.g[A3][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[S3][0]);
            c.g[S4][0] = c.g[T1][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[S2][0]);
            c.g[S3][0] = c.g[T2][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S0][0]);
            c.g[S2][0] = c.g[T0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0xb0), c.g[RA][0]);
            c.g[S7][0] = c.g[T3][0];
            c.g[RA][0] = sx(0x00426d70);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2980));
            oc698_callee::OC698_SCE_SIF_RPC_GET_PACKET.call(c, 0x00426d70)?;
            c.g[S0][0] = c.g[V0][0];
            let t = c.g[S0][0] == 0u64;
            c.g[V0][0] = 0xffffffffffffffff;
            if t {
                break 'b_426ed4;
            } else {
                'b_426e00: {
                    'b_426dfc: {
                        c.cycles += 16;
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc0));
                        c.g[A0][0] = c.g[FP][0] & 0x2;
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x18));
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                        c.sw(c.g[S1][0] as u32, c.g[S0][0]);
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[S7][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x20), c.g[S6][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x24), c.g[S2][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x28), c.g[S4][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x2c), c.g[S3][0]);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[S0][0]);
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[S1][0]);
                        let t = c.g[A0][0] != 0u64;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x34), c.g[V0][0]);
                        if t {
                            break 'b_426dfc;
                        } else {
                            'b_426ddc: {
                                c.cycles += 2;
                                let t = c.g[S5][0] != c.g[S4][0];
                                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S3][0] as i64)) as u64;
                                if t {
                                    break 'b_426ddc;
                                } else {
                                    c.cycles += 6;
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[A0][0] = c.g[S5][0];
                                    c.g[RA][0] = sx(0x00426dd4);
                                    if c.g[V0][0] == 0 {
                                        c.g[A1][0] = c.g[S2][0];
                                    }
                                    oc698_callee::OC698_SCE_SIF_WRITE_BACK_DCACHE
                                        .call(c, 0x00426dd4)?;
                                    let t = true;
                                    c.g[V0][0] = c.g[FP][0] & 0x1;
                                    if t {
                                        break 'b_426e00;
                                    } else {
                                        break 'b_426ddc;
                                    }
                                }
                            }
                            'b_426dec: {
                                c.cycles += 2;
                                let t = (c.g[S2][0] as i64) <= 0;
                                c.g[A0][0] = c.g[S5][0];
                                if t {
                                    break 'b_426dec;
                                } else {
                                    c.cycles += 2;
                                    c.g[RA][0] = sx(0x00426dec);
                                    c.g[A1][0] = c.g[S2][0];
                                    oc698_callee::OC698_SCE_SIF_WRITE_BACK_DCACHE
                                        .call(c, 0x00426dec)?;
                                    break 'b_426dec;
                                }
                            }
                            c.cycles += 2;
                            let t = (c.g[S3][0] as i64) <= 0;
                            c.g[A0][0] = c.g[S4][0];
                            if t {
                                break 'b_426dfc;
                            } else {
                                c.cycles += 2;
                                c.g[RA][0] = sx(0x00426dfc);
                                c.g[A1][0] = c.g[S3][0];
                                oc698_callee::OC698_SCE_SIF_WRITE_BACK_DCACHE
                                    .call(c, 0x00426dfc)?;
                                break 'b_426dfc;
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.g[FP][0] & 0x1;
                    break 'b_426e00;
                }
                'b_426ec0: {
                    'b_426eb0: {
                        'b_426e54: {
                            c.cycles += 2;
                            if c.g[V0][0] == 0u64 {
                                c.g[S3][0] = 0x1;
                                break 'b_426e54;
                            } else {
                                'b_426e1c: {
                                    'b_426e18: {
                                        c.cycles += 2;
                                        let t = c.g[S7][0] != 0u64;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_426e18;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.sw((c.g[S0][0] as u32).wrapping_add(0x30), 0u64);
                                            if t {
                                                break 'b_426e1c;
                                            } else {
                                                break 'b_426e18;
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                                    break 'b_426e1c;
                                }
                                c.cycles += 12;
                                c.g[V0][0] = 0xffffffffffffffff;
                                c.g[A0][0] = 0xffffffff80000000;
                                c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                                c.g[A3][0] = c.g[S5][0];
                                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                c.g[T1][0] = c.g[S2][0];
                                c.g[A0][0] |= 0xa;
                                c.g[A1][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x00426e44);
                                c.g[A2][0] = 0x40;
                                oc698_callee::OC698_SCE_SIF_SEND_CMD.call(c, 0x00426e44)?;
                                let t = c.g[V0][0] != 0u64;
                                c.g[V0][0] = 0u64;
                                if t {
                                    break 'b_426ed4;
                                } else {
                                    c.cycles += 2;
                                    let t = true;
                                    if t {
                                        break 'b_426eb0;
                                    } else {
                                        break 'b_426e54;
                                    }
                                }
                            }
                        }
                        'b_426e7c: {
                            c.cycles += 6;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[S3][0]);
                            c.g[RA][0] = sx(0x00426e64);
                            c.g[A0][0] = c.g[SP][0];
                            oc698_callee::OC698_CREATE_SEMA.call(c, 0x00426e64)?;
                            let t = (c.g[V0][0] as i64) >= 0;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                            if t {
                                break 'b_426e7c;
                            } else {
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x00426e74);
                                c.g[A0][0] = c.g[S0][0];
                                oc698_callee::OC698_SCE_SIF_RPC_FREE_PACKET.call(c, 0x00426e74)?;
                                let t = true;
                                c.g[V0][0] = 0xfffffffffffffffd;
                                if t {
                                    break 'b_426ed4;
                                } else {
                                    break 'b_426e7c;
                                }
                            }
                        }
                        c.cycles += 11;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x30), c.g[S3][0]);
                        c.g[A0][0] = 0xffffffff80000000;
                        c.g[A3][0] = c.g[S5][0];
                        c.g[T1][0] = c.g[S2][0];
                        c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                        c.g[A0][0] |= 0xa;
                        c.g[A1][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x00426ea0);
                        c.g[A2][0] = 0x40;
                        oc698_callee::OC698_SCE_SIF_SEND_CMD.call(c, 0x00426ea0)?;
                        let t = c.g[V0][0] != 0u64;
                        if t {
                            break 'b_426ec0;
                        } else {
                            c.cycles += 2;
                            c.g[RA][0] = sx(0x00426eb0);
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            oc698_callee::OC698_DELETE_SEMA.call(c, 0x00426eb0)?;
                            break 'b_426eb0;
                        }
                    }
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00426eb8);
                    c.g[A0][0] = c.g[S0][0];
                    oc698_callee::OC698_SCE_SIF_RPC_FREE_PACKET.call(c, 0x00426eb8)?;
                    let t = true;
                    c.g[V0][0] = 0xfffffffffffffffe;
                    if t {
                        break 'b_426ed4;
                    } else {
                        break 'b_426ec0;
                    }
                }
                c.cycles += 5;
                c.g[RA][0] = sx(0x00426ec8);
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                oc698_callee::OC698_WAIT_SEMA.call(c, 0x00426ec8)?;
                c.g[RA][0] = sx(0x00426ed0);
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                oc698_callee::OC698_DELETE_SEMA.call(c, 0x00426ed0)?;
                c.g[V0][0] = 0u64;
                break 'b_426ed4;
            }
        }
        c.cycles += 12;
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[FP][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.g[S7][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S6][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S5][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S4][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
        c.pc = t;
        Ok(())
    })
}

/// `int sceSifCheckStatRpc(client *cd)` (0x426f08): 1 when the client's packet is
/// still ours (sequence number `[cd+4] == [pkt+0x18]`) and in use (`[pkt+0x10] & 1`),
/// else 0.
#[cfg_attr(not(test), allow(dead_code))]
pub fn sce_sif_check_stat_rpc(c: &mut Cpu) {
    'b_426f34: {
        c.cycles += 3;
        c.g[A1][0] = c.lw(c.g[A0][0] as u32);
        let t = c.g[A1][0] == 0u64;
        if t {
            break 'b_426f34;
        } else {
            c.cycles += 4;
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4));
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x18));
            let t = c.g[V1][0] != c.g[V0][0];
            if t {
                break 'b_426f34;
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10));
                c.g[V0][0] &= 0x1;
                let t = c.g[V0][0] != 0u64;
                if t {
                    c.cycles += 2;
                    let t = c.g[RA][0] as u32;
                    c.g[V0][0] = 0x1;
                    c.pc = t;
                    return;
                } else {
                    break 'b_426f34;
                }
            }
        }
    }
    c.cycles += 2;
    let t = c.g[RA][0] as u32;
    c.g[V0][0] = 0u64;
    c.pc = t;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::events::driven;

    use crate::difftest::fakes::machine;

    use crate::difftest::check;

    use crate::difftest::DATA;

    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;
    use crate::difftest::elf_image;
    use crate::difftest::put_words;
    use crate::difftest::scramble;

    /// The SIF RPC packet pool `sceSifCallRpc` and `sceSifBindRpc` take packets
    /// from (`sceSifRpc_GetPacket`): a counter, the packet array and its length.
    pub(crate) const SIF_RPC_POOL: u32 = 0x0052_d680;

    /// [`SIF_RPC_POOL`]'s length (0 in a test machine: the calls fail at once).
    pub(crate) const SIF_RPC_POOL_COUNT: u32 = 0x0052_d688;

    /// The RPC manager's packet pool (`libmrpc_GetPacket`): a counter, the
    /// packet array and its length.
    pub(crate) const MRPC_POOL: u32 = 0x0052_8fc0;

    /// Memory-card RPC client block (all `sceMc*` share it); +0x24 is the
    /// up word (0: every `sceMc*` returns -100).
    pub(crate) const LIBMC_CLIENT: u32 = 0x0052_71c0;

    /// Free SIF RPC packet table at 0x52d680 so BIND_RPC and CALL_RPC can
    /// succeed headless: GetPacket reads the packet count at +8 and the
    /// first packet at +4, then claims a packet whose [pkt+0x10] bit0 is
    /// clear. Four free packets cover one BIND plus one CALL per side.
    /// Gated on `seed % 9 == 8`: other seeds keep count 0 (bind/call fail,
    /// old paths preserved). A free packet gates success the way the
    /// hardware does; exhausted/absent tables fail exactly as before.
    pub(crate) fn sif_packet_setup(c: &mut Cpu, seed: u32) {
        if seed % 9 == 8 {
            for i in 0..4u32 {
                c.bus.write32(DATA + 0x700 + 0x40 * i + 0x10, 0);
            }
            c.bus.write32(0x0052_d680, 0);
            c.bus.write32(0x0052_d684, DATA + 0x700);
            c.bus.write32(0x0052_d688, 4);
        } else {
            c.bus.write32(0x0052_d688, 0);
        }
    }

    /// Client struct for the SIF manager tests (`sceSifMCallRpc` et al.).
    pub(crate) const SIF_CLIENT: u32 = DATA + 0x100;

    /// Scratch packet used to back crafted `libmrpc_GetPacket` pools.
    pub(crate) const SIF_PACKET: u32 = DATA + 0x400;

    /// Write `len` bytes of packet slots at `base` (stride 0x40), with
    /// the used/free flag of slot `i` from `used(i)`.
    pub(crate) fn packet_slots(c: &mut Cpu, base: u32, len: u32, used: &dyn Fn(u32) -> bool) {
        for i in 0..len {
            for w in 0..16 {
                c.bus.write32(base + i * 0x40 + w * 4, 0);
            }
            if used(i) {
                c.bus.write32(base + i * 0x40 + 0x10, 1);
            }
            c.bus.write32(base + i * 0x40 + 0x18, 0x1000 + i);
        }
    }

    /// Common fixture: ELF image (format strings, tables), scrambled
    /// registers, game-like gp, the SIF RPC pool drained (the real
    /// `sceSifCallRpc` fails fast with -1), the MC client down, and the
    /// SIF packet pool zeroed. Each test raises what its seeds need.
    pub(crate) fn mrpc_setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x0040_b6d0 ^ (seed as u64) << 12 ^ salt);
        elf_image(c);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(SIF_RPC_POOL_COUNT, 0);
        c.bus.write32(LIBMC_CLIENT + 0x24, 0);
        c.bus.write32(MRPC_POOL, 0);
        c.bus.write32(MRPC_POOL + 4, 0);
        c.bus.write32(MRPC_POOL + 8, 0);
        r
    }

    /// Gate words of this module's fakes (in the machine's RAM).
    pub(crate) const OC698_WAIT_GATE: u32 = DATA + 0x7200;

    pub(crate) const OC698_DMA_GATE: u32 = DATA + 0x7204;

    pub(crate) const OC698_SEMA_FAIL_GATE: u32 = DATA + 0x7208;

    pub(crate) const OC698_SEMA_FAIL_SKIP: u32 = DATA + 0x720c;

    pub(crate) const OC698_GETREG_GATE: u32 = DATA + 0x7210;

    pub(crate) const OC698_GETREG_VALUE: u32 = DATA + 0x7214;

    pub(crate) const OC698_GATE_MAGIC: u32 = 0x4f43_3639;

    /// `WaitSema` with its gate set: the sema is already signalled (the IOP
    /// answered at once), so the wait returns its id without blocking.
    pub(crate) fn oc698_fake_wait_sema(c: &mut Cpu) {
        if c.bus.read32(OC698_WAIT_GATE) != OC698_GATE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(oc698_fake_wait_sema),
                ee::s15::f_00423de0__generated,
            );
        }
        c.g[V0][0] = sx(c.g[A0][0] as u32);
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `sceSifSetDma` with its gate set: the DMA queue is full, so it returns
    /// 0 and nothing is sent.
    pub(crate) fn oc698_fake_set_dma(c: &mut Cpu) {
        if c.bus.read32(OC698_DMA_GATE) != OC698_GATE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(oc698_fake_set_dma),
                ee::s15::f_00424160__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// Run on the main guest thread (a test machine has none), so the kernel
    /// calls that reschedule (`DeleteSema`) come back to the caller.
    pub(crate) fn oc698_on_thread(c: &mut Cpu) {
        let saved = (c.pc, c.g[A0], c.g[A1], c.g[RA]);
        ssx3_ps2::kernel::start_main_thread(c, saved.0, 0, 0);
        (c.pc, c.g[A0], c.g[A1], c.g[RA]) = saved;
    }

    /// Hook both fakes, open the gate at `gate`, and run on the main guest
    /// thread.
    pub(crate) fn oc698_answered_on_thread(c: &mut Cpu, gate: u32) {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00423DE0),
            oc698_fake_wait_sema,
            crate::difftest::fakes::prev_cell(oc698_fake_wait_sema),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00424160),
            oc698_fake_set_dma,
            crate::difftest::fakes::prev_cell(oc698_fake_set_dma),
        );
        c.bus.write32(gate, OC698_GATE_MAGIC);
        oc698_on_thread(c);
    }

    /// The syscall hook with its gates set: after `OC698_SEMA_FAIL_SKIP` more
    /// `CreateSema` calls (syscall 0x40), one fails with -1; `sceSifGetReg`
    /// (syscall 0x7a) returns the word at `OC698_GETREG_VALUE`; every other
    /// syscall goes to the machine's hook.
    pub(crate) fn oc698_syscall(c: &mut Cpu, at: u32) {
        if c.bus.read32(OC698_SEMA_FAIL_GATE) == OC698_GATE_MAGIC && c.g[V1][0] as u32 == 0x40 {
            let skip = c.bus.read32(OC698_SEMA_FAIL_SKIP);
            c.bus.write32(OC698_SEMA_FAIL_SKIP, skip.wrapping_sub(1));
            if skip == 0 {
                c.g[V0][0] = u64::MAX;
                return;
            }
        }
        if c.bus.read32(OC698_GETREG_GATE) == OC698_GATE_MAGIC && c.g[V1][0] as u32 == 0x7a {
            c.g[V0][0] = sx(c.bus.read32(OC698_GETREG_VALUE));
            return;
        }
        (ssx3_ps2::platform::HOOKS.syscall)(c, at)
    }

    /// Make the `CreateSema` after `skip` successful ones fail, on the main
    /// guest thread.
    pub(crate) fn oc698_create_sema_fails_after(c: &mut Cpu, skip: u32) {
        c.hooks.syscall = oc698_syscall;
        c.bus.write32(OC698_SEMA_FAIL_GATE, OC698_GATE_MAGIC);
        c.bus.write32(OC698_SEMA_FAIL_SKIP, skip);
        oc698_on_thread(c);
    }

    /// One free packet in the SIF RPC pool (`{total, packets, count}`).
    pub(crate) fn oc698_one_free_packet(c: &mut Cpu, total: u32) {
        c.bus.write32(SIF_RPC_POOL, total);
        c.bus.write32(SIF_RPC_POOL + 4, SIF_PACKET);
        c.bus.write32(SIF_RPC_POOL_COUNT, 1);
        packet_slots(c, SIF_PACKET, 1, &|_| false);
    }

    /// Zero the client struct at `SIF_CLIENT`.
    pub(crate) fn oc698_clear_client(c: &mut Cpu) {
        for i in 0..16 {
            c.bus.write32(SIF_CLIENT + i * 4, 0);
        }
    }

    driven!(oc698_write_back_gen_driven, ee::s15::f_00426358__generated);

    driven!(oc698_get_packet_gen_driven, ee::s15::f_004265d0__generated);

    /// Bind: no packet (-1); a free packet, in synchronous mode (sema made;
    /// the wait blocks with no IOP answering, or on the guest thread returns
    /// at once (the IOP answered: 0), or the send fails (-2)) and in
    /// asynchronous mode (mode bit 0: no sema, send only); the sema's
    /// `CreateSema` failing (-3, the packet freed).
    #[test]
    fn sce_sif_bind_rpc_matches() {
        check(
            ee::s15::f_00426b48__generated,
            sce_sif_bind_rpc,
            192,
            &|c, seed| {
                mrpc_setup(c, seed, 0x0042_6b48);
                c.pc = 0x0042_6b48;
                oc698_clear_client(c);
                c.g[A0][0] = SIF_CLIENT as u64;
                c.g[A1][0] = 0x2222;
                c.g[A2][0] = (seed / 4 % 2) as u64;
                if seed % 4 != 0 {
                    oc698_one_free_packet(c, seed % 2);
                    match seed / 8 % 3 {
                        1 => oc698_answered_on_thread(c, OC698_WAIT_GATE),
                        2 => oc698_answered_on_thread(c, OC698_DMA_GATE),
                        _ => {}
                    }
                } else {
                    oc698_on_thread(c);
                }
                if seed >= 120 {
                    oc698_create_sema_fails_after(c, 0);
                }
            },
        );
    }

    /// Call: no packet (-1); a free packet with write-back of the send and
    /// receive buffers (distinct or the same buffer, sizes zero or not) or
    /// none (mode bit 1); synchronous (sema, wait, delete) and asynchronous
    /// (mode bit 0, with or without an end callback) sends; the send failing
    /// (-2) and `CreateSema` failing (-3).
    #[test]
    fn sce_sif_call_rpc_matches() {
        check(
            ee::s15::f_00426d18__generated,
            sce_sif_call_rpc,
            384,
            &|c, seed| {
                mrpc_setup(c, seed, 0x0042_6d18);
                c.pc = 0x0042_6d18;
                oc698_clear_client(c);
                c.bus.write32(SIF_CLIENT + 0x14, (DATA + 0x80) as u32);
                c.g[A0][0] = SIF_CLIENT as u64;
                c.g[A1][0] = 0x77;
                c.g[A2][0] = (seed % 4) as u64;
                // Ninth argument (end_param) on the caller's stack.
                c.bus.write32(crate::difftest::SP, (DATA + 0x300) as u32);
                let (send, recv) = [
                    (DATA + 0x1400, DATA + 0x1500),
                    (DATA + 0x1440, DATA + 0x1440),
                    (DATA + 0x1400, DATA + 0x1500),
                    (DATA + 0x1480, DATA + 0x1480),
                ][(seed / 4 % 4) as usize];
                let (ssize, rsize) = [
                    (0x80u32, 0x40u32),
                    (0x40, 0x80),
                    (0, 0),
                    (0x80, 0),
                    (0, 0x40),
                ][(seed / 16 % 5) as usize];
                c.g[A3][0] = send as u64;
                c.g[T0][0] = ssize as u64;
                c.g[T1][0] = recv as u64;
                c.g[T2][0] = rsize as u64;
                c.g[T3][0] = (seed / 80 % 2 * 0x0041_2345) as u64;
                if seed / 2 % 3 != 0 {
                    oc698_one_free_packet(c, seed / 80 % 2);
                    match seed / 240 + seed / 8 % 3 {
                        1 => oc698_answered_on_thread(c, OC698_WAIT_GATE),
                        2 => oc698_answered_on_thread(c, OC698_DMA_GATE),
                        3 => oc698_create_sema_fails_after(c, 0),
                        _ => {}
                    }
                }
            },
        );
    }

    /// No packet, another call's packet (sequence mismatch), a matching
    /// packet not in use, and a matching packet in use.
    #[test]
    fn sce_sif_check_stat_rpc_matches() {
        check(
            ee::s15::f_00426f08__generated,
            sce_sif_check_stat_rpc,
            120,
            &|c, seed| {
                let mut r = mrpc_setup(c, seed, 0x0042_6f08);
                c.pc = 0x0042_6f08;
                oc698_clear_client(c);
                let seq = r.next_u32();
                c.bus
                    .write32(SIF_CLIENT, if seed % 4 == 0 { 0 } else { SIF_PACKET });
                c.bus
                    .write32(SIF_CLIENT + 4, if seed % 4 == 1 { seq ^ 1 } else { seq });
                c.bus.write32(SIF_PACKET + 0x18, seq);
                c.bus.write32(
                    SIF_PACKET + 0x10,
                    r.next_u32() & !1 | (seed % 4 == 3) as u32,
                );
                c.g[A0][0] = SIF_CLIENT as u64;
            },
        );
    }

    /// fs semaphore word (-1 until `sceFs_SemaInit` creates it).
    pub(crate) const FS_SEMA: u32 = 0x0045_5214;

    /// fd-table semaphore word (-1 until `sceFs_FdSemaInit` creates it).
    pub(crate) const FS_FD_SEMA: u32 = 0x0045_5218;

    /// Nonzero once `sceFsInit` ran.
    pub(crate) const FS_INITIALISED: u32 = 0x0045_520c;

    /// "SIF RPC library initialised" word of `sceSifInitRpc`.
    pub(crate) const SIF_RPC_INITIALISED: u32 = 0x0045_5180;

    /// The fd table: 32 entries of 16 bytes, in-use word at +4.
    pub(crate) const FS_FD_TABLE: u32 = 0x0052_ec00;

    /// The RPC stamp compared by `sceFs_NeedsRebind`, and the two known ones.
    pub(crate) const FS_STAMP: u32 = 0x0052_ee28;

    pub(crate) const FS_STAMP_A: u32 = 0x0045_5164;

    pub(crate) const FS_STAMP_B: u32 = 0x0045_5220;

    /// The fs RPC client (its server word is at +0x24).
    #[allow(dead_code)]
    pub(crate) const FS_CLIENT: u32 = 0x0052_ee00;

    /// Shared fs state for the open/init fixtures: which semaphores exist,
    /// whether the fs is initialised, stamps (a rebind needed on seed % 7 == 3),
    /// a full fd table (seed % 5 == 4) and SIF packets (seed % 9 == 8).
    pub(crate) fn fs_setup(c: &mut Cpu, seed: u32) {
        c.bus
            .write32(FS_SEMA, if seed % 2 == 0 { 7 } else { u32::MAX });
        c.bus
            .write32(FS_FD_SEMA, if seed / 2 % 2 == 0 { 9 } else { u32::MAX });
        c.bus
            .write32(FS_INITIALISED, if seed % 3 == 0 { 0 } else { 1 });
        c.bus.write32(SIF_RPC_INITIALISED, 1);
        if seed % 7 == 3 {
            put_words(c, FS_STAMP, &[0x0101_0101]);
            put_words(c, FS_STAMP_A, &[0x0202_0202]);
            put_words(c, DATA + 0x40, &[0x0303_0303]);
            put_words(c, FS_STAMP_B, &[DATA + 0x40]);
        }
        for i in 0..32 {
            c.bus
                .write32(FS_FD_TABLE + 16 * i + 4, (seed % 5 == 4) as u32);
        }
        sif_packet_setup(c, seed);
    }

    driven!(
        sce_sif_init_iop_heap_gen_driven,
        ee::s15::f_0042ab18__generated
    );

    /// `sceFsInit`: SIF init, handlers, bind spin, fd semaphore, init RPC.
    #[allow(dead_code)]
    pub(crate) fn fs_init_setup(c: &mut Cpu, seed: u32) {
        fs_setup(c, seed);
        // SIF RPC init already ran on most seeds; the others run it for real.
        c.bus.write32(SIF_RPC_INITIALISED, (seed % 5 != 0) as u32);
        c.bus
            .write32(FS_CLIENT + 0x24, if seed % 4 < 2 { 0 } else { 0x1_0000 });
    }

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) use crate::game::lib::eafile::tests::oc813_cd_init_setup;

    pub(crate) use crate::game::lib::eafile::tests::oc813_hook_all;

    pub(crate) use crate::game::lib::eafile::tests::OC813_BIND_LEFT;
    pub(crate) use crate::game::lib::eafile::tests::OC813_BIND_RES;
    pub(crate) use crate::game::lib::eafile::tests::OC813_CALL_RES;

    pub(crate) use crate::game::lib::eafile::tests::OC813_DINTR_VAL;

    pub(crate) use crate::game::lib::eafile::tests::OC813_GATE;

    pub(crate) use crate::game::lib::eafile::tests::OC813_MAGIC;

    pub(crate) use crate::game::lib::eafile::tests::OC813_SEEDS;

    /// The fixture reaches the early outs, the directory-list and root-scan
    /// branches and the full init: many distinct cycle totals.
    #[test]
    fn ea_file_cd_init_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..OC813_SEEDS {
            let mut c = fresh();
            oc813_cd_init_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s14::f_003e4040__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 12,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
    }

    /// `sceFsInit`: brings up SIF RPC, binds the fs RPC server (retrying
    /// while the server word is 0), clears the fd table, creates the fd
    /// semaphore and asks the IOP for its version (`sceSifCallRpc`).
    pub(crate) fn oc813_fs_init_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 813_002, 12);
        oc813_hook_all();
        c.bus.write32(OC813_GATE, OC813_MAGIC);
        c.pc = 0x0042_7a90;
        // sceSifInitRpc already done (its flag), so the real callee is short.
        c.bus.write32(0x0045_5180, 1);
        c.bus.write32(OC813_DINTR_VAL, seed & 1);
        let case = (seed >> 1) % 5;
        c.bus
            .write32(OC813_BIND_RES, if case == 2 { u32::MAX } else { 0 });
        c.bus.write32(OC813_BIND_LEFT, (case == 4) as u32);
        c.bus
            .write32(OC813_CALL_RES, if case == 3 { u32::MAX } else { 0 });
        // The IOP's reply (uncached alias of 0x52e340): version word at +4.
        put_words(
            c,
            0x0052_e340,
            &[
                seed.wrapping_mul(0x9e37_79b9),
                if case == 0 { 2 } else { 3 },
            ],
        );
        c.bus.write32(0x0045_5218, 5 + seed % 3);
    }

    #[test]
    fn sce_fs_init_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..40 {
            let mut c = fresh();
            oc813_fs_init_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_00427a90__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 6,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
    }
}
