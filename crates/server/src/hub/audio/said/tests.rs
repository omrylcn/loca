//! Whose screen is shared: one side at a time, only over a connected call
//! with both sides there, told to the other side alone and only when it
//! changes, and gone with the connection or the call.
use protocol::audio::{AudioClientFrame, AudioServerFrame};
use tokio::sync::mpsc;

use crate::hub::audio::tests::two_people;
use crate::hub::Hub;

const SDP: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";

struct Side {
    id: u64,
    rx: mpsc::Receiver<AudioServerFrame>,
    resume: String,
}

impl Side {
    fn join(hub: &Hub, session: &str) -> Self {
        let (tx, rx) = mpsc::channel(64);
        let (id, _) = hub.audio_register(session.into(), tx).unwrap();
        let resume = String::new();
        Self { id, rx, resume }
    }
    /// What this side was told of screens since last asked: "on", "off", or
    /// an error's code. Its newest resume key is kept.
    fn told(&mut self) -> Vec<&'static str> {
        let mut told = Vec::new();
        while let Ok(frame) = self.rx.try_recv() {
            match frame {
                AudioServerFrame::PeerScreen { on, .. } => told.push(if on { "on" } else { "off" }),
                AudioServerFrame::Error { code, .. } => told.push(code),
                AudioServerFrame::Accepted { resume, .. } => self.resume = resume,
                _ => {}
            }
        }
        told
    }
    fn screen(&self, hub: &Hub, id: &str, on: bool) {
        let call_id = id.into();
        hub.audio_frame(self.id, AudioClientFrame::Screen { call_id, on });
    }
}

fn negotiate(hub: &Hub, a: &Side, b: &Side, id: &str) {
    let (call_id, sdp) = (id.to_string(), SDP.to_string());
    hub.audio_frame(a.id, AudioClientFrame::Offer { call_id, sdp });
    let (call_id, sdp) = (id.to_string(), SDP.to_string());
    hub.audio_frame(b.id, AudioClientFrame::Answer { call_id, sdp });
    let call_id = id.to_string();
    hub.audio_frame(a.id, AudioClientFrame::Connected { call_id });
}

#[test]
fn a_screen_is_shared_only_over_a_connected_call_and_by_one_side_at_a_time() {
    let (hub, _dir, a, b, room) = two_people();
    let (mut a, mut b, mut b_other) = (
        Side::join(&hub, &a),
        Side::join(&hub, &b),
        Side::join(&hub, &b),
    );
    hub.audio_frame(a.id, AudioClientFrame::Invite { room });
    let id = hub.audio_lock().calls.keys().next().unwrap().clone();
    // While it rings: not the caller, not a device that rings.
    a.screen(&hub, &id, true);
    b.screen(&hub, &id, true);
    assert_eq!(
        (a.told(), b.told()),
        (vec!["invalid_state"], vec!["invalid_state"])
    );
    let call_id = id.clone();
    hub.audio_frame(b.id, AudioClientFrame::Accept { call_id });
    // Answered but not connected: not yet.
    a.screen(&hub, &id, true);
    assert_eq!(a.told(), ["invalid_state"]);
    negotiate(&hub, &a, &b, &id);
    assert!(a.told().is_empty() && b.told().is_empty());

    // Connected: the other side hears it once, however often it is said.
    a.screen(&hub, &id, true);
    a.screen(&hub, &id, true);
    assert_eq!((a.told(), b.told()), (vec![], vec!["on"]));
    // The second screen is refused, and stopping it stops nothing of the first.
    b.screen(&hub, &id, true);
    b.screen(&hub, &id, false);
    assert_eq!((a.told(), b.told()), (vec![], vec!["screen_taken"]));
    // Another device of the same person is not in the call.
    b_other.screen(&hub, &id, false);
    assert_eq!(
        (a.told(), b.told(), b_other.told()),
        (vec![], vec![], vec!["forbidden_call"])
    );
    // Stopped, it is the other's turn.
    a.screen(&hub, &id, false);
    a.screen(&hub, &id, false);
    b.screen(&hub, &id, true);
    assert_eq!((a.told(), b.told()), (vec!["on"], vec!["off"]));

    let call_id = id.clone();
    hub.audio_frame(
        a.id,
        AudioClientFrame::End {
            call_id,
            resume: None,
        },
    );
    b.screen(&hub, &id, false);
    assert_eq!((a.told(), b.told()), (vec![], vec!["forbidden_call"]));
}

#[test]
fn a_shared_screen_ends_with_its_connection_and_is_said_again_after_a_rejoin() {
    let (hub, _dir, a_session, b_session, room) = two_people();
    let mut a = Side::join(&hub, &a_session);
    let mut b = Side::join(&hub, &b_session);
    hub.audio_frame(a.id, AudioClientFrame::Invite { room });
    let id = hub.audio_lock().calls.keys().next().unwrap().clone();
    let call_id = id.clone();
    hub.audio_frame(b.id, AudioClientFrame::Accept { call_id });
    negotiate(&hub, &a, &b, &id);
    a.screen(&hub, &id, true);
    assert_eq!(b.told(), ["on"]);

    // The person watching reloads: nobody is there to be shown anything.
    hub.audio_disconnect(b.id);
    a.screen(&hub, &id, true);
    assert_eq!(a.told(), ["invalid_state"]);
    let mut back = Side::join(&hub, &b_session);
    let (call_id, resume) = (id.clone(), b.resume.clone());
    hub.audio_frame(back.id, AudioClientFrame::Rejoin { call_id, resume });
    // Not before the new connection is negotiated; then it is news again.
    a.screen(&hub, &id, true);
    assert_eq!((a.told(), back.told()), (vec!["invalid_state"], vec![]));
    negotiate(&hub, &a, &back, &id);
    a.screen(&hub, &id, true);
    assert_eq!((a.told(), back.told()), (vec![], vec!["on"]));

    // The person sharing reloads: the screen went with their page, and the
    // one who stayed may share.
    let (call_id, resume) = (id.clone(), a.resume.clone());
    let again = Side::join(&hub, &a_session);
    hub.audio_frame(again.id, AudioClientFrame::Rejoin { call_id, resume });
    negotiate(&hub, &again, &back, &id);
    back.screen(&hub, &id, true);
    assert_eq!(back.told(), Vec::<&str>::new());
}
