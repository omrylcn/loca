//! Care hears who came (`hub/admission/arrivals.rs`). A person's line when
//! they become a member, a Smaster's when they came in by a name of their
//! own, each said once per person, across a restart and across two servers
//! on one database. Sign-ins through routes, refused uses, and the turns
//! the lines do not make are in `tests/ws/care_arrivals.rs`.

use std::sync::Arc;

use super::super::{Approve, Hub, JoinRequestCreate};
use super::{admit_with_key, critical_restart_hub};
use crate::store::{MemberRecord, Store};

fn texts(hub: &Hub) -> Vec<String> {
    let (_rx, history) = hub.subscribe("iye");
    history
        .into_iter()
        .filter(|message| message.sender == "loca")
        .map(|line| line.text)
        .collect()
}

fn db(dir: &tempfile::TempDir) -> Arc<Store> {
    Arc::new(Store::open(dir.path().join("care.db").to_str()).unwrap())
}

const DEPUTY: &str =
    "`deputy` (Smaster) came in for the first time — given the rank by the Master.";

#[test]
fn someone_admitted_to_the_building_is_announced_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = db(&dir);
    let hub = critical_restart_hub(store.clone(), "root");

    admit_with_key(&hub, "ada", "user", "master");
    assert!(hub
        .admit_member_once("ada", "user", "master")
        .unwrap()
        .1
        .is_none());
    admit_with_key(&hub, "bot", "agent", "master");
    admit_with_key(&hub, "bot2", "agent", "master-agent:maria");
    // A name the page would read as emphasis is shown as it is.
    admit_with_key(&hub, "b-_e_", "user", "smaster:de__p");
    admit_with_key(&hub, "cem", "user", "master-console");
    let said = [
        "`ada` (user) joined the Building — admitted by the Master.",
        "`bot` (agent) joined the Building — admitted by the Master.",
        "`bot2` (agent) joined the Building — admitted by `maria` (Master Agent).",
        "`b-_e_` (user) joined the Building — admitted by `de__p` (Smaster).",
        "`cem` (user) joined the Building — admitted at the Master desk.",
    ];
    assert_eq!(texts(&hub), said);

    drop(hub);
    let hub = critical_restart_hub(store, "root");
    assert_eq!(texts(&hub), said, "the lines are kept, and not said again");
}

#[test]
fn an_approved_join_request_of_a_person_says_who_approved_it() {
    let dir = tempfile::tempdir().unwrap();
    let hub = critical_restart_hub(db(&dir), "root");
    hub.mint_admission_stock(2, 3_600_000, None);
    let ip: std::net::IpAddr = "10.0.0.7".parse().unwrap();
    let request = |name: &str, kind: &str| match hub.create_join_request(name, kind, ip) {
        JoinRequestCreate::Created { request_id, .. } => request_id,
        _ => panic!("expected Created"),
    };
    let person = request("ada", "user");
    let agent = request("bot", "agent");
    assert_eq!(
        hub.approve_join_request(&person, "smaster:deputy", None),
        Approve::Approved
    );
    assert_eq!(
        hub.approve_join_request(&agent, "master", None),
        Approve::Approved
    );
    assert_eq!(
        hub.approve_join_request(&person, "master", None),
        Approve::AlreadyApproved
    );
    assert_eq!(
        texts(&hub),
        [
            "ada (user) wants to join — approve or deny it in Join requests.",
            "bot (agent) wants to join — approve or deny it in Join requests.",
            "`ada` (user) joined the Building — admitted by `deputy` (Smaster).",
        ]
    );
}

#[test]
fn a_smaster_arrives_once_by_a_name_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let store = db(&dir);
    let hub = critical_restart_hub(store.clone(), "root");

    // Using the code is not the arrival; the arrival is said once.
    let code = hub.add_smaster("deputy").unwrap();
    let deputy = hub.resolve_authority(Some(&code), None);
    let principal = deputy.principal_id.clone().unwrap();
    assert!(texts(&hub).is_empty());
    hub.note_smaster_arrival(&principal);
    hub.note_smaster_arrival(&principal);
    assert_eq!(texts(&hub), [DEPUTY]);

    // A code minted without a name waits for the name its holder chooses;
    // a later rename says nothing.
    let unnamed = hub.add_smaster(&hub.unnamed_smaster_name()).unwrap();
    let holder = hub.resolve_authority(Some(&unnamed), None);
    let holder_id = holder.principal_id.clone().unwrap();
    hub.note_smaster_arrival(&holder_id);
    assert_eq!(texts(&hub).len(), 1, "{:?}", texts(&hub));
    hub.rename_profile(&holder, "ayse").unwrap();
    hub.note_smaster_arrival(&holder_id);
    let renamed = hub.resolve_authority(Some(&unnamed), None);
    hub.rename_profile(&renamed, "ayse2").unwrap();
    hub.note_smaster_arrival(&holder_id);
    let said = [
        DEPUTY,
        "`ayse` (Smaster) came in for the first time — given the rank by the Master.",
    ];
    assert_eq!(texts(&hub), said);

    // A restart says neither again; the Master is no arrival.
    drop(hub);
    let hub = critical_restart_hub(store, "root");
    hub.note_smaster_arrival(&principal);
    hub.note_smaster_arrival(&holder_id);
    let master = hub.resolve_authority(Some("root"), None);
    hub.note_smaster_arrival(&master.principal_id.unwrap());
    assert_eq!(texts(&hub), said);

    // A removed Smaster says nothing.
    let gone = hub.add_smaster("gone").unwrap();
    let gone_id = hub
        .resolve_authority(Some(&gone), None)
        .principal_id
        .unwrap();
    let record = hub
        .smasters()
        .into_iter()
        .find(|r| r.name == "gone")
        .unwrap();
    hub.revoke_smaster_ref(&record.management_id).unwrap();
    hub.note_smaster_arrival(&gone_id);
    assert_eq!(texts(&hub), said);
}

/// The record that the line was said is the line's own unique operation:
/// two servers on one database say it once between them, and a key said
/// once is refused again in the same process, memory-only included.
#[test]
fn a_line_said_once_is_said_once_between_two_servers() {
    let dir = tempfile::tempdir().unwrap();
    let first = critical_restart_hub(db(&dir), "root");
    let second = critical_restart_hub(db(&dir), "root");
    let code = first.add_smaster("deputy").unwrap();
    let principal = first
        .resolve_authority(Some(&code), None)
        .principal_id
        .unwrap();
    first.note_smaster_arrival(&principal);
    second.note_smaster_arrival(&principal);
    assert_eq!(texts(&first), [DEPUTY]);
    assert!(texts(&second).is_empty(), "{:?}", texts(&second));

    let memory = critical_restart_hub(Arc::new(Store::open(None).unwrap()), "root");
    assert!(memory.care_line(|_| None, "once".into(), Some("k")));
    assert!(!memory.care_line(|_| None, "once".into(), Some("k")));
    assert!(first.care_line(|_| None, "once".into(), Some("k")));
    assert!(!second.care_line(|_| None, "once".into(), Some("k")));
    assert_eq!(texts(&memory), ["once"]);
}

/// A legacy name that holds `@` or a backtick calls nobody and breaks no
/// quote.
#[test]
fn a_legacy_name_with_an_at_sign_calls_nobody() {
    let hub = critical_restart_hub(Arc::new(Store::open(None).unwrap()), "root");
    hub.announce_admitted(&MemberRecord {
        id: "mbid_legacy".into(),
        secret_hash: String::new(),
        principal_id: None,
        name: "@all `x".into(),
        kind: "user".into(),
        joined_at: 0,
        admitted_by: "smaster:@bob".into(),
    });
    let (_rx, history) = hub.subscribe("iye");
    let line = history.last().unwrap();
    assert_eq!(
        line.text,
        "`＠all 'x` (user) joined the Building — admitted by `＠bob` (Smaster)."
    );
    assert!(crate::hub::mentioned_names(&line.text).is_empty());
    for name in ["all", "bob", "loca-care"] {
        assert!(!crate::ws::msg_addresses(line, name, true, true), "{name}");
    }
}

/// A Building upgraded from a release that announced nobody: whoever had
/// already come in is not an arrival; someone who comes in after the
/// upgrade is, named or not.
#[test]
fn smasters_who_came_in_before_the_upgrade_are_not_arrivals() {
    let dir = tempfile::tempdir().unwrap();
    let hub = critical_restart_hub(db(&dir), "root");
    // Before the upgrade: a named Smaster and an unnamed one who signed in,
    // and a code nobody has used yet.
    let old = hub.add_smaster("old").unwrap();
    let old_id = hub
        .resolve_authority(Some(&old), None)
        .principal_id
        .unwrap();
    let unnamed = hub.add_smaster(&hub.unnamed_smaster_name()).unwrap();
    let unnamed_holder = hub.resolve_authority(Some(&unnamed), None);
    let unnamed_id = unnamed_holder.principal_id.clone().unwrap();
    let pending = hub.add_smaster("pending").unwrap();
    drop(hub);
    // An older release kept no list of who was in.
    rusqlite::Connection::open(dir.path().join("care.db"))
        .unwrap()
        .execute(
            "DELETE FROM building_settings WHERE key = 'smasters_already_in'",
            [],
        )
        .unwrap();

    let hub = critical_restart_hub(db(&dir), "root");
    hub.resolve_authority(Some(&old), None);
    hub.note_smaster_arrival(&old_id);
    let holder = hub.resolve_authority(Some(&unnamed), None);
    hub.rename_profile(&holder, "ayse").unwrap();
    hub.note_smaster_arrival(&unnamed_id);
    assert!(texts(&hub).is_empty(), "{:?}", texts(&hub));

    // The code first used after the upgrade, and Smasters made after it.
    let pending_id = hub
        .resolve_authority(Some(&pending), None)
        .principal_id
        .unwrap();
    hub.note_smaster_arrival(&pending_id);
    let fresh = hub.add_smaster("fresh").unwrap();
    let fresh_id = hub
        .resolve_authority(Some(&fresh), None)
        .principal_id
        .unwrap();
    hub.note_smaster_arrival(&fresh_id);
    let new_unnamed = hub.add_smaster(&hub.unnamed_smaster_name()).unwrap();
    let new_holder = hub.resolve_authority(Some(&new_unnamed), None);
    let new_id = new_holder.principal_id.clone().unwrap();
    hub.note_smaster_arrival(&new_id);
    hub.rename_profile(&new_holder, "bora").unwrap();
    hub.note_smaster_arrival(&new_id);

    // A later opening keeps the first list: the newcomers stay arrivals once.
    drop(hub);
    let hub = critical_restart_hub(db(&dir), "root");
    for id in [&old_id, &unnamed_id, &pending_id, &fresh_id, &new_id] {
        hub.note_smaster_arrival(id);
    }
    let came = |name: &str| {
        format!("`{name}` (Smaster) came in for the first time — given the rank by the Master.")
    };
    assert_eq!(texts(&hub), [came("pending"), came("fresh"), came("bora")]);
}
