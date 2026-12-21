//! What the fault table found, one test per finding: each path held to the rule a store fault broke there before it was fixed.
//!
//! The table itself, its paths and the sweep of every access are in
//! `fault_table.rs`.
use std::sync::Arc;

use protocol::audio::{AudioClientFrame, AudioServerFrame};

use super::fault_table::{each_fault, find, Setup, Table, ROOT};
use crate::hub::RecoverMutex;
use crate::sync::{fault, work};

/// Review 4, M1: a store error never ends a Birebir call, on any read of
/// the Birebir sweeps, a call frame or an answer.
#[test]
fn a_failed_read_never_ends_a_birebir_call() {
    let mut found = Vec::new();
    for path in ["the Birebir sweeps", "a Birebir frame"] {
        found.extend(each_fault(path, false, |before, after| {
            (after.calls != before.calls)
                .then(|| format!("calls {:?} became {:?}", before.calls, after.calls))
        }));
    }
    found.extend(each_fault("accept", false, |_, after| {
        after.calls.is_empty().then(|| "the call ended".to_string())
    }));
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 4, N9: no single failed read panics the server on any Meeting
/// path (the own-loca registry's lookup did, for every loca id).
#[test]
fn a_failed_read_never_panics_a_meeting_path() {
    let mut found = Vec::new();
    for path in [
        "join",
        "take-back",
        "the per-second check",
        "mute a person",
        "evict",
        "end for everyone",
    ] {
        found.extend(each_fault(path, true, |_, _| None));
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 4, M2: with the coworker rules on, a failed read inside the door
/// held a person as a ruled agent and refused them: the per-second check
/// put them out, a take-back dropped their held seat. Never now.
#[test]
fn a_failed_read_at_the_door_puts_no_person_out() {
    let mut found = each_fault("the per-second check", false, |before, after| {
        (!after.seated_names().is_superset(&before.seated_names()))
            .then(|| format!("{:?} became {:?}", before.seated, after.seated))
    });
    found.extend(each_fault("take-back", false, |before, after| {
        let back = after
            .seated
            .iter()
            .any(|seated| seated.name == "ayse" && seated.seat == 1);
        (after.held != before.held && !back)
            .then(|| format!("held {:?} became {:?}", before.held, after.held))
    }));
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 4, N2: an invite whose callee's devices cannot be read is not
/// answered `offline`: no missed-call line is written for a person who was
/// never shown as away, and the caller may try again.
#[test]
fn a_failed_read_writes_no_missed_call_line() {
    let found = each_fault("invite", false, |before, after| {
        (after.lines != before.lines && after.calls.is_empty()).then(|| {
            format!(
                "{} lines became {}, no call",
                before.line_count(),
                after.line_count()
            )
        })
    });
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review web 3, N5: an invite the store cannot answer (the pair or the
/// callee's devices unread) tells the caller `retry`, never the
/// `unavailable` of a call that is not allowed, nor `offline`.
#[test]
fn an_invite_the_store_cannot_answer_is_retry() {
    let path = find("invite");
    let (setup, run) = (path.setup, path.run);
    let mut table = Table::new(setup);
    work::take();
    run(&mut table);
    let (_, reads) = work::take();
    let mut found = Vec::new();
    let mut retried = 0;
    for k in 1..=reads {
        let mut table = Table::new(setup);
        fault::fail_at(k);
        run(&mut table);
        fault::heal();
        let told = table.sent().frames.remove("gul").unwrap_or_default();
        retried += told.iter().filter(|f| *f == "error retry").count();
        if let Some(wrong) = told
            .iter()
            .find(|f| *f == "error unavailable" || *f == "error offline")
        {
            found.push(format!("read {k} failing: the caller was told {wrong}"));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
    assert!(retried > 0, "some read of the invite is a store read");
}

/// Found by the fault table: an eviction whose row could not be written
/// was still applied, so a restart would let the person back. An eviction
/// is now refused `unavailable` unless its row is stored first.
#[test]
fn an_eviction_is_applied_only_once_its_row_is_stored() {
    let found = each_fault("evict", false, |before, after| {
        (after.seated.len() < before.seated.len() && after.rows == 0)
            .then(|| "out with no row stored".to_string())
    });
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 4, N1: one side the store cannot read must not mask the other
/// side's definite no: a caller whose session ended ends the call, even
/// while nothing about the callee can be read.
#[test]
fn an_unread_side_does_not_keep_a_call_the_other_side_may_not_make() {
    let table = Table::new(Setup::Call);
    let hash = crate::store::secret_hash(&table.people["gul"].token);
    table.hub.sessions.lock_or_recover().remove(&hash);
    {
        let mut audio = table.hub.audio.lock_or_recover();
        audio.last_sweep = None;
        audio.last_socket_sweep = Some(std::time::Instant::now());
    }
    fault::fail_randomly(1, 100);
    table.hub.audio_sweep();
    fault::heal();
    assert!(
        table.hub.audio.lock_or_recover().calls.is_empty(),
        "the caller may no longer call: the call ends"
    );
}

/// Review 4, N4: a call that ends unanswered leaves its line even when the
/// store cannot say whether its people are still here (dm_read_only took a
/// failed read for "gone" and dropped the line). Only the line's own write
/// failing loses it, and says so.
#[test]
fn a_failed_read_never_loses_a_call_line() {
    let path = find("cancel a ringing call");
    let (setup, run) = (path.setup, path.run);
    let mut table = Table::new(setup);
    work::take();
    run(&mut table);
    let (_, reads) = work::take();
    let mut found = Vec::new();
    for k in 1..=reads {
        let mut table = Table::new(setup);
        let before = table.state();
        let log = super::Log::default();
        fault::fail_at(k);
        tracing::dispatcher::with_default(&log.dispatch(), || run(&mut table));
        fault::heal();
        let after = table.state();
        let own_write = log.text().contains("could not record a call line");
        if after.calls.is_empty() && after.lines == before.lines && !own_write {
            found.push(format!("read {k} failing: the call ended with no line"));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 4, N3: a ban needs no store, so a ban made while the store cannot
/// answer still takes the seat at the next per-second check.
#[test]
fn a_ban_takes_the_seat_while_the_store_cannot_answer() {
    let mut table = Table::new(Setup::NoCall);
    let root = table.hub.resolve_authority(Some(ROOT), None);
    table
        .hub
        .moderate("hall", protocol::ModAction::Ban, "can", &root)
        .unwrap();
    fault::fail_randomly(3, 100);
    super::hub::sweep(&table.hub);
    fault::heal();
    let state = table.state();
    assert!(!state.seated_names().contains("can"), "{:?}", state.seated);
}

/// Review 4, S2: what changes in memory between the reads and the lock is
/// checked again under the lock. An Operator demoted in that window
/// neither evicts nor ends: both are refused `forbidden`, nothing changes.
#[test]
fn an_operator_demoted_between_the_read_and_the_lock_evicts_and_ends_nothing() {
    let mut table = Table::new(Setup::NoCall);
    let root = table.hub.resolve_authority(Some(ROOT), None);
    let ayse = table.people["ayse"].principal.clone();
    table
        .hub
        .appoint_loca_operator("hall", &ayse, &root)
        .unwrap();
    let demoting = table.hub.clone();
    table.hub.audio.lock_or_recover().meeting.ask_hook = Some(Arc::new(move || {
        if demoting.loca_operator("hall").is_some() {
            let root = demoting.resolve_authority(Some(ROOT), None);
            demoting.revoke_loca_operator("hall", &root).unwrap();
        }
    }));
    let before = table.state();
    let eda = table.people["eda"].principal.clone();
    table.send(
        "ayse",
        AudioClientFrame::MeetingEvict {
            room: "hall".into(),
            principal: eda,
        },
    );
    let refused = table.frames("ayse").into_iter().find_map(|f| match f {
        AudioServerFrame::MeetingError { code, .. } => Some(code),
        _ => None,
    });
    assert_eq!(refused, Some("forbidden"));
    assert_eq!(table.state(), before, "nobody evicted");
    let root = table.hub.resolve_authority(Some(ROOT), None);
    table
        .hub
        .appoint_loca_operator("hall", &ayse, &root)
        .unwrap();
    table.send(
        "ayse",
        AudioClientFrame::MeetingEnd {
            room: "hall".into(),
        },
    );
    let refused = table.frames("ayse").into_iter().find_map(|f| match f {
        AudioServerFrame::MeetingError { code, .. } => Some(code),
        _ => None,
    });
    assert_eq!(refused, Some("forbidden"));
    assert_eq!(table.state(), before, "the meeting goes on");
}

/// Review 4, S2: a target whose Building rank rises in memory between the
/// read and the lock (the Smaster registry gains their name) is neither
/// muted nor evicted by an Operator.
#[test]
fn a_target_raised_between_the_read_and_the_lock_is_not_acted_on() {
    let mut table = Table::new(Setup::NoCall);
    let root = table.hub.resolve_authority(Some(ROOT), None);
    let ayse = table.people["ayse"].principal.clone();
    table
        .hub
        .appoint_loca_operator("hall", &ayse, &root)
        .unwrap();
    let raising = table.hub.clone();
    table.hub.audio.lock_or_recover().meeting.ask_hook = Some(Arc::new(move || {
        raising.smasters.lock_or_recover().insert(
            "sm-can".into(),
            crate::store::SmasterRecord {
                secret_hash: "sm-can".into(),
                principal_id: "pr_sm_can".into(),
                management_id: "smm_can".into(),
                name: "can".into(),
            },
        );
    }));
    let before = table.state();
    let can = table.people["can"].principal.clone();
    for frame in [
        AudioClientFrame::MeetingMutePerson {
            room: "hall".into(),
            principal: can.clone(),
        },
        AudioClientFrame::MeetingEvict {
            room: "hall".into(),
            principal: can.clone(),
        },
    ] {
        table.send("ayse", frame);
        table.hub.audio.lock_or_recover().meeting.skew += 3_100;
    }
    assert_eq!(table.state(), before, "can is neither muted nor evicted");
}

/// Review 5, M1: a failed read at a Birebir `rejoin`, or at the keyed `end`
/// of a page that came back, answered `forbidden_call`: the page dropped a
/// connected call, and the other side lost it 20 s later. The key proves
/// the same person and tab, and the call is kept on an unread anyway
/// (CALL-6), so the side is taken back (or the call ended) as asked.
#[test]
fn a_failed_read_never_refuses_a_page_taking_its_call_back() {
    let mut found = Vec::new();
    for name in [
        "rejoin a held call",
        "end a held call from the page that came back",
    ] {
        let path = find(name);
        let reads = super::fault_table::healthy(&path).sites.len() as u64;
        for k in 1..=reads {
            let mut table = Table::new(path.setup);
            fault::fail_at(k);
            (path.run)(&mut table);
            fault::heal();
            let refused = table.frames("gul-again").iter().any(|f| {
                matches!(
                    f,
                    AudioServerFrame::Error {
                        code: "forbidden_call",
                        ..
                    }
                )
            });
            if refused {
                found.push(format!("{name}, read {k} failing: forbidden_call"));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 5, nit 4: an eviction whose row lands but whose write is reported
/// failed is refused `unavailable` with the person still seated; its row
/// must not stay behind to keep them out after a restart.
#[test]
fn an_eviction_refused_leaves_no_row_behind() {
    let path = find("evict");
    let reads = super::fault_table::healthy(&path).sites.len() as u64;
    let mut found = Vec::new();
    for k in 1..=reads {
        let mut table = Table::new(path.setup);
        fault::fault_at(k, fault::Kind::Applied);
        (path.run)(&mut table);
        fault::heal();
        let state = table.state();
        if state.seated_names().contains("eda") && state.rows > 0 {
            found.push(format!(
                "write {k} reported failed: eda seated, a row stored"
            ));
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 5, nit 6 and the fault table: the first `hello` deletes the
/// eviction rows of every call not taken back; one failure there left a
/// row of a gone call for good (until the next start). The sweep now
/// retries the clean-up until it succeeds.
#[test]
fn a_failed_clean_up_of_eviction_rows_is_retried_by_the_sweep() {
    let path = find("adoption at the first hello");
    let reads = super::fault_table::healthy(&path).sites.len() as u64;
    let mut found = Vec::new();
    for kind in [fault::Kind::Fails, fault::Kind::CommitFails] {
        for k in 1..=reads {
            let mut table = Table::new(path.setup);
            fault::fault_at(k, kind);
            (path.run)(&mut table);
            fault::heal();
            super::hub::sweep(&table.hub);
            let left = table.hub.store.meeting_evictions("m1-gone").unwrap();
            if !left.is_empty() {
                found.push(format!("access {k} ({kind:?}): a gone call's row stays"));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Review 5, S2: a socket whose person the store cannot read now is not
/// refused: `audio_register` answers `retry`, which the page tells apart
/// from a refusal and keeps trying (its `unavailable` stopped it after
/// about six tries).
#[test]
fn a_socket_the_store_cannot_read_is_told_to_retry() {
    let path = find("register a socket");
    let reads = super::fault_table::healthy(&path).sites.len() as u64;
    let mut answers = Vec::new();
    for k in 1..=reads {
        let table = Table::new(path.setup);
        let token = table.people["can"].token.clone();
        let (tx, _rx) = tokio::sync::mpsc::channel(8);
        fault::fail_at(k);
        let answer = table.hub.audio_register(token, tx);
        fault::heal();
        answers.push(answer.map(|_| "registered").unwrap_or_else(|code| code));
    }
    assert!(
        answers.iter().all(|answer| *answer == "retry"),
        "{answers:?}"
    );
    assert!(protocol::audio::AUDIO_ERROR_CODES.contains(&"retry"));
}

/// Review 5, nit 1: a socket let go twice (the hub let it go, then its task
/// ends) changes nothing the second time: a connected call it held stays
/// held for its page, instead of ending at once.
#[test]
fn a_socket_let_go_twice_keeps_its_held_call() {
    let mut table = Table::new(Setup::Connected);
    let gul = table.people["gul"].socket;
    table.hub.audio_disconnect(gul);
    let held = table.state();
    assert!(
        held.calls.iter().any(|call| call.contains("away true")),
        "{:?}",
        held.calls
    );
    table.hub.audio_disconnect(gul);
    assert_eq!(table.state(), held);
}

/// Review 5, nit 2: a crafted `meeting_join` to an id of the conversations'
/// space that names no Birebir reached the own-loca registry's `.expect`:
/// a store error there panicked the socket's task. No meeting runs in that
/// space, so such a join is refused before the registry is asked.
#[test]
fn a_join_to_a_conversation_id_is_refused_without_a_panic() {
    let mut table = Table::new(Setup::NoCall);
    let mut frame = super::fault_table::join_frame("page-boss", None, None);
    if let AudioClientFrame::MeetingJoin { room, .. } = &mut frame {
        *room = "bb-0123456789abcdef0123456789abcdef".into();
    }
    fault::fail_randomly(5, 100);
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| table.send("boss", frame)));
    fault::heal();
    assert!(ran.is_ok(), "the server panicked");
    let refused = table.frames("boss").into_iter().find_map(|f| match f {
        AudioServerFrame::MeetingError { code, .. } => Some(code),
        _ => None,
    });
    assert!(
        matches!(refused, Some("forbidden" | "unavailable")),
        "{refused:?}"
    );
}

/// Review 5, nit 3: a meeting that ended between an act's reads and the
/// lock is answered `not_seated` (true: there is no such meeting now), not
/// `forbidden`, which tells the page the person lacks a right.
#[test]
fn an_act_on_a_meeting_ended_meanwhile_is_not_seated() {
    let mut table = Table::new(Setup::NoCall);
    let ending = table.hub.clone();
    table.hub.audio.lock_or_recover().meeting.ask_hook = Some(Arc::new(move || {
        let mut audio = ending.audio.lock_or_recover();
        let now = audio.meeting.now(ending.now());
        if let Some(out) = audio.meeting.book.end(now, "hall", None) {
            ending.meeting_deliver(&mut audio, out);
        }
    }));
    let can = table.people["can"].principal.clone();
    table.send(
        "boss",
        AudioClientFrame::MeetingMutePerson {
            room: "hall".into(),
            principal: can,
        },
    );
    let refused = table.frames("boss").into_iter().find_map(|f| match f {
        AudioServerFrame::MeetingError { code, .. } => Some(code),
        _ => None,
    });
    assert_eq!(refused, Some("not_seated"));
}

/// Review 5, S3 (the call line): a call's line reads nothing under the
/// audio lock before its write, and is still not written when one of its
/// people is gone (the conversation is read-only then, CALL-3).
#[test]
fn a_call_line_is_one_write_that_checks_its_people() {
    let path = find("cancel a ringing call");
    let sites = super::fault_table::healthy(&path).sites;
    let line_reads: Vec<&String> = sites
        .iter()
        .filter(|site| site.contains("write_call_line") && !site.contains("insert_"))
        .collect();
    assert!(line_reads.is_empty(), "{line_reads:?}");
    let mut table = Table::new(path.setup);
    let hale = table.people["hale"].principal.clone();
    let before = table.state();
    let side = rusqlite::Connection::open(table.db()).unwrap();
    side.execute(
        "UPDATE principals SET disabled_at = 1 WHERE id = ?1",
        [&hale],
    )
    .unwrap();
    (path.run)(&mut table);
    assert_eq!(
        table.state().line_count(),
        before.line_count(),
        "no line once hale is gone"
    );
}
