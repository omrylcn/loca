# Meeting (a loca's group voice call)

## What it is
Up to twelve people seated at a loca talk by voice; a start rings nobody. Each browser holds one WebRTC connection to the media
process (`loca-media`), which forwards the sound and keeps none; room-server drives it over a control socket, keeps who sits
where in memory, relays one offer and its answer per seat on `/audio/ws`, and writes one line in the loca when it ends.

## Sub-features
- Join or start, leave, end for everyone (by rank); seats 1 to 12, the thirteenth `full`; one endpoint per person (`elsewhere`, `replace`).
- Own mute (no packet leaves the page; media drops a muted seat too), hands, mute a person, mute all, evict until it ends; Silence for me.
- Holds and returns: a closed socket keeps its seat 5 min while media holds it, 20 s once both are gone; a returning page proves its
  seat with the `meeting_joined` key and keeps its connection; a media restart resets every seat (`meeting_reset`) and ends nothing.
- The 1 s sweep: a ban, kick or moderation mute takes the seat within about 2 s; `meeting_available` as media comes and goes.
- The end line `Meeting · N people · M min`; the `meetings` summary (sidebar mark, Join strip; a start in another loca where one sits: a notice with Join and Dismiss, at most 3, the desktop's, Profile › Meetings in this browser; the summary names no starter, so a start made on another of the person's devices is told, until a roster naming them comes); the `meeting` extension; at most 16 meetings.
- Agents (MEET-8, PROTO-12): a seated person brings in up to 3 (`meeting_agent`), no seat or sound, memory only; a post marked `meeting` asks one.
- Web: Start in the loca header, the strip under the tabs, one soft start tone; the panel (seat order, who speaks, muted, away, hands,
  Mute with the microphone's choice, Raise hand, Their sound, Share screen (`docs/dev/features/meeting-screen.md`), an agent on the stage (`docs/dev/features/meeting-stage.md`), an agent's voice (`docs/dev/features/meeting-voice.md`), Call someone (`docs/dev/features/meeting-call.md`), Leave, rank controls); the pill elsewhere; Still there?

## Where it lives
- `crates/protocol/src/audio/meeting.rs` (parts, limits, the line), `crates/protocol/src/media.rs` (the control channel, `slot_of`).
- `crates/server/src/store/meeting.rs`: `meeting_evictions` (call id, principal), the one table; declared from `crates/server/src/store/messages.rs`.
- `crates/server/src/hub/meeting/`: `book.rs` and `book/` (the seats, pure; `crates/server/src/hub/meeting/book/claim.rs` takes a seat back),
  `channel.rs` (frames, who may act), `eligibility.rs`, `sweep.rs`, `link.rs` (control client), `callid.rs`, `line.rs`; agents: `agents.rs`, `crates/server/src/hub/meeting/book/agents.rs`, `mark.rs`.
- `web/assets/meeting.js` (the model; `meetingCore` its pure parts), `web/assets/meetingpanel.js` (the only painter), `web/assets/meetingtable.js` (agents, Ask), `web/assets/meetingstart.js` (starts elsewhere).
- also uses: `crates/server/src/hub/audio.rs`, `crates/server/src/audio_ws.rs`, `crates/protocol/src/audio.rs`, `web/assets/audiocall.js`, `web/assets/audiocall.css`, `web/assets/calltones.js` (see `docs/dev/features/calls.md`): `audiocall.js` hands every audio-channel frame to `locaMeeting.heard`; the Meeting styles, the `meeting` tone
- also uses: `skill/agent-room/turn_marks.py` (see `docs/dev/features/talk.md`): the paragraph of a turn asked in a meeting
- also uses: `crates/server/src/hub/loca_kind/policy.rs` (`meeting`, `takes_extension`), `crates/server/src/hub/extensions.rs` (no page)

## Wire
- `GET /audio/ws`; `ready.features` holds `meeting` while media is connected (then `meeting_available`). Frames listed under
  `meeting_*_frames` in `docs/protocol-frames.json`; behaviour in `docs/protocol.md` "Meetings". `LOCA_MEDIA_SOCKET` names
  the control socket (`docker-compose.yml` sets it to media's `LOCA_MEDIA_SOCKET_DIR`/ctl.sock, checked by `test_self_host.py`); unset, or nothing listening there, Meeting is unavailable. Receiver in seat `r` hears seat `s` on slot `s - 1` if `s < r`, else `s - 2`.

## How a user reaches it
- The loca's Operator, the Master or a Smaster turns on the Meeting extension (off everywhere). Start meeting in the loca header; once one runs, Join on the strip; the panel opens on the right (the whole screen on a phone). Text: `docs/using-loca.md` "Meetings".

## How to drive it in a test
- Rust: `cargo test -p server --bin room-server meeting` (the book and a Hub with an in-process media end; `LOCA_MEETING_SEED=<n>`);
  `cargo test -p server --test ws_roundtrip meeting` (`crates/server/tests/ws/meeting_kit.rs`: `FakeMedia`; agents: `meeting_agents.rs`, `meeting_mark.rs`); the real stack:
  `cargo test -p server --test meeting_e2e` (`crates/server/tests/meeting_e2e/`: room-server, `loca-media`, str0m clients).
- Browser, fake frames and media: `tests/browser/meeting.spec.js` (`tests/browser/support/meeting.js`), pure parts `tests/browser/meeting-core.spec.js`, agents `tests/browser/meeting-agents.spec.js` (Outbox: `meeting-agents-outbox.spec.js`);
  real WebRTC with an in-page forwarder: `tests/browser/meeting-loop.spec.js`; the real server and media in Chromium:
  `tests/browser/meeting-real.spec.js` (runs with `LOCA_MEDIA_BIN`, skipped without it); starts elsewhere: `tests/browser/meeting-start-toast.spec.js`.

## Invariants
- MEET-1 to MEET-12, PROTO-12 (the meeting mark), CALL-1 (humans only on the audio channel), CALL-3 (the line), PROTO-1, WEB-2, WEB-4 (model and one painter), WEB-6.

## Traps
- A Meeting frame's `t` starts with `meeting`: `audiocall.js` never sees one, and the browser list test reads two lists.
- A roster goes to people who have the loca open too: the delivery check asks the sweep's watchers, not only the seats.
- A returning page proves its seat with the `key` of `meeting_joined` (bound to call, seat, person and `conn`, which the tab keeps
  in `sessionStorage`): a seat media still holds comes back with no new connection; any other is a fresh join. A duplicated tab
  shares the `conn`: the older socket hears `replaced`, forgets its seat and `conn`, and does not rejoin.
- The root key derives the call-id and seat keys: a changed `ADMIN_TOKEN` makes running meetings unreadable to the next start.
- The peak after a restart is the larger of the seats held then and those seated after: a meeting that shrank before it can count fewer.
- Shipping: compose service `media`, profile `meeting`, control socket on volume `media-control` at `/run/loca-media/`,
  `LOCA_MEDIA_PUBLIC_IP` (IPv4). Restarting `media` resets every seat (a new offer each) and ends no meeting; media gone 30 s ends every meeting.
- `audiocall.js`, `chat.js` and `web/index.html` are at their line ceilings: the Meeting reaches them by changed lines only.
- The receive slots are fixed for the life of a connection: a join or leave of others changes no SDP, only who a slot carries.
- A join is taken only from one the loca has seated (its socket): the notice's Join opens the loca, waits for its `members` frame, and starts no meeting. A start is a loca new in `meetings`, or a later `started_at`, at most 2 min old.


## Decisions
- One painter, one model, as the Birebir call (WEB-4): a restyle changes `meetingpanel.js` and the CSS, never the meeting.
- Disconnected for five seconds is lost, `meeting_resync` at most every 3 s, given up after 2 min: ICE `failed` comes too late.
- First sound: the press asks for the microphone and the seat at once; the answer never waits for ICE gathering; no STUN or TURN.
- Mute takes the track off the line (`replaceTrack(null)`): `track.enabled = false` alone still sends silence or DTX.
- The rank controls follow the roster's `rank` and `started_by_rank`; the server still decides, the page only hides.
- `in_meeting` (2026-12-20): a Birebir call by or to someone seated in a meeting answers `in_meeting`, not `busy`: only to the other
  person of an open Birebir with the right to call, naming no loca, rate-limited, each try leaving a line the person called sees.
