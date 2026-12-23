//! The test bench: a media process on loopback (in a thread, or the real binary as a child process), a
//! stand-in room-server on its control socket, and str0m clients that stand in for browsers.
//!
//! Every wait ends at a wall-clock deadline.
mod media;
mod room;
mod tap;

pub(crate) use crate::test_support::{
    deadline, Heard, Impair, Peer, PeerOpts, Transport, PACKET_EVERY, UNITS_PER_PACKET,
};
pub(crate) use media::{Control, Media};
pub(crate) use room::Room;
pub(crate) use tap::TapReader;
