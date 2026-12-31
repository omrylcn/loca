//! Room attachment endpoints (docs/rfc-room-attachments.md).
//!
//! Both are gated by the same `RoomAccess` extractor as every other
//! `/rooms/:id/...` route, so only a member/valid session of THIS loca reaches
//! them. Security decisions that must not be skipped live here, not in the
//! store: the type is decided by SNIFFING the bytes (never the client's
//! `content-type`), the display name is sanitized (never a path), the body is
//! size-capped, and the served blob carries `nosniff` + an always-`attachment`
//! disposition so nothing is ever inline-executed.
use crate::{
    store, HeaderMap, Hub, IntoResponse, Json, Path, RoomAccess, SenderType, State, StatusCode,
    SESSION_HEADER,
};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::HeaderValue;

/// `POST /rooms/:id/attachments` — raw bytes in the body, `x-filename` +
/// `content-type` in headers. Returns the stored ref `{id,sha256,name,mime,size}`.
pub(crate) async fn upload_attachment(
    State(hub): State<Hub>,
    access: RoomAccess,
    headers: HeaderMap,
    request: axum::extract::Request,
) -> impl IntoResponse {
    if !hub.attachments_enabled() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "attachments are not available on this server",
        )
            .into_response();
    }
    // Identity: with a session the uploader is that principal (a membership
    // by its id, `mb:<mbid_>`, never its key); otherwise it is required only
    // when the building requires sessions (dev servers don't).
    let session = headers.get(SESSION_HEADER).and_then(|v| v.to_str().ok());
    let identity = hub.session_identity(session);
    let uploader = match identity.as_ref() {
        Some(idy) => idy
            .member
            .as_ref()
            .map(|m| format!("mb:{m}"))
            .unwrap_or_else(|| {
                let kind = match idy.kind {
                    SenderType::Agent => "agent",
                    SenderType::User => "user",
                };
                format!("{kind}:{}", idy.name)
            }),
        None if session.is_some() => {
            return (StatusCode::UNAUTHORIZED, "invalid session token").into_response();
        }
        None if hub.require_sessions() => {
            return (StatusCode::UNAUTHORIZED, "session token required").into_response();
        }
        None => "anon".to_string(),
    };

    // Read no further than the limit in force and a little more: a body that
    // goes on is refused without being held whole.
    let most = hub.file_limit_bytes();
    let Ok(body) = axum::body::to_bytes(request.into_body(), most as usize + 4096).await else {
        return over_the_limit(most).into_response();
    };
    if body.is_empty() {
        return (StatusCode::BAD_REQUEST, "empty file").into_response();
    }
    if body.len() as u64 > most {
        return over_the_limit(most).into_response();
    }

    // The type is what the BYTES are, never what the header claims. A claimed
    // content-type that disagrees with the sniff is a 415 (e.g. a script sent
    // as image/png). The stored mime is the sniffed one.
    let sniffed = match sniff_mime(&body) {
        Some(m) => m,
        None => {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported file type (allowed: png, jpeg, webp, pdf, zip, apk, and text files such as txt, md, html, json, csv)",
            )
                .into_response();
        }
    };
    if let Some(claimed) = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
        if !mime_matches(claimed, sniffed) {
            return (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "file content does not match the declared content-type",
            )
                .into_response();
        }
    }

    let raw_name = headers
        .get("x-filename")
        .map(|v| filename_header(v.as_bytes()));
    let name = sanitize_filename(raw_name.as_deref(), sniffed);

    // The write waits for the disk, off the threads that serve everyone else.
    let stored = tokio::task::spawn_blocking(move || {
        hub.put_pending_attachment(&access.room, &uploader, &name, sniffed, &body)
    })
    .await
    .unwrap_or(Err(store::AttachError::Storage));
    match stored {
        Ok(att) => (StatusCode::CREATED, Json(att)).into_response(),
        Err(store::AttachError::Disabled) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "attachments are not available on this server",
        )
            .into_response(),
        Err(store::AttachError::QuotaRoom) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "this loca's attachment quota is full",
        )
            .into_response(),
        Err(store::AttachError::QuotaBuilding) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "the building's attachment storage is full",
        )
            .into_response(),
        Err(store::AttachError::Storage) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "could not store the file — try again",
        )
            .into_response(),
    }
}

fn over_the_limit(most: u64) -> (StatusCode, String) {
    let most = most as f64 / (1024.0 * 1024.0);
    let most = format!("{most:.1}");
    let most = most.trim_end_matches(".0");
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        format!("the file is larger than this server takes ({most} MB)"),
    )
}

/// `GET /rooms/:id/attachments/:att_id` — serve a blob IFF a message in THIS
/// loca references it. 404 otherwise (including a valid hash referenced only in
/// another loca — no cross-room read).
pub(crate) async fn get_attachment(
    State(hub): State<Hub>,
    access: RoomAccess,
    Path((_room, att_id)): Path<(String, String)>,
) -> impl IntoResponse {
    if !hub.attachments_enabled() {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "attachments are not available on this server",
        )
            .into_response();
    }
    // The file is read and hashed off the threads that serve everyone else.
    let read =
        tokio::task::spawn_blocking(move || hub.read_room_attachment(&access.room, &att_id)).await;
    let Ok(Some(serve)) = read else {
        return (StatusCode::NOT_FOUND, "no such attachment in this loca").into_response();
    };
    served_blob(serve)
}

/// A stored blob as it is served: its sniffed type, `nosniff`, and always
/// offered as a download. Every route that serves a blob answers with this.
pub(crate) fn served_blob(serve: store::BlobServe) -> axum::response::Response {
    let mut out = HeaderMap::new();
    out.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(&served_type(&serve.mime))
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    // Never let the browser second-guess the type, and never inline-execute:
    // even a PDF/HTML-looking blob is offered as a download the user opens
    // deliberately. Images still render in an <img> tag (disposition is ignored
    // there), so inline preview in the client is unaffected.
    out.insert(
        "X-Content-Type-Options",
        HeaderValue::from_static("nosniff"),
    );
    let disposition = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        disposition_safe(&serve.name),
        rfc5987_encode(&serve.name)
    );
    out.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    (out, serve.bytes).into_response()
}

/// The `content-type` a stored blob is served with. `text/plain` is only ever
/// stored for bytes that were valid UTF-8 at upload (`sniff_mime`), and the
/// blob store serves only bytes that still hash to their id, so the charset
/// is said rather than left for the browser to guess.
fn served_type(mime: &str) -> String {
    if mime == "text/plain" {
        "text/plain; charset=utf-8".to_string()
    } else {
        mime.to_string()
    }
}

/// Recognize a blob from its leading bytes. Returns the stored mime, or `None`
/// for anything outside the allowlist. Text is any valid UTF-8 with no NUL.
fn sniff_mime(bytes: &[u8]) -> Option<&'static str> {
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.starts_with(PNG) {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"%PDF-") {
        return Some("application/pdf");
    }
    // A zip archive: a local file header, or the end record alone (an empty
    // archive). It is stored and served as a download only, never opened in
    // the page (`get_attachment` sends `attachment` + `nosniff`); its contents
    // are not inspected. Office files and jars are zips too and pass as zip.
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return Some("application/zip");
    }
    // Text last: valid UTF-8 with no NUL byte. A binary file with a stray magic
    // mismatch never slips through as text because the NUL/│UTF-8 check rejects it.
    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return Some("text/plain");
    }
    None
}

/// The claimed content-type (minus params) must match the sniffed type.
/// Everything but text is exact. Text bytes cannot say which text format they
/// are, and a browser labels a file by its extension (`text/html`,
/// `application/json`, `text/csv`), so any text label is accepted, and so are
/// the few `application/*` labels that name plain-text formats. The blob is
/// still stored and served as `text/plain` with `nosniff` and an attachment
/// disposition, so an uploaded HTML page is offered as text to download and
/// never rendered or run.
fn mime_matches(claimed: &str, sniffed: &str) -> bool {
    let c = claimed
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if sniffed == "text/plain" {
        c.starts_with("text/") || TEXT_APPLICATION_TYPES.contains(&c.as_str())
    } else if sniffed == "application/zip" {
        // Browsers label a .zip differently: Windows sends
        // application/x-zip-compressed, others application/zip.
        matches!(
            c.as_str(),
            "application/zip"
                | "application/x-zip-compressed"
                | "application/x-zip"
                // An Android package is a zip, and keeps its own name.
                | "application/vnd.android.package-archive"
        )
    } else {
        c == sniffed
    }
}

/// `application/*` labels a browser or the kit gives to plain-text formats.
const TEXT_APPLICATION_TYPES: &[&str] = &[
    "application/json",
    "application/ld+json",
    "application/x-ndjson",
    "application/xml",
    "application/yaml",
    "application/x-yaml",
    "application/toml",
    "application/x-sh",
    "application/javascript",
    "application/x-javascript",
    "application/sql",
];

/// Sanitize `x-filename` into display metadata: strip control chars and header
/// injection, never a path component, cap at 255 UTF-8 bytes. Empty → a default
/// name from the sniffed type.
fn sanitize_filename(raw: Option<&str>, sniffed: &str) -> String {
    let cleaned: String = raw
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    let capped = cap_bytes(cleaned.trim(), 255);
    if capped.is_empty() {
        default_name(sniffed).to_string()
    } else {
        capped
    }
}

/// The ASCII fallback for a quoted `Content-Disposition filename`. Control
/// chars are already gone; the `"` and `\` that would break the quote and every
/// non-ASCII character (a header value cannot carry it) become `_`. The real
/// name travels in `filename*`.
fn disposition_safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c == '"' || c == '\\' || !c.is_ascii() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// RFC 5987 `filename*` value: UTF-8, percent-encoded outside `attr-char`.
/// Browsers show this name, so "kuş özeti.md" downloads under its own name.
fn rfc5987_encode(name: &str) -> String {
    let mut out = String::with_capacity(name.len() * 3);
    for b in name.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            );
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Read the `x-filename` header into a name. A header carries bytes, not
/// text, so a name outside ASCII arrives in one of three shapes:
/// - percent-encoded ASCII (the web client and the kit send this): decoded
///   when every escape is valid and the result is UTF-8, kept as typed
///   otherwise (`100%.txt`);
/// - raw UTF-8 bytes (curl from an older kit): read as UTF-8;
/// - Latin-1 bytes (a browser that sent `ö` unencoded): read as Latin-1.
fn filename_header(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) if text.is_ascii() => percent_decode(text).unwrap_or_else(|| text.to_string()),
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Strict percent-decoding: `None` when an escape is malformed or the bytes
/// are not UTF-8, so a name that merely contains `%` is kept as written.
fn percent_decode(text: &str) -> Option<String> {
    if !text.contains('%') {
        return Some(text.to_string());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3)?;
            let hex = std::str::from_utf8(hex).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn default_name(sniffed: &str) -> &'static str {
    match sniffed {
        "image/png" => "attachment.png",
        "image/jpeg" => "attachment.jpg",
        "image/webp" => "attachment.webp",
        "application/pdf" => "attachment.pdf",
        "application/zip" => "attachment.zip",
        _ => "attachment.txt",
    }
}

/// Truncate to at most `max` bytes on a UTF-8 char boundary (never splits a
/// multibyte char, so the result is always valid UTF-8).
fn cap_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_recognizes_allowlist_and_rejects_others() {
        assert_eq!(
            sniff_mime(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("image/png")
        );
        assert_eq!(sniff_mime(&[0xFF, 0xD8, 0xFF, 0x00]), Some("image/jpeg"));
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&[0, 0, 0, 0]);
        webp.extend_from_slice(b"WEBP");
        assert_eq!(sniff_mime(&webp), Some("image/webp"));
        assert_eq!(sniff_mime(b"%PDF-1.7\n"), Some("application/pdf"));
        assert_eq!(sniff_mime(b"PK\x03\x04\x14\x00"), Some("application/zip"));
        let mut empty_zip = b"PK\x05\x06".to_vec();
        empty_zip.extend_from_slice(&[0; 18]);
        assert_eq!(sniff_mime(&empty_zip), Some("application/zip"));
        assert_eq!(sniff_mime(b"just some text"), Some("text/plain"));
        // A NUL byte means not-text; with no magic match it is unsupported.
        assert_eq!(sniff_mime(&[0x00, 0x01, 0x02, 0x03]), None);
        // An ELF binary (script/executable) sent as bytes: rejected.
        assert_eq!(sniff_mime(&[0x7F, b'E', b'L', b'F', 0x00]), None);
    }

    #[test]
    fn text_is_served_as_utf8_and_other_kinds_as_stored() {
        assert_eq!(served_type("text/plain"), "text/plain; charset=utf-8");
        for kind in ["image/png", "application/pdf", "application/zip"] {
            assert_eq!(served_type(kind), kind);
        }
    }

    #[test]
    fn turkish_filenames_survive_the_header() {
        // Percent-encoded, as the web client and the kit send it.
        assert_eq!(
            filename_header(b"ku%C5%9F%20%C3%B6zeti%20%C4%B0%C4%9Fd%C4%B1r.md"),
            "kuş özeti İğdır.md"
        );
        // Raw UTF-8 from an older kit's curl.
        assert_eq!(filename_header("çalışma.json".as_bytes()), "çalışma.json");
        // Latin-1 bytes from a browser that sent `ö` unencoded.
        assert_eq!(
            filename_header(&[b'r', 0xF6, b'.', b't', b'x', b't']),
            "rö.txt"
        );
        // A plain name with a literal percent stays as written.
        assert_eq!(filename_header(b"100%.txt"), "100%.txt");
        assert_eq!(filename_header(b"a%2"), "a%2");
        assert_eq!(filename_header(b"report.html"), "report.html");
    }

    #[test]
    fn disposition_carries_ascii_fallback_and_utf8_name() {
        assert_eq!(disposition_safe("kuş \"x\".md"), "ku_ _x_.md");
        assert_eq!(rfc5987_encode("kuş özeti.md"), "ku%C5%9F%20%C3%B6zeti.md");
        let header = format!(
            "attachment; filename=\"{}\"; filename*=UTF-8''{}",
            disposition_safe("ığ.md"),
            rfc5987_encode("ığ.md")
        );
        assert!(HeaderValue::from_str(&header).is_ok(), "{header}");
    }

    #[test]
    fn claimed_type_must_match_sniff() {
        assert!(mime_matches("image/png", "image/png"));
        assert!(mime_matches("image/png; charset=binary", "image/png"));
        assert!(!mime_matches("image/png", "application/pdf"));
        // A script claimed as png must fail against a text sniff.
        assert!(!mime_matches("image/png", "text/plain"));
        // Text accepts any text label and the plain-text application labels.
        assert!(mime_matches("text/markdown", "text/plain"));
        assert!(mime_matches("text/plain", "text/plain"));
        assert!(mime_matches("text/html", "text/plain"));
        assert!(mime_matches("text/csv; charset=utf-8", "text/plain"));
        assert!(mime_matches("application/json", "text/plain"));
        assert!(mime_matches("application/x-yaml", "text/plain"));
        // A text label never covers binary bytes, and a binary label never
        // covers text.
        assert!(!mime_matches("text/html", "image/png"));
        assert!(!mime_matches("application/octet-stream", "text/plain"));
        assert!(!mime_matches("application/pdf", "text/plain"));
        // A zip accepts each browser's label for it, and nothing else.
        assert!(mime_matches("application/zip", "application/zip"));
        assert!(mime_matches(
            "application/x-zip-compressed",
            "application/zip"
        ));
        assert!(mime_matches("application/x-zip", "application/zip"));
        assert!(!mime_matches("image/png", "application/zip"));
        assert!(!mime_matches("application/zip", "text/plain"));
    }

    #[test]
    fn filename_is_sanitized_and_never_a_path() {
        assert_eq!(
            sanitize_filename(Some("../../etc/passwd"), "text/plain"),
            ".._.._etc_passwd"
        );
        assert_eq!(sanitize_filename(Some("a\r\nb: c"), "text/plain"), "ab: c");
        assert_eq!(sanitize_filename(Some("  "), "image/png"), "attachment.png");
        assert_eq!(sanitize_filename(None, "application/pdf"), "attachment.pdf");
        assert_eq!(sanitize_filename(None, "application/zip"), "attachment.zip");
        // A CRLF injection attempt loses the control chars.
        assert!(!sanitize_filename(Some("x\r\nSet-Cookie: y"), "text/plain").contains('\n'));
    }

    #[test]
    fn filename_capped_at_255_bytes_on_boundary() {
        let long = "é".repeat(200); // 400 bytes
        let out = sanitize_filename(Some(&long), "text/plain");
        assert!(out.len() <= 255);
        assert!(std::str::from_utf8(out.as_bytes()).is_ok());
    }

    #[test]
    fn disposition_neutralizes_quotes() {
        assert_eq!(disposition_safe("a\"b\\c"), "a_b_c");
    }
}
