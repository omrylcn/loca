//! The Building's backups over HTTP (`/building/backups`): the Master alone
//! reaches them, a backup is taken beside the server's work and proven by
//! the real snapshot tool, no route takes a path or gives a backup's content
//! out, and a large one is streamed, not held.
use super::*;

const MASTER: &str = "backups-master-key";

async fn ask(method: &str, url: &str, key: &str, body: Option<Value>) -> (u16, String) {
    let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
    let mut request = reqwest::Client::new()
        .request(method, url)
        .header("x-admin-token", key);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    (answer.status().as_u16(), answer.text().await.unwrap())
}

async fn backups(base: &str) -> Value {
    let (status, text) = ask("GET", &format!("{base}/building/backups"), MASTER, None).await;
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

/// Wait for the backup that runs to end; how it ended.
async fn ended(base: &str) -> Value {
    for _ in 0..600 {
        let now = backups(base).await;
        if now["running_since"].is_null() {
            return now;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the backup did not end in a minute");
}

#[tokio::test]
async fn back_up_now_answers_at_once_and_makes_what_the_snapshot_tool_verifies() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("building.db");
    let env = [("DB_PATH", db.to_str().unwrap().to_string())];
    let (port, guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let url = format!("{base}/building/backups");
    create_test_room(port, MASTER, "product-team").await;
    let said = ask(
        "POST",
        &format!("{base}/rooms/product-team/messages"),
        MASTER,
        Some(serde_json::json!({"sender": "MASTER", "sender_type": "user", "text": "the plan"})),
    )
    .await;
    assert!(said.0 < 300, "{said:?}");

    // Off, with nothing set, until the Master says so; each change answers
    // with how things stand.
    let first = backups(&base).await;
    assert_eq!(first["on"], false);
    assert_eq!(first["minute"], Value::Null);
    assert_eq!(first["next_at"], Value::Null);
    assert_eq!(first["kept_on_disk"], true);
    let (status, text) = ask(
        "PUT",
        &url,
        MASTER,
        Some(serde_json::json!({"on": true, "minute": 75, "keep": 3})),
    )
    .await;
    assert_eq!(status, 200, "{text}");
    let set: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((&set["minute"], &set["keep"]), (&75.into(), &3.into()));
    assert_eq!(set["next_at"].as_u64().unwrap() / 60_000 % 1440, 75);
    for refused in [
        serde_json::json!({"minute": 1440}),
        serde_json::json!({"keep": 0}),
        serde_json::json!({"keep": 91}),
        serde_json::json!({"minute": "04:00"}),
        serde_json::json!({"folder": "/tmp"}),
    ] {
        let (status, text) = ask("PUT", &url, MASTER, Some(refused.clone())).await;
        assert_eq!(status, 400, "{refused}: {text}");
    }
    assert_eq!(backups(&base).await["keep"], 3, "a refusal changes nothing");

    let (status, text) = ask("POST", &url, MASTER, None).await;
    assert_eq!(status, 202, "{text}");
    let done = ended(&base).await;
    assert_eq!(done["last"]["state"], "done", "{done}");
    let kept = &done["backups"][0];
    assert_eq!(kept["kind"], "hand");
    let zip = std::path::PathBuf::from(kept["path"].as_str().unwrap());
    let unzipped = dir.path().join("unzipped");
    zip::ZipArchive::new(std::fs::File::open(&zip).unwrap())
        .unwrap()
        .extract(&unzipped)
        .unwrap();
    let tool =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/storage_snapshot.py");
    let python = std::env::var("PYTHON").unwrap_or_else(|_| "python3".into());
    let said = std::process::Command::new(python)
        .arg(tool)
        .arg("verify")
        .arg(&unzipped)
        .output()
        .expect("python3 runs the snapshot tool");
    assert!(
        said.status.success(),
        "{}",
        String::from_utf8_lossy(&said.stderr)
    );

    // What it all takes on the disk, part by part.
    let (status, text) = ask("GET", &format!("{base}/building/space"), MASTER, None).await;
    assert_eq!(status, 200, "{text}");
    let space: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(space["backups"], kept["bytes"]);
    assert_eq!(space["files"], 0);
    assert_eq!(space["deleted_locas"], 0);
    let on_disk = std::fs::metadata(&db).unwrap().len();
    assert!(space["database"].as_u64().unwrap() >= on_disk, "{space}");
    assert!(space["free"].as_u64().unwrap() > 0, "{space}");

    // Only an entry's id is a handle; nothing like a path finds anything,
    // and no address gives a backup's content.
    let id = kept["id"].as_str().unwrap();
    let file = zip.file_name().unwrap().to_str().unwrap();
    for other in [
        file.to_string(),
        "..%2Fbuilding.db".into(),
        "..".into(),
        format!("{id}%2F..%2F..%2Fbuilding.db"),
    ] {
        let (status, _) = ask("DELETE", &format!("{url}/{other}"), MASTER, None).await;
        assert!((400..500).contains(&status), "{other}: {status}");
    }
    for way in [format!("{url}/{id}"), format!("{url}/{id}/zip")] {
        let (status, text) = ask("GET", &way, MASTER, None).await;
        assert!(matches!(status, 404 | 405), "{way}: {status} {text}");
    }
    assert!(zip.exists() && db.exists());

    // A restart finds it; Delete removes file and entry.
    drop(guard);
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let again = backups(&base).await;
    assert_eq!(again["backups"][0]["id"], id);
    assert_eq!(again["keep"], 3);
    let (status, text) = ask(
        "DELETE",
        &format!("{base}/building/backups/{id}"),
        MASTER,
        None,
    )
    .await;
    assert_eq!(status, 200, "{text}");
    assert!(!zip.exists());
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["backups"],
        serde_json::json!([])
    );
}

#[tokio::test]
async fn without_a_database_there_is_nothing_to_back_up_and_it_says_so() {
    let (port, _guard) = spawn_server_env(MASTER, &[]).await;
    let url = format!("http://127.0.0.1:{port}/building/backups");
    let (status, text) = ask("GET", &url, MASTER, None).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["kept_on_disk"],
        false
    );
    let (_, space) = ask(
        "GET",
        &format!("http://127.0.0.1:{port}/building/space"),
        MASTER,
        None,
    )
    .await;
    let space: Value = serde_json::from_str(&space).unwrap();
    assert_eq!(
        (&space["kept_on_disk"], &space["free"]),
        (&false.into(), &Value::Null)
    );
    for (method, body) in [
        ("POST", None),
        ("PUT", Some(serde_json::json!({"on": true}))),
    ] {
        let (status, text) = ask(method, &url, MASTER, body).await;
        assert_eq!(status, 409, "{method}");
        assert!(text.contains("nothing to back up"), "{method}: {text}");
    }
}

/// The most memory the server has had, in MB (Linux says it).
#[cfg(target_os = "linux")]
fn most_memory(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    let kb: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
    kb / 1024
}

/// A server on a database of so many MB, made of rows no message list reads.
async fn large_building(db: &std::path::Path, mb: u64) -> (u16, ServerGuard) {
    let env = [("DB_PATH", db.to_str().unwrap().to_string())];
    let (_, guard) = spawn_server_env(MASTER, &env).await;
    drop(guard);
    rusqlite::Connection::open(db)
        .unwrap()
        .execute_batch(&format!(
            "CREATE TABLE padding (id INTEGER PRIMARY KEY, bytes BLOB);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {mb})
             INSERT INTO padding (bytes) SELECT zeroblob(1048576) FROM n;"
        ))
        .unwrap();
    spawn_server_env(MASTER, &env).await
}

/// The files a process has open, deleted ones too.
#[cfg(target_os = "linux")]
fn open_files(pid: u32) -> Vec<String> {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .map(|to| to.display().to_string())
        .collect()
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_backup_is_streamed_never_held_in_memory_and_puts_nothing_in_a_temporary_folder() {
    const MB: u64 = 96;
    let dir = tempfile::tempdir().unwrap();
    let (port, guard) = large_building(&dir.path().join("large.db"), MB).await;
    let base = format!("http://127.0.0.1:{port}");
    backups(&base).await;
    let before = most_memory(guard.id());
    // SQLite's own temporary files have this in their names wherever they
    // are; the container's /tmp is 16 MB.
    let (pid, stop) = (guard.id(), std::sync::atomic::AtomicBool::new(false));
    let (done, seen) = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let mut seen = std::collections::BTreeSet::new();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                seen.extend(open_files(pid));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            seen
        });
        let done = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let url = format!("{base}/building/backups");
                let (status, text) = ask("POST", &url, MASTER, None).await;
                assert_eq!(status, 202, "{text}");
                ended(&base).await
            })
        });
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        (done, watcher.join().unwrap())
    });
    assert_eq!(done["last"]["state"], "done", "{done}");
    assert!(
        seen.iter().any(|file| file.contains(".zip.db.part")),
        "the copy is written in the backups' folder: {seen:?}"
    );
    assert!(
        !seen.iter().any(|file| file.contains("etilqs")),
        "and nowhere else: {seen:?}"
    );
    let grew = most_memory(guard.id()) - before;
    assert!(
        grew < MB / 3,
        "a backup of {MB} MB took {grew} MB more memory"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_asked_to_stop_does_not_wait_for_its_backup_and_keeps_no_half_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("large.db");
    let (port, guard) = large_building(&db, 96).await;
    let base = format!("http://127.0.0.1:{port}");
    let url = format!("{base}/building/backups");
    let folder = dir.path().join("large.db-backups");
    let names = || -> Vec<String> {
        std::fs::read_dir(&folder)
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let (status, text) = ask("POST", &url, MASTER, None).await;
    assert_eq!(status, 202, "{text}");
    while !names().iter().any(|name| name.ends_with(".db.part")) {
        assert!(!backups(&base).await["running_since"].is_null());
    }
    let took = guard.stop().await;
    assert!(took.as_secs() < 2, "it took {took:?} to stop");
    let left = names();
    assert!(
        !left.is_empty() && !left.iter().any(|name| name.ends_with(".zip")),
        "it stopped in the middle, and nothing there has a whole one's name: {left:?}"
    );

    let env = [("DB_PATH", db.to_str().unwrap().to_string())];
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let now = backups(&format!("http://127.0.0.1:{port}")).await;
    assert_eq!(names(), Vec::<String>::new());
    assert_eq!(now["backups"], serde_json::json!([]));
    assert_eq!(now["running_since"], Value::Null);
    assert_eq!(now["last"]["state"], "failed");
    let reason = now["last"]["reason"].as_str().unwrap();
    assert!(reason.contains("server stopped"), "{reason}");
}

#[tokio::test]
async fn a_start_that_cannot_write_serves_and_settles_the_stopped_backup_later() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("stuck.db");
    let env = [("DB_PATH", db.to_str().unwrap().to_string())];
    let (_, guard) = spawn_server_env(MASTER, &env).await;
    drop(guard);
    // A backup was running when the server died, and the database takes no
    // word of it: what a full disk does.
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch(
        "INSERT INTO building_backups (id, file, kind, started_at, state)
         VALUES ('00aa00aa00aa00aa', 'loca-by-hand-20261219-010000-00aa00aa00aa00aa.zip', 'hand', 1, 'running');
         CREATE TRIGGER full BEFORE UPDATE ON building_backups
         BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
    )
    .unwrap();
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    assert!(!backups(&base).await["running_since"].is_null());
    c.execute_batch("DROP TRIGGER full").unwrap();
    // The sweep comes every 15 seconds.
    let now = ended(&base).await;
    assert_eq!(now["last"]["state"], "failed", "{now}");
    assert!(now["last"]["reason"]
        .as_str()
        .unwrap()
        .contains("server stopped"));
    let (status, text) = ask("POST", &format!("{base}/building/backups"), MASTER, None).await;
    assert_eq!(status, 202, "{text}");
}

#[tokio::test]
async fn a_stranger_is_refused_before_what_it_sends_is_judged() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("order.db");
    let env = [("DB_PATH", db.to_str().unwrap().to_string())];
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let url = format!("http://127.0.0.1:{port}/building/backups");
    for (key, body, json, status) in [
        ("", "{", true, 401),
        ("", "{}", false, 401),
        ("nope", "{", true, 401),
        (MASTER, "{", true, 400),
        (MASTER, "{}", false, 415),
    ] {
        let mut request = reqwest::Client::new().put(&url).body(body);
        if !key.is_empty() {
            request = request.header("x-admin-token", key);
        }
        if json {
            request = request.header("content-type", "application/json");
        }
        let answer = request.send().await.unwrap().status().as_u16();
        assert_eq!(answer, status, "key {key:?}, body {body:?}, json {json}");
    }
}

/// PRINCIPLES "Birebir" and a person's own loca: the Master reads that a file
/// of a private conversation is lost, its date and its hash, and nothing of
/// what it is, whose, or where; nor does the log.
#[tokio::test]
async fn a_lost_file_of_a_private_conversation_is_told_without_its_name_its_people_or_its_loca() {
    use super::my_loca::{home, member, send, sess, ADMIN, MASTER};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("private.db");
    let log = dir.path().join("server.log");
    let env = [
        ("DB_PATH", db.to_str().unwrap().to_string()),
        ("REQUIRE_SESSIONS", "1".into()),
        (SERVER_LOG_FILE, log.to_str().unwrap().to_string()),
    ];
    let (port, _guard) = spawn_server_env(MASTER, &env).await;
    let base = format!("http://127.0.0.1:{port}");
    let (post, get) = (reqwest::Method::POST, reqwest::Method::GET);
    let (_, kestrel) = member(&base, "kestrel", "user").await;
    let (_, heron) = member(&base, "heron", "user").await;
    create_test_room(port, MASTER, "team").await;
    for name in ["kestrel", "heron"] {
        let (status, v) = send(
            post.clone(),
            format!("{base}/rooms/team/invites"),
            &ADMIN,
            Some(serde_json::json!({ "name": name })),
        )
        .await;
        assert!(status < 300, "{v}");
    }
    let (status, opened) = send(
        post.clone(),
        format!("{base}/birebirs"),
        &sess(&kestrel),
        Some(serde_json::json!({ "name": "heron" })),
    )
    .await;
    assert!(status < 300, "{opened}");
    let birebir = opened["birebir"]["room"].as_str().unwrap().to_string();
    let own = home(&base, &heron).await["my_loca"]["room"]
        .as_str()
        .expect("a loca of heron's own")
        .to_string();

    for (room, who, name) in [
        (&birebir, &kestrel, "letter-to-heron.txt"),
        (&own, &heron, "diary.txt"),
    ] {
        let upload = reqwest::Client::new()
            .post(format!("{base}/rooms/{room}/attachments"))
            .header("x-session-token", who)
            .header("content-type", "text/plain")
            .header("x-filename", name)
            .body(format!("the words of {name}"))
            .send()
            .await
            .unwrap();
        assert!(upload.status().is_success(), "{room}: {}", upload.status());
        let id = upload.json::<Value>().await.unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, v) = send(
            post.clone(),
            format!("{base}/rooms/{room}/messages"),
            &sess(who),
            Some(serde_json::json!({
                "sender": "x", "sender_type": "user", "text": "here", "attachments": [id],
            })),
        )
        .await;
        assert!(status < 300, "{v}");
        let file = dir.path().join("attachments").join(&id[..2]).join(&id);
        let kept = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let url = format!("{base}/building/backups");
        assert_eq!(send(post.clone(), url.clone(), &ADMIN, None).await.0, 202);
        let mut now = Value::Null;
        for _ in 0..600 {
            now = send(get.clone(), url.clone(), &ADMIN, None).await.1;
            if now["running_since"].is_null() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let reason = now["last"]["reason"].as_str().expect("it failed");
        assert!(
            reason.contains("a private conversation") && reason.contains(&id),
            "{name}: {reason}"
        );
        assert!(reason.contains(" on 20"), "its date: {reason}");
        let logged = std::fs::read_to_string(&log).unwrap();
        assert!(
            logged.contains("backup: failed"),
            "the log is read: {logged}"
        );
        for told in [reason, &logged] {
            for private in [name, "kestrel", "heron", room.as_str()] {
                assert!(!told.contains(private), "{private} is told: {told}");
            }
        }
        std::fs::write(&file, kept).unwrap();
    }
}
