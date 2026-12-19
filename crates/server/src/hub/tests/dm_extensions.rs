//! A direct message's one extension after a restart: Notes, decided by the room's kind, whatever its stored settings say (AUTH-21).

use std::sync::Arc;

use super::super::Hub;
use super::{critical_admin_session, critical_restart_hub};
use crate::store::Store;
use protocol::ServerFrame;

const ROOT: &str = "dm-extensions-root";

fn restarted(path: &std::path::Path) -> Hub {
    let store = Arc::new(Store::open(path.to_str()).unwrap());
    critical_restart_hub(store, ROOT)
}

/// Two older shapes of a direct message's row: one saved with no extension
/// (opened before direct messages had Notes), one from before loca
/// extensions, with no set at all (which reads as every default one).
#[test]
fn an_old_direct_message_has_exactly_notes_after_a_restart() {
    for (shape, change) in [
        ("none", "json_set(settings, '$.extensions', json('[]'))"),
        ("no set", "json_remove(settings, '$.extensions')"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dm.db");
        let room = {
            let hub = restarted(&path);
            let token = critical_admin_session(&hub, ROOT);
            let master = hub.session_identity(Some(&token)).expect("master session");
            hub.admit_member("ayse", "user", "master").expect("member");
            hub.open_dm(&master, "ayse").expect("dm").0.room
        };
        let changed = rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                &format!("UPDATE rooms SET settings = {change} WHERE room = ?1"),
                [&room],
            )
            .unwrap();
        assert_eq!(changed, 1);

        let hub = restarted(&path);
        let notes = Some(vec!["notes".to_string()]);
        // What the page reads (`GET /rooms/:id/settings`)...
        assert_eq!(hub.settings(&room).extensions, notes, "{shape}: settings");
        assert_eq!(hub.enabled_extensions(&room), ["notes"], "{shape}");
        // ... and what a settings frame carries to its open sockets.
        let (mut frames, _history) = hub.subscribe(&room);
        hub.set_lead(&room, None, "test").unwrap();
        let sent = std::iter::from_fn(|| frames.try_recv().ok())
            .find_map(|frame| match frame {
                ServerFrame::Settings { settings } => Some(settings.extensions),
                _ => None,
            })
            .expect("a settings frame");
        assert_eq!(sent, notes, "{shape}: the frame");
    }
}
