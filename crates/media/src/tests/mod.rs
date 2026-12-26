//! The in-process tests of loca-media: real str0m clients on loopback against the media loop.
mod admission;
pub(crate) mod faults;
mod forwarding;
mod full_call;
mod harness;
mod hostile;
mod impaired;
mod load;
mod screen;
mod soak;
mod tap;
mod tcp;
