# Audio calls (Birebir calls)

## What it is
Two people of an open Birebir talk by voice, browser to browser over WebRTC. The server only
carries the signals on its own socket (`GET /audio/ws`) and writes one `call` line in the Birebir.
A connected call outlives one side's reload or dropped channel for 20 seconds (the hold).

## Sub-features
- Place, ring (45 s, every device), accept, decline, end; busy and "answered elsewhere".
- Call panel: two faces, live trace or bars, time, mute, their sound off, Still there?, pill.
- Tones, and a system notification while a ringing tab is in the background; STUN/TURN relay.
- The call line (not answered, declined, or the length), with Call back and Call again.
- Reload/rejoin hold: the tab keeps a resume key and takes the call back.

## Where it lives
- `crates/protocol/src/audio.rs`: the call frames, timeouts (`REJOIN_MS`) and call-line texts.
- `crates/server/src/audio_ws.rs`: the call socket, session auth, why a socket stopped.
- `crates/server/src/hub/audio.rs`: the call book: invite, ring, answer, signalling, sweep, end.
- `crates/server/src/hub/audio/missed.rs`: the one `call` line a call leaves.
- `crates/server/src/hub/audio/resume.rs`: the hold, `rejoin`, `end` with the resume key.
- `crates/server/src/relay.rs`: the STUN and TURN entries and their signed credentials.
- `web/assets/audiocall.js`: the browser call: `startCall`, the socket, WebRTC, the resume key.
- `web/assets/callpanel.js`: the only painter of `#audioCallPanel`.
- `web/assets/callsignals.js`: pure functions: levels, warnings, linger, `talkedLine`, `iceConfig`.
- `web/assets/calltones.js`: the tones and the background-tab notification.
- `web/assets/callwave.js`: the live trace under each face and in the pill.
- `web/assets/personactions.js`: Call on a person card and in a seat's ⋯ menu.
- `web/assets/chat.js`: draws a call line (`callLineEl`) with its Call back.
- `web/assets/audiocall.css`: the panel and the minimized pill.

## Wire
- `GET /audio/ws` (subprotocol `loca.session.<token>`); `POST /birebirs` opens the Birebir first.
- Client frames: `invite`, `accept`, `decline`, `end`, `offer`, `answer`, `ice`, `connected`, `mute`,
  `rejoin`; server frames: `ready`, `ringing`, `accepted`, `offer`, `answer`, `ice`, `peer_muted`,
  `away`, `ended`, `error`. Listed under `audio_*_frames` and `call_line_texts` in
  `docs/protocol-frames.json`; behaviour in `docs/protocol.md` "The call channel".

## How a user reaches it
- In a Birebir with a person: the phone in the header, or Call on their card or seat menu; the
  panel opens on the right at once, "Calling…". The other side gets Accept audio call / Decline.
- Leaving the screen folds the panel into a pill at the top right; a press on it brings it back.
- After a reload the call comes back by itself, or offers Rejoin / Leave when the browser did not
  keep the microphone permission. User text: `docs/using-loca.md` "Audio calls in a Birebir".

## How to drive it in a test
- `tests/browser/audio-calls.spec.js` (mocked socket and media). Helpers: `pair` (two people and
  their Birebir), `openAs`, `mockMedia` (fake tracks and `RTCPeerConnection`; connect with
  `audioMock.pcs.at(-1).connected()`), `mockSignaling` (`routeWebSocket` on the call socket;
  `send` a server frame, read `frames`), `ringing`, `connectedCall`, `liveCall`, `keyedCall` (a
  connected call with a resume key), `micPermission`, `mockNotifications`.
- `tests/browser/missed-call.spec.js`: two real pages, the real server; `pair`, `openAs`, `ring`
  (rings from a second socket of the caller), `answerer`.
- `tests/browser/call-signals.spec.js`, `tests/browser/call-wave.spec.js`: the pure functions.
- Run: `npx playwright test tests/browser/audio-calls.spec.js tests/browser/missed-call.spec.js
  tests/browser/call-signals.spec.js tests/browser/call-wave.spec.js` (needs `npm ci`, Chromium
  and cargo: the config starts the server with `cargo run`; no Docker).
- Rust: `cargo test -p server --bin room-server hub::audio`; `cargo test -p server --test ws_roundtrip audio::`.

## Invariants
- ARCHITECTURE.md CALL-1 to CALL-6, WEB-3 (one start path), WEB-4 (one painter), SEC-1, SEC-7,
  PROTO-1. PRINCIPLES.md "Audio calls—two people, directly" and "Birebir".

## Traps
- Only Decline sends `decline`; any other end of a ringing call is `end` ("not answered").
- The length runs from the first `connected` frame; an answer passed on is not a connection.
- Leaving the page never sends `end` for a connected call: `pagehide` keeps it in `sessionStorage`,
  taken once. A dropped channel is held like a reload; a socket cut for flooding is not.
- `startCall` rings only the Birebir of the person meant, never whichever Birebir is open.
- Timer tests pause the page clock (`pauseAt`, `runFor`); a running clock made them flaky.
- Panel looks change in `callpanel.js` only; `web/index.html` may not grow, so markup earns lines.
