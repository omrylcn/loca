//! A profile picture at the store, against the attachment sweep: the sweep
//! never takes a picture's file, even while an upload of the very bytes of
//! an orphaned blob races it.

use super::super::Store;

/// A clock shaped like a real one (milliseconds since the epoch).
const T0: u64 = 1_800_000_000_000;
const BIG: u64 = 1 << 30;

fn member(store: &Store, name: &str) -> String {
    let key = format!("mb_{name}PICTUREFIXTURE");
    store
        .add_member(&key, name, "user", T0 - 1_000, "master")
        .unwrap();
    store.principal_for_credential(&key).unwrap().id
}

/// Leave `bytes` as an orphan: a stored blob nothing cites, the state a
/// sweep deletes.
fn orphan(store: &Store, bytes: &[u8]) {
    store
        .put_pending_attachment("room", "u", "f.png", "image/png", bytes, T0, BIG, BIG)
        .unwrap();
    store
        .conn()
        .unwrap()
        .execute("DELETE FROM attachment_pending", [])
        .unwrap();
}

/// One's own picture: set by oneself, nobody told.
fn own(id: &str) -> super::super::PictureSetter<'_> {
    super::super::PictureSetter {
        by: id,
        teller: None,
    }
}

#[test]
fn the_sweep_racing_an_upload_of_an_orphans_bytes_leaves_a_readable_picture() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pictures.db");
    let store = Store::open_at(path.to_str(), T0).unwrap();
    let ada = member(&store, "ada");
    let bytes = b"\x89PNG\r\n\x1a\n picture bytes".to_vec();
    let sha = super::super::attachment_index::sha_hex(&bytes);
    for round in 0..40 {
        orphan(&store, &bytes);
        std::thread::scope(|scope| {
            let sweeper = scope.spawn(|| {
                for _ in 0..20 {
                    store.sweep_attachments(T0 + 10_000_000, 1);
                }
            });
            store
                .set_profile_picture(&ada, own(&ada), "image/png", &bytes, T0, BIG)
                .unwrap();
            sweeper.join().unwrap();
        });
        // Whichever ran first, the picture is there and served.
        let served = store
            .read_profile_picture(&sha)
            .unwrap_or_else(|| panic!("round {round}: the picture is gone"));
        assert_eq!(served, bytes, "round {round}");
        assert_eq!(store.sweep_attachments(T0 + 10_000_000, 1), 0);
        assert!(store.read_profile_picture(&sha).is_some());
        // Cleared, nothing cites it and its file goes at once.
        store.clear_profile_picture(&ada, None).unwrap();
        assert!(store.read_profile_picture(&sha).is_none());
    }
}

#[test]
fn a_suspended_persons_picture_is_kept_by_the_sweep_and_not_served() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pictures.db");
    let store = Store::open_at(path.to_str(), T0).unwrap();
    let ada = member(&store, "ada");
    let bytes = b"\x89PNG\r\n\x1a\n kept while away".to_vec();
    let sha = super::super::attachment_index::sha_hex(&bytes);
    store
        .set_profile_picture(&ada, own(&ada), "image/png", &bytes, T0, BIG)
        .unwrap();
    store
        .conn()
        .unwrap()
        .execute(
            "UPDATE principals SET disabled_at = ?2 WHERE id = ?1",
            rusqlite::params![ada, T0 as i64],
        )
        .unwrap();
    assert!(store.read_profile_picture(&sha).is_none());
    assert_eq!(store.sweep_attachments(T0 + 10_000_000, 1), 0);
    store
        .conn()
        .unwrap()
        .execute(
            "UPDATE principals SET disabled_at = NULL WHERE id = ?1",
            rusqlite::params![ada],
        )
        .unwrap();
    assert_eq!(store.read_profile_picture(&sha).unwrap(), bytes);
}

#[test]
fn a_picture_past_the_buildings_quota_is_refused_and_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pictures.db");
    let store = Store::open_at(path.to_str(), T0).unwrap();
    let ada = member(&store, "ada");
    let first = b"first picture".to_vec();
    store
        .set_profile_picture(&ada, own(&ada), "image/png", &first, T0, 20)
        .unwrap();
    assert_eq!(
        store
            .set_profile_picture(
                &ada,
                own(&ada),
                "image/png",
                b"a second, longer picture",
                T0,
                20
            )
            .err(),
        Some(super::super::PictureStoreError::QuotaBuilding)
    );
    let sha = super::super::attachment_index::sha_hex(&first);
    assert_eq!(
        store.profile_card(&ada).picture.as_deref(),
        Some(sha.as_str())
    );
}
