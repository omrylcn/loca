//! The long run: one call of twelve for eight minutes with churn every two seconds (leaves and joins,
//! mutes, drops, TCP seats), on the media binary. Outside the gate; run in release:
//! `cargo test --release -p loca-media -- --ignored --nocapture eight_minutes`.
use std::time::{Duration, Instant};

use protocol::media::{ToMedia, MAX_CAP};

use super::harness::{deadline, Media, PeerOpts, Room, Transport};

#[test]
#[ignore = "an eight-minute measured run; run in release"]
fn eight_minutes_of_churn_leave_memory_flat_and_every_count_at_zero() {
    let media = Media::spawn_binary(300);
    let mut room = Room::open_on(
        media,
        MAX_CAP,
        (1..=MAX_CAP).map(|_| PeerOpts::default()).collect(),
    );
    let start = Instant::now();
    let run = Duration::from_secs(8 * 60);
    let mut samples = Vec::new();
    let mut round = 0u32;
    let mut next_churn = start;
    let mut next_sample = start + Duration::from_secs(60);
    let mut muted: Option<u8> = None;
    while start.elapsed() < run {
        room.step();
        let now = Instant::now();
        if now >= next_sample {
            next_sample += Duration::from_secs(30);
            samples.push(room.media.usage().1);
        }
        if now < next_churn {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        next_churn += Duration::from_secs(2);
        round += 1;
        let seat = (round % u32::from(MAX_CAP)) as u8 + 1;
        match round % 4 {
            0 => room.replace(seat, PeerOpts::default()),
            1 => {
                let transport = if round % 8 == 1 {
                    Transport::Tcp
                } else {
                    Transport::Udp
                };
                room.replace(
                    seat,
                    PeerOpts {
                        transport,
                        ..PeerOpts::default()
                    },
                );
            }
            2 => {
                if let Some(back) = muted.take() {
                    room.send(ToMedia::Muted {
                        call: room.call.clone(),
                        seat: back,
                        muted: false,
                    });
                }
                room.send(ToMedia::Muted {
                    call: room.call.clone(),
                    seat,
                    muted: true,
                });
                muted = Some(seat);
            }
            _ => {
                room.send(ToMedia::Drop {
                    call: room.call.clone(),
                    seat,
                });
                room.peers.retain(|p| p.seat != seat);
                if muted == Some(seat) {
                    muted = None;
                }
                let peer = room.admit(seat);
                room.peers.push(peer);
            }
        }
    }
    if let Some(back) = muted.take() {
        room.send(ToMedia::Muted {
            call: room.call.clone(),
            seat: back,
            muted: false,
        });
    }
    let settled = Instant::now();
    room.run_until(
        "after the churn every seat hears every other",
        Duration::from_secs(30),
        |r| r.peers.iter().all(|p| p.connected) && r.all_hear_all(settled, 10),
    );
    for peer in &room.peers {
        peer.assert_slots_right();
    }
    let (cpu, end_rss) = room.media.usage();
    println!("{round} churn steps in {:?}; media CPU {cpu:?}; RSS samples (KiB, every 30 s from minute 1): {samples:?}; at the end {end_rss}", start.elapsed());
    let first = samples[0];
    assert!(
        end_rss <= first + 4096,
        "media grew from {first} KiB to {end_rss} KiB"
    );
    room.send(ToMedia::Close {
        call: room.call.clone(),
    });
    room.peers.clear();
    let by = deadline(Duration::from_secs(10));
    loop {
        let status = room.media.status();
        if (
            status.calls,
            status.seats,
            status.routes,
            status.tcp_connections,
        ) == (0, 0, 0, 0)
        {
            println!("at the end: {status:?}");
            break;
        }
        assert!(
            Instant::now() < by,
            "counts did not return to zero: {status:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
