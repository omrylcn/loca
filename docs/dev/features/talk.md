# Talk (talking to an agent)
Verified: 0.32.6

## What it is
In a Birebir with an agent, the phone starts a talk, not a call: the browser's recogniser writes
what the person says, a pause posts it as one message marked spoken, and the agent's answers are
read aloud by the browser's voice. No sound leaves the browser; the server is no peer.

## Sub-features
- Sending on a pause: `QUIET_MS` (2 s), twice after a connective; Send now; Esc discards and ends.
- The spoken mark (`voice`) and the agent's `more` ("still working"); 15 s with no start says it may be offline.
- Reading answers aloud (600-character cap; Their sound off, or no voice for the language: shown, not read).
- Pause: 20 s of silence, a hidden tab, voice typing, a browser that needs a press, Mute. Echo guard.
- Refused sends kept apart (Send again); unsent words back to that Birebir's box; one talk per Birebir per browser
  (Web Lock); resume once after a reload (20 s); the Files tab keeps it; none during an audio call.

## Where it lives
- `web/assets/talk.js`: the talk's state, quiet meter (`locaTalkVad`), echo guard, resume record, Web Lock.
- `web/assets/talk.css`, `web/assets/recognizer.js` (shared with voice typing), `web/assets/sendpost.js` (`deliverPost`).
- also uses: `web/assets/audiocall.js`, `web/assets/callpanel.js`, `web/assets/callwave.js` (the meter's probe),
  `web/assets/personactions.js` (Talk in the seat menu) (see `docs/dev/features/calls.md`); `web/assets/roster.js` (`seatsAtTable`) (see `docs/dev/features/people-and-floors.md`)
- also uses: `web/assets/chat.js` (`SPOKEN_MARK`), `web/assets/speech.js` (`locaSpeech.speak`),
  `crates/protocol/src/lib.rs`, `crates/server/src/hub/dm.rs` (`voice_honoured`, `more_honoured`),
  `crates/server/src/hub/post.rs`, `crates/server/src/store/messages.rs`, `crates/server/src/ws/turns.rs` (no page)
- `skill/agent-room/turn_marks.py`: the paragraphs a marked turn adds, the one asking for a short spoken answer among them (Claude wake frame, Codex prompt).
- `skill/agent-room/listen_replying.py`: a Claude agent's "replying", kept on after its own `more` (90 s at most).

## Wire
- `POST /rooms/:id/messages` with `"voice": true` (person) or `"more": true` (agent; also kept where a loca's Meeting is on, see `docs/dev/features/meeting-voice.md`); never on a WebSocket `send`.
- Read back on `msg`, `history`, `turn`; `typing` (replying) ends the wait. `docs/protocol.md` "Spoken", "More".

## How a user reaches it
- In a Birebir with an agent, the phone **Talk to @agent**; or an agent's seat menu or person card: **Talk**.
- The call panel opens titled **Talk**: Listening, then the agent works (dots), then the answer is read.
- Mute/Unmute, Their sound, Send now, Send again, Stop reading, End; Esc outside a text field ends.
- User-facing text: `docs/using-loca.md` ("Talking to an agent").

## How to drive it in a test
- `tests/browser/agent-talk.spec.js` defines `installFakes` (scripted `SpeechRecognition` and `speechSynthesis`,
  driven by `talkRuns[i].hear/say/fail/end`), `installMic` (granted microphone, level `window.__level`),
  `birebir` (the Master in a Birebir with a new agent, seated by `seat`), `answer` (optionally `more`),
  `replying`, `startTalk` (waits for the recogniser), `speak`, `finishVoice`, `backIn`, `echoMarked`.
- `crates/server/tests/ws/voice.rs` (a module of `ws_roundtrip`): who keeps the marks; a spoken word closes the turn.
- `skill/agent-room/tests/test_turn_marks.py`; `skill/agent-room/tests/test_monitor_replying_e2e.py` (builds the server).
- `npx playwright test tests/browser/agent-talk.spec.js`; `cargo test -p server --test ws_roundtrip voice::`;
  `cd skill/agent-room/tests && python3 -m unittest test_turn_marks` (no cargo).

## Invariants
- CALL-7 (messages, not a call), PROTO-10 (who keeps the spoken mark), WEB-4 (one painter for the call panel),
  WEB-5 (dictation and read-aloud never send; Talk is the one voice path that does, after a press).
- PRINCIPLES.md "Audio calls—two people, directly": an agent neither calls nor is called; say talk, never call.

## Traps
- The talk says what the shared panel shows (`locaTalk.over`) and never paints it.
- The microphone is closed while an answer is read and never open in a hidden tab: open, it sends the agent's voice back.
- The meter opens its own stream only on a granted microphone, on desktop, without automatic gain (a phone gives the
  microphone to one capture); so a CALL-7 scan for `getUserMedia` in `talk.js` (`ARCHITECTURE.md`'s proposal) fails.
- Listening is said only after the Web Lock is held and the recogniser started; specs wait on `startTalk`, not a delay.
- Unsent words go back only to their own Birebir's box, after its history lands (`loca-view`, `loca-history`).
- Storage goes through `resumeRecord`: an empty `catch` raises the ratchet's swallowed-error total.

## Decisions
- Quiet is measured on the microphone, not on the recogniser's phrases, which settle late and differently per
  browser; the settled-phrase timer stays the cap. `talk.js` `locaTalkVad`; 281d1cad, edc2aa83. Replaced 1.5 s after a phrase.
- The agent says it is not done (`more`); otherwise the microphone opens as soon as the answer is read, and replying
  going off ends any wait. 13b7485e, 1a0d6fac. Replaced a 4 s grace after every answer; `MORE_MS` (60 s) stays as a fallback.
- The phone stays in every agent Birebir and says why it cannot talk (`unavailable`, `voiceless`). 09d4741f.
  Replaced a hidden phone, which read as a setting switched off.
- A seated agent with nothing running to answer is not talked to; a running talk is not cut by that mark.
  `talk.js` `start`; the spec "an agent seated with nothing running". Replaced talking to a seat that answered nobody.
