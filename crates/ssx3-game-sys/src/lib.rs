//! # ssx3-game-sys
//!
//! The PS2 system libraries the game links, as native Rust (`docs/plans/single-loop.md`,
//! milestone C3): the execution manager's frame handshake, the graphics manager's kick, libcdvd,
//! the EA file layer, sceFs, libmc, libusbkb and libkernel's setup. Semaphores are counters and
//! flags in typed machine state (`Cpu::state`), threads are jobs (`Hooks::start_job`), interrupt
//! handlers are routed by `Hooks::add_handler`. Each unit lists its replacements in `TYPED`
//! (address, register adapter, name); `ssx3-game` installs them over the register-level bodies.

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, mmi, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod appsync;
pub mod cdvd;
pub mod crt;
pub mod deci2;
pub mod dirtyrpc;
pub mod dma;
pub mod dtoa;
pub mod ea_mem_zero;
pub mod ea_mutex;
pub mod ea_stream;
pub mod ea_stream_file;
pub mod eafile;
pub mod ealib;
pub mod eh;
pub mod execman;
pub mod float_bits;
pub mod frame_state;
pub mod fs;
pub mod gfxman;
pub mod graph;
mod guest_call;
pub mod int64_multiply;
pub mod kernel;
pub mod malloc;
pub mod mc;
pub mod mpeg;
pub mod pad;
pub mod printf;
pub mod request_callback;
pub mod rtti;
pub mod scf;
pub mod sif;
pub mod snd;
pub mod snd_cfg;
pub mod snd_chan;
pub mod snd_dsp;
pub mod snd_ee;
pub mod snd_fx;
pub mod snd_handles;
pub mod snd_lookup;
pub mod snd_memory;
pub mod snd_state;
pub mod snd_util;
pub mod sndenc;
pub mod sndstrm;
pub mod softfp;
pub mod speech;
pub mod speech_bank;
pub mod stdio;
pub mod string;
pub mod usbkb;
pub mod wprintf;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        appsync::TYPED,
        cdvd::TYPED,
        crt::TYPED,
        deci2::TYPED,
        dirtyrpc::TYPED,
        dma::TYPED,
        dtoa::TYPED,
        ea_mem_zero::TYPED,
        ea_mutex::TYPED,
        ea_stream::file::TYPED,
        ea_stream::read::TYPED,
        ea_stream_file::TYPED,
        eafile::TYPED,
        ealib::TYPED,
        eh::TYPED,
        execman::TYPED,
        frame_state::TYPED,
        float_bits::TYPED,
        fs::TYPED,
        gfxman::TYPED,
        graph::TYPED,
        int64_multiply::TYPED,
        kernel::TYPED,
        malloc::TYPED,
        mc::TYPED,
        mpeg::TYPED,
        pad::TYPED,
        request_callback::TYPED,
        rtti::TYPED,
        scf::TYPED,
        sif::TYPED,
        snd::TYPED,
        snd_dsp::TYPED,
        snd_cfg::TYPED,
        snd_chan::TYPED,
        snd_ee::TYPED,
        snd::banks::TYPED,
        snd::channels::TYPED,
        snd::driver::TYPED,
        snd::play::TYPED,
        snd::voice_out::TYPED,
        snd_fx::TYPED,
        snd_handles::TYPED,
        snd_lookup::TYPED,
        snd_memory::TYPED,
        snd_util::TYPED,
        sndenc::TYPED,
        snd::stream::channels::TYPED,
        snd::stream::feed::TYPED,
        snd::stream::packets::TYPED,
        softfp::TYPED,
        speech::TYPED,
        stdio::TYPED,
        string::TYPED,
        usbkb::TYPED,
        wprintf::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
