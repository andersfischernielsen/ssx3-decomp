//! The EA stream files (EA REAL `stream.c`, the `STREAM_*` functions), native: a ring buffer in
//! the caller's memory block that reads queued files (through the EAFile layer) or memory
//! blocks, splits the data into chunks (`{type, size}` headers) and hands each chunk to a tap
//! chosen by the type filters. Users: the SND streams, world streaming, the script cache / RCMP
//! AV player and the menu movie.
//!
//! The stream header (`STREAMHEADERtag`) and the request, filter and tap arrays after it are
//! typed state ([`state`], `c.state::<StreamFiles>()`); the ring, the chunk headers in it, the
//! EAFile records and the caller's block outside the header stay guest memory. The handles the
//! callers keep stay guest addresses: a tap handle is the guest address of its 0x10-byte entry in
//! the old layout (`STREAM_create` returns the first one), the EAFile callbacks get the header
//! (block) address as their user data.

pub mod file;
pub mod read;
pub mod ring;
pub mod state;
