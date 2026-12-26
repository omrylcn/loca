# Calling a person into a Meeting

## What it is
A person in a Meeting calls one who is not in it: someone seated in the loca, or on its Floor (on the Ground floor, in the Building).
It rings on every device of theirs, wherever they are; accepting seats them in the loca if they had no seat, and joins them.

## Sub-features
- Call someone in the meeting panel: a searched list, seated people first, and each one's state (Calling…, Declined, No answer, Busy, Not here).
- The incoming call: the Birebir panel, ring, title and desktop notice; Join and Decline. One line in the loca when a seat was given.

## Where it lives
- `crates/server/src/hub/meeting/ring.rs` (the rings: one per person called, in memory, pure), `crates/server/src/hub/meeting/calls.rs` (frames, the accept,
  the sweep), `crates/server/src/hub/meeting/callee.rs` (who can be called: the one rule of list, ring and accept).
- `crates/server/src/hub/invites/mint.rs`: a seat's invite minted, alone or with its line in one transaction (`crates/server/src/store/seats.rs`).
- `web/assets/meetingcall.js`: the list, the caller's states, the incoming call.
- also uses: `web/assets/callpanel.js`, `web/assets/calltones.js`, `web/assets/audiocall.js` (see `docs/dev/features/calls.md`), `web/assets/meetingstart.js` (see `docs/dev/features/meeting.md`)

## Wire
- On `GET /audio/ws`, memory only. The caller: `meeting_callable` (the list), `meeting_call`, `meeting_call_cancel`; told `meeting_call_state`.
  The person called: `meeting_ring`, `meeting_ring_ended`; `meeting_call_accept` and `meeting_call_decline` name the ring alone, and the loca's
  id comes with `meeting_call_accepted`. `meetings[].calls` says calling is on there. `docs/protocol.md` "Meetings", "Calling a person in".

## How a user reaches it
- In a meeting, Call someone in the panel. Text: `docs/using-loca.md` "Meetings".

## How to drive it in a test
- `cargo test -p server --bin room-server meeting::tests::calls`; `cargo test -p server --test ws_roundtrip meeting_calls`; `tests/browser/meeting-call.spec.js`
  (two and three pages, a real server, media's socket played by `tests/browser/support/callhouse.js`), `tests/browser/meeting-call-page.spec.js` (one page, frames played).

## Invariants
- MEET-11, MEET-1, MEET-5, MEET-6, CALL-3, DATA-10, WEB-4, PRINCIPLES "Meetings".

## Traps
- Every end of a ring is found in one place, `Hub::settle_rings` (after each change of a meeting, each second): a new way to end adds a case there. An accepted ring stays, as a held place, until the person's page has joined or 30 s passed: it counts among the twelve.

## Decisions
- The seat is minted at the accept, under `audio`, with its line in one transaction. Rejected: mint at the ring (a decline would have to take it back).
- `GET /rooms/{id}/callable` is not used: it is a rank's list and names the whole Building. Its checks (`invite_door`,
  `invite_seat`) are shared. On the Ground floor the list names everyone in the Building, as PRINCIPLES says; whom the rule keeps out
  is refused as one who does not exist.
