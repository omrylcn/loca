//! The browsers' sound: one thread that runs every person's WebRTC connection at the pace of real audio, apart from the signalling.
//!
//! A person's connection keeps sending and hearing while the test awaits a socket, a request or a
//! process restart, as a browser's does. Every person speaks a marked packet every 20 ms while
//! connected and not silenced.
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use loca_media::test_support::{Heard, Peer, PACKET_EVERY};

/// One person's connection.
pub struct Voice {
    pub peer: Peer,
    /// Speaks every 20 ms while true (a person who stopped sending, or a muted page that sends nothing).
    pub speaking: bool,
    /// Payloads to send instead, one every 20 ms, before any marked packet: real Opus, for the
    /// transcriber.
    pub script: std::collections::VecDeque<Vec<u8>>,
}

#[derive(Default)]
pub struct Line {
    /// By person.
    pub voices: BTreeMap<usize, Voice>,
    /// What stopped the thread, if a client failed.
    pub failed: Option<String>,
}

impl Line {
    pub fn peer(&self, person: usize) -> Option<&Peer> {
        self.voices.get(&person).map(|v| &v.peer)
    }

    /// Packets `listener` heard from `speaker`'s current connection that it sent after `after`.
    pub fn heard_after(&self, listener: usize, speaker: usize, after: Instant) -> usize {
        self.heard_list(listener, speaker, after).len()
    }

    /// The packets themselves, in the order heard.
    pub fn heard_list(&self, listener: usize, speaker: usize, after: Instant) -> Vec<Heard> {
        let (Some(me), Some(them)) = (self.peer(listener), self.peer(speaker)) else {
            return Vec::new();
        };
        me.heard
            .iter()
            .filter(|h| {
                h.from == them.seat
                    && h.at > after
                    && them
                        .sent_at
                        .get(h.number as usize)
                        .is_some_and(|t| *t > after)
            })
            .copied()
            .collect()
    }

    /// Whether everyone in `people` heard at least `n` packets from every other one, sent after `after`.
    pub fn all_hear_all(&self, people: &[usize], after: Instant, n: usize) -> bool {
        people.iter().all(|me| {
            people
                .iter()
                .filter(|o| *o != me)
                .all(|o| self.heard_after(*me, *o, after) >= n)
        })
    }

    /// For a failure message: who is connected and what each heard from each other since `after`.
    pub fn summary(&self, after: Instant) -> String {
        let people: Vec<usize> = self.voices.keys().copied().collect();
        people
            .iter()
            .map(|me| {
                let voice = &self.voices[me];
                let from: Vec<String> = people
                    .iter()
                    .filter(|o| *o != me)
                    .map(|o| format!("{o}:{}", self.heard_after(*me, *o, after)))
                    .collect();
                format!(
                    "person {me} seat {} connected {} speaking {} sent {} heard [{}]",
                    voice.peer.seat,
                    voice.peer.connected,
                    voice.speaking,
                    voice.peer.sent_at.len(),
                    from.join(" ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// The thread and the connections it runs. Stopped when dropped.
pub struct Voices {
    line: Arc<Mutex<Line>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Voices {
    pub fn start() -> Voices {
        let line = Arc::new(Mutex::new(Line::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (line, stop) = (line.clone(), stop.clone());
            std::thread::Builder::new()
                .name("e2e-voices".into())
                .spawn(move || run(&line, &stop))
                .expect("voices thread")
        };
        Voices {
            line,
            stop,
            thread: Some(thread),
        }
    }

    /// The connections, held while the guard lives; fails the test if a client failed.
    pub fn line(&self) -> MutexGuard<'_, Line> {
        let line = self.line.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(why) = &line.failed {
            panic!("a client's connection failed: {why}");
        }
        line
    }

    pub fn put(&self, person: usize, peer: Peer) {
        self.line().voices.insert(
            person,
            Voice {
                peer,
                speaking: true,
                script: Default::default(),
            },
        );
    }

    pub fn remove(&self, person: usize) -> Option<Voice> {
        self.line().voices.remove(&person)
    }

    /// The person sends these payloads, one every 20 ms, then goes on as before.
    pub fn say(&self, person: usize, payloads: Vec<Vec<u8>>) {
        if let Some(voice) = self.line().voices.get_mut(&person) {
            voice.script.extend(payloads);
        }
    }

    pub fn speaking(&self, person: usize, speaking: bool) {
        if let Some(voice) = self.line().voices.get_mut(&person) {
            voice.speaking = speaking;
        }
    }
}

impl Drop for Voices {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                eprintln!("the voices thread panicked");
            }
        }
    }
}

fn run(line: &Mutex<Line>, stop: &AtomicBool) {
    let mut next_speak = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let round = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut line = line.lock().unwrap_or_else(|e| e.into_inner());
            for voice in line.voices.values_mut() {
                voice.peer.pump();
            }
            if Instant::now() >= next_speak {
                next_speak = Instant::now() + PACKET_EVERY;
                for voice in line.voices.values_mut() {
                    if !voice.peer.connected {
                        continue;
                    }
                    if let Some(payload) = voice.script.pop_front() {
                        voice.peer.send_payload(payload);
                    } else if voice.speaking {
                        voice.peer.speak();
                    }
                }
            }
        }));
        if let Err(panic) = round {
            let why = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "a panic".into());
            line.lock().unwrap_or_else(|e| e.into_inner()).failed = Some(why);
            return;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
