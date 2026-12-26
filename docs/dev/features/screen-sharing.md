# Screen sharing
Verified: 0.37.0

## What it is
One person of a connected Birebir call shows the other their screen, a window or a tab, and stops when
they like. The picture goes from browser to browser on the call's own connection; the server only
passes on who shares, and keeps it with the call in memory.

## Sub-features
- Share screen and Stop sharing in the call panel; Stop sharing in the pill, under one's own picture on the stage and in the browser's bar.
- The stage above the conversation, as large for the one who shares as for the other: the picture whole, whose it is, Full screen. A phone watches and cannot share.
- One screen at a time; the other's button is off, its title says whose is on. After a rejoin the side that stayed goes on sharing.

## Where it lives
- `web/assets/callscreen.js`: the call's side: the video line of each connection, `screen`, what the panel says of it (`model`).
- `web/assets/screenview.js`, `web/assets/screenview.css`: the browser's chooser (`pick`), how a screen is sent (`put`, `tune`) and
  the stage (`show`, `hide`; `makeRoom` leaves full screen for a ring or a question), for a Meeting too.
- also uses: `crates/server/src/hub/audio/said.rs` (see calls.md)

## Wire
- `screen {call_id, on}` and `peer_screen {call_id, on}` on `GET /audio/ws`, the error `screen_taken`, and a video section after
  the audio one in `offer` and `answer`: `docs/protocol.md` "The call channel", "A shared screen".

## How a user reaches it
- In a connected call, Share screen in the call panel; the browser asks which. User text: `docs/using-loca.md` "Audio calls in a Birebir".

## How to drive it in a test
- `tests/browser/call-screen.spec.js`: two real pages, the real server, real WebRTC, a moving canvas as the screen. Helpers: `inCall`,
  `watching` (the size of what arrives, and that it moves), `stageSeen`, `soundGoesOn`, `openAs` with `share` and `old`.
- Rust: `cargo test -p server --bin room-server hub::audio::said`; over the wire in `cargo test -p server --test ws_roundtrip audio::`.

## Invariants
- CALL-2, CALL-8, WEB-4, PROTO-1; PRINCIPLES.md "Audio calls—two people, directly".

## Traps
- The other page can be an older one: its answer to the video line is `recvonly`, or its offer has none. That is how
  `callscreen.js` knows not to share (`both`); there is no capability frame.
- `getDisplayMedia` needs the press itself: nothing may be awaited before `screenView.pick()`.
- The chooser stays open as long as the person likes: what was true at the press is asked again after it (`start`).
- Below 1100 px the call panel lies over the conversation: it folds when a screen comes on, either side's, and `returnToCall`
  leaves it folded when the press came for a picture out of view (`unseen`); a press while watching opens it.
  A test must ask `stageSeen`: `toBeVisible` also passes with the panel over the stage.
- When only the sharer's call channel is dead and nobody has noticed yet, the other side can keep the last frame for up to
  45 seconds: the server learns of it from its own ping.
- A relay's `max-bps` (docs/self-host.md) bounds the sound and the picture together: at 64000 the screen is slow and soft.

## Decisions
- The first offer has a video line with nothing on it (`addTransceiver`), turned on with `replaceTrack` and one `screen` frame.
  Rejected: a second offer when sharing starts: it needs glare handling and a server that takes offers in mid-call, and
  puts the sound at risk at each press. An empty line sends no packets; `max-bundle` gives it no candidates or relay port of its own.
- The server decides whose screen is on (`said.rs`), so two presses at one moment have one answer on both pages.
- No sound is asked for, so nothing of the call can come back as an echo.
- A reload never shares again by itself: a page that has just loaded has no press to ask with, and the person may not expect it.
