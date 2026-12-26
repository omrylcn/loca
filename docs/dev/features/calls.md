# Audio calls (Birebir calls)
Verified: 0.33.0

## What it is
Two people of an open Birebir talk by voice, browser to browser over WebRTC. The server only
carries the signals on its own socket (`GET /audio/ws`) and writes one `call` line in the Birebir.
A connected call outlives one side's reload or dropped channel for 20 seconds (the hold).

## Sub-features
- Place, ring (45 s, every device), accept, decline, end; busy and "answered elsewhere".
- Call panel: two faces, live trace or bars, time, mute, their sound off, Still there?, pill; the peer's name opens their card.
- Tones, and a system notification while a ringing tab is in the background (`showDesktop` in `sounds.js`: the person's switch decides); STUN/TURN relay.
- The call line (not answered, declined, or the length), with Call back and Call again; the hold (a resume key per tab).

## Where it lives
- `crates/protocol/src/audio.rs`: the call frames, timeouts (`RING_TIMEOUT_MS`, `REJOIN_MS`), the frame cap, call-line texts.
- `crates/server/src/audio_ws.rs` (the socket: human sessions only, why it stopped), `crates/server/src/hub/audio.rs`
  (the call book: invite, ring, answer, signalling, sweep, end), `crates/server/src/hub/audio/missed.rs` (the one line),
  `crates/server/src/hub/audio/resume.rs` (the hold, `rejoin`), `crates/server/src/hub/audio/said.rs` (`mute`, `screen`), `crates/server/src/relay.rs` (STUN/TURN, signed credentials).
- `web/assets/audiocall.js`: the browser call: `startCall`, the socket, WebRTC, the resume key, `describe()`.
- `web/assets/callpanel.js` (the only painter of `#audioCallPanel`, Talk's too), `web/assets/callsignals.js` (pure: levels,
  warnings, linger, `talkedLine`, `iceConfig`), `web/assets/calltones.js`, `web/assets/callwave.js`, `web/assets/audiocall.css`.
- `web/assets/personactions.js`: Message, Call (and the Talk page's Talk) on a person card and a seat's ⋯ menu.
- also uses: `web/assets/chat.js` (`callLineEl`: a call line with its Call back) (no page), `web/assets/callscreen.js` (see screen-sharing.md)

## Wire
- `GET /audio/ws` (subprotocol `loca.session.<token>`); `POST /birebirs` opens the Birebir first. Client frames: `invite`, `accept`, `decline`, `end`, `offer`, `answer`, `ice`, `connected`, `mute`,
  `screen`, `rejoin`; server frames: `ready`, `ringing`, `accepted`, `offer`, `answer`, `ice`, `peer_muted`,
  `peer_screen`, `away`, `ended`, `error`. Listed under `audio_*_frames` and `call_line_texts` in
  `docs/protocol-frames.json`; behaviour in `docs/protocol.md` "The call channel".

## How a user reaches it
- In a Birebir with a person: the phone in the header, or Call on their card or seat menu; the
  panel opens at once, "Calling…". The other side gets Accept / Decline; Accept opens the Birebir's Messages beside it.
- Leaving the screen folds the panel into a pill at the top right. After a reload the call comes back by itself, or offers
  Rejoin / Leave without a kept microphone permission. User text: `docs/using-loca.md` "Audio calls in a Birebir".

## How to drive it in a test
- `tests/browser/audio-calls.spec.js` (mocked socket and media). Helpers: `pair` (two people and
  their Birebir), `openAs`, `mockMedia` (fake tracks and `RTCPeerConnection`; connect with
  `audioMock.pcs.at(-1).connected()`), `mockSignaling` (`routeWebSocket` on the call socket;
  `send` a server frame, read `frames`), `ringing`, `connectedCall`, `liveCall`, `keyedCall` (a
  connected call with a resume key), `micPermission`, `mockNotifications`.
- `tests/browser/missed-call.spec.js`: two real pages, the real server; `pair`, `openAs`, `ring`
  (rings from a second socket of the caller), `answerer`. Pure functions: `call-signals.spec.js`, `call-wave.spec.js`.
- Run (`npm ci`, Chromium, cargo; no Docker): `npx playwright test tests/browser/audio-calls.spec.js tests/browser/missed-call.spec.js`
- Rust: `cargo test -p server --bin room-server hub::audio`; `cargo test -p server --test ws_roundtrip audio::`.

## Invariants
- CALL-1 to CALL-6, WEB-3 (one start path), WEB-4, SEC-1, SEC-7, PROTO-1; PRINCIPLES.md "Audio calls—two people, directly".

## Traps
- Only Decline sends `decline`; any other end of a ringing call is `end` ("not answered").
- Leaving the page never sends `end` for a connected call: `pagehide` keeps it in `sessionStorage`,
  taken once. A dropped channel is held like a reload; a socket cut for flooding is not.
- `startCall` rings only the Birebir of the person meant, never whichever Birebir is open.
- Timer tests pause the page clock (`page.clock.pauseAt`, `runFor`); a running clock made them flaky.
- "Call" also names calling someone into a loca (`web/assets/calldialog.js`, the coworker rules): not this feature.
- `web/index.html` may not grow, so new panel markup earns its lines.

## Decisions
- The server relays signalling and never audio, keeps none of it, and calls live in memory (CALL-2, `audio_ws.rs`):
  Loca promises a call is not recorded. The first design (60180765).
- Only the server writes the line, its length from the first `connected` frame (CALL-3, CALL-5; efb22b70, `missed.rs`):
  an answer passed on is not a connection. An agent is never called: Talk is messages (CALL-7, `docs/dev/features/talk.md`).
- A connected call is held `REJOIN_MS` (20 s) when one side's socket closes; the tab rejoins with its resume key. 696fc8d4.
  Replaced `pagehide` sending End and the server ending on the first closed socket: a reload ended the call for both.
- `audiocall.js` describes, `callpanel.js` paints and writes text only when it changes (WEB-4, cda3b4c9), so a restyle
  never touches the call logic. Replaced a panel `audiocall.js` wrote itself, which said only "Connected".
- Each person's TURN credential is signed with the relay's secret and the same inside a twelve-hour window (`relay.rs`,
  SEC-7, d609013e): the relay counts its quota by username; a username per call would hand one person a quota per call.
