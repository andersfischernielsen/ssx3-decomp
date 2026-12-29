//! SIF: the EE↔IOP link, with the IOP side provided natively.
//!
//! The game's own EE-side SIF/RPC library code runs recompiled. It talks to
//! the IOP by DMA (`SifSetDma` syscall) and receives replies through SIF0 DMA
//! interrupts. This module plays the IOP: it parses the command packets the EE
//! sends, answers RPC calls with native implementations of the IOP servers
//! (loadfile, fileio, iopheap, cdvdfsv, pad, mc, EA's sound driver), and writes
//! reply packets into the EE's receive buffer, raising DMAC channel 5.
//!
//! Protocol details are ported from ps2-web-recomp `runtime/src/iop/sif.cpp`
//! and `cdvdfsv.cpp` (MIT, Copyright (c) 2026 Samir Nuri).

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use crate::cpu::Cpu;
use crate::iso::{Disc, SECTOR};
use ssx3_ee_rt::Time;

const RPC_RECV_ADDR: u32 = 0xDEAD_BEF0;
const SERVER_XOR: u32 = 0xACAC_ACAC;
const CMD_BUFFER: u32 = 0x0001_E000;
const CMD_REND: u32 = 0x8000_0008;
const CMD_SET_SREG: u32 = 0x8000_0001;

/// An EE → IOP DMA (`SifSetDma`) takes this to start ...
const SIF_DMA_START: Time = Time::from_cycles(256);
/// ... and this per byte: one byte per bus clock.
const SIF_DMA_BYTE: Time = Time::from_bus_cycles(1);

/// `(method, args, send_size, recv, recv_size) -> done`
type Server = fn(&mut Cpu, u32, u32, u32, u32, u32) -> bool;

pub struct Sif {
    mainaddr: u32,
    msflag: u32,
    smflag: u32,
    ee_recv: u32,
    data_addr: u32,
    processed: bool,
    outgoing: VecDeque<Vec<u8>>,
    sreg: [u32; 32],
    ee_dma_id: u32,
    /// When the last EE → IOP DMA is done.
    ee_dma_done: Time,
    pub disc: Option<Disc>,
    fds: BTreeMap<i32, (u32, u32, u32)>, // fd → (sector, size, pos)
    next_fd: i32,
    iop_heap: u32,
    stream_pos: u32,
    pub trace: bool,
    pub loaded_modules: Vec<String>,
    pub unknown_servers: BTreeMap<u32, u32>,
    /// Host pad state (active-high button bits) per port.
    pub pad_buttons: [u16; 2],
    /// Host analog sticks per port: rx, ry, lx, ly (0x80 = centre).
    pub pad_sticks: [[u8; 4]; 2],
    pub loadfile_version: [u8; 4],
    pub pads: Vec<crate::pad::OpenPort>,
    pub pad_frame: u32,
    /// EA's SNDDRV ('SND') has been bound; it then expects periodic ticks.
    pub snd_bound: bool,
    /// Recompiled IOP (`SSX3_IOP=1`), see `iop_bridge.rs`.
    pub iop: Option<Box<crate::iop_bridge::IopSide>>,
    /// Native sound driver (`SSX3_SND=native`), see `snd_native.rs`.
    pub native_snd: Option<Box<crate::snd_native::NativeSnd>>,
}

impl Default for Sif {
    fn default() -> Self {
        Self::new()
    }
}

impl Sif {
    pub fn new() -> Self {
        Self {
            mainaddr: 0,
            msflag: 0,
            smflag: 0x60000,
            ee_recv: 0,
            data_addr: 0,
            processed: true,
            outgoing: VecDeque::new(),
            sreg: [0; 32],
            ee_dma_id: 1,
            ee_dma_done: Time::ZERO,
            disc: None,
            fds: BTreeMap::new(),
            next_fd: 3,
            iop_heap: 0x0010_0000,
            stream_pos: 0,
            trace: ssx3_core::config::var("SSX3_TRACE_SIF").is_some(),
            loaded_modules: Vec::new(),
            unknown_servers: BTreeMap::new(),
            pad_buttons: [0; 2],
            pad_sticks: [[0x80; 4]; 2],
            loadfile_version: *b"3000",
            pads: Vec::new(),
            pad_frame: 0,
            snd_bound: false,
            iop: None,
            native_snd: None,
        }
    }

    pub fn open_disc(&mut self, path: PathBuf) -> std::io::Result<()> {
        self.disc = Some(Disc::open(&path)?);
        Ok(())
    }
}

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.bus.ram_u32(a & 0x01FF_FFFF)
}
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.bus.set_ram_u32(a & 0x01FF_FFFF, v);
}

/// EA's SNDDRV → EE command (SIF user command 1): `kind` 0 = tick (opt =
/// the IOP address for the next tag buffer), 2 = upload done (opt = token).
pub(crate) fn send_user_cmd1(c: &mut Cpu, opt: u32, kind: u32) {
    send(c, &[0x14, 0, 1, opt, kind]);
}

/// Queue a raw IOP → EE packet (used by the recompiled IOP).
pub(crate) fn send_raw(c: &mut Cpu, bytes: Vec<u8>) {
    m!(c).sif.outgoing.push_back(bytes);
    pump(c);
}

fn send(c: &mut Cpu, words: &[u32]) {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    m!(c).sif.outgoing.push_back(bytes);
    pump(c);
}

/// RPC end packet: header(4 words) + record, packet, rpc, client, command,
/// server, buffer, cbuffer.
#[allow(clippy::too_many_arguments)]
fn rend(
    dest: u32,
    record: u32,
    packet: u32,
    rpc: u32,
    client: u32,
    command: u32,
    server: u32,
    buf: u32,
    cbuf: u32,
) -> [u32; 12] {
    [
        48, dest, CMD_REND, 0, record, packet, rpc, client, command, server, buf, cbuf,
    ]
}

/// Deliver the next queued packet to the EE once it acknowledged the last.
pub fn pump(c: &mut Cpu) {
    if !m!(c).sif.processed || m!(c).sif.outgoing.is_empty() || m!(c).sif.ee_recv == 0 {
        return;
    }
    let p = m!(c).sif.outgoing.pop_front().unwrap();
    if m!(c).sif.trace {
        let w: Vec<String> = p
            .chunks(4)
            .take(12)
            .map(|b| format!("{:08x}", u32::from_le_bytes(b.try_into().unwrap())))
            .collect();
        eprintln!("[sif] -> ee {}", w.join(" "));
    }
    let at = m!(c).sif.ee_recv;
    c.bus.write_bytes(at, &p);
    m!(c).sif.processed = false;
    m!(c).hw.d_stat |= 1 << 5;
    m!(c).hw.irq_dirty = true;
    c.request_event();
    if m!(c).kernel.trace_threads {
        eprintln!("[thread] force cyc {}", c.now());
    }
}

pub fn packet_processed(c: &mut Cpu) {
    m!(c).sif.processed = true;
    pump(c);
}

pub fn get_reg(c: &mut Cpu, reg: u32) -> u32 {
    match reg {
        1 => m!(c).sif.mainaddr,
        2 => CMD_BUFFER,
        3 => m!(c).sif.msflag,
        4 => m!(c).sif.smflag,
        0x8000_0000 => 0,
        0x8000_0002 => 1,
        r if r & 0x8000_0000 != 0 => m!(c).sif.sreg[(r & 31) as usize],
        _ => 0,
    }
}

pub fn set_reg(c: &mut Cpu, reg: u32, v: u32) {
    match reg {
        1 => m!(c).sif.mainaddr = v,
        3 => m!(c).sif.msflag |= v,
        // SMFLAG keeps SIFINIT|CMDINIT|BOOTEND set: our IOP is always booted.
        4 => {}
        r if r & 0x8000_0000 != 0 => m!(c).sif.sreg[(r & 31) as usize] = v,
        _ => {}
    }
}

pub fn dma_stat(c: &mut Cpu, id: u32) -> i32 {
    if id + 1 == m!(c).sif.ee_dma_id && c.now() < m!(c).sif.ee_dma_done {
        0
    } else {
        -1
    }
}

/// `SifSetDma(transfers, count)`: each transfer is {src, dest, size, attr}.
pub fn set_dma(c: &mut Cpu, transfers: u32, count: u32) -> u32 {
    let count = count.max(1);
    let mut bytes = 0u64;
    for i in 0..count {
        let base = transfers + i * 16;
        let src = rd(c, base) & 0x01FF_FFFF;
        let dst = rd(c, base + 4);
        let size = rd(c, base + 8) & 0x7FFF_FFFF;
        bytes += size as u64;
        transfer(c, src, dst, size);
    }
    finish_dma(c, bytes)
}

/// One transfer of a list: to the RPC receive area, the reboot or command buffers, or plain data.
fn transfer(c: &mut Cpu, src: u32, dst: u32, size: u32) {
    if dst == RPC_RECV_ADDR {
        m!(c).sif.data_addr = src;
    } else if dst == 0 {
        reboot(c, src);
    } else if dst == CMD_BUFFER {
        command(c, src, size);
    } else {
        // Plain EE→IOP data: mirror into IOP RAM.
        let data = c.bus.read_bytes(src, size as usize);
        let o = (dst & 0x1F_FFFF) as usize;
        let end = (o + data.len()).min(m!(c).iop.len());
        let n = end.saturating_sub(o);
        m!(c).iop[o..end].copy_from_slice(&data[..n]);
        crate::snd_native::note_dma(c, dst, size);
    }
}

/// The DMA's completion time and id, after the transfers of one `SifSetDma`.
fn finish_dma(c: &mut Cpu, bytes: u64) -> u32 {
    let done = m!(c).sif.ee_dma_done.max(c.now()) + SIF_DMA_START + SIF_DMA_BYTE * bytes;
    m!(c).sif.ee_dma_done = done;
    let id = m!(c).sif.ee_dma_id;
    m!(c).sif.ee_dma_id += 1;
    id
}

fn reboot(c: &mut Cpu, src: u32) {
    let path = c.bus.read_cstr(src + 24);
    if path.is_empty() {
        // Not a reboot request: plain data DMA'd to IOP address 0.
        return;
    }
    eprintln!("[sif] IOP reboot: \"{path}\"");
    // The replacement IOP image carries its own LOADFILE; libsif checks its
    // version string ("PsIIloadfile" + 4 digits) after the reboot.
    if let Some(img) = path.split_once(' ').map(|(_, p)| p.to_string())
        && let Some(d) = m!(c).sif.disc.as_mut()
        && let Some(e) = d.find(&img)
    {
        let data = d.read_vec(e.sector, e.size.div_ceil(SECTOR as u32));
        let tag = b"PsIIloadfile";
        if let Some(i) = data.windows(tag.len()).position(|w| w == tag) {
            let v = &data[i + tag.len()..i + tag.len() + 4];
            m!(c).sif.loadfile_version.copy_from_slice(v);
            eprintln!("[sif] LOADFILE version {}", String::from_utf8_lossy(v));
        }
    }
}

fn command(c: &mut Cpu, src: u32, size: u32) {
    let w: Vec<u32> = (0..14).map(|i| rd(c, src + i * 4)).collect();
    let cid = w[2];
    if m!(c).sif.trace {
        let s: Vec<String> = w.iter().map(|x| format!("{x:08x}")).collect();
        eprintln!("[sif] ee -> cmd {}", s.join(" "));
    }
    let _ = size;
    // SSX3_IOP=1: commands for the recompiled IOP modules go there instead.
    let data_addr = m!(c).sif.data_addr;
    if crate::iop_bridge::command(c, &w, data_addr, src) {
        return;
    }
    match cid {
        0x8000_0001 => {
            // SET_SREG from the EE. IOP modules acknowledge their init handshakes by
            // setting the same register on the EE side; echo it back.
            m!(c).sif.sreg[(w[4] & 31) as usize] = w[5];
            send(c, &[24, 0, CMD_SET_SREG, 0, w[4], w[5]]);
        }
        0x8000_0002 => {
            if w[3] == 0 {
                m!(c).sif.ee_recv = w[4] & 0x01FF_FFFF;
            } else {
                send(c, &[24, 0, CMD_SET_SREG, 0, 0, 1]);
            }
        }
        0x8000_0008 => {} // RPC end for IOP-side clients: we have none.
        0x8000_0009 => {
            // Bind: record, packet, rpc, client, server id.
            let (record, packet, rpc, client, server) = (w[4], w[5], w[6], w[7], w[8]);
            if server == 0x0053_4E44 {
                m!(c).sif.snd_bound = true;
            }
            let known = server_for(server).is_some();
            if !known {
                *m!(c).sif.unknown_servers.entry(server).or_default() += 1;
            }
            if m!(c).sif.trace || !known {
                eprintln!(
                    "[sif] bind {server:#010x}{}",
                    if known {
                        ""
                    } else {
                        " (no HLE server; answering generically)"
                    }
                );
            }
            let r = rend(
                w[1],
                record,
                packet,
                rpc,
                client,
                0x8000_0009,
                server ^ SERVER_XOR,
                RPC_RECV_ADDR,
                0xDEAD_CAFE,
            );
            send(c, &r);
        }
        0x8000_000A => {
            // Call: record, packet, rpc, client, fno, ssize, recv, rsize, rmode, server.
            let (record, packet, rpc, client) = (w[4], w[5], w[6], w[7]);
            let (fno, ssize, recv, rsize, server) = (w[8], w[9], w[10], w[11], w[13] ^ SERVER_XOR);
            let args = m!(c).sif.data_addr;
            if m!(c).sif.trace {
                eprintln!(
                    "[sif] call {server:#010x} fn {fno:#x} send {ssize} recv {recv:#x}/{rsize}"
                );
            }
            let done = match server_for(server) {
                Some(f) => f(c, fno, args, ssize, recv & 0x01FF_FFFF, rsize),
                None => {
                    *m!(c).sif.unknown_servers.entry(server).or_default() += 1;
                    if rsize > 0 {
                        let z = vec![0u8; rsize as usize];
                        c.bus.write_bytes(recv, &z);
                    }
                    true
                }
            };
            if done {
                let r = rend(w[1], record, packet, rpc, client, 0x8000_000A, 0, 0, 0);
                send(c, &r);
            }
        }
        0x8000_000C => {
            // Get other data: copy IOP memory to EE.
            let (record, packet, rpc, receive, srca, dst, n) =
                (w[4], w[5], w[6], w[7], w[8], w[9], w[10]);
            let o = (srca & 0x1F_FFFF) as usize;
            let data = m!(c).iop[o..(o + n as usize).min(0x20_0000)].to_vec();
            c.bus.write_bytes(dst, &data);
            let r = rend(w[1], record, packet, rpc, receive, 0x8000_000C, 0, 0, 0);
            send(c, &r);
        }
        // EA SNDDRV user command 0. Type 1 = "upload this block to SPU RAM"
        // (id at +0x14, see 0x3c4450); the driver acknowledges with user
        // command 1, type 2, opt = id (handled at 0x3c1578 → 0x3c4918).
        0 => {
            if crate::snd_native::enabled() {
                let packet: Vec<u8> = w.iter().take(12).flat_map(|v| v.to_le_bytes()).collect();
                if let Some(token) = crate::snd_native::user_cmd0(c, &packet)
                    && token != 0
                {
                    crate::snd_native::reply(c, token, 2);
                }
            } else if w[4] == 1 {
                send(c, &[0x14, 0, 1, w[5], 2]);
            } else if m!(c).sif.trace {
                eprintln!("[snd] user cmd type {}", w[4]);
            }
        }
        _ => {
            if m!(c).sif.trace {
                eprintln!("[sif] unhandled command {cid:#010x}");
            }
        }
    }
}

fn server_for(id: u32) -> Option<Server> {
    Some(match id {
        0x8000_0001 => fileio,
        0x8000_0003 => iopheap,
        0x8000_0006 => loadfile,
        0x8000_0592 => cd_init,
        0x8000_0593 => cd_scmd,
        0x8000_0595 => cd_ncmd,
        0x8000_0596 => cd_misc,
        0x8000_0597 => cd_search,
        0x8000_059A | 0x8000_059C => cd_ready,
        0x8000_0100 | 0x8000_0101 => crate::pad::rpc,
        0x8000_0400 if crate::mc_native::enabled() => crate::mc_native::rpc,
        0x8000_0400 => mcserv,
        0x0053_4E44 => snd,
        _ => return None,
    })
}

// ------------------------------------------------------------------ servers

fn loadfile(c: &mut Cpu, method: u32, args: u32, _s: u32, ret: u32, _rs: u32) -> bool {
    match method {
        0x00 => {
            let path = c.bus.read_cstr(args + 8);
            eprintln!("[loadfile] {path}");
            if let Some((id, result)) = crate::iop_bridge::load_module(c, &path) {
                m!(c).sif.loaded_modules.push(path);
                wr(c, ret, id);
                wr(c, ret + 4, result);
                return true;
            }
            m!(c).sif.loaded_modules.push(path);
            let id = m!(c).sif.loaded_modules.len() as u32 + 1;
            wr(c, ret, id);
            wr(c, ret + 4, 0);
        }
        0x06 => {
            m!(c).sif.loaded_modules.push("<buffer>".into());
            let id = m!(c).sif.loaded_modules.len() as u32 + 1;
            wr(c, ret, id);
            wr(c, ret + 4, 0);
        }
        0x09 => wr(c, ret, (-202i32) as u32),
        0xFF => {
            let v = m!(c).sif.loadfile_version;
            c.bus.write_bytes(ret, &v)
        }
        _ => wr(c, ret, 0),
    }
    true
}

fn iopheap(c: &mut Cpu, method: u32, args: u32, _s: u32, ret: u32, _rs: u32) -> bool {
    match method {
        1 | 4 => {
            let size = (rd(c, args) + 255) & !255;
            let a = m!(c).sif.iop_heap;
            m!(c).sif.iop_heap += size;
            if m!(c).sif.iop_heap > 0x1F_0000 {
                m!(c).sif.iop_heap = 0x10_0000;
            }
            wr(c, ret, a)
        }
        5 => wr(c, ret, 0x20_0000),
        6 | 7 => wr(c, ret, 0x0E_0000),
        _ => wr(c, ret, 0),
    }
    true
}

fn fileio(c: &mut Cpu, method: u32, args: u32, _s: u32, ret: u32, _rs: u32) -> bool {
    let word = |c: &mut Cpu, i: u32| rd(c, args + 4 * i);
    let result: i32 = match method {
        0 => {
            let path = c.bus.read_cstr(args + 4);
            let found = if path.to_ascii_lowercase().starts_with("cdrom") {
                m!(c).sif.disc.as_mut().and_then(|d| d.find(&path))
            } else {
                None
            };
            let r = match found {
                Some(e) if !e.dir => {
                    let fd = m!(c).sif.next_fd;
                    m!(c).sif.next_fd += 1;
                    m!(c).sif.fds.insert(fd, (e.sector, e.size, 0));
                    fd
                }
                _ => -2,
            };
            eprintln!("[fileio] open {path} -> {r}");
            r
        }
        1 => {
            let fd = word(c, 0) as i32;
            if m!(c).sif.fds.remove(&fd).is_some() {
                0
            } else {
                -9
            }
        }
        2 => {
            let (fd, buf, n) = (word(c, 0) as i32, word(c, 1), word(c, 2));
            match m!(c).sif.fds.get(&fd).copied() {
                Some((sector, size, pos)) => {
                    let n = n.min(size.saturating_sub(pos));
                    let data = read_file(c, sector, pos, n);
                    c.bus.write_bytes(buf, &data);
                    m!(c).sif.fds.insert(fd, (sector, size, pos + n));
                    n as i32
                }
                None => -9,
            }
        }
        3 => word(c, 2) as i32,
        4 => {
            let (fd, off, whence) = (word(c, 0) as i32, word(c, 1) as i32, word(c, 2));
            match m!(c).sif.fds.get(&fd).copied() {
                Some((sector, size, pos)) => {
                    let base = match whence {
                        0 => 0,
                        1 => pos as i64,
                        _ => size as i64,
                    };
                    let np = (base + off as i64).clamp(0, size as i64) as u32;
                    m!(c).sif.fds.insert(fd, (sector, size, np));
                    np as i32
                }
                None => -9,
            }
        }
        _ => {
            eprintln!("[fileio] method {method}");
            -1
        }
    };
    wr(c, ret, result as u32);
    true
}

fn read_file(c: &mut Cpu, sector: u32, pos: u32, n: u32) -> Vec<u8> {
    let Some(d) = m!(c).sif.disc.as_mut() else {
        return vec![0; n as usize];
    };
    let first = sector + pos / SECTOR as u32;
    let skip = (pos % SECTOR as u32) as usize;
    let count = (skip as u32 + n).div_ceil(SECTOR as u32);
    let buf = d.read_vec(first, count);
    buf[skip..skip + n as usize].to_vec()
}

/// Read `count` sectors from the disc into EE memory at `dst`.
pub fn read_sectors_to_ee(c: &mut Cpu, sector: u32, count: u32, dst: u32) {
    let data = match m!(c).sif.disc.as_mut() {
        Some(d) => d.read_vec(sector, count),
        None => vec![0; count as usize * SECTOR],
    };
    c.bus.write_bytes(dst, &data);
}

fn cd_init(c: &mut Cpu, _m: u32, _a: u32, _s: u32, ret: u32, rsize: u32) -> bool {
    if rsize >= 16 {
        wr(c, ret + 12, 0xFF);
    }
    true
}

fn bcd(v: u32) -> u8 {
    (((v / 10) << 4) | (v % 10)) as u8
}

fn cd_scmd(c: &mut Cpu, method: u32, _a: u32, _s: u32, ret: u32, rsize: u32) -> bool {
    match method {
        0x01 => {
            // Fixed RTC by default so runs are reproducible (the game seeds its
            // RNG from it, e.g. the rider line-up). SSX3_RTC=<unix secs> pins a
            // specific time; SSX3_REAL_CLOCK=1 uses the host clock.
            let secs = crate::clock::seconds(12 * 3600);
            let (s, m, h) = (
                (secs % 60) as u32,
                (secs / 60 % 60) as u32,
                (secs / 3600 % 24) as u32,
            );
            wr(c, ret, 1);
            c.bus.write_bytes(
                ret + 4,
                &[
                    0,
                    bcd(s),
                    bcd(m),
                    bcd((h + 9) % 24),
                    0,
                    bcd(14),
                    bcd(10),
                    bcd(26),
                ],
            );
        }
        0x03 => wr(c, ret, 0x14),
        0x04 => wr(c, ret, 0),
        0x05 => {
            wr(c, ret, 1);
            wr(c, ret + 4, 0);
        }
        0x0C => wr(c, ret, 0x0A),
        0x27 => {
            wr(c, ret, 1);
            wr(c, ret + 4, 0);
            if rsize >= 12 {
                wr(c, ret + 8, 0);
            }
        }
        _ => {
            eprintln!("[cdvdfsv] S command {method:#x}");
            wr(c, ret, 1);
        }
    }
    true
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn settings_reach_both_clock_consumers() {
        // Isolate environment and the process-wide provider from parallel tests.
        let Ok(expected) = std::env::var("SSX3_CLOCK_TEST_EXPECT") else {
            for (name, real, rtc, provider, expected) in [
                ("unset", None, None, None, "43200"),
                ("zero", Some("0"), None, None, "43200"),
                ("one", Some("1"), None, None, "host"),
                ("empty", Some(""), None, None, "host"),
                ("false", Some("false"), None, None, "host"),
                ("true", Some("true"), None, None, "host"),
                ("other", Some("2"), None, None, "host"),
                ("pinned", Some("1"), Some("3600"), None, "3600"),
                ("pinned-zero", Some("1"), Some("0"), None, "0"),
                ("invalid-rtc", Some("0"), Some("bad"), None, "43200"),
                ("provider", None, None, Some("1"), "host"),
                ("env-over-provider", Some("0"), None, Some("1"), "43200"),
            ] {
                let mut command = std::process::Command::new(std::env::current_exe().unwrap());
                command
                    .args([
                        "--exact",
                        "sif::clock_tests::settings_reach_both_clock_consumers",
                        "--nocapture",
                    ])
                    .env_remove("SSX3_REAL_CLOCK")
                    .env_remove("SSX3_RTC")
                    .env_remove("SSX3_CLOCK_TEST_PROVIDER")
                    .env("SSX3_CLOCK_TEST_EXPECT", expected);
                if let Some(value) = real {
                    command.env("SSX3_REAL_CLOCK", value);
                }
                if let Some(value) = rtc {
                    command.env("SSX3_RTC", value);
                }
                if let Some(value) = provider {
                    command.env("SSX3_CLOCK_TEST_PROVIDER", value);
                }
                let output = command.output().unwrap();
                assert!(
                    output.status.success(),
                    "{name}: {}\n{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            return;
        };
        if let Ok(value) = std::env::var("SSX3_CLOCK_TEST_PROVIDER") {
            assert!(
                ssx3_core::config::set_provider(Box::new(move |key| {
                    (key == "SSX3_REAL_CLOCK").then(|| value.clone())
                }))
                .is_ok()
            );
        }
        let host_now = || {
            web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        let before = host_now();
        let mut c = crate::new_cpu();
        assert!(cd_scmd(&mut c, 1, 0, 0, 0x1000, 12));
        let cd = [
            c.bus.read8(0x1005),
            c.bus.read8(0x1006),
            c.bus.read8(0x1007),
        ];
        let mc = crate::mc_native::now();
        let after = host_now();
        let times: Vec<u64> = if expected == "host" {
            (before..=after).collect()
        } else {
            vec![expected.parse().unwrap()]
        };
        let matches = |sec: u64, bcd_encoded: bool| {
            let parts = [
                (sec % 60) as u8,
                (sec / 60 % 60) as u8,
                ((sec / 3600 + 9) % 24) as u8,
            ];
            if bcd_encoded {
                parts.map(|v| bcd(v as u32))
            } else {
                parts
            }
        };
        assert!(
            times.iter().any(|&sec| cd == matches(sec, true)),
            "CDVD: {cd:?}"
        );
        assert!(
            times.iter().any(|&sec| mc[1..4] == matches(sec, false)),
            "memory card: {mc:?}"
        );
    }
}

fn cd_ncmd(c: &mut Cpu, method: u32, args: u32, _s: u32, ret: u32, rsize: u32) -> bool {
    let (sector, count, dst) = (rd(c, args), rd(c, args + 4), rd(c, args + 8));
    match method {
        0x01 => {
            if rsize >= 4 {
                wr(c, ret, 0);
            }
            if m!(c).sif.trace {
                let mode = rd(c, args + 12);
                eprintln!(
                    "[cdvdfsv] read lsn {sector:#x} count {count} -> {dst:#x} mode {mode:#x} args {args:#x}"
                );
            }
            read_sectors_to_ee(c, sector, count, dst);
        }
        0x04 => wr(c, ret, 1),
        0x05 | 0x08 => {}
        0x09 => {
            let cmd = rd(c, args + 12);
            match cmd {
                1 => {
                    m!(c).sif.stream_pos = sector;
                    wr(c, ret, 1)
                }
                2 => {
                    let pos = m!(c).sif.stream_pos;
                    m!(c).sif.stream_pos += count;
                    wr(c, ret, count);
                    read_sectors_to_ee(c, pos, count, dst);
                }
                4 | 9 => {
                    m!(c).sif.stream_pos = sector;
                    wr(c, ret, 1)
                }
                6 => wr(c, ret, sector),
                _ => wr(c, ret, 1),
            }
        }
        0x0D => {
            // Read into IOP memory.
            if rsize >= 4 {
                wr(c, ret, 0);
            }
            let data = match m!(c).sif.disc.as_mut() {
                Some(d) => d.read_vec(sector, count),
                None => vec![0; count as usize * SECTOR],
            };
            let o = (dst & 0x1F_FFFF) as usize;
            let end = (o + data.len()).min(0x20_0000);
            m!(c).iop[o..end].copy_from_slice(&data[..end - o]);
        }
        0x0E => wr(c, ret, 2),
        _ => {
            eprintln!("[cdvdfsv] N command {method:#x}");
            wr(c, ret, 1);
        }
    }
    true
}

fn cd_misc(_c: &mut Cpu, _m: u32, _a: u32, _s: u32, _r: u32, _rs: u32) -> bool {
    true
}

fn cd_search(c: &mut Cpu, _m: u32, args: u32, size: u32, ret: u32, _rs: u32) -> bool {
    let off = if size == 0x124 { 0x20 } else { 0x24 };
    let path = c.bus.read_cstr(args + off);
    let found = m!(c).sif.disc.as_mut().and_then(|d| d.find(&path));
    if let Some(e) = &found {
        wr(c, args, e.sector);
        wr(c, args + 4, e.size);
    }
    eprintln!(
        "[cdvdfsv] search {path} -> {}",
        if found.is_some() { "found" } else { "missing" }
    );
    wr(c, ret, found.is_some() as u32);
    true
}

fn cd_ready(c: &mut Cpu, _m: u32, _a: u32, _s: u32, ret: u32, _rs: u32) -> bool {
    wr(c, ret, 2);
    true
}

/// Memory card server: report no card present.
fn mcserv(c: &mut Cpu, method: u32, _a: u32, _s: u32, ret: u32, rsize: u32) -> bool {
    if m!(c).sif.trace {
        eprintln!("[mcserv] method {method:#x}");
    }
    if rsize >= 4 {
        // -10: no card (mcGetInfo style results are negative on absence)
        wr(c, ret, (-10i32) as u32);
    }
    true
}

/// Per-VBlank IOP activity: EA's sound driver tick. SNDDRV sends user SIF
/// command 1 with type 0 every audio frame; the EE handler (0x3c1578) signals
/// the sound thread (0x3c19a8), which mixes and DMAs its next command buffer.
pub fn vblank(c: &mut Cpu) {
    crate::iop_bridge::vblank(c);
    if m!(c).sif.snd_bound && !crate::snd_native::enabled() {
        send(c, &[0x14, 0, 1, 0, 0]);
    }
}

/// EA's SNDDRV ('SND'): accept every request.
fn snd(c: &mut Cpu, method: u32, _a: u32, _s: u32, ret: u32, rsize: u32) -> bool {
    if crate::snd_native::enabled() {
        crate::snd_native::rpc(c, method, _a, _s);
    }
    if m!(c).sif.trace {
        eprintln!("[snd] method {method:#x} recv {rsize}");
    }
    if rsize > 0 {
        let z = vec![0u8; rsize as usize];
        c.bus.write_bytes(ret, &z);
    }
    true
}

/// `Hooks::sif_rpc`: an RPC answered directly (the typed libsif), without the command packets,
/// the DMA, the interrupt and the semaphore of the real round trip. Every server here finishes
/// at once, so the caller's wait is already over when this returns. `None` while the recompiled
/// IOP serves RPCs (its packets are the way to it).
pub fn native_rpc(c: &mut Cpu, op: ssx3_ee_rt::cpu::SifRpc) -> Option<[u32; 3]> {
    use ssx3_ee_rt::cpu::SifRpc;
    // The DMA and status requests are the machine's own, with or without the recompiled IOP.
    match op {
        SifRpc::Dma { src, dst, size } => {
            transfer(c, src & 0x01FF_FFFF, dst, size);
            return Some([finish_dma(c, size as u64), 0, 0]);
        }
        SifRpc::SetDma { transfers, count } => return Some([set_dma(c, transfers, count), 0, 0]),
        SifRpc::DmaStat { id } => return Some([dma_stat(c, id) as u32, 0, 0]),
        _ => {}
    }
    if m!(c).sif.iop.is_some() {
        return None;
    }
    match op {
        SifRpc::UserCmd { packet } => {
            if !crate::snd_native::enabled() {
                return None;
            }
            let w: Vec<u32> = (0..14).map(|i| rd(c, packet + i * 4)).collect();
            if w[2] != 0 {
                return None;
            }
            let bytes: Vec<u8> = w.iter().take(12).flat_map(|v| v.to_le_bytes()).collect();
            if let Some(token) = crate::snd_native::user_cmd0(c, &bytes)
                && token != 0
            {
                crate::snd_native::reply(c, token, 2);
            }
            Some([0; 3])
        }
        SifRpc::Dma { .. } | SifRpc::SetDma { .. } | SifRpc::DmaStat { .. } => None,
        SifRpc::Bind { server } => {
            if server == 0x0053_4E44 {
                m!(c).sif.snd_bound = true;
            }
            let known = server_for(server).is_some();
            if !known {
                *m!(c).sif.unknown_servers.entry(server).or_default() += 1;
            }
            if m!(c).sif.trace || !known {
                eprintln!(
                    "[sif] bind {server:#010x}{}",
                    if known {
                        ""
                    } else {
                        " (no HLE server; answering generically)"
                    }
                );
            }
            Some([server ^ SERVER_XOR, RPC_RECV_ADDR, 0xDEAD_CAFE])
        }
        SifRpc::Call {
            serve,
            fno,
            send,
            ssize,
            recv,
            rsize,
        } => {
            let server = serve ^ SERVER_XOR;
            if m!(c).sif.trace {
                eprintln!(
                    "[sif] call {server:#010x} fn {fno:#x} send {ssize} recv {recv:#x}/{rsize}"
                );
            }
            match server_for(server) {
                Some(f) => {
                    f(c, fno, send & 0x01FF_FFFF, ssize, recv & 0x01FF_FFFF, rsize);
                }
                None => {
                    *m!(c).sif.unknown_servers.entry(server).or_default() += 1;
                    if rsize > 0 {
                        let z = vec![0u8; rsize as usize];
                        c.bus.write_bytes(recv, &z);
                    }
                }
            }
            Some([0; 3])
        }
    }
}
