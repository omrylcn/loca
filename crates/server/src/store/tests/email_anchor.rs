//! The e-mail anchor's upgrade, its account check and its requests' time: a
//! database the previous release wrote opens with every row as it was and
//! gains only new tables; each person without an e-mail is told once,
//! whenever the check first finds them so; a request nobody answers expires.

use rusqlite::{params, Connection};

use super::super::account_checks::ACCOUNT_CHECKS;
use super::super::free_keys::KeyRequest;
use super::super::{Decided, Decision, Filed, NewRequest, Store};

const NEW: [&str; 7] = [
    "account_checks",
    "principal_emails",
    "email_changes",
    "email_changes_recent",
    "free_keys",
    "free_key_requests",
    "free_key_requests_one_open",
];

fn rows(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(sql).unwrap();
    let rows = stmt
        .query_map([], |row| {
            let n = row.as_ref().column_count();
            let mut cells = Vec::new();
            for i in 0..n {
                cells.push(match row.get_ref(i)? {
                    rusqlite::types::ValueRef::Text(text) => {
                        String::from_utf8_lossy(text).into_owned()
                    }
                    other => format!("{other:?}"),
                });
            }
            Ok(cells.join("|"))
        })
        .unwrap();
    rows.collect::<rusqlite::Result<_>>().unwrap()
}

fn schema(conn: &Connection) -> Vec<String> {
    rows(
        conn,
        "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
    )
}

/// A Building as 0.29.4 left it: people, an agent, a removed person, keys
/// and a live session, and none of this version's tables.
fn previous_release(path: &str) {
    let store = Store::open_at(Some(path), 1_000).unwrap();
    store
        .add_member("mb_ada-key", "ada", "user", 1_000, "master")
        .unwrap();
    store
        .add_member("mb_bot-key", "bot", "agent", 1_000, "master")
        .unwrap();
    let gone = store
        .add_member("mb_gone-key", "gone", "user", 1_000, "master")
        .unwrap();
    store
        .add_smaster("sm_deputy-code", "deputy", 1_000)
        .unwrap();
    store.revoke_member_cascade(&gone.id, 2_000).unwrap();
    drop(store);
    let conn = Connection::open(path).unwrap();
    let ada: String = conn
        .query_row(
            "SELECT id FROM principals WHERE display_name = 'ada'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let credential: String = conn
        .query_row(
            "SELECT id FROM credentials WHERE principal_id = ?1",
            params![ada],
            |r| r.get(0),
        )
        .unwrap();
    conn.execute(
        "INSERT INTO principal_sessions (id, principal_id, credential_id, created_at, expires_at, revoked_at)
         VALUES ('st-hash', ?1, ?2, 1000, 99999999999999, NULL)",
        params![ada, credential],
    )
    .unwrap();
    for name in NEW.iter().rev() {
        let kind = if name.ends_with("_recent") || name.ends_with("_one_open") {
            "INDEX"
        } else {
            "TABLE"
        };
        conn.execute(&format!("DROP {kind} IF EXISTS {name}"), [])
            .unwrap();
    }
}

#[test]
fn the_previous_releases_database_opens_unchanged_and_asks_its_people_once() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("loca.db");
    let p = path.to_str().unwrap();
    previous_release(p);
    let conn = Connection::open(p).unwrap();
    let kept = [
        "SELECT * FROM principals ORDER BY id",
        "SELECT * FROM credentials ORDER BY id",
        "SELECT * FROM principal_sessions ORDER BY id",
        "SELECT * FROM members ORDER BY id",
        "SELECT * FROM smasters ORDER BY management_id",
    ];
    let before: Vec<Vec<String>> = kept.iter().map(|sql| rows(&conn, sql)).collect();
    let schema_before = schema(&conn);
    drop(conn);

    let store = Store::open_at(Some(p), 5_000).unwrap();
    drop(store);
    let conn = Connection::open(p).unwrap();
    let after: Vec<Vec<String>> = kept.iter().map(|sql| rows(&conn, sql)).collect();
    assert_eq!(before, after, "no existing row rewritten, no session ended");
    // Only this version's tables and indexes were added.
    let added: Vec<String> = schema(&conn)
        .into_iter()
        .filter(|row| !schema_before.contains(row))
        .collect();
    assert_eq!(added.len(), NEW.len(), "{added:#?}");
    for name in NEW {
        assert!(
            added.iter().any(|row| row.contains(&format!("|{name}|"))),
            "{name}"
        );
    }
    drop(conn);

    // The start's check (the Hub runs it as it starts): the live people
    // without an e-mail (ada, the Smaster) are told once, by Loca; the agent
    // and the removed person are not.
    let store = Store::open_at(Some(p), 6_000).unwrap();
    let told: Vec<String> = store
        .check_accounts(None, 6_000)
        .unwrap()
        .into_iter()
        .map(|notice| notice.principal_id)
        .collect();
    assert_eq!(told.len(), 2);
    let conn = Connection::open(p).unwrap();
    assert_eq!(told_names(&conn), vec!["ada", "deputy"]);
    let (sender, title, body): (String, String, String) = conn
        .query_row(
            "SELECT sender_name, title, body FROM notifications LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(sender, "Loca");
    assert_eq!(title, ACCOUNT_CHECKS[0].title);
    assert!(body.contains("your profile is missing your e-mail"));
    assert!(body.contains("Add it in Profile"));
    assert!(body.contains("if you sign out or lose your key"));

    // Never twice: not at a later start, not after an address is added and
    // cleared again.
    assert!(store.check_accounts(None, 7_000).unwrap().is_empty());
    let ada: String = conn
        .query_row(
            "SELECT id FROM principals WHERE display_name = 'ada'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for email in [Some("ada@example.test"), None] {
        store
            .set_email(&super::super::EmailChange {
                principal_id: &ada,
                email,
                by_principal: None,
                at: 8_000,
                limit: None,
            })
            .unwrap();
    }
    assert!(store.check_accounts(None, 9_000).unwrap().is_empty());
    drop(store);
    drop(Store::open_at(Some(p), 10_000).unwrap());
    assert_eq!(told_names(&conn), vec!["ada", "deputy"]);
}

/// Who an account check told, by name.
fn told_names(conn: &Connection) -> Vec<String> {
    rows(
        conn,
        "SELECT p.display_name FROM account_checks c
         JOIN principals p ON p.id = c.principal_id ORDER BY p.display_name",
    )
}

#[test]
fn a_person_made_later_without_an_e_mail_is_told_once_and_one_with_an_address_is_not() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("loca.db");
    let store = Store::open_at(path.to_str(), 1_000).unwrap();
    assert!(store.check_accounts(None, 1_000).unwrap().is_empty());
    let later = store
        .add_member("mb_later-key", "later", "user", 2_000, "master")
        .unwrap()
        .principal_id
        .unwrap();
    let told = store.check_accounts(Some(&later), 2_000).unwrap();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].check, "email");
    assert!(store
        .check_accounts(Some(&later), 3_000)
        .unwrap()
        .is_empty());
    assert!(store.check_accounts(None, 3_000).unwrap().is_empty());
    // Someone with an address, and an agent, are never told.
    let kept = store
        .add_member("mb_kept-key", "kept", "user", 4_000, "master")
        .unwrap()
        .principal_id
        .unwrap();
    store
        .set_email(&super::super::EmailChange {
            principal_id: &kept,
            email: Some("kept@example.test"),
            by_principal: None,
            at: 4_000,
            limit: None,
        })
        .unwrap();
    let bot = store
        .add_member("mb_bot-key", "bot", "agent", 4_000, "master")
        .unwrap()
        .principal_id
        .unwrap();
    assert!(store.check_accounts(Some(&kept), 5_000).unwrap().is_empty());
    assert!(store.check_accounts(Some(&bot), 5_000).unwrap().is_empty());
    assert!(store.check_accounts(None, 5_000).unwrap().is_empty());
}

#[test]
fn a_request_nobody_answers_expires_and_cannot_be_approved_after() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("loca.db");
    let store = Store::open_at(path.to_str(), 1_000).unwrap();
    let ada = store
        .add_member("mb_ada-key", "ada", "user", 1_000, "master")
        .unwrap()
        .principal_id
        .unwrap();
    store
        .conn()
        .unwrap()
        .execute(
            "INSERT INTO principal_emails (principal_id, email, set_by_principal, set_at)
             VALUES (?1, 'ada@example.test', NULL, 1000)",
            params![ada],
        )
        .unwrap();
    let key = store
        .add_free_key("mb_free", "member", None, 1_000, 1_000 + 7 * 86_400_000)
        .unwrap();
    let at = 2_000;
    let expires_at = at + 72 * 60 * 60 * 1_000;
    let filed = store
        .file_key_request(&NewRequest {
            free_key_id: &key.id,
            email: "ada@example.test",
            account_id: &ada,
            username: None,
            matched_by: "email",
            at,
            expires_at,
            notice: None,
        })
        .unwrap();
    assert_eq!(filed, Filed::Asked(None));
    // One open request per key.
    let again = store
        .file_key_request(&NewRequest {
            free_key_id: &key.id,
            email: "ada@example.test",
            account_id: &ada,
            username: None,
            matched_by: "email",
            at: at + 1,
            expires_at,
            notice: None,
        })
        .unwrap();
    assert_eq!(again, Filed::Open);
    let open: KeyRequest = store
        .latest_key_request(&key.id, expires_at - 1)
        .unwrap()
        .unwrap();
    assert_eq!(open.decision, None);
    let late = store
        .decide_key_request(&Decision {
            request_id: &open.id,
            by_principal: "pr_master",
            at: expires_at,
            approve: true,
            new_account: None,
            notice: None,
        })
        .unwrap();
    assert!(
        matches!(&late, Decided::Already(done) if done == "expired"),
        "{late:?}"
    );
    // The key itself is still free, and nobody holds it.
    let key = store.free_key("mb_free").unwrap().unwrap();
    assert_eq!(key.claimed_by, None);
}

#[test]
fn a_key_that_cancels_and_asks_again_stops_being_heard_after_five_requests() {
    use super::super::free_keys::KEY_REQUESTS_PER_KEY;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("loca.db");
    let store = Store::open_at(path.to_str(), 1_000).unwrap();
    let ada = store
        .add_member("mb_ada-key", "ada", "user", 1_000, "master")
        .unwrap()
        .principal_id
        .unwrap();
    let key = store
        .add_free_key("mb_free", "member", None, 1_000, 1_000 + 7 * 86_400_000)
        .unwrap();
    let ask = |at: u64| {
        store
            .file_key_request(&NewRequest {
                free_key_id: &key.id,
                email: "ada@example.test",
                account_id: &ada,
                username: None,
                matched_by: "username",
                at,
                expires_at: at + 72 * 60 * 60 * 1_000,
                notice: None,
            })
            .unwrap()
    };
    for round in 0..KEY_REQUESTS_PER_KEY as u64 {
        assert_eq!(ask(2_000 + round * 10), Filed::Asked(None), "round {round}");
        assert!(store
            .withdraw_key_request(&key.id, 2_005 + round * 10)
            .unwrap());
    }
    // The sixth files nothing, so the Master gets no sixth notice.
    assert_eq!(ask(3_000), Filed::TooMany);
    let rows: i64 = store
        .conn()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM free_key_requests", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, KEY_REQUESTS_PER_KEY);
    // The key itself still works for a new person with their own address.
    assert!(store.free_key("mb_free").unwrap().unwrap().claimable(3_000));
}
