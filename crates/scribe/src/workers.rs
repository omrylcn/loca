//! The threads that talk to the speech-to-text endpoint: two that transcribe, one that asks its health.
//!
//! The engine hands a worker a job only when one is free, so at most [`IN_FLIGHT`] requests run and
//! the waiting queue stays the engine's (it can drop from it). Every thread ends when the engine does.
use std::sync::{mpsc, Arc, Mutex};
use tokio::sync::mpsc as tokio_mpsc;

use crate::engine::Event;
use crate::stt::{self, Job};
use crate::Settings;

/// Requests to the endpoint at once.
pub(crate) const IN_FLIGHT: usize = 2;

/// Starts the threads; jobs go in through the returned sender.
pub(crate) fn start(settings: &Settings, events: tokio_mpsc::Sender<Event>) -> mpsc::Sender<Job> {
    let (jobs, queue) = mpsc::channel::<Job>();
    let queue = Arc::new(Mutex::new(queue));
    for k in 0..IN_FLIGHT {
        let queue = queue.clone();
        let events = events.clone();
        let endpoint = settings.endpoint.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("loca-scribe-stt-{k}"))
            .spawn(move || {
                let agent = stt::agent();
                loop {
                    // A poisoned lock means the other worker panicked; this one goes on.
                    let job = match queue.lock() {
                        Ok(queue) => queue.recv(),
                        Err(poisoned) => poisoned.into_inner().recv(),
                    };
                    let Ok(job) = job else { return };
                    let done = stt::transcribe(&agent, &endpoint, &job);
                    drop(job);
                    if events.blocking_send(Event::Done(done)).is_err() {
                        return;
                    }
                }
            });
        if let Err(e) = spawned {
            eprintln!("loca-scribe: a speech-to-text worker could not start: {e}");
        }
    }
    let endpoint = settings.endpoint.clone();
    let every = settings.health_every;
    let spawned = std::thread::Builder::new()
        .name("loca-scribe-health".into())
        .spawn(move || {
            let agent = stt::agent();
            loop {
                let up = stt::healthy(&agent, &endpoint);
                if events.blocking_send(Event::Health(up)).is_err() {
                    return;
                }
                std::thread::sleep(every);
            }
        });
    if let Err(e) = spawned {
        eprintln!("loca-scribe: the health thread could not start: {e}");
    }
    jobs
}
