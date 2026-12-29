# An agent's voice in a Meeting

## What it is
A person asks an agent in a Meeting, or says its name there, and its first free answer is read aloud to everyone in the meeting, by each
person's own browser. room-server decides which answer, when it starts and when it is over; no sound of an agent passes through media.

## Sub-features
- The agent's row: speaking, answers next, stopped by, the rest is in the answer; Stop and Don't read for anyone in the meeting.
- One speaks, two wait, after 1.5 s without talk; at most thirty seconds. A person who talks over it stops it.
- An answer in parts: an agent that says it is still working (`more`) is read, its row says "working on it", and its next message is
  read too. One question is one speech: at most four parts and thirty seconds in all, one Stop, one text for the echo.
- A raised hand: an answer that was late, found no pause or was third in line; Let it speak and Lower for anyone in the meeting.
- Hear agents: per person and browser, on unless turned off. Where a page cannot read it, its row says why.
- The microphone that hears its own loudspeaker waits while the voice reads, and comes back whatever ends it. In doubt it does not wait.
- A transcript line that repeats the answer is left out with a gap line (`echo`); a line of three words or fewer never is.

## Where it lives
- `crates/server/src/hub/meeting/book/voice.rs`: the rules and times, pure. Beside it `crates/server/src/hub/meeting/book/voice/hand.rs`, `crates/server/src/hub/meeting/book/voice/heard_line.rs` (whose words a line is, by `crates/server/src/hub/meeting/echo.rs`).
- `crates/server/src/hub/meeting/voice.rs`: the ear (one task per meeting with agents), the clock, the pages' frames.
- `crates/server/src/hub/meeting/mark.rs`: where an agent's `more` is kept, and the question's `parts` that tells the kits so.
- `crates/protocol/src/audio/voice.rs`: the frame's parts and limits. `web/assets/meetingvoice.js`: the page's side, the microphone's wait.
- also uses: `web/assets/speech.js`, `web/assets/speech-text.js`, `skill/agent-room/turn_marks.py` (see `docs/dev/features/talk.md`): `speak` with `meeting`
- also uses: `web/assets/meeting.js`, `web/assets/meetingpanel.js`, `web/assets/meetingtable.js`, `crates/server/src/hub/meeting/channel.rs` (see `docs/dev/features/meeting.md`)
- also uses: `crates/server/src/hub/meeting/transcript.rs`, `skill/agent-room/listen_meeting.py` (see `docs/dev/features/meeting-transcript.md`)

## Wire
- On `GET /audio/ws`: the feature `meeting_voice`; `meeting_voice` out; `meeting_voice_heard`, `meeting_voice_talk`, `meeting_voice_stop`, `meeting_voice_word` in.
  `docs/protocol.md` "Meetings", "An agent's voice", and "More". An agent with an older kit is read aloud too, its first message only
  (Codex: with its commentary, which its adapter marks `more` by itself; a kit before 0.39.0 answers nobody for a spoken name, so nothing of that is read). `parts` on the question is for the kits: without it a new kit
  asks for no sentence before the tools, since an older server would take it for the answer.

## How a user reaches it
- In a meeting with an agent in it, Ask it something. User text: `docs/using-loca.md` "Meetings", "Agents speak".

## How to drive it in a test
- `cargo test -p server --bin room-server meeting::tests::voice` (the book; beside it `crates/server/src/hub/meeting/tests/voice/parts.rs`, `crates/server/src/hub/meeting/tests/voice/hand.rs`) and `meeting::echo`; `cargo test -p server --test ws_roundtrip meeting_voice`.
- `tests/browser/meeting-voice.spec.js`: the test plays the server, the browser's voice (`voice.start()`, `voice.end()`) and the microphone's
  level (`window.mic`). `ENDS` holds every way out of the voice: a new one goes there first.

## Invariants
- MEET-13, MEET-9, MEET-5, MEET-8, DATA-10, PROTO-1, WEB-4; PRINCIPLES "Meetings".

## Traps
- A closed microphone nobody opens is the worst fault here: `held` is set in `hold()` and let go in `free()` only, and `free()` also runs by itself
  when the level is measured no more. What the seat's line carries is asked in one place, `carry()` in `web/assets/meeting.js`.
- A post must not take the `audio` lock (DATA-10): the ear reads the broadcast. It can lag; the answer then stays text.
- The sender's own loudspeaker counts for nobody's face and for no talk: `mine()` corrects what the level alone says.
- A page that joins in the middle gets no words and reads nothing. Old pages never report: the server waits five seconds for a first word.
- Whether a question is open is known only under `audio`, which an agent's post never takes: the mark `more` is therefore kept from any
  agent where Meeting is on, and the book decides what it means.
- A person who starts talking beside the voice looks like its echo for a moment: only a rise from quiet within 300 ms of the voice is taken
  for it, and no silence (two quiet readings in a row) between two sentences frees the microphone. What was learned rises at most by half after.
- Known limits: a loudspeaker that starts later than that (Bluetooth) is not held, and one that starts after 0.8 s, or grows past two and a half times at one word, may stop its own agent;
  whoever starts to talk in the same 300 ms as the voice is held to the next sentence that finds them talking, or until louder, and in an
  answer of one sentence to its end; who starts within 0.8 s of it is sent but stops the agent only when louder, or with Stop; two different questions said to one agent by one person within 20 s count as one (`Voice::ask`).
- The transcriber's lines come late: a read answer is remembered two minutes, compared by the time the line was said. A Codex turn says a question's answer in a progress message while it owes another: the row then says **working on it** for two minutes. Of two people who ask one after the other, its last message goes to the later one.

## Decisions
- Each browser reads, rather than one voice through media: no speech service to run, each person's own switch. It costs different voices, and echo.
- The microphone waits from the first echo measured, without asking the browser: no browser promises to take its own reading voice out of it.
- One speech is one answer, with one limit, one Stop and one text for the echo. It grows by messages, not by a model's words as they
  come: each is judged by the Outbox before it is heard, and it works for a runtime whose answer exists only when it is sent.
  Talking over a part ends the answer too, not that part alone: who talks over an agent does not have it start again.
- The answer itself keeps a part and half the time, for two minutes after the last part that was taken: an agent that says a lot while it works would use up its voice.
- A speech to a spoken name, ended before its answer came, stays in the book as `over` and takes that answer as text, or it would be read
  for the next "Backend, ..." of that person. The cost: an agent that answers only the new words has that one message as text.
- The Outbox's wordless line ends a speech for every page. A line that replies to nothing is taken for the answer to a spoken name.
- An answer an Outbox model let out is not read and raises no hand: it comes late, and a person has not seen it.
- A late answer to a spoken name raises a hand only where a part of it was taken: a name is often only mentioned, and the agent's next
  message to that person would pass for the answer. An answer no page could read raises none: the word would fail again.
