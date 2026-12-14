//! A person's uploaded profile picture on the real binary: the allowlist's
//! refusals, who may set and clear one, how it is served, and how its file
//! lives and goes with the card, the sweep, a suspension and a revoke.
use serde_json::json;

use super::picture_bytes::*;
use super::*;

const ROOT: &str = "picture-fixture-root";
const ROOM: &str = "picture-table";

struct Building {
    dir: tempfile::TempDir,
    db: std::path::PathBuf,
    base: String,
    port: u16,
    _guard: ServerGuard,
}

async fn boot() -> Building {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("pictures.db");
    let (port, guard) = spawn_server_env(
        ROOT,
        &[
            ("DB_PATH", db.to_string_lossy().to_string()),
            ("REQUIRE_INVITE", "1".into()),
        ],
    )
    .await;
    create_test_room(port, ROOT, ROOM).await;
    Building {
        dir,
        db,
        base: format!("http://127.0.0.1:{port}"),
        port,
        _guard: guard,
    }
}

async fn call(
    base: &str,
    method: reqwest::Method,
    path: &str,
    key: Option<(&str, &str)>,
    body: Option<Vec<u8>>,
) -> reqwest::Response {
    let mut request = reqwest::Client::new().request(method, format!("{base}{path}"));
    if let Some((header, value)) = key {
        request = request.header(header, value);
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    request.send().await.unwrap()
}

async fn call_json(
    base: &str,
    method: reqwest::Method,
    path: &str,
    key: (&str, &str),
    body: Value,
) -> reqwest::Response {
    reqwest::Client::new()
        .request(method, format!("{base}{path}"))
        .header(key.0, key.1)
        .json(&body)
        .send()
        .await
        .unwrap()
}

/// `PUT /profile/picture` with `key` (a membership key or the root key);
/// the status and the answer's text.
async fn put_picture(base: &str, key: &str, bytes: Vec<u8>) -> (u16, String) {
    let response = call(
        base,
        reqwest::Method::PUT,
        "/profile/picture",
        Some(("x-admin-token", key)),
        Some(bytes),
    )
    .await;
    (response.status().as_u16(), response.text().await.unwrap())
}

async fn get_picture(base: &str, sha: &str, key: Option<(&str, &str)>) -> reqwest::Response {
    call(
        base,
        reqwest::Method::GET,
        &format!("/profile/pictures/{sha}"),
        key,
        None,
    )
    .await
}

async fn profile(base: &str, key: &str) -> Value {
    call(
        base,
        reqwest::Method::GET,
        "/profile",
        Some(("x-admin-token", key)),
        None,
    )
    .await
    .json()
    .await
    .unwrap()
}

async fn picture_of(base: &str, key: &str) -> Option<String> {
    profile(base, key).await["principal"]["picture"]
        .as_str()
        .map(str::to_string)
}

/// How many notifications `key`'s person holds.
async fn notification_count(base: &str, key: &str) -> usize {
    let notes: Value = call(
        base,
        reqwest::Method::GET,
        "/notifications",
        Some(("x-admin-token", key)),
        None,
    )
    .await
    .json()
    .await
    .unwrap();
    notes["notifications"].as_array().unwrap().len()
}

/// Admit `name` and return its membership key.
async fn member_key(base: &str, name: &str, kind: &str) -> String {
    call_json(
        base,
        reqwest::Method::POST,
        "/members",
        ("x-admin-token", ROOT),
        json!({ "name": name, "kind": kind }),
    )
    .await
    .json::<Value>()
    .await
    .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string()
}

fn sha_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn blob_file(building: &Building, sha: &str) -> std::path::PathBuf {
    building
        .dir
        .path()
        .join("attachments")
        .join(&sha[..2])
        .join(sha)
}

/// Run the attachment sweep now: deleting a closed loca sweeps
/// (`store/loca_removal.rs`), so close and delete a loca made for it.
async fn sweep(building: &Building, room: &str) {
    create_test_room(building.port, ROOT, room).await;
    let master = Some(("x-admin-token", ROOT));
    let closed = call_json(
        &building.base,
        reqwest::Method::PUT,
        &format!("/rooms/{room}/settings"),
        ("x-admin-token", ROOT),
        json!({ "archived": true }),
    )
    .await;
    assert!(closed.status().is_success(), "close: {}", closed.status());
    let deleted = call(
        &building.base,
        reqwest::Method::DELETE,
        &format!("/rooms/{room}/records"),
        master,
        None,
    )
    .await;
    assert_eq!(deleted.status(), 204);
}

/// A room attachment of `bytes`, cited by a message in `ROOM`.
async fn cite_in_room(building: &Building, bytes: &[u8]) -> String {
    let uploaded: Value = call(
        &building.base,
        reqwest::Method::POST,
        &format!("/rooms/{ROOM}/attachments"),
        Some(("x-admin-token", ROOT)),
        Some(bytes.to_vec()),
    )
    .await
    .json()
    .await
    .unwrap();
    let id = uploaded["id"].as_str().unwrap().to_string();
    let posted = reqwest::Client::new()
        .post(format!("{}/rooms/{ROOM}/messages", building.base))
        .header("x-admin-token", ROOT)
        .json(&json!({ "sender": "MASTER", "sender_type": "user", "text": "a file", "attachments": [id] }))
        .send()
        .await
        .unwrap();
    assert!(posted.status().is_success(), "post: {}", posted.status());
    id
}

#[tokio::test]
async fn every_picture_the_allowlist_does_not_name_is_refused_and_changes_nothing() {
    let building = boot().await;
    let base = &building.base;
    let ada = member_key(base, "pic-ada", "user").await;
    let first = png(64, 64);
    assert_eq!(put_picture(base, &ada, first.clone()).await.0, 200);
    let kept = Some(sha_of(&first));

    let sof1_then_sof0 = jpeg_with(
        &[jpeg_sof(0xC1, 60_000, 60_000), jpeg_sof(0xC0, 256, 256)],
        &[],
    );
    let trailing = |mut bytes: Vec<u8>| {
        bytes.extend_from_slice(b"\0trailing");
        bytes
    };
    let mut second_ihdr = png(64, 64);
    // A second IHDR right after the first one.
    let ihdr = second_ihdr[8..33].to_vec();
    second_ihdr.splice(33..33, ihdr);
    let mut webp_trailing = webp(64, 64);
    webp_trailing.extend_from_slice(b"XX");
    let refused: Vec<(&str, Vec<u8>, u16, &str)> = vec![
        (
            "a JPEG whose first frame header is SOF1 60000x60000, then a fake SOF0 256x256",
            sof1_then_sof0,
            400,
            "metadata",
        ),
        ("a second IHDR", second_ihdr, 400, "metadata"),
        (
            "a PNG with tEXt",
            png_with(64, 64, &[png_chunk(b"tEXt", b"Comment\0hello")]),
            400,
            "metadata",
        ),
        (
            "a PNG with iCCP",
            png_with(64, 64, &[png_chunk(b"iCCP", b"icc\0\0\x78\x01")]),
            400,
            "metadata",
        ),
        (
            "a PNG with eXIf",
            png_with(64, 64, &[png_chunk(b"eXIf", b"MM\0*\0\0\0\x08")]),
            400,
            "metadata",
        ),
        (
            "a JPEG with APP1",
            jpeg_with(
                &[jpeg_sof(0xC0, 64, 64)],
                &[jpeg_segment(0xE1, b"Exif\0\0MM\0*")],
            ),
            400,
            "metadata",
        ),
        ("bytes after IEND", trailing(png(64, 64)), 400, "metadata"),
        ("bytes after EOI", trailing(jpeg(64, 64)), 400, "metadata"),
        ("bytes after the RIFF size", webp_trailing, 400, "metadata"),
        (
            "a VP8X canvas other than the frame",
            webp_file(&[vp8x(0, 512, 512), vp8l(64, 64)]),
            400,
            "metadata",
        ),
        (
            "an animated WebP",
            webp_file(&[
                vp8x(0x02, 64, 64),
                webp_chunk(b"ANIM", &[0; 6]),
                webp_chunk(b"ANMF", &[0; 16]),
            ]),
            400,
            "animated",
        ),
        (
            "an APNG",
            png_with(64, 64, &[png_chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0])]),
            400,
            "animated",
        ),
        ("a picture that is not square", png(64, 80), 400, "square"),
        ("63 pixels a side", png(63, 63), 400, "64 to 512"),
        ("513 pixels a side", jpeg(513, 513), 400, "64 to 512"),
        (
            "256 KiB and one byte",
            png_of_length(256 * 1024 + 1),
            413,
            "256 KiB",
        ),
        (
            "a file that is no picture",
            b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec(),
            415,
            "PNG, JPEG or WebP",
        ),
    ];
    for (what, bytes, status, said) in refused {
        let (got, text) = put_picture(base, &ada, bytes).await;
        assert_eq!(got, status, "{what}: {text}");
        assert!(text.contains(said), "{what}: {text}");
        assert_eq!(
            picture_of(base, &ada).await,
            kept,
            "{what} changed the card"
        );
    }
}

/// The chunks and segments the allowlist names, held to their sizes and
/// counts: a listed name does not carry a payload past the image.
#[tokio::test]
async fn a_listed_chunk_with_more_than_its_size_or_a_second_one_is_refused() {
    let building = boot().await;
    let base = &building.base;
    let cy = member_key(base, "pic-cy", "user").await;
    let ancillary = |chunks: Vec<Vec<u8>>| png_with(64, 64, &chunks);
    let mut thumbnail_app0 = vec![b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 1, 1];
    thumbnail_app0.extend_from_slice(&[0, 0, 0]);
    let mut payload_app0 = vec![b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0];
    payload_app0.extend(std::iter::repeat_n(0x7Au8, 2000));
    let alpha = webp_chunk(b"ALPH", &[0x00, 0x55, 0x55, 0x55]);
    let refused: Vec<(&str, Vec<u8>, &str)> = vec![
        (
            "a pHYs carrying 200 KiB",
            ancillary(vec![png_chunk(b"pHYs", &vec![0x11; 200 * 1024])]),
            "metadata",
        ),
        (
            "a pHYs of 10 bytes",
            ancillary(vec![png_chunk(b"pHYs", &[0; 10])]),
            "metadata",
        ),
        (
            "an sRGB of 2 bytes",
            ancillary(vec![png_chunk(b"sRGB", &[0, 0])]),
            "metadata",
        ),
        (
            "a gAMA of 5 bytes",
            ancillary(vec![png_chunk(b"gAMA", &[0; 5])]),
            "metadata",
        ),
        (
            "two pHYs",
            ancillary(vec![
                png_chunk(b"pHYs", &[0; 9]),
                png_chunk(b"pHYs", &[0; 9]),
            ]),
            "metadata",
        ),
        (
            "two gAMA",
            ancillary(vec![
                png_chunk(b"gAMA", &[0; 4]),
                png_chunk(b"gAMA", &[0; 4]),
            ]),
            "metadata",
        ),
        (
            "a PLTE of 769 bytes",
            ancillary(vec![png_chunk(b"PLTE", &[0; 769])]),
            "metadata",
        ),
        (
            "a PLTE not of whole colours",
            ancillary(vec![png_chunk(b"PLTE", &[0; 10])]),
            "metadata",
        ),
        (
            "a tRNS of 257 bytes",
            ancillary(vec![png_chunk(b"tRNS", &[0; 257])]),
            "metadata",
        ),
        (
            "a JPEG with two APP0",
            jpeg_with(
                &[jpeg_sof(0xC0, 64, 64)],
                &[jpeg_segment(0xE0, &payload_app0[..14])],
            ),
            "metadata",
        ),
        (
            "an APP0 with a payload after the JFIF header",
            {
                let mut file = vec![0xFF, 0xD8];
                file.extend(jpeg_segment(0xE0, &payload_app0));
                file.extend_from_slice(&jpeg(64, 64)[20..]);
                file
            },
            "metadata",
        ),
        (
            "an APP0 announcing a thumbnail",
            {
                let mut file = vec![0xFF, 0xD8];
                file.extend(jpeg_segment(0xE0, &thumbnail_app0));
                file.extend_from_slice(&jpeg(64, 64)[20..]);
                file
            },
            "metadata",
        ),
        (
            "a WebP with two ALPH",
            webp_file(&[vp8x(0x10, 96, 96), alpha.clone(), alpha, vp8(96, 96)]),
            "metadata",
        ),
        (
            "a WebP colour profile of 4097 bytes",
            webp_file(&[vp8x(0x20, 96, 96), webp_iccp(4097), vp8(96, 96)]),
            "metadata",
        ),
        (
            "a WebP with two colour profiles",
            webp_file(&[
                vp8x(0x20, 96, 96),
                webp_iccp(512),
                webp_iccp(512),
                vp8(96, 96),
            ]),
            "metadata",
        ),
        (
            "a WebP colour profile its header does not announce",
            webp_file(&[vp8x(0, 96, 96), webp_iccp(512), vp8(96, 96)]),
            "metadata",
        ),
        (
            "a JPEG colour profile of 4097 bytes",
            jpeg_with(&[jpeg_sof(0xC0, 64, 64)], &[jpeg_icc(1, 1, 4097)]),
            "metadata",
        ),
        (
            "a JPEG with two colour profiles",
            jpeg_with(
                &[jpeg_sof(0xC0, 64, 64)],
                &[jpeg_icc(1, 1, 512), jpeg_icc(1, 1, 512)],
            ),
            "metadata",
        ),
        (
            "a JPEG colour profile in two parts",
            jpeg_with(
                &[jpeg_sof(0xC0, 64, 64)],
                &[jpeg_icc(1, 2, 512), jpeg_icc(2, 2, 512)],
            ),
            "metadata",
        ),
    ];
    for (what, bytes, said) in refused {
        let (got, text) = put_picture(base, &cy, bytes).await;
        assert_eq!(got, 400, "{what}: {text}");
        assert!(text.contains(said), "{what}: {text}");
        assert_eq!(picture_of(base, &cy).await, None, "{what} changed the card");
    }

    // One colour profile of up to 4 KiB is what a browser's canvas export
    // writes, and is taken.
    let dee = member_key(base, "pic-dee", "user").await;
    for (what, bytes) in [
        (
            "a WebP colour profile of 4096 bytes",
            webp_file(&[vp8x(0x20, 96, 96), webp_iccp(4096), vp8(96, 96)]),
        ),
        (
            "a WebP with a colour profile and alpha",
            webp_file(&[
                vp8x(0x30, 96, 96),
                webp_iccp(512),
                webp_chunk(b"ALPH", &[0x00, 0x55, 0x55, 0x55]),
                vp8(96, 96),
            ]),
        ),
        (
            "a JPEG colour profile of 4096 bytes",
            jpeg_with(&[jpeg_sof(0xC0, 64, 64)], &[jpeg_icc(1, 1, 4096)]),
        ),
    ] {
        let (status, text) = put_picture(base, &dee, bytes.clone()).await;
        assert_eq!(status, 200, "{what}: {text}");
        assert_eq!(picture_of(base, &dee).await, Some(sha_of(&bytes)), "{what}");
    }
}

#[tokio::test]
async fn each_allowed_format_is_taken_up_to_its_limits() {
    let building = boot().await;
    let base = &building.base;
    let bo = member_key(base, "pic-bo", "agent").await;
    let mut progressive = jpeg(128, 128);
    // The same file with a progressive frame header (SOF2).
    let at = progressive
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .unwrap();
    progressive[at + 1] = 0xC2;
    let mut alpha = vec![0x00];
    alpha.extend_from_slice(&[0x55; 7]);
    let accepted: Vec<(&str, Vec<u8>, &str)> = vec![
        ("a PNG", png(64, 64), "image/png"),
        (
            "a PNG over the 64 KiB every other route takes",
            png(256, 256),
            "image/png",
        ),
        (
            "a PNG of exactly 256 KiB",
            png_of_length(256 * 1024),
            "image/png",
        ),
        ("a baseline JPEG", jpeg(512, 512), "image/jpeg"),
        ("a progressive JPEG", progressive, "image/jpeg"),
        ("a lossless WebP", webp(200, 200), "image/webp"),
        ("a lossy WebP", webp_file(&[vp8(96, 96)]), "image/webp"),
        (
            "an extended WebP with alpha",
            webp_file(&[vp8x(0x10, 96, 96), webp_chunk(b"ALPH", &alpha), vp8(96, 96)]),
            "image/webp",
        ),
    ];
    assert!(png(256, 256).len() > 64 * 1024);
    for (what, bytes, mime) in accepted {
        let (status, text) = put_picture(base, &bo, bytes.clone()).await;
        assert_eq!(status, 200, "{what}: {text}");
        let sha = sha_of(&bytes);
        let saved: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(saved["picture"], sha.as_str(), "{what}");
        let served = get_picture(base, &sha, Some(("x-admin-token", &bo))).await;
        assert_eq!(served.status(), 200, "{what}");
        assert_eq!(served.headers()["content-type"], mime, "{what}");
        assert_eq!(served.bytes().await.unwrap().to_vec(), bytes, "{what}");
    }
}

#[tokio::test]
async fn a_picture_is_served_only_while_a_card_shows_it_with_its_headers() {
    let building = boot().await;
    let base = &building.base;
    let ada = member_key(base, "pic-ada", "user").await;

    // A sha that exists only as a room attachment is no picture.
    let attachment = png(70, 70);
    let cited = cite_in_room(&building, &attachment).await;
    assert_eq!(cited, sha_of(&attachment));
    let read = get_picture(base, &cited, Some(("x-admin-token", ROOT))).await;
    assert_eq!(read.status(), 404);

    let picture = png(64, 64);
    let sha = sha_of(&picture);
    let (status, saved) = put_picture(base, &ada, picture.clone()).await;
    assert_eq!(status, 200, "{saved}");
    let mine = profile(base, &ada).await;
    assert_eq!(mine["principal"]["picture"], sha.as_str());
    assert_eq!(mine["pictures_available"], true);
    let listed: Vec<Value> = call(
        base,
        reqwest::Method::GET,
        "/profiles",
        Some(("x-admin-token", ROOT)),
        None,
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(
        listed
            .iter()
            .any(|p| p["display_name"] == "pic-ada" && p["picture"] == sha.as_str()),
        "{listed:?}"
    );

    // Nobody without a credential reads it.
    assert_eq!(get_picture(base, &sha, None).await.status(), 401);
    let served = get_picture(base, &sha, Some(("x-admin-token", &ada))).await;
    assert_eq!(served.status(), 200);
    let headers = served.headers().clone();
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["cache-control"], "private, no-cache");
    assert_eq!(headers["etag"], format!("\"{sha}\"").as_str());
    assert_eq!(
        headers["content-security-policy"],
        "sandbox; default-src 'none'"
    );
    assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    assert_eq!(served.bytes().await.unwrap().to_vec(), picture);
    let unchanged = reqwest::Client::new()
        .get(format!("{base}/profile/pictures/{sha}"))
        .header("x-admin-token", &ada)
        .header("if-none-match", format!("\"{sha}\""))
        .send()
        .await
        .unwrap();
    assert_eq!(unchanged.status(), 304);
    // A matching tag is answered before the file is read: with the file gone
    // the tag still answers 304, and a plain read 404.
    std::fs::rename(
        blob_file(&building, &sha),
        building.dir.path().join("aside"),
    )
    .unwrap();
    let unchanged = reqwest::Client::new()
        .get(format!("{base}/profile/pictures/{sha}"))
        .header("x-admin-token", &ada)
        .header("if-none-match", format!("\"{sha}\""))
        .send()
        .await
        .unwrap();
    assert_eq!(unchanged.status(), 304);
    assert_eq!(
        get_picture(base, &sha, Some(("x-admin-token", &ada)))
            .await
            .status(),
        404
    );
    std::fs::rename(
        building.dir.path().join("aside"),
        blob_file(&building, &sha),
    )
    .unwrap();

    // A guest's session, scoped to one loca, sees the pictures beside the
    // names it sees.
    let invite = invite_for(base, ROOT, ROOM, "pic-guest").await;
    let guest = session_with(base, ("x-room-token", &invite), "pic-guest", Some(ROOM)).await;
    let read = get_picture(base, &sha, Some(("x-session-token", &guest))).await;
    assert_eq!(read.status(), 200);
    // ...but sets none: a loca's session is no profile login.
    let wrote = call(
        base,
        reqwest::Method::PUT,
        "/profile/picture",
        Some(("x-session-token", &guest)),
        Some(png(64, 64)),
    )
    .await;
    assert_eq!(wrote.status(), 401);

    // The card cannot set or name a picture; only the upload does.
    let card = reqwest::Client::new()
        .put(format!("{base}/profile/card"))
        .header("x-admin-token", &ada)
        .json(&json!({ "picture": cited }))
        .send()
        .await
        .unwrap();
    assert_eq!(card.status(), 400);
    assert_eq!(picture_of(base, &ada).await, Some(sha.clone()));

    // Cleared, it is no longer served.
    let cleared = call(
        base,
        reqwest::Method::DELETE,
        "/profile/picture",
        Some(("x-admin-token", &ada)),
        None,
    )
    .await;
    assert_eq!(cleared.status(), 200);
    assert_eq!(picture_of(base, &ada).await, None);
    let read = get_picture(base, &sha, Some(("x-admin-token", ROOT))).await;
    assert_eq!(read.status(), 404);
}

/// A Building whose file storage cannot be opened (here its `attachments`
/// directory is a file) keeps no pictures and says so; a memory-only one has
/// no profile at all.
#[tokio::test]
async fn a_server_without_file_storage_says_it_keeps_no_pictures() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("attachments"), b"not a directory").unwrap();
    let db = dir.path().join("no-files.db");
    let (port, _guard) =
        spawn_server_env(ROOT, &[("DB_PATH", db.to_string_lossy().to_string())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let view = profile(&base, ROOT).await;
    assert_eq!(view["pictures_available"], false, "{view}");
    let (status, text) = put_picture(&base, ROOT, png(64, 64)).await;
    assert_eq!(status, 503, "{text}");
    assert!(text.contains("cannot store pictures now"), "{text}");

    let (port, _memory) = spawn_server_env(ROOT, &[]).await;
    let base = format!("http://127.0.0.1:{port}");
    let (status, _) = put_picture(&base, ROOT, png(64, 64)).await;
    assert_eq!(status, 401, "a memory-only server has no profile to set");
}

#[tokio::test]
async fn replacing_or_clearing_a_picture_deletes_its_file_unless_a_message_cites_it() {
    let building = boot().await;
    let base = &building.base;
    let ada = member_key(base, "pic-ada", "user").await;

    let first = png(64, 64);
    let second = png(72, 72);
    assert_eq!(put_picture(base, &ada, first.clone()).await.0, 200);
    assert!(blob_file(&building, &sha_of(&first)).exists());
    assert_eq!(put_picture(base, &ada, second.clone()).await.0, 200);
    assert!(
        !blob_file(&building, &sha_of(&first)).exists(),
        "a replaced picture nothing cites is deleted at once"
    );
    assert!(blob_file(&building, &sha_of(&second)).exists());

    // A picture whose bytes a message also cites keeps its file.
    let shared = png(80, 80);
    cite_in_room(&building, &shared).await;
    assert_eq!(put_picture(base, &ada, shared.clone()).await.0, 200);
    assert!(!blob_file(&building, &sha_of(&second)).exists());
    let last = jpeg(64, 64);
    assert_eq!(put_picture(base, &ada, last.clone()).await.0, 200);
    assert!(
        blob_file(&building, &sha_of(&shared)).exists(),
        "a message still cites it"
    );
    let rows = |sha: String| {
        let conn = rusqlite::Connection::open(&building.db).unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM attachment_blobs WHERE sha = ?1",
            [sha],
            |row| row.get::<_, i64>(0),
        )
        .unwrap()
    };
    assert_eq!(rows(sha_of(&shared)), 1);
    assert_eq!(rows(sha_of(&first)), 0);

    // Two people with the same picture: clearing one keeps the other's.
    let bo = member_key(base, "pic-bo", "agent").await;
    assert_eq!(put_picture(base, &bo, last.clone()).await.0, 200);
    let cleared = call(
        base,
        reqwest::Method::DELETE,
        "/profile/picture",
        Some(("x-admin-token", &ada)),
        None,
    )
    .await;
    assert_eq!(cleared.status(), 200);
    assert!(blob_file(&building, &sha_of(&last)).exists());
    let read = get_picture(base, &sha_of(&last), Some(("x-admin-token", &ada))).await;
    assert_eq!(read.status(), 200, "Bo's card still shows it");
    let cleared = call(
        base,
        reqwest::Method::DELETE,
        "/profile/picture",
        Some(("x-admin-token", &bo)),
        None,
    )
    .await;
    assert_eq!(cleared.status(), 200);
    assert!(!blob_file(&building, &sha_of(&last)).exists());
    assert_eq!(rows(sha_of(&last)), 0);
}

#[tokio::test]
async fn a_suspended_persons_picture_survives_the_sweep_and_returns_on_resume() {
    let building = boot().await;
    let base = &building.base;
    let ada = member_key(base, "pic-ada", "user").await;
    let picture = png(64, 64);
    let sha = sha_of(&picture);
    assert_eq!(put_picture(base, &ada, picture).await.0, 200);
    let id = member_ref(&ada);
    let suspend = |on: bool| {
        let id = id.clone();
        async move {
            let response = reqwest::Client::new()
                .post(format!("{base}/members/{id}/suspension"))
                .header("x-admin-token", ROOT)
                .json(&json!({ "suspended": on }))
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success(), "{}", response.status());
        }
    };
    suspend(true).await;
    let read = get_picture(base, &sha, Some(("x-admin-token", ROOT))).await;
    assert_eq!(read.status(), 404, "not served while suspended");
    sweep(&building, "pic-sweep-one").await;
    assert!(
        blob_file(&building, &sha).exists(),
        "the sweep counts a suspended person's picture"
    );
    suspend(false).await;
    let read = get_picture(base, &sha, Some(("x-admin-token", ROOT))).await;
    assert_eq!(read.status(), 200, "served again after resume");

    // While suspended, the Master can still clear it, and it is gone on resume.
    let ada_id = profile(base, &ada).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let told_before = notification_count(base, &ada).await;
    suspend(true).await;
    let cleared = call(
        base,
        reqwest::Method::DELETE,
        &format!("/profiles/{ada_id}/picture"),
        Some(("x-admin-token", ROOT)),
        None,
    )
    .await;
    assert_eq!(cleared.status(), 204, "{}", cleared.text().await.unwrap());
    suspend(false).await;
    assert_eq!(picture_of(base, &ada).await, None);
    assert_eq!(
        notification_count(base, &ada).await,
        told_before + 1,
        "told, read once resumed"
    );
}

#[tokio::test]
async fn a_revoke_a_leave_and_a_smasters_removal_end_the_picture() {
    let building = boot().await;
    let base = &building.base;
    let revoked = member_key(base, "pic-revoked", "agent").await;
    let leaver = member_key(base, "pic-leaver", "user").await;
    let code: String = call_json(
        base,
        reqwest::Method::POST,
        "/smasters",
        ("x-admin-token", ROOT),
        json!({ "name": "pic-deputy" }),
    )
    .await
    .json::<Value>()
    .await
    .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let pictures = [png(64, 64), png(66, 66), png(68, 68)];
    for (key, picture) in [&revoked, &leaver, &code].into_iter().zip(&pictures) {
        let (status, text) = put_picture(base, key, picture.clone()).await;
        assert_eq!(status, 200, "{text}");
    }

    let revoke = call(
        base,
        reqwest::Method::DELETE,
        &format!("/members/{}", member_ref(&revoked)),
        Some(("x-admin-token", ROOT)),
        None,
    )
    .await;
    assert!(revoke.status().is_success(), "{}", revoke.status());
    let own = session_with(base, ("x-room-token", &leaver), "pic-leaver", None).await;
    let left = reqwest::Client::new()
        .post(format!("{base}/membership/leave"))
        .header("x-session-token", &own)
        .json(&json!({ "confirm": "leave" }))
        .send()
        .await
        .unwrap();
    assert_eq!(left.status(), 200);
    let removed = call(
        base,
        reqwest::Method::DELETE,
        &format!("/smasters/{code}"),
        Some(("x-admin-token", ROOT)),
        None,
    )
    .await;
    assert!(removed.status().is_success(), "{}", removed.status());

    let conn = rusqlite::Connection::open(&building.db).unwrap();
    let left_with_pictures: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM principals WHERE picture IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left_with_pictures, 0, "every picture went with its person");
    for picture in &pictures {
        let read = get_picture(base, &sha_of(picture), Some(("x-admin-token", ROOT))).await;
        assert_eq!(read.status(), 404);
    }
    sweep(&building, "pic-sweep-two").await;
    for picture in &pictures {
        assert!(!blob_file(&building, &sha_of(picture)).exists());
    }
}

#[tokio::test]
async fn only_the_ranks_clear_a_persons_picture_and_nobody_else_sets_it() {
    let building = boot().await;
    let base = &building.base;
    let ada = member_key(base, "pic-ada", "user").await;
    let bo = member_key(base, "pic-bo", "agent").await;
    let deputy: String = call_json(
        base,
        reqwest::Method::POST,
        "/smasters",
        ("x-admin-token", ROOT),
        json!({ "name": "pic-deputy" }),
    )
    .await
    .json::<Value>()
    .await
    .unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let ada_picture = png(64, 64);
    assert_eq!(put_picture(base, &ada, ada_picture.clone()).await.0, 200);
    let ada_id = profile(base, &ada).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let master_id = profile(base, ROOT).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(put_picture(base, ROOT, png(90, 90)).await.0, 200);

    // Bo's upload is Bo's: there is no way to name Ada.
    assert_eq!(put_picture(base, &bo, png(100, 100)).await.0, 200);
    assert_eq!(picture_of(base, &ada).await, Some(sha_of(&ada_picture)));
    let set_other = call(
        base,
        reqwest::Method::PUT,
        &format!("/profiles/{ada_id}/picture"),
        Some(("x-admin-token", ROOT)),
        Some(png(64, 64)),
    )
    .await;
    // A person's picture is theirs alone: not even the Master sets it
    // (an agent's is also its coworker's and the Master's: card_writers.rs).
    assert_eq!(
        set_other.status(),
        403,
        "nobody sets another person's picture"
    );
    // A member or an agent clears nobody else's.
    let clear = |key: String, target: String| async move {
        call(
            base,
            reqwest::Method::DELETE,
            &format!("/profiles/{target}/picture"),
            Some(("x-admin-token", &key)),
            None,
        )
        .await
        .status()
        .as_u16()
    };
    assert_eq!(clear(bo.clone(), ada_id.clone()).await, 403);
    // A Smaster clears neither the Master's nor its own rank's...
    assert_eq!(clear(deputy.clone(), master_id.clone()).await, 403);
    assert!(picture_of(base, ROOT).await.is_some());
    // ...and does clear a member's, who is told.
    assert_eq!(clear(deputy.clone(), ada_id.clone()).await, 204);
    assert_eq!(picture_of(base, &ada).await, None);
    let notes: Value = call(
        base,
        reqwest::Method::GET,
        "/notifications",
        Some(("x-admin-token", &ada)),
        None,
    )
    .await
    .json()
    .await
    .unwrap();
    let notice = notes["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["title"] == "Your profile picture was removed")
        .unwrap_or_else(|| panic!("{notes}"))
        .clone();
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("pic-deputy"), "{body}");
    assert!(
        !body.contains("Profile"),
        "no editor to point to yet: {body}"
    );
    let told = notification_count(base, &ada).await;
    // A clear with nothing to clear changes nothing and tells nobody.
    assert_eq!(clear(deputy.clone(), ada_id.clone()).await, 204);
    assert_eq!(notification_count(base, &ada).await, told);
    // The Master clearing its own picture through the ranks' route tells nobody.
    let master_notes = notification_count(base, ROOT).await;
    assert_eq!(clear(ROOT.to_string(), master_id.clone()).await, 204);
    assert_eq!(picture_of(base, ROOT).await, None);
    assert_eq!(notification_count(base, ROOT).await, master_notes);
    // The Master clears anyone's, a Smaster's included.
    let deputy_id = profile(base, &deputy).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(put_picture(base, &deputy, png(110, 110)).await.0, 200);
    assert_eq!(clear(ROOT.to_string(), deputy_id).await, 204);
    assert_eq!(picture_of(base, &deputy).await, None);
    assert_eq!(clear(ROOT.to_string(), "pr_nobody".into()).await, 404);
}

#[tokio::test]
async fn picture_uploads_are_rate_limited_per_person() {
    let building = boot().await;
    let base = &building.base;
    let ada = member_key(base, "pic-ada", "user").await;
    let bo = member_key(base, "pic-bo", "agent").await;
    for _ in 0..30 {
        assert_eq!(put_picture(base, &ada, b"no picture".to_vec()).await.0, 415);
    }
    let (status, text) = put_picture(base, &ada, png(64, 64)).await;
    assert_eq!(status, 429, "{text}");
    assert_eq!(put_picture(base, &bo, png(64, 64)).await.0, 200);
}

#[tokio::test]
async fn a_v0_29_4_database_takes_a_picture_and_keeps_it_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("old.db");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch(include_str!("../fixtures/upgrade-v0.29.4/v0.29.4.sql"))
        .unwrap();
    let db = db.to_string_lossy().to_string();
    // The generator's synthetic root key (see ws/upgrade_v0_29_4.rs).
    let root = "fixture-v0294-root";
    let (port, guard) = spawn_server_env(root, &[("DB_PATH", db.clone())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let listed: Vec<Value> = call(
        &base,
        reqwest::Method::GET,
        "/profiles",
        Some(("x-admin-token", root)),
        None,
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(!listed.is_empty());
    assert!(listed.iter().all(|p| p.get("picture").is_none()));
    let picture = png(64, 64);
    let (status, text) = put_picture(&base, root, picture.clone()).await;
    assert_eq!(status, 200, "{text}");
    drop(guard);
    wait_for_server_shutdown(port).await;
    let (port, _guard) = spawn_server_env(root, &[("DB_PATH", db)]).await;
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(picture_of(&base, root).await, Some(sha_of(&picture)));
    let read = get_picture(&base, &sha_of(&picture), Some(("x-admin-token", root))).await;
    assert_eq!(read.status(), 200);
    assert_eq!(read.bytes().await.unwrap().to_vec(), picture);
}

/// After a rollback to an older server, its sweep deletes the picture files
/// and their rows it does not know are cited. A card left pointing at a
/// picture whose row is gone is cleared when the server starts.
#[tokio::test]
async fn a_picture_whose_file_row_is_gone_is_cleared_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir
        .path()
        .join("rolled-back.db")
        .to_string_lossy()
        .to_string();
    let (port, guard) = spawn_server_env(ROOT, &[("DB_PATH", db.clone())]).await;
    let base = format!("http://127.0.0.1:{port}");
    let ada = member_key(&base, "pic-ada", "user").await;
    let bo = member_key(&base, "pic-bo", "agent").await;
    let lost = png(64, 64);
    let kept = png(66, 66);
    assert_eq!(put_picture(&base, &ada, lost.clone()).await.0, 200);
    assert_eq!(put_picture(&base, &bo, kept.clone()).await.0, 200);
    drop(guard);
    wait_for_server_shutdown(port).await;
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "DELETE FROM attachment_blobs WHERE sha = ?1",
            [sha_of(&lost)],
        )
        .unwrap();
    let (port, _guard) = spawn_server_env(ROOT, &[("DB_PATH", db)]).await;
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(picture_of(&base, &ada).await, None);
    assert_eq!(picture_of(&base, &bo).await, Some(sha_of(&kept)));
}

/// A member agent with a picture made the Master Agent keeps it; removed,
/// the picture goes with it.
#[tokio::test]
async fn a_master_agents_removal_ends_its_picture() {
    let building = boot().await;
    let base = &building.base;
    let scout = member_key(base, "pic-scout", "agent").await;
    assert_eq!(put_picture(base, &scout, png(64, 64)).await.0, 200);
    let master = ("x-admin-token", ROOT);
    let floor: Value = call_json(
        base,
        reqwest::Method::POST,
        "/groups",
        master,
        json!({ "name": "pic-floor" }),
    )
    .await
    .json()
    .await
    .unwrap();
    let on = call_json(
        base,
        reqwest::Method::PUT,
        "/building/settings/master-agent",
        master,
        json!({ "on": true, "floors": [floor["id"]] }),
    )
    .await;
    assert!(on.status().is_success(), "{}", on.text().await.unwrap());
    let promoted = call_json(
        base,
        reqwest::Method::POST,
        "/keys",
        master,
        json!({ "kind": "master_agent", "member": "pic-scout" }),
    )
    .await;
    assert_eq!(promoted.status(), 201, "{}", promoted.text().await.unwrap());
    let agents: Value = call(
        base,
        reqwest::Method::GET,
        "/master-agents",
        Some(master),
        None,
    )
    .await
    .json()
    .await
    .unwrap();
    let id = agents[0]["id"].as_str().unwrap().to_string();
    let count = || {
        rusqlite::Connection::open(&building.db)
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM principals WHERE picture IS NOT NULL",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
    };
    assert_eq!(count(), 1, "the promoted agent keeps its picture");
    let removed = call(
        base,
        reqwest::Method::DELETE,
        &format!("/master-agents/{id}"),
        Some(master),
        None,
    )
    .await;
    assert!(removed.status().is_success(), "{}", removed.status());
    assert_eq!(count(), 0);
}

/// What the allowlist takes is held to what a decoder reads of it: a
/// restart interval of its own size, the JFIF header and colour profile
/// before the frame header, a transparency chunk that fits the colour type,
/// and a colour profile that is shaped like one.
#[tokio::test]
async fn a_listed_segment_is_held_to_its_place_its_size_and_its_shape() {
    let building = boot().await;
    let base = &building.base;
    let eve = member_key(base, "pic-eve", "user").await;
    // A JPEG with `segment` right after its frame header, and no JFIF
    // header before it (so a JFIF header there is the only one).
    let after_frame = |segment: Vec<u8>| {
        let mut file = jpeg(64, 64);
        file.drain(2..20);
        let sos = file.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        file.splice(sos..sos, segment);
        file
    };
    let palette = png_chunk(b"PLTE", &[0; 6]);
    let mut short = icc_profile(512);
    short[..4].copy_from_slice(&511u32.to_be_bytes());
    let mut unsigned = icc_profile(512);
    unsigned[36..40].copy_from_slice(b"xxxx");
    let jfif = [b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0];
    let refused: Vec<(&str, Vec<u8>)> = vec![
        (
            "a restart interval of 4 data bytes",
            jpeg_with(
                &[jpeg_sof(0xC0, 64, 64)],
                &[jpeg_segment(0xDD, &[0, 4, 0, 0])],
            ),
        ),
        (
            "a JFIF header after the frame header",
            after_frame(jpeg_segment(0xE0, &jfif)),
        ),
        (
            "a colour profile after the frame header",
            after_frame(jpeg_icc(1, 1, 512)),
        ),
        (
            "a grey tRNS of 3 bytes",
            png_with(64, 64, &[png_chunk(b"tRNS", &[0; 3])]),
        ),
        (
            "an RGB tRNS of 2 bytes",
            png_coloured(64, 64, 2, &[png_chunk(b"tRNS", &[0; 2])]),
        ),
        (
            "a palette tRNS longer than the palette",
            png_coloured(64, 64, 3, &[palette.clone(), png_chunk(b"tRNS", &[0; 3])]),
        ),
        (
            "a tRNS on grey with alpha",
            png_coloured(64, 64, 4, &[png_chunk(b"tRNS", &[0; 2])]),
        ),
        (
            "a tRNS on RGBA",
            png_coloured(64, 64, 6, &[png_chunk(b"tRNS", &[0; 6])]),
        ),
        (
            "a colour profile of 127 bytes",
            webp_file(&[
                vp8x(0x20, 96, 96),
                webp_chunk(b"ICCP", &icc_profile(127)),
                vp8(96, 96),
            ]),
        ),
        (
            "a colour profile whose length is not its own",
            webp_file(&[vp8x(0x20, 96, 96), webp_chunk(b"ICCP", &short), vp8(96, 96)]),
        ),
        (
            "a JPEG colour profile without its signature",
            jpeg_with(&[jpeg_sof(0xC0, 64, 64)], &[jpeg_icc_of(1, 1, &unsigned)]),
        ),
    ];
    for (what, bytes) in refused {
        let (got, text) = put_picture(base, &eve, bytes).await;
        assert_eq!(got, 400, "{what}: {text}");
        assert_eq!(
            picture_of(base, &eve).await,
            None,
            "{what} changed the card"
        );
    }
    let fay = member_key(base, "pic-fay", "user").await;
    for (what, bytes) in [
        (
            "a restart interval of its own size",
            jpeg_with(&[jpeg_sof(0xC0, 64, 64)], &[jpeg_segment(0xDD, &[0, 4])]),
        ),
        (
            "a grey tRNS",
            png_with(64, 64, &[png_chunk(b"tRNS", &[0, 0])]),
        ),
        (
            "an RGB tRNS",
            png_coloured(64, 64, 2, &[png_chunk(b"tRNS", &[0; 6])]),
        ),
        (
            "a palette tRNS as long as the palette",
            png_coloured(64, 64, 3, &[palette, png_chunk(b"tRNS", &[0; 2])]),
        ),
        (
            "a colour profile of 128 bytes",
            jpeg_with(&[jpeg_sof(0xC0, 64, 64)], &[jpeg_icc(1, 1, 128)]),
        ),
    ] {
        let (status, text) = put_picture(base, &fay, bytes).await;
        assert_eq!(status, 200, "{what}: {text}");
    }
}

/// A member or an agent gets one answer from the ranks' clear, whatever the
/// id names: someone suspended, someone revoked, or nobody.
#[tokio::test]
async fn an_unranked_caller_learns_nothing_from_the_ranks_clear() {
    let building = boot().await;
    let base = &building.base;
    let gil = member_key(base, "pic-gil", "agent").await;
    let away = member_key(base, "pic-away", "user").await;
    let gone = member_key(base, "pic-gone", "user").await;
    let away_id = profile(base, &away).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let gone_id = profile(base, &gone).await["principal"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let suspended = call_json(
        base,
        reqwest::Method::POST,
        &format!("/members/{}/suspension", member_ref(&away)),
        ("x-admin-token", ROOT),
        json!({ "suspended": true }),
    )
    .await;
    assert!(suspended.status().is_success());
    let revoked = call(
        base,
        reqwest::Method::DELETE,
        &format!("/members/{}", member_ref(&gone)),
        Some(("x-admin-token", ROOT)),
        None,
    )
    .await;
    assert!(revoked.status().is_success());
    let mut answers = Vec::new();
    for target in [away_id, gone_id, "pr_nobody".to_string()] {
        let response = call(
            base,
            reqwest::Method::DELETE,
            &format!("/profiles/{target}/picture"),
            Some(("x-admin-token", &gil)),
            None,
        )
        .await;
        answers.push((response.status().as_u16(), response.text().await.unwrap()));
    }
    assert_eq!(answers[0].0, 403, "{answers:?}");
    assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
}
