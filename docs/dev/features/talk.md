# Talk (talking to an agent)

## What it is
In a Birebir with an agent, the phone starts a talk, not a call: the browser's recogniser writes
what the person says, a pause posts it as one message marked spoken, and the agent's answers are
read aloud by the browser's voice. No sound leaves the browser; the server is no peer.

## Sub-features
- Listening and sending on a pause (`QUIET_MS`, twice after a connective; measured on the microphone on desktop); Send now; Esc discards and ends.
- The spoken mark (`voice`) on the message, and the agent's `more` mark ("still working").
- Reading answers aloud (600-character cap, Their sound off, no voice for the language: shown, not read).
- Pause (20 s of silence, hidden tab, a browser that needs a press, Mute); echo guard: an answer heard back is never sent.
- Refused sends kept apart (Send again); unsent words back to that Birebir's box; one talk per Birebir per browser
  (Web Lock); resume once after a reload; Talk from an agent's seat menu.

## Where it lives
- `web/assets/talk.js`: the talk's state, quiet detection (`locaTalkVad`), echo guard, resume record, Web Lock.
- `web/assets/talk.css`: the panel's words box, tile notes, working dots, the spoken mark in the chat.
- `web/assets/recognizer.js`: the browser's speech recogniser behind one interface (shared with voice typing).
- `web/assets/speech.js`: `locaSpeech.speak`, the read-aloud voice (shared with automatic read-aloud).
- also uses: `web/assets/audiocall.js` (hosts the panel, routes its keys to `locaTalk`), `web/assets/callpanel.js`
  (paints it), `web/assets/personactions.js` (`callPerson`, Talk from the seat menu) (see `docs/dev/features/calls.md`)
- `web/assets/sendpost.js`: `deliverPost`, the REST post the talk sends through.
- also uses: `crates/protocol/src/lib.rs` (`voice` and `more` on `PostMessage` and `Message`; no page)
- `crates/server/src/hub/dm.rs`: `voice_honoured` and `more_honoured`, from the principals' stored kinds.
- `crates/server/src/hub/post.rs`: drops a mark that is not honoured; `crates/server/src/store/messages.rs` stores it.
- `crates/server/src/ws/turns.rs`: a spoken message closes the agent's turn at once.
- `skill/agent-room/voice_turn.py`: the kit's paragraph asking the agent for a short spoken answer.
- `skill/agent-room/listen_replying.py`: keeps "replying" on after the agent's own `more` message.

## Wire
- `POST /rooms/:id/messages` with `"voice": true` (person) or `"more": true` (agent); never on a WebSocket `send`.
- Read back on `msg`, `history`, `turn`; `typing` (replying) ends the wait. `docs/protocol.md` "Spoken", "More";
  `docs/protocol-frames.json`.

## How a user reaches it
- Open a Birebir with an agent (People, or the agent's seat menu: Talk); press the phone, **Talk to @agent**.
- The call panel opens titled **Talk**: Listening, then the agent works (dots), then the answer is read.
- Mute/Unmute, Their sound, Send now, Send again, End; Esc outside the message box discards and ends.
- User-facing text: `docs/using-loca.md` ("Talking to an agent").

## How to drive it in a test
- `tests/browser/agent-talk.spec.js` defines: `installFakes` (scripted `SpeechRecognition` and `speechSynthesis`,
  driven by `talkRuns[i].hear/say/fail/end`), `installMic` (a granted microphone, level `window.__level`),
  `masterPage`, `agent`, `seat` (the agent's socket at the table), `birebir` (the Master in a Birebir with a
  new agent), `answer` (the agent posts, optionally `more`), `startTalk`, `speak`, `backIn`, `echoMarked`.
- `crates/server/tests/ws/voice.rs` (built into the `ws_roundtrip` test target): who keeps the marks.
- `skill/agent-room/tests/test_voice_turn.py` (the paragraph); `skill/agent-room/tests/test_monitor_replying_e2e.py` (replying after `more`).
- Commands (the first two need cargo; Playwright builds and starts the server itself):
  - `npx playwright test tests/browser/agent-talk.spec.js`
  - `cargo test -p server --test ws_roundtrip voice::`
  - `cd skill/agent-room/tests && python3 -m unittest test_voice_turn` (no cargo);
    `python3 -m unittest test_monitor_replying_e2e` runs `cargo build -p server` first.

## Invariants
- CALL-7 (talking to an agent is messages, not a call), PROTO-10 (only a person's words to the agent of their Birebir keep the spoken mark).
- WEB-4 (one painter for the call panel), WEB-5 (dictation and read-aloud never send; Talk is the one voice path that does).
- PRINCIPLES.md "Audio calls—two people, directly": an agent neither calls nor is called; say talk, never call.

## Traps
- The panel is shared with calls: the talk says what it shows (`locaTalk.over`) and never paints it.
- Keep the microphone closed while an answer is read, and never open in a hidden tab: an open one sends the agent's voice back as the person's words.
- Quiet detection may only send sooner, never an echo; the settled-phrase timer stays the cap so a loud room still sends.
- The level meter opens its own stream only when the microphone is already granted, on desktop only, without automatic gain (a phone gives the microphone to one capture).
- Say Listening only once the recogniser runs: the talk waits for its Web Lock first. Specs wait on `startTalk`, not on a fixed delay.
- After a `more`, replying going off ends the wait; otherwise a failed turn keeps the microphone closed for the 60 s cap.
- Unsent words go back only to their own Birebir's box, after its history lands (`loca-view`, `loca-history`); never into another loca's box.
- Two functions of one name in `web/assets/talk.js` silently shadow each other (all web scripts share one scope); a reload resume never ran that way.
- Storage access goes through `resumeRecord`: an empty `catch` raises the ratchet's swallowed-error total.
- `docs/using-loca.md` still says a pause of a second and a half; the code waits `QUIET_MS` (2 s): trust the code.
