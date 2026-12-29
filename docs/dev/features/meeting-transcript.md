# Meeting transcript (a meeting's speech as text)

## What it is
Where a loca allows it, a person in a Meeting turns its transcript on; each seat's speech comes back as text under that person's
name. Media copies the meeting's packets to `loca-scribe`, which decodes each seat, cuts utterances and sends each to the operator's
speech-to-text service (voxserve); room-server maps seat to person, stores each line, shows it to the meeting and lets the loca read it
for 30 days. Agents in the meeting get the lines with their next turn; saying an agent's name wakes it (2b). Sound is never kept.

## Sub-features
- The tap: `tap {call, on}` (media control version 2), a copy of every forwarded packet of a tapped call, one reader, never waited on.
- Per seat in scribe: 60 ms reorder, Opus decode at 16 kHz with FEC and concealment, DTX filled with silence, a voice detector against the
  seat's own noise floor, the echo gate across seats, the endpointer (500 ms silence, 15 s cap, 300 ms of voice).
- "Leave me out": a seat in `out` is decoded only for the echo gate; nothing of it is held or sent.
- The speech-to-text client: an in-memory WAV, `hotwords[]` and `deadline_ms` (voxserve's), at most 2 at once, a queue of 8 or 10 s,
  the oldest a `gap busy`; 429 tried once more; a refused name list sent once without it; `stt up|busy|down` from `GET /v1/models`.
- room-server (MEET-9): the scribe link, the state in the book (memory only, back paused after a restart), one path to the tap and
  `listen`, lines stored then shown, the fence, the end line, Summarize (PROTO-12), retention, Strike and named wakes (2b).
- Kit: the pull at each wake (`meeting_context`), Summarize's whole text, the named turn (`meeting_named`), `meeting-text`, the card; Codex reads them in words of its own.
- Web: Turn on, the banner (Pause, Leave me out), People | Text, the chip, Strike, the end line's Text and Summarize, the read-only view.

## Where it lives
- `crates/protocol/src/media/tap.rs`, `crates/protocol/src/scribe.rs`, `crates/media/src/tap.rs`, `crates/scribe/`, `crates/sidecar/`;
  `crates/protocol/src/audio/transcript.rs` (the line, the roster's state, the limits).
- `crates/server/src/hub/meeting/book/transcript.rs` (the rules, pure), `crates/server/src/hub/meeting/transcript.rs` (acts, lines,
  sweep), `crates/server/src/hub/meeting/scribe.rs` (the link), `crates/server/src/hub/meeting/control.rs` (shared with `link.rs`),
  `crates/server/src/hub/meeting/named.rs` (2b), `crates/server/src/store/meeting_text.rs`, `crates/server/src/routes/meeting_text.rs`.
- Kit: `skill/agent-room/listen_meeting.py`, `skill/agent-room/codex_meeting.py`, `skill/agent-room/turn_context.py`, `skill/agent-room/connect.d/meeting.sh`, `skill/agent-room/cards/transcript.md`.
- Web: `web/assets/meetingtext.js` (the model; the Meeting's painter and model paint it and route its frames).
- also uses: `skill/agent-room/turn_marks.py` (see `docs/dev/features/talk.md`): Summarize's paragraph
- also uses: `crates/protocol/src/media.rs`, `crates/media/src/call.rs`, `crates/media/src/commands.rs` (see `docs/dev/features/meeting.md`)

## Wire
- Media control: `tap {call, on}`, sent only when the negotiated version is 2 or more (`protocol::media::speaks_tap`).
- Tap socket (`LOCA_MEDIA_TAP_DIR`/tap.sock): binary `hello`, `packet`, `gone`, `closed`; layout in `crates/protocol/src/media/tap.rs`.
- Scribe control v2 (`LOCA_SCRIBE_SOCKET_DIR`/ctl.sock; room-server's `LOCA_SCRIBE_SOCKET`): `hello`, `listen {call, ask, out, hotwords,
  lang}`, `stop {call, ask}` in; `hello`, `said`, `gap {…, why}`, `stt {state}`, `listening {call, ask, out}`, `stopped {call, ask}` out.
- Audio channel: `meeting_transcript {room, on}`, `meeting_leave_out {room, out}` in; `meeting_text {room, started_at, lines}` out;
  `meeting_roster.transcript` (`leaving_out`/`pausing` until scribe confirms), `meetings[].transcript`; (2b) `meeting_named`.
- REST: `GET /rooms/:id/transcript` (`?meeting=`, `?after=`, `&seated=me`), `DELETE …?line=`; behaviour in `docs/protocol.md` "Meetings".

## How a user reaches it
- The operator sets scribe up (`docs/self-host.md` "Meeting transcripts"); the loca's Operator, the Master or a Smaster turns the
  `transcript` extension on; a person seated in a meeting turns it on (the banner in the meeting panel).

## How to drive it in a test
- `cargo test -p loca-media --lib tests::tap` (a real media; `crates/media/src/tests/harness/tap.rs` stands in for scribe).
- `cargo test -p loca-scribe` (fixtures `crates/scribe/src/tests/speech.rs`, endpoint `crates/scribe/src/tests/fake_stt.rs`);
  cost: `cargo test --release -p loca-scribe --test cli -- --ignored --nocapture what_scribe_costs`.
- room-server: `cargo test -p server --bin room-server meeting::tests::transcript meeting_text named`;
  `cargo test -p server --test ws_roundtrip meeting_transcript` (fake scribe: `crates/server/tests/ws/scribe_kit.rs`).
- Kit: `cd skill/agent-room/tests && python3 -m unittest test_listen_meeting test_codex_meeting test_turn_marks`. Browser: `tests/browser/meeting-transcript.spec.js`.

## Invariants
- MEET-7 (the tap), MEET-9 (the transcript), MEET-2, MEET-3 (the end line), PROTO-12 (Summarize), DATA-1, DATA-6, DATA-7, DATA-8,
  DATA-10, SRV-1 (scribe is its own process), PRINCIPLES "Meetings" (its text changes with 2a, by the owner's word).

## Traps
- One act a second per person (`rate`); its line and roster may come in either order; loca watchers get `meeting_text` too.
- A seat's stream is per occupant `n`: a new `n` with sequence numbers starting over is a new stream; the same `n` would call them late.
- Both socket directories must be 0700 (the binaries refuse otherwise); compose's named volumes take the image's mode.
- Without `LOCA_SCRIBE_STT_KEY` compose still names the key file, empty: scribe then asks the endpoint with no key.

## Decisions
- Opus decoder `opus-pure` (2026-12-21): pure Rust, BSD-3-Clause, SILK decode and concealment bit-exact with libopus 1.6.1 by its own
  reference tests, encoder for the fixtures; replaces the plan's libopus binding, which needed cmake or a system library in the image.
- Voice detector (2026-12-21): the meeting study rig's energy rule (4.9 % WER on six synthetic meetings) without its −48 dBFS floor, which lost
  quiet human speech; a 3 s window minimum lets a new steady noise be learned. A neural detector can replace `vad.rs` after E2.
- Scribe drops every call when room-server's connection ends (fail closed); room-server sends `listen` again and marks the gap.
- A meeting taken back whose lines the store cannot read comes back off, not paused: scribe listens to nothing until a person asks.
- One route, `/rooms/:id/transcript` (GET, DELETE), the extension's own segment: `router()` is at its line ceiling.
