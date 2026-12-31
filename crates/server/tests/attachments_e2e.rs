//! End-to-end over the real binary: upload a blob, cite it on a message, fetch
//! it back, and prove the room-isolation / rejection / lifecycle contract from
//! docs/rfc-room-attachments.md. The server runs with DB_PATH so attachments
//! are enabled (memory-only mode disables them). The open door (no ADMIN_TOKEN /
//! no REQUIRE_INVITE) lets a test post without minting sessions — the room
//! isolation we assert is enforced by the attachment ref index, not by auth.

use std::time::Duration;

use serde_json::Value;
struct ServerGuard {
    _child: tokio::process::Child,
}

async fn spawn(db_path: &str) -> (String, ServerGuard) {
    spawn_with(db_path, &[]).await
}

async fn spawn_with(db_path: &str, env: &[(&str, &str)]) -> (String, ServerGuard) {
    let port_file = format!("{db_path}.port");
    let _ = std::fs::remove_file(&port_file);

    let bin = env!("CARGO_BIN_EXE_room-server");
    let child = tokio::process::Command::new(bin)
        .env("PORT", "0")
        .env("BOUND_PORT_FILE", &port_file)
        .env("RUST_LOG", "warn")
        .env("ADMIN_TOKEN", "")
        .env("DB_PATH", db_path)
        .envs(env.iter().copied())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let guard = ServerGuard { _child: child };

    let client = reqwest::Client::new();
    let mut port = None;
    for _ in 0..100 {
        if port.is_none() {
            port = std::fs::read_to_string(&port_file)
                .ok()
                .and_then(|value| value.parse::<u16>().ok());
        }
        if let Some(port) = port {
            if let Ok(r) = client
                .get(format!("http://127.0.0.1:{port}/health"))
                .send()
                .await
            {
                if r.status().is_success() {
                    return (format!("http://127.0.0.1:{port}"), guard);
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("server did not come up");
}

/// A byte string whose leading bytes sniff as PNG. The rest is arbitrary — the
/// server never decodes the image, it only recognizes and stores the bytes.
fn png_bytes(tag: u8) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    v.extend_from_slice(&[tag; 64]);
    v
}

async fn upload(
    client: &reqwest::Client,
    base: &str,
    room: &str,
    bytes: Vec<u8>,
    content_type: &str,
    filename: &str,
) -> reqwest::Response {
    client
        .post(format!("{base}/rooms/{room}/attachments"))
        .header("content-type", content_type)
        .header("x-filename", filename)
        .body(bytes)
        .send()
        .await
        .unwrap()
}

async fn send_msg(
    client: &reqwest::Client,
    base: &str,
    room: &str,
    text: &str,
    attachments: &[&str],
) -> reqwest::Response {
    client
        .post(format!("{base}/rooms/{room}/messages"))
        .json(&serde_json::json!({
            "sender": "tester",
            "sender_type": "agent",
            "text": text,
            "attachments": attachments,
        }))
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn offline_snapshot_restores_real_http_history_and_attachment() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let db = data.join("att.sqlite3");
    let (base, mut server) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();
    let bytes = png_bytes(2);
    let attachment: Value = upload(
        &client,
        &base,
        "alpha",
        bytes.clone(),
        "image/png",
        "proof.png",
    )
    .await
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let id = attachment["id"].as_str().unwrap().to_string();
    assert!(send_msg(
        &client,
        &base,
        "alpha",
        "history survives offline restore",
        &[&id]
    )
    .await
    .status()
    .is_success());
    server._child.kill().await.unwrap();
    server._child.wait().await.unwrap();

    let script =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/storage_snapshot.py");
    let snapshot = dir.path().join("snapshot");
    let restored = dir.path().join("restore");
    let python = std::env::var("PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    for (action, source, target) in [
        ("backup", db.as_path(), snapshot.as_path()),
        ("restore", snapshot.as_path(), restored.as_path()),
    ] {
        let result = std::process::Command::new(&python)
            .arg(&script)
            .arg(action)
            .arg(source)
            .arg(target)
            .arg("--server-stopped")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}: {}",
            action,
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let (restored_base, _restored_server) =
        spawn(&restored.join("loca.sqlite3").to_string_lossy()).await;
    let history: Vec<Value> = client
        .get(format!("{restored_base}/rooms/alpha/messages"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(history
        .iter()
        .any(|row| row["text"] == "history survives offline restore"));
    let downloaded = client
        .get(format!("{restored_base}/rooms/alpha/attachments/{id}"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(downloaded.as_ref(), bytes);
    assert_eq!(hex(&Sha256::digest(&downloaded)), id);
}

#[tokio::test]
async fn upload_cite_fetch_roundtrip_and_room_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();
    let bytes = png_bytes(1);

    // 1. Upload → 201 with a ref whose id == sha256.
    let up = upload(
        &client,
        &base,
        "alpha",
        bytes.clone(),
        "image/png",
        "pic.png",
    )
    .await;
    assert_eq!(up.status(), 201, "upload should be created");
    let ref_obj: Value = up.json().await.unwrap();
    let id = ref_obj["id"].as_str().unwrap().to_string();
    assert_eq!(ref_obj["sha256"].as_str().unwrap(), id, "id == sha256");
    assert_eq!(ref_obj["mime"].as_str().unwrap(), "image/png");
    assert_eq!(ref_obj["name"].as_str().unwrap(), "pic.png");
    assert_eq!(ref_obj["size"].as_u64().unwrap(), bytes.len() as u64);

    // 2. A pending (uploaded but not yet cited) blob is NOT fetchable: GET auth
    //    requires a referencing message in this room, not merely an upload.
    let pre = client
        .get(format!("{base}/rooms/alpha/attachments/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        pre.status(),
        404,
        "an un-cited upload must not be fetchable"
    );

    // 3. Cite it on a message → 201, and the flip pending→referenced happens.
    let msg = send_msg(&client, &base, "alpha", "here is a pic", &[&id]).await;
    assert_eq!(msg.status(), 201, "message citing a valid upload");
    let msg_obj: Value = msg.json().await.unwrap();
    assert_eq!(
        msg_obj["attachments"][0]["id"].as_str().unwrap(),
        id,
        "the accepted message carries the ref"
    );

    // 4. Now GET succeeds with the exact bytes + safe serve headers.
    let got = client
        .get(format!("{base}/rooms/alpha/attachments/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(got.status(), 200, "referenced blob is fetchable");
    assert_eq!(
        got.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(got.headers().get("content-type").unwrap(), "image/png");
    assert!(
        got.headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("attachment;"),
        "never inline-executed"
    );
    let served = got.bytes().await.unwrap();
    assert_eq!(
        served.as_ref(),
        bytes.as_slice(),
        "bytes round-trip exactly"
    );

    // 5. Cross-room isolation: the SAME id, known by hash, is 404 from another
    //    loca that never referenced it — no cross-room read.
    let cross = client
        .get(format!("{base}/rooms/beta/attachments/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        cross.status(),
        404,
        "no cross-room read with a guessed hash"
    );

    // 6. Durability: the message reloads from SQLite with its attachments.
    let history: Vec<Value> = client
        .get(format!("{base}/rooms/alpha/messages?since=0"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let carried = history
        .iter()
        .any(|m| m["attachments"].get(0).and_then(|a| a["id"].as_str()) == Some(id.as_str()));
    assert!(
        carried,
        "reloaded message must still carry its attachment ref"
    );
}

/// A browser labels an HTML or JSON file by its extension. The bytes are text,
/// so the upload is accepted, and the blob is stored and served as plain text
/// with `nosniff` and an attachment disposition: an uploaded page is never
/// rendered or run in the browser.
#[tokio::test]
async fn html_and_json_files_upload_as_plain_text() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();

    let page = b"<!doctype html><script>alert(1)</script><p>report</p>\n".to_vec();
    let up = upload(
        &client,
        &base,
        "alpha",
        page.clone(),
        "text/html",
        "report.html",
    )
    .await;
    assert_eq!(up.status(), 201, "an HTML file is a text file");
    let html_ref: Value = up.json().await.unwrap();
    assert_eq!(html_ref["mime"].as_str().unwrap(), "text/plain");
    assert_eq!(html_ref["name"].as_str().unwrap(), "report.html");

    let data = b"{\"ok\": true, \"items\": [1, 2]}\n".to_vec();
    let up = upload(
        &client,
        &base,
        "alpha",
        data,
        "application/json",
        "data.json",
    )
    .await;
    assert_eq!(up.status(), 201, "a JSON file is a text file");
    let json_ref: Value = up.json().await.unwrap();
    assert_eq!(json_ref["mime"].as_str().unwrap(), "text/plain");

    let html_id = html_ref["id"].as_str().unwrap().to_string();
    let json_id = json_ref["id"].as_str().unwrap().to_string();
    let msg = send_msg(&client, &base, "alpha", "two files", &[&html_id, &json_id]).await;
    assert_eq!(msg.status(), 201, "a message may cite both");

    let got = client
        .get(format!("{base}/rooms/alpha/attachments/{html_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(got.status(), 200);
    // Text is stored only when the bytes are UTF-8, and served saying so.
    assert_eq!(
        got.headers().get("content-type").unwrap(),
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        got.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert!(
        got.headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("attachment;"),
        "an HTML file is offered as a download, never rendered"
    );
    assert_eq!(got.bytes().await.unwrap().to_vec(), page);

    // A binary body claimed as JSON is still refused.
    let fake = upload(
        &client,
        &base,
        "alpha",
        vec![0x00, 0x01, 0x02, 0x03],
        "application/json",
        "fake.json",
    )
    .await;
    assert_eq!(fake.status(), 415, "binary bytes are not a JSON file");
}

/// A Turkish file name reaches the server percent-encoded (a header cannot
/// carry "ş" as text), is stored as typed, and is served back with an ASCII
/// fallback plus the real name in `filename*`.
#[tokio::test]
async fn turkish_file_name_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();

    let up = upload(
        &client,
        &base,
        "alpha",
        b"rapor\n".to_vec(),
        "text/markdown",
        "ku%C5%9F%20%C3%B6zeti%20%C4%B1%C4%9F.md",
    )
    .await;
    assert_eq!(up.status(), 201);
    let att: Value = up.json().await.unwrap();
    assert_eq!(att["name"].as_str().unwrap(), "kuş özeti ığ.md");
    let id = att["id"].as_str().unwrap().to_string();
    let msg = send_msg(&client, &base, "alpha", "rapor", &[&id]).await;
    assert_eq!(msg.status(), 201);
    let msg_obj: Value = msg.json().await.unwrap();
    assert_eq!(
        msg_obj["attachments"][0]["name"].as_str().unwrap(),
        "kuş özeti ığ.md"
    );

    let got = client
        .get(format!("{base}/rooms/alpha/attachments/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(got.status(), 200);
    let disposition = got
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(
        disposition,
        "attachment; filename=\"ku_ _zeti __.md\"; filename*=UTF-8''ku%C5%9F%20%C3%B6zeti%20%C4%B1%C4%9F.md"
    );
}

/// An Android package of the size a server is set to take goes up, is cited
/// and comes back whole under its own name; past the limit the answer names it.
#[tokio::test]
async fn a_server_takes_files_up_to_the_size_it_is_set_to() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let limit = (120 * 1024 * 1024).to_string();
    let env = [
        ("ATTACHMENT_MAX_BYTES", limit.as_str()),
        ("ATTACHMENT_ROOM_MAX_BYTES", "1073741824"),
    ];
    let (base, _g) = spawn_with(&db.to_string_lossy(), &env).await;
    let client = reqwest::Client::new();
    let mut apk = b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec();
    apk.resize(110 * 1024 * 1024, 0x5A);
    let kind = "application/vnd.android.package-archive";
    let up = upload(&client, &base, "alpha", apk.clone(), kind, "app.apk").await;
    assert_eq!(up.status(), 201);
    let file: Value = up.json().await.unwrap();
    assert_eq!(file["name"], "app.apk");
    let id = file["id"].as_str().unwrap().to_string();
    let msg = send_msg(&client, &base, "alpha", "the build", &[&id]).await;
    assert_eq!(msg.status(), 201);
    let got = client
        .get(format!("{base}/rooms/alpha/attachments/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(got.status(), 200);
    let named = got.headers()["content-disposition"].to_str().unwrap();
    assert!(named.contains("filename=\"app.apk\""), "{named}");
    assert!(got.bytes().await.unwrap() == apk, "the bytes that went up");

    let list: Value = client
        .get(format!("{base}/rooms/alpha/attachments?limit=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["max_bytes"], 120 * 1024 * 1024);
    apk.resize(120 * 1024 * 1024 + 1, 0x5A);
    let over = upload(&client, &base, "alpha", apk, kind, "big.apk").await;
    assert_eq!(over.status(), 413);
    assert!(over.text().await.unwrap().contains("(120 MB)"));
}

#[tokio::test]
async fn zip_uploads_with_each_browser_label_and_is_served_as_a_download() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();
    // A local file header followed by some content: the sniff reads the
    // signature only.
    let mut zip = b"PK\x03\x04\x14\x00\x00\x00\x08\x00".to_vec();
    zip.extend_from_slice(&[0x5A; 64]);

    // Windows browsers label a .zip application/x-zip-compressed.
    let up = upload(
        &client,
        &base,
        "alpha",
        zip.clone(),
        "application/x-zip-compressed",
        "logs.zip",
    )
    .await;
    assert_eq!(up.status(), 201, "a zip upload is accepted");
    let ref_obj: Value = up.json().await.unwrap();
    assert_eq!(ref_obj["mime"].as_str().unwrap(), "application/zip");
    assert_eq!(ref_obj["name"].as_str().unwrap(), "logs.zip");
    let id = ref_obj["id"].as_str().unwrap().to_string();

    let msg = send_msg(&client, &base, "alpha", "the logs", &[&id]).await;
    assert_eq!(msg.status(), 201, "a message may cite a zip");

    let got = client
        .get(format!("{base}/rooms/alpha/attachments/{id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(got.status(), 200);
    assert_eq!(got.headers()["content-type"], "application/zip");
    assert_eq!(got.headers()["x-content-type-options"], "nosniff");
    assert!(
        got.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment;"),
        "a zip is offered as a download, never inline"
    );
    assert_eq!(got.bytes().await.unwrap().to_vec(), zip);

    // The other common label works too; a zip claimed as an image does not.
    let mut other = zip.clone();
    other.push(0x01);
    let plain = upload(&client, &base, "alpha", other, "application/zip", "b.zip").await;
    assert_eq!(plain.status(), 201);
    let disguised = upload(&client, &base, "alpha", zip, "image/png", "pic.png").await;
    assert_eq!(
        disguised.status(),
        415,
        "zip bytes claimed as png are refused"
    );
}

#[tokio::test]
async fn rejects_type_mismatch_and_bad_citations() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();

    // A script/text body sent AS image/png: the sniff disagrees with the claim.
    let mismatch = upload(
        &client,
        &base,
        "alpha",
        b"#!/bin/sh\nrm -rf /\n".to_vec(),
        "image/png",
        "evil.png",
    )
    .await;
    assert_eq!(mismatch.status(), 415, "content must match declared type");

    // An unrecognized binary type (no allowlist magic, not UTF-8 text).
    let unknown = upload(
        &client,
        &base,
        "alpha",
        vec![0x00, 0x01, 0x02, 0x03, 0x7F, b'E', b'L', b'F'],
        "application/octet-stream",
        "blob.bin",
    )
    .await;
    assert_eq!(unknown.status(), 415, "unsupported type rejected");

    // A message citing an id that was never uploaded here → 400, no message.
    let fake = "a".repeat(64);
    let bad = send_msg(&client, &base, "alpha", "cite a ghost", &[&fake]).await;
    assert_eq!(bad.status(), 400, "unknown attachment id rejects the post");

    // Citing more than the per-message cap → 400.
    let ids: Vec<String> = (0..5).map(|i| format!("{i}").repeat(64)).collect();
    let refs: Vec<&str> = ids.iter().map(|s| s.as_str()).collect();
    let too_many = send_msg(&client, &base, "alpha", "too many", &refs).await;
    assert_eq!(
        too_many.status(),
        400,
        "over the per-message attachment cap"
    );

    // The ghost citation left no message behind.
    let history: Vec<Value> = client
        .get(format!("{base}/rooms/alpha/messages?since=0"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        history.iter().all(|m| m["text"] != "cite a ghost"),
        "a rejected post must not persist"
    );
}

#[tokio::test]
async fn caption_less_image_is_allowed_but_fully_empty_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();

    // An empty message with no attachments is still rejected.
    let empty = send_msg(&client, &base, "alpha", "", &[]).await;
    assert_eq!(empty.status(), 400, "a truly empty message is rejected");

    // But an image with no caption is a real message.
    let png = png_bytes(3);
    let up: Value = upload(
        &client,
        &base,
        "alpha",
        png.clone(),
        "image/png",
        "shot.png",
    )
    .await
    .json()
    .await
    .unwrap();
    let id = up["id"].as_str().unwrap();
    let msg = send_msg(&client, &base, "alpha", "", &[id]).await;
    assert_eq!(
        msg.status(),
        201,
        "an attachment with empty text is allowed"
    );
}

#[tokio::test]
async fn identical_bytes_dedupe_to_one_id() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("att.sqlite3");
    let (base, _g) = spawn(&db.to_string_lossy()).await;
    let client = reqwest::Client::new();
    let bytes = png_bytes(7);

    let a: Value = upload(
        &client,
        &base,
        "alpha",
        bytes.clone(),
        "image/png",
        "one.png",
    )
    .await
    .json()
    .await
    .unwrap();
    let b: Value = upload(
        &client,
        &base,
        "alpha",
        bytes.clone(),
        "image/png",
        "two.png",
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(
        a["id"].as_str().unwrap(),
        b["id"].as_str().unwrap(),
        "identical bytes are content-addressed to the same id"
    );
}

/// Lower-case hex of `bytes` (a SHA-256 digest no longer formats with `{:x}`).
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
