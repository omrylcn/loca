//! A principal is the person (or agent); a key only proves it. So a principal
//! minted now has a random id: nothing about it can be computed from the key
//! it was first given, and two principals minted with different keys share
//! nothing anyone could derive. Rows minted before random ids keep the ids
//! they had (the migrations reproduce them, see `member_keys.rs` and the
//! v0.13.0 upgrade tests).

use super::super::{hashed_id, secret_hash, ApproveTxn, Store};

const AT: u64 = 1_800_000_000_000;

/// Every id an earlier version derived, or anyone might try to derive, from
/// `key`.
fn derivations(key: &str) -> Vec<String> {
    let mut ids = vec![
        hashed_id("pr_", key),
        format!("pr_{}", &secret_hash(key)[..32]),
    ];
    for role in ["member", "smaster", "master_agent", "master", "credential"] {
        ids.push(hashed_id("pr_", &format!("{role}:{key}")));
    }
    ids
}

fn assert_random(principal: &str, keys: &[&str], what: &str) {
    assert!(
        principal.starts_with("pr_") && principal.len() == 35,
        "{what}: {principal} keeps the shape of a principal id"
    );
    for key in keys {
        assert!(
            !derivations(key).iter().any(|id| id == principal),
            "{what}: {principal} can be computed from a key"
        );
        assert!(
            !principal.contains(&secret_hash(key)[..8]),
            "{what}: {principal} carries part of a key's hash"
        );
    }
}

#[test]
fn a_new_principal_id_cannot_be_computed_from_its_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("random.db").to_str()).unwrap();
    let keys = [
        "mb_0001aaaa0001aaaa",
        "mb_0002bbbb0002bbbb",
        "sm_0003cccc0003cccc",
        "ma_0004dddd0004dddd",
        "mb_0005eeee0005eeee",
        "root-0006ffff",
    ];

    let first = store
        .add_member(keys[0], "first", "agent", AT, "master")
        .unwrap();
    let second = store
        .add_member(keys[1], "second", "human", AT, "master")
        .unwrap();
    let smaster = store.add_smaster(keys[2], "deputy", AT).unwrap();
    let agent = store
        .add_master_agent(keys[3], "steward", "master", AT)
        .unwrap();
    store
        .mint_admission_rights(&["right-1".into()], "master", AT, AT + 60_000)
        .unwrap();
    store
        .create_join_request("jr-1", "jr-secret", "asker", "agent", AT)
        .unwrap();
    let approved = match store.approve_join_request_atomic(
        ("jr-1", keys[4]),
        ("master", "pr_master"),
        AT + 1,
        Default::default(),
    ) {
        ApproveTxn::Committed(member, _) => member,
        other => panic!("approval did not commit: {other:?}"),
    };
    store
        .ensure_master_principal(keys[5], "Master", AT)
        .unwrap();
    let master = store.active_master_principal().unwrap();

    let minted = [
        (first.principal_id.clone().unwrap(), "a member"),
        (second.principal_id.clone().unwrap(), "a second member"),
        (smaster.principal_id.clone(), "a Smaster"),
        (agent.principal_id.clone(), "a Master Agent"),
        (
            approved.principal_id.clone().unwrap(),
            "an approved join request",
        ),
        (master.id.clone(), "the first Master"),
    ];
    for (principal, what) in &minted {
        assert_random(principal, &keys, what);
    }
    let distinct: std::collections::HashSet<&String> = minted.iter().map(|(p, _)| p).collect();
    assert_eq!(distinct.len(), minted.len(), "every principal is its own");

    // Each key still finds its own principal: the binding is stored, not
    // computed.
    for (key, principal) in [
        (keys[0], &minted[0].0),
        (keys[1], &minted[1].0),
        (keys[2], &minted[2].0),
        (keys[3], &minted[3].0),
        (keys[4], &minted[4].0),
        (keys[5], &minted[5].0),
    ] {
        assert_eq!(
            store.principal_for_credential(key).map(|p| p.id).as_ref(),
            Some(principal)
        );
    }

    // The Master's root key turned over: the same Master, not a new one.
    store
        .ensure_master_principal("root-rotated-0007", "Master", AT + 2)
        .unwrap();
    assert_eq!(
        store
            .principal_for_credential("root-rotated-0007")
            .map(|p| p.id),
        Some(master.id.clone())
    );
}

#[test]
fn issuing_and_revoking_keys_never_changes_who_someone_is() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("keys.db").to_str()).unwrap();
    let key = "mb_1111aaaa1111aaaa";
    let member = store
        .add_member(key, "keeper", "agent", AT, "master")
        .unwrap();
    let principal = member.principal_id.clone().unwrap();
    let backup = store
        .create_credential(&principal, "backup", "ak_backup-2222", AT + 1)
        .unwrap();
    let original = store
        .list_credentials(&principal)
        .into_iter()
        .find(|c| c.id != backup.id)
        .unwrap();
    store
        .revoke_credential(&principal, &original.id, AT + 2)
        .unwrap();
    assert!(store.principal_for_credential(key).is_none());
    assert_eq!(
        store
            .principal_for_credential("ak_backup-2222")
            .map(|p| p.id),
        Some(principal.clone())
    );
    let third = store
        .create_credential(&principal, "third", "ak_third-3333", AT + 3)
        .unwrap();
    store
        .revoke_credential(&principal, &backup.id, AT + 4)
        .unwrap();
    assert_eq!(
        store
            .principal_for_credential("ak_third-3333")
            .map(|p| p.id),
        Some(principal.clone())
    );
    assert_eq!(store.list_credentials(&principal).len(), 3);
    assert!(store
        .list_credentials(&principal)
        .iter()
        .any(|c| c.id == third.id));
}
