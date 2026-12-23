//! A stand-in speech-to-text endpoint on loopback: it records each request's fields and answers as the test says.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// One transcription request as the endpoint saw it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seen {
    pub model: String,
    pub language: String,
    pub deadline_ms: String,
    pub hotwords: Vec<String>,
    /// Samples of the WAV, read from its header (16 kHz mono 16-bit).
    pub samples: usize,
    pub rate: u32,
    pub authorization: Option<String>,
}

pub(crate) struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub delay: Duration,
}

impl Reply {
    pub(crate) fn text(text: &str) -> Reply {
        Reply {
            status: 200,
            headers: Vec::new(),
            body: serde_json::json!({"text": text, "speech": "yes"}).to_string(),
            delay: Duration::ZERO,
        }
    }

    pub(crate) fn status(status: u16, body: &str) -> Reply {
        Reply {
            status,
            headers: Vec::new(),
            body: body.into(),
            delay: Duration::ZERO,
        }
    }

    pub(crate) fn after(mut self, delay: Duration) -> Reply {
        self.delay = delay;
        self
    }

    pub(crate) fn header(mut self, name: &str, value: &str) -> Reply {
        self.headers.push((name.into(), value.into()));
        self
    }
}

type Answer = Box<dyn Fn(usize, &Seen) -> Reply + Send>;

struct Shared {
    seen: Mutex<Vec<Seen>>,
    answer: Mutex<Answer>,
    models_ok: AtomicBool,
    running: AtomicUsize,
    most_running: AtomicUsize,
}

pub(crate) struct FakeStt {
    pub url: String,
    shared: Arc<Shared>,
}

impl FakeStt {
    /// An endpoint serving model `balbal` that answers every request with `answer(index, seen)`.
    pub(crate) fn start(answer: impl Fn(usize, &Seen) -> Reply + Send + 'static) -> FakeStt {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake endpoint");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let shared = Arc::new(Shared {
            seen: Mutex::new(Vec::new()),
            answer: Mutex::new(Box::new(answer)),
            models_ok: AtomicBool::new(true),
            running: AtomicUsize::new(0),
            most_running: AtomicUsize::new(0),
        });
        let serving = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let shared = serving.clone();
                std::thread::spawn(move || handle(stream, &shared));
            }
        });
        FakeStt { url, shared }
    }

    pub(crate) fn seen(&self) -> Vec<Seen> {
        self.shared.seen.lock().unwrap().clone()
    }

    pub(crate) fn set_models_ok(&self, ok: bool) {
        self.shared.models_ok.store(ok, Ordering::SeqCst);
    }

    /// The most transcription requests that ran at once.
    pub(crate) fn most_at_once(&self) -> usize {
        self.shared.most_running.load(Ordering::SeqCst)
    }
}

fn handle(stream: TcpStream, shared: &Shared) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let header = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    let len: usize = header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let reply = match (method, path) {
        ("GET", "/v1/models") if shared.models_ok.load(Ordering::SeqCst) => Reply::status(
            200,
            r#"{"object":"list","data":[{"id":"balbal","object":"model"}]}"#,
        ),
        ("GET", "/v1/models") => Reply::status(503, r#"{"error":{"code":"unavailable"}}"#),
        ("POST", "/v1/audio/transcriptions") => {
            let boundary = header("content-type")
                .and_then(|c| c.split("boundary=").nth(1).map(str::to_string))
                .unwrap_or_default();
            let mut seen = parse(&body, &boundary);
            seen.authorization = header("authorization");
            let index = {
                let mut all = shared.seen.lock().unwrap();
                all.push(seen.clone());
                all.len() - 1
            };
            let now = shared.running.fetch_add(1, Ordering::SeqCst) + 1;
            shared.most_running.fetch_max(now, Ordering::SeqCst);
            let reply = (shared.answer.lock().unwrap())(index, &seen);
            std::thread::sleep(reply.delay);
            shared.running.fetch_sub(1, Ordering::SeqCst);
            reply
        }
        _ => Reply::status(404, "{}"),
    };
    let mut out = format!(
        "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (k, v) in &reply.headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    out.push_str(&reply.body);
    let mut stream = stream;
    // The client may have given up; that is its business.
    let _sent = stream.write_all(out.as_bytes());
}

/// The fields of a multipart form, read plainly: the test's own client wrote it.
fn parse(body: &[u8], boundary: &str) -> Seen {
    let mut seen = Seen::default();
    let marker = format!("--{boundary}");
    let text = body;
    let mut start = 0;
    let find = |hay: &[u8], needle: &[u8], from: usize| {
        hay[from..]
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|p| p + from)
    };
    while let Some(at) = find(text, marker.as_bytes(), start) {
        let part_start = at + marker.len();
        let Some(next) = find(text, marker.as_bytes(), part_start) else {
            break;
        };
        let part = &text[part_start..next.saturating_sub(2)];
        start = next;
        let Some(split) = find(part, b"\r\n\r\n", 0) else {
            continue;
        };
        let head = String::from_utf8_lossy(&part[..split]).to_string();
        let value = &part[split + 4..];
        let name = head
            .split("name=\"")
            .nth(1)
            .and_then(|n| n.split('"').next())
            .unwrap_or("")
            .to_string();
        let as_text = String::from_utf8_lossy(value).to_string();
        match name.as_str() {
            "model" => seen.model = as_text,
            "language" => seen.language = as_text,
            "deadline_ms" => seen.deadline_ms = as_text,
            "hotwords[]" => seen.hotwords.push(as_text),
            "file" if value.len() >= 44 => {
                seen.rate = u32::from_le_bytes(value[24..28].try_into().unwrap());
                seen.samples = (value.len() - 44) / 2;
            }
            _ => {}
        }
    }
    seen
}
