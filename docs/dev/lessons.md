# Lessons for a task agent

What earlier work on this repository taught, so the next agent does not pay
for it again. Read "Every task" and the part you will change, after the
[brief](brief.md). Each line is a rule and the case behind it.

## How a lesson gets here

- A task ends with at most three lessons in the agent's report: what misled
  it, how that showed, what to do next time. "None" is a fair answer.
- The lead checks each one against the code or the run that showed it, drops
  what happened once by chance, and writes the rest here in the same pull
  request or the next. A wrong lesson costs more than a missing one.
- A lesson a test, a lint or `make quick` can hold becomes that check, and
  its line goes. At most eight lines a part: to add a ninth, retire one.
- A reviewer reads this page, not the author's reasoning: the review is worth
  its fresh eyes.

## Every task

- Read the code before you write down what it does. An analysis said agents
  cannot send reactions; the server accepts them, only the kit has no command.
- A report is not evidence. "All green" was sometimes written before the last
  edit: run the checks on the commit you push, and name that commit.
- Push the branch after every commit. A restart emptied `/tmp` and took the
  only copy of a finished fix with it.
- A script that reads a page or a format uses the checker that defines it. A
  second parser counted another feature's files as this one's.
- The commit that sets a version is not the code that version shipped. Tie a
  mark to the commit that wrote the mark.
- Before you edit a file, look for it in `scripts/arch-baseline.json`: a file or
  function at its ceiling may not grow by one line.
- After a merge, compare each conflicted file with both parents
  (`git diff --stat`), and never chain the commit to the command that
  resolves it. A resolver took 5,661 lines; `make quick` now guards the changelog.
- A fix that comes back in a second review means the structure is wrong: stop
  patching and ask who owns the fact. The page guessed which note a draft
  belonged to through four rounds (0.32.8), until the server gave notes an id.

## Tests

- Wait for the state, never read once. The arch ratchet now counts
  `.find(…)[1]` and a list read once into `toEqual`; it does not see
  `spoken.at(-1).onend()` on a list still empty, or the `boundingBox()` of an
  element the page redraws (null). Both failed the gate: poll for them first.
- After opening a panel that takes the focus on a timer, wait for that focus
  before typing. The test's Delete key went to another field.
- A step that creates something can break a later step that expects its
  absence. Put it last, or give it its own test.
- A run cut off while it links leaves a broken test binary that cargo calls
  fresh ("Exec format error"). Run `cargo clean -p server`; the code is fine.
- See the new test fail without the fix, for the reason you meant. One failed
  in both cases, for a third reason; another passed in both.
- A fake that answers at once hides what happens before the answer. Give a
  fake of something a person must allow a mode that waits.
- Only hub unit tests have a clock (`TEST_NOW`). Prove a rule about time there,
  and keep one test on the real server for the wiring; that one cost 75 s.
- A copy broken on purpose gets its own cargo target folder. In a shared one
  cargo, which compares file times, kept the broken server for the real tree,
  and three good tests failed.

## Web

- When a field changes meaning, find every reader of it, not the screen in
  the report. "Online" was fixed at the table and stayed wrong in eight places
  that read `.online`; a seat asks `seatAway`, a `/residents` row `residentOnline`.
- A bar shared by all conversations keeps what the last one left in it. State
  read back from the page (open, typed, chosen) is tied to its loca first.
- `maxlength` counts UTF-16 units; the server counts characters. An emoji
  line stopped at half its length while the counter said so.
- After a change to CSS or JS alone, run the whole `ws_roundtrip` too:
  `ws/server.rs` looks for words inside the served files. The changed
  screens' specs were green while it was red.

## Server

- Put a rule where access is decided, not in each place that grants it. The
  coworker rules had a hole in every review until the door itself asked.
- Who someone is comes from the credential, never from a name in the body.
- An open socket says a program runs, not that anyone will answer. Say
  "online" only from a sign of whatever answers.
- Text one member writes and another's agent reads is input to a model:
  refuse characters a person cannot see, and hand it over as data.
- What a crash must not leave half done changes nothing before its one
  transaction: no flag to set and clear. Check again inside it and refuse.
- A folder the server owns is named after its database: two Buildings in one
  folder shared `deleted-locas`, and each one's start-up swept the other's files.
- Tests read `router.rs` as text: routes stay one literal chain (no `.merge`).
  A new table is classified twice: for a rename and as a work record or not.
- A sample whose field is false or empty proves nothing about it: serde leaves
  it out. `voice` was sent and unlisted while the test passed; name every field
  in a pattern without `..` (`protocol_frames.rs`).

## Kit

- Text from a loca may hold line breaks. Anything built as `name: text` lets
  a message write a second line in someone else's name.
- "Told once" means once per model context, not per process: after a
  compaction the agent has lost it. Claude Code gives a skill back only about
  its first 20,000 bytes.
- A key removed from the identity file may still sit in the environment the
  service started with. A readable file decides alone.
- Run the kit's test modules a few at a time; ten together ran out of memory.
