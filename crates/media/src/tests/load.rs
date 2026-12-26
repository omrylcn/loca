//! The measured limit: as many calls of twelve as the media process carries, the media binary as its own
//! process. Outside the gate; run in release, ideally with media on a CPU of its own:
//! `LOCA_MEDIA_TEST_CPU=2 taskset -c 3,4 cargo test --release -p loca-media -- --ignored --nocapture
//! how_many_calls`.
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use protocol::media::{CallId, ToMedia, MAX_CAP};

use super::harness::{deadline, Media, Peer, PeerOpts, PACKET_EVERY};

/// What one step of the load run saw.
struct Measured {
    calls: usize,
    sent: u64,
    delivered: u64,
    p50: Duration,
    p99: Duration,
    media_cpu: f64,
    rss_kib: u64,
    secs: f64,
}

/// Drives one call's twelve peers in this thread until all are connected, then for `window` after the
/// barrier; returns them.
fn drive(
    mut peers: Vec<Peer>,
    talkers: usize,
    start: Arc<Barrier>,
    window: Duration,
) -> (Vec<Peer>, Instant) {
    let by = deadline(Duration::from_secs(60));
    while !peers.iter().all(|p| p.connected) {
        for peer in &mut peers {
            peer.pump();
        }
        assert!(Instant::now() < by, "a call never connected");
        std::thread::sleep(Duration::from_millis(2));
    }
    start.wait();
    let began = Instant::now();
    let mut next = began;
    while began.elapsed() < window + Duration::from_millis(500) {
        for peer in &mut peers {
            peer.pump();
        }
        if Instant::now() >= next && began.elapsed() < window {
            next += PACKET_EVERY;
            for peer in peers.iter_mut().take(talkers) {
                peer.speak();
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    (peers, began)
}

fn measure(calls: usize, talkers: usize, window: Duration) -> Measured {
    let media = Media::spawn_binary(300);
    let (mut control, _) = media.control();
    let mut groups = Vec::new();
    let by = deadline(Duration::from_secs(120));
    for c in 0..calls {
        let call = CallId(format!("load-{c}"));
        control.send(&ToMedia::Open {
            call: call.clone(),
            cap: MAX_CAP,
        });
        let mut peers = Vec::new();
        for seat in 1..=MAX_CAP {
            control.send(&ToMedia::Admit {
                call: call.clone(),
                seat,
                muted: false,
                screen: false,
            });
            let (n, offer) = control.offer_in(&call, seat, by, &mut Vec::new());
            let (peer, answer) = Peer::answer_with(seat, &offer, media.addr(), PeerOpts::default());
            control.send(&ToMedia::Answer {
                call: call.clone(),
                seat,
                n,
                sdp: answer,
            });
            peers.push(peer);
        }
        groups.push(peers);
    }
    let barrier = Arc::new(Barrier::new(calls + 1));
    let threads: Vec<_> = groups
        .into_iter()
        .map(|peers| {
            let barrier = barrier.clone();
            std::thread::spawn(move || drive(peers, talkers, barrier, window))
        })
        .collect();
    barrier.wait();
    let (cpu0, _) = media.usage();
    let t0 = Instant::now();
    std::thread::sleep(window);
    let (cpu1, rss_kib) = media.usage();
    let secs = t0.elapsed().as_secs_f64();
    let (mut sent, mut delivered, mut latencies) = (0u64, 0u64, Vec::new());
    for thread in threads {
        let (peers, began) = thread.join().expect("a call's thread");
        let end = began + window;
        for me in &peers {
            sent += me
                .sent_at
                .iter()
                .filter(|t| **t >= began && **t < end)
                .count() as u64;
            for h in &me.heard {
                let from = &peers[usize::from(h.from) - 1];
                let at = from.sent_at[h.number as usize];
                if at >= began && at < end {
                    delivered += 1;
                    latencies.push(h.at.saturating_duration_since(at));
                }
            }
        }
    }
    latencies.sort_unstable();
    let pick = |q: f64| {
        latencies
            .get(((latencies.len() as f64 - 1.0) * q) as usize)
            .copied()
            .unwrap_or_default()
    };
    Measured {
        calls,
        sent,
        delivered,
        p50: pick(0.5),
        p99: pick(0.99),
        media_cpu: (cpu1 - cpu0).as_secs_f64() / secs,
        rss_kib,
        secs,
    }
}

fn run_until_late(talkers: usize, steps: &[usize]) {
    println!("{talkers} talking per call");
    println!("calls | packets/s in | forwarded/s | delivered | p50 ms | p99 ms | media CPU | media RSS MB");
    for &calls in steps {
        let m = measure(calls, talkers, Duration::from_secs(15));
        let expected = m.sent * u64::from(MAX_CAP - 1);
        let share = m.delivered as f64 / expected.max(1) as f64;
        println!(
            "{} | {:.0} | {:.0} | {:.2} % | {:.1} | {:.1} | {:.0} % | {:.1}",
            m.calls,
            m.sent as f64 / m.secs,
            m.delivered as f64 / m.secs,
            share * 100.0,
            m.p50.as_secs_f64() * 1000.0,
            m.p99.as_secs_f64() * 1000.0,
            m.media_cpu * 100.0,
            m.rss_kib as f64 / 1024.0
        );
        if share < 0.99 || m.p99 > Duration::from_millis(50) {
            println!("stops forwarding in time at {calls} calls");
            break;
        }
    }
}

#[test]
#[ignore = "a measured load run of several minutes; run in release"]
fn how_many_calls_of_twelve_all_talking_the_media_process_carries() {
    run_until_late(12, &[1, 2, 4, 6, 8, 10, 12, 14, 16, 20, 24]);
}

#[test]
#[ignore = "a measured load run of several minutes; run in release"]
fn how_many_calls_of_twelve_with_two_talking_the_media_process_carries() {
    run_until_late(2, &[4, 8, 16, 24, 32, 40, 48, 56, 64]);
}

/// What 180 waiting seats (15 calls whose browsers never answered) cost the media process while
/// nothing else happens: their own str0m timers, and the loop's ticks.
#[test]
#[ignore = "a measured run of the media binary"]
fn what_waiting_seats_cost_at_rest() {
    let media = Media::spawn_binary(300);
    let (mut control, _) = media.control();
    let by = deadline(Duration::from_secs(60));
    for c in 0..15 {
        let call = CallId(format!("rest-{c}"));
        control.send(&ToMedia::Open {
            call: call.clone(),
            cap: MAX_CAP,
        });
        for seat in 1..=MAX_CAP {
            control.send(&ToMedia::Admit {
                call: call.clone(),
                seat,
                muted: false,
                screen: false,
            });
        }
        control.offer_in(&call, MAX_CAP, by, &mut Vec::new());
    }
    std::thread::sleep(Duration::from_secs(2));
    let (cpu0, _) = media.usage();
    std::thread::sleep(Duration::from_secs(10));
    let (cpu1, rss) = media.usage();
    println!(
        "180 waiting seats at rest: {:.1} % of a core, {:.1} MB",
        (cpu1 - cpu0).as_secs_f64() * 10.0,
        rss as f64 / 1024.0
    );
}
