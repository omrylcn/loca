# Screen sharing in a Meeting

## What it is
One person in a Meeting shows everyone in it their screen, a window or a tab. The picture goes to the media process on the
sharer's own connection and is forwarded as it is to every other seat; room-server says whose it is, and nothing is kept.

## Sub-features
- Share screen and Stop sharing in the meeting panel; Stop sharing in the pill, over the stage and in the browser's own bar.
- The stage above the loca's chat with whose screen it is and Full screen; whoever joins later sees it at once. A phone watches and cannot share.
- One screen at a time: the others' key rests (its title says whose is on). Whoever may mute the sharer has Stop their screen in their ⋯.
- A viewer whose line is too slow reads "Paused: your connection is slow" over the last picture; the sound goes on.
- It ends with the sharer's seat (left, removed, its hold run out, the meeting's end), a reload of their page, or a move to another device.

## Where it lives
- `crates/server/src/hub/meeting/book/screen.rs`: the one sharer, what ends a share, what media is told (`Meeting::unshare`).
- `crates/media/src/call/screen.rs` (whose video goes on, key-frame asks), `crates/media/src/lane.rs` (one viewer's paced queue).
- `web/assets/meetingscreen.js`: this page's capture, the two video lines, the key and what the roster's sharer means here.
- also uses: `web/assets/meeting.js`, `web/assets/meetingpanel.js`, `crates/server/src/hub/meeting/channel.rs`, `crates/protocol/src/media.rs` (see `docs/dev/features/meeting.md`)
- also uses: `web/assets/screenview.js`, `web/assets/screenview.css` (see `docs/dev/features/screen-sharing.md`): the browser's chooser and the stage, a Birebir call's too

## Wire
- On `GET /audio/ws`: the feature `meeting_screen` (`ready`, `meeting_available`), `meeting_join.screen`, `meeting_screen`, `meeting_screen_stop`,
  `meeting_screen_stopped`, `meeting_screen_paused`, `meeting_roster.screen`, the error `sharing`: `docs/protocol.md` "Meetings", "A shared screen".
- On media's control socket, version 3: `admit.screen` (the offer has the two video lines), `screen {call, seat}` (forward this seat's video, or nobody's); from media
  `screen_paused {call, seat, paused}` (this viewer's lane is held, or goes on).

## How a user reaches it
- In a meeting, Share screen in the panel; the browser asks which. User text: `docs/using-loca.md` "Meetings".

## How to drive it in a test
- `tests/browser/meeting-screen.spec.js`: fake frames and media (`fakeChannel({ screens })`, `offerSdp({ screen })`, `roster(..., { screen })`, `meetingMock.screen`);
  real pictures in Chromium: `tests/browser/meeting-real.spec.js`, "a shared screen" (needs `LOCA_MEDIA_BIN`).
- `cargo test -p loca-media screen` (str0m clients; `share`, `narrow`, `assert_showable`); the cost: `cargo build --release -p loca-media`, then the ignored
  `what_a_screen_costs_a_meeting_of_twelve` with `--release`. `cargo test -p server --bin room-server meeting::tests::screen`,
  `cargo test -p server --test ws_roundtrip meeting_screen`, `cargo test -p server --test meeting_e2e screen` (build `loca-media` and `loca-scribe` first).

## Invariants
- MEET-10, MEET-4, MEET-7, WEB-4, PROTO-1.

## Traps
- A page sends `screen` in its join only while the features hold `meeting_screen`: a server from before it refuses a frame with an unknown
  field. A page seated while an older media process ran has no key until its next join.
- A rank's stop of an away sharer is in memory only (`Side::stopped_by`): a room-server restart before the sharer is back forgets it.
- Before a connection is up a sender can have no encodings to set: `screenView.tune` runs again in `connected`.
- The tab keeps its `conn` over a reload, so its seat comes back still named: a page that captures nothing answers such a roster with `meeting_screen {on: false}`.
- Below 1100 px the panel lies over the stage: it folds when a screen comes on, and again when the person comes back from elsewhere (`stage`).
- `getDisplayMedia` needs the press itself, and its chooser stays open as long as one likes: seat and sharer are asked again after it.
- A roster's sharer goes with its content: `sweep.rs` compares it, or a change of sharer alone is never sent.
- A media process from before version 3 beside a new room-server offers no video line; the reverse is never told of a screen. Neither shows the key.

## Decisions
- Two idle video lines in every offer from the start. Rejected: a new offer when someone shares, or a second connection: each puts everyone's
  sound at risk at a press. A page or media without them has the audio offer unchanged.
- VP8 alone: every browser encodes and decodes it, and a key frame shows in its first bytes, which the lane needs. No simulcast: the small layer's text is unreadable.
- 2.5 Mbit/s and 15 frames a second at most (the page's `maxBitrate`, media's ingress budget); the sharer's browser goes lower by itself.
  A meeting of twelve with one moving screen and everyone talking (release build, i7-9700K): 9 % of one core against 5 % without, 26 Mbit/s of
  picture to eleven viewers (28 with headers), 19 MB against 13; all sound heard, its 99th percentile 7 ms in both.
- The sound comes first: it is never queued, and each viewer's screen is paced in its own lane, which is held for 5 to 60 s when it
  cannot drain or the viewer reports loss or a growing delay (`a_viewer_whose_line_is_too_narrow_for_the_screen_keeps_the_sound`).
- Loss means loss over 10 % of at least 25 packets in a second, judged once a second, twice in a row: one packet lost on a page of still
  text is no narrow line. The server says when a lane is held; the page does not guess it from silence, because how often a still screen's
  frame is repeated is the browser's own affair (Chromium: about once a second).
- On ICE-TCP the kernel may hold at most 16 KiB unsent (`tcp.rs`, `UNSENT`): what waits in media can still be passed by the sound, what waits in
  the kernel cannot. The limit alone does little: it is looked at only when a new buffer starts, so each packet goes with `MSG_EOR`.
- One ask for a key frame serves every viewer, at most one a second for a start and one in 3 s for a repair: each costs everyone about 100 KB.
