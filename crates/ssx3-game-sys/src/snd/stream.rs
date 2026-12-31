//! The SND streams: the stream records and their requests, the packet player that hands the
//! decoders their blocks, and the service pass that feeds them from the stream files
//! (`docs/porting/sound-native.md`, "The streams").

pub mod channels;
pub mod feed;
pub mod packets;
pub mod state;
