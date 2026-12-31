//! The SND streaming player (`SNDSTRM_*`): its functions moved to [`crate::snd::stream`]
//! (`packets`, `channels`, `feed`) over the typed state of `snd::stream::state`. The old paths
//! stay as re-exports.

pub use crate::snd::stream::channels::*;
pub use crate::snd::stream::feed::{
    calc_data_rate, frames_callback, parse_stream_header_value, release_callback, service,
};
pub use crate::snd::stream::packets::{
    call_find_by_channel, call_get_buffered_bytes, call_pop_block, call_release_bytes,
    call_run_callbacks,
};
