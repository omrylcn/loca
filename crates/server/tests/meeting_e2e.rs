//! Meeting end to end: the real room-server and the real loca-media binary, with str0m clients as the people's browsers.
//!
//! Each test starts both processes on loopback (media beside room-server in the target directory; see
//! `kit`), seats people over REST, and drives every person's `/audio/ws` and WebRTC connection. The tests
//! take turns (`kit::exclusive`). The long ones (twelve people, seventeen meetings, thirty timed joins, a
//! page that never answers) are under `long::`; skip them with `-- --skip long::`.
#![cfg(target_os = "linux")]

#[path = "meeting_e2e/kit.rs"]
mod kit;
#[path = "meeting_e2e/table.rs"]
mod table;
#[path = "meeting_e2e/voices.rs"]
mod voices;

#[path = "meeting_e2e/long.rs"]
mod long;
#[path = "meeting_e2e/moderation.rs"]
mod moderation;
#[path = "meeting_e2e/recover.rs"]
mod recover;
#[path = "meeting_e2e/restarts.rs"]
mod restarts;
#[path = "meeting_e2e/screen.rs"]
mod screen;
#[path = "meeting_e2e/sound.rs"]
mod sound;
#[path = "meeting_e2e/together.rs"]
mod together;
#[path = "meeting_e2e/transcript.rs"]
mod transcript;
