// An agent's answer read aloud in the Meeting, in the page: the voice, Stop, who hears it, why it is not read here, and the microphone that waits for it and always comes back.
//
// The audio channel is the test's (support/meeting.js fakeChannel): it sends meeting_voice as the server does
// (docs/protocol.md "Meetings"; crates/server/tests/ws/meeting_voice.rs holds the server to it). The browser's voice
// is a fake the test starts and ends, and the microphone's level is a series the test plays (hears), up and down as
// speech is: what a real loudspeaker does to a real microphone is not shown here.
const { test, expect } = require("./support/suite")(__filename);
const { stage, openAs, fakeChannel, fakeMedia, offerSdp, roster, joinAndConnect } = require("./support/meeting");

const KEREM = ["kerem", "p-kerem", 2];
const BOT = { principal_id: "p-backend", name: "backend", added_by: "kerem" }, INFRA = { principal_id: "p-infra", name: "infra", added_by: "kerem" };
const VOICES = [{ voiceURI: "v-en", name: "English", lang: "en-US", localService: true }, { voiceURI: "v-tr", name: "Turkish", lang: "tr-TR", localService: true }];
const WORDS = "The build is green and kerem can merge it today.";
const TWO = "The build is green. Kerem can merge it today.";
// What a microphone reads, ten a second: `lead` once, then `loop` for as long as it goes on. Speech has a quiet
// reading in every few, never two in a row; the gap between two sentences has.
const QUIET = 0.002, SYLLABLES = [0.35, 0.8, 0, 1, 0.6, 0.9, 0, 0.5, 0.75, 0, 0.95, 0.45];
const speech = (peak, lead = []) => ({ lead, loop: SYLLABLES.map(level => level * peak) });
const ECHO = speech(0.06, [QUIET]), LOUD = speech(0.35);
let pageErrors = [];
test.beforeEach(({ page }) => { pageErrors = []; page.on("pageerror", error => pageErrors.push(error.message)); });
test.afterEach(() => expect(pageErrors).toEqual([]));

// voice.calls: every utterance; voice.start() and voice.end() are the browser's onstart and onend for the last one.
async function fakeVoice(page, voices) {
  await page.addInitScript(voices => {
    const calls = [], last = () => calls.at(-1)?.utterance;
    window.voice = { calls, cancels: 0, start: () => last().onstart?.(), end: () => last().onend?.(), fail: error => last().onerror?.({ error }) };
    window.mic = { from: 0, lead: [], loop: [0.002] };
    window.hears = sound => { window.mic = sound === null ? null : { from: performance.now(), ...sound }; };
    window.reads = 0;
    window.micLevel = () => {
      window.reads += 1;
      if (!window.mic) return null;
      const { from, lead, loop } = window.mic, at = Math.floor((performance.now() - from) / 100);
      return at < lead.length ? lead[at] : loop[(at - lead.length) % loop.length];
    };
    const synth = { getVoices: () => voices, addEventListener() {}, resume() {}, cancel() { window.voice.cancels += 1; },
      speak(utterance) { calls.push({ utterance, text: utterance.text, lang: utterance.lang }); } };
    Object.defineProperty(window, "speechSynthesis", { configurable: true, value: voices ? synth : undefined });
    Object.defineProperty(window, "SpeechSynthesisUtterance", { configurable: true, value: voices ? class { constructor(text) { this.text = text; } } : undefined });
  }, voices);
}
async function seated(page, request, { features = ["meeting", "meeting_voice"], voices = VOICES } = {}) {
  const s = await stage(request, { members: ["ada"] }), me = s.people.ada;
  await fakeMedia(page);
  await fakeVoice(page, voices);
  const signal = await fakeChannel(page, me, { features });
  await openAs(page, me, s.room);
  const people = [[me.name, me.id, 1], KEREM];
  let rev = 1;
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now() - 60_000, full: false }] });
  await page.evaluate(() => { callWave.probe = () => ({ read: () => window.micLevel(), release() {} }); });
  await joinAndConnect(page, signal, s.room, { people, rev });
  const list = () => signal.send({ ...roster(s.room, ++rev, people), agents: [BOT, INFRA] });
  const says = state => signal.send({ t: "meeting_voice", room: s.room, ...state });
  list();
  await expect(row(page)).toHaveCount(1);
  // The page knows how quiet it is here: a voice that began sooner would be held for nobody.
  await expect.poll(() => page.evaluate(() => reads)).toBeGreaterThan(6);
  return { ...s, me, signal, list, says, heard: () => signal.sent("meeting_voice_heard").map(f => [f.message, f.on]), talk: () => signal.sent("meeting_voice_talk").map(f => f.on) };
}
const answer = (message = 11, text = WORDS, agent = BOT) => ({ agent: agent.principal_id, name: agent.name, message, ...(text ? { text } : {}) });
// A part marked `more` was over, and its agent works on the next.
const between = (message = 11, why = "read") => ({ ...over(why, {}, message), working: [answer(message, "")] });
const over = (why, extra = {}, message = 11) => ({ ended: { ...answer(message, ""), why, ...extra } });
const row = (page, agent = BOT) => page.locator(`#meetingPanel .meeting-agent[data-agent="${agent.principal_id}"]`);
const voiceLine = (page, agent) => row(page, agent).locator(".meeting-agentvoice");
const presence = (page, agent) => row(page, agent).locator(".meeting-agentstate");
const held = page => row(page).locator(".meeting-agenthold");
const stop = page => row(page).getByRole("button", { name: "Stop @backend speaking" });
const hear = page => page.getByRole("switch", { name: "Hear agents" });
const calls = page => page.evaluate(() => voice.calls.map(c => c.text));
const cancels = page => page.evaluate(() => voice.cancels);
const sends = page => page.evaluate(() => !!meetingMock.pcs.at(-1).transceivers[0].sender.track);
const mic = (page, sound) => page.evaluate(sound => hears(sound), typeof sound === "number" ? { lead: [], loop: [sound] } : sound);
// The voice begins with this sound in the microphone.
const startWith = (page, sound) => page.evaluate(sound => { hears(sound); voice.start(); }, sound);
const quietAWhile = async page => { await mic(page, QUIET); await expect.poll(() => page.evaluate(() => performance.now() - window.mic.from)).toBeGreaterThan(700); };
// Whether the microphone was sent, asked all along for a while.
const sentAllAlong = (page, ms) => page.evaluate(ms => new Promise(done => {
  const seen = new Set(), asking = setInterval(() => seen.add(!!meetingMock.pcs.at(-1).transceivers[0].sender.track), 20);
  setTimeout(() => { clearInterval(asking); done([...seen]); }, ms);
}), ms);
const lit = (page, s) => page.evaluate(id => locaMeeting.describe().panel.people.find(p => p.id === id)?.speaking, s.me.id);
const start = page => page.evaluate(() => voice.start());

async function speaks(page, s, message = 11, { text = WORDS, sound = null } = {}) {
  const before = (await calls(page)).length;
  s.says({ speaking: answer(message, text) });
  await expect.poll(() => calls(page)).toHaveLength(before + 1);
  if (sound) await startWith(page, sound); else await start(page);
}
// The answer is read here and the loudspeaker is in the microphone: the microphone waits.
async function waits(page, s, { text = WORDS, sound = ECHO } = {}) {
  s.says({ speaking: answer(11, text) });
  await expect.poll(() => calls(page)).toHaveLength(1);
  await startWith(page, sound);
  await expect.poll(() => sends(page)).toBe(false);
  await expect(held(page)).toHaveText("Your microphone waits while @backend speaks.");
}

test("the answer is read by this browser's voice a sentence at a time, and its row shows it until it is over", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says({ waiting: [answer(11, "")] });
  await expect(voiceLine(page)).toContainText("answers next");
  // Its presence ("away" for this agent, which no program runs) is not said beside its voice.
  await expect(presence(page)).toHaveText("");
  await expect(presence(page, INFRA)).toHaveText("away");
  await expect(row(page).getByRole("button", { name: "Don't read @backend's answer aloud" })).toHaveText("Don't read");
  expect(await calls(page)).toEqual([]);
  s.says({ speaking: answer(11, "Done, see [the notes](https://example.invalid/n).\n\n```\ncargo test\n```\n\nThe run https://example.invalid/run is green 🎉") });
  await expect(voiceLine(page)).toContainText("speaking");
  await expect(presence(page)).toHaveText("");
  await expect(row(page)).toHaveAttribute("aria-label", "@backend, speaking");
  // The first sentence is with the voice at once; the server hears of it when the voice begins.
  await expect.poll(() => calls(page)).toEqual(["Done, see the notes."]);
  expect(s.heard()).toEqual([]);
  await start(page);
  await expect.poll(s.heard).toEqual([[11, true]]);
  await expect(stop(page)).toBeVisible();
  await page.evaluate(() => { voice.end(); voice.start(); });
  expect(await calls(page)).toEqual(["Done, see the notes.", "The run is green"]);
  await page.evaluate(() => voice.end());
  await expect.poll(s.heard).toEqual([[11, true], [11, false]]);
  // Others still hear it.
  await expect(voiceLine(page)).toContainText("speaking");
  s.says(over("read"));
  await expect(voiceLine(page)).toBeHidden();
  await expect(presence(page)).toHaveText("away");
  await expect(page.locator("#feed [data-speech-note]:not(.hidden)")).toHaveCount(0);
});

test("a long answer is read to a sentence's end within 400 characters, and the row says the rest is in the answer", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says({ speaking: answer(11, "The build is green and the tests are done on this machine today. ".repeat(12)) });
  for (let at = 1; at <= 6; at += 1) {
    await expect.poll(() => calls(page)).toHaveLength(at);
    await page.evaluate(() => { voice.start(); voice.end(); });
  }
  await expect.poll(s.heard).toEqual([[11, true], [11, false]]);
  const read = (await calls(page)).join(" ");
  expect(read.length).toBeLessThanOrEqual(400);
  expect(read).toMatch(/today\.$/);
  s.says(over("read"));
  await expect(voiceLine(page)).toHaveText("the rest is in the answer");
});

test("it goes on while its person looks at another loca, and stops when they leave the meeting", async ({ page, request }) => {
  const s = await seated(page, request);
  await speaks(page, s);
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#meetingPanel.minimized")).toBeVisible();
  await expect(page.locator(".meeting-pillsays")).toHaveText("@backend is speaking");
  expect(await cancels(page)).toBe(0);
  await page.locator('#meetingPanel [data-meeting="leave"]').click();
  await expect(page.locator("#meetingPanel")).toHaveCount(0);
  expect(await cancels(page)).toBe(1);
});

test("Stop silences it at once here, and everywhere when the server says so", async ({ page, request }) => {
  const s = await seated(page, request);
  await speaks(page, s);
  await stop(page).click();
  expect(await cancels(page)).toBe(1);
  await expect.poll(() => s.signal.sent("meeting_voice_stop")).toEqual([{ t: "meeting_voice_stop", room: s.room, message: 11 }]);
  s.says(over("stopped", { by: s.me.name }));
  await expect(voiceLine(page)).toHaveText("stopped by you");

  await speaks(page, s, 21);
  s.says(over("stopped", { by: "kerem" }, 21));
  await expect(voiceLine(page)).toHaveText("stopped by @kerem");
  await expect(page.locator("#meetingAnnounce")).toHaveText("@kerem stopped @backend.");
  expect(await cancels(page)).toBe(2);
  // A waiting answer: Don't read.
  s.says({ waiting: [answer(31, "", INFRA)] });
  await row(page, INFRA).getByRole("button", { name: "Don't read @infra's answer aloud" }).click();
  await expect.poll(() => s.signal.last("meeting_voice_stop").message).toBe(31);
});

test("between two parts of an answer the row says the agent works on it, and the next part is read", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says({ speaking: { ...answer(11, "Checking the last run."), limit_ms: 15_000 } });
  await expect.poll(() => calls(page)).toEqual(["Checking the last run."]);
  await expect(voiceLine(page)).toContainText("speaking");
  await page.evaluate(() => { voice.start(); voice.end(); });
  s.says(between());
  await expect(voiceLine(page)).toContainText("working on it");
  await expect(row(page)).toHaveAttribute("aria-label", "@backend, working on it");
  // One line says it: not "replying…" beside it, though the agent's kit goes on saying so.
  await page.evaluate(names => document.dispatchEvent(new CustomEvent("loca-typers", { detail: names })), [BOT.name, INFRA.name]);
  await expect(presence(page, INFRA)).toHaveText("replying…");
  await expect(presence(page)).toHaveText("");
  // Nothing was missed: nobody is told that the answer is in writing.
  await expect(page.locator("#meetingAnnounce")).not.toContainText("answered in writing");
  s.says({ waiting: [answer(12, "")] });
  await expect(voiceLine(page)).toContainText("answers next");
  s.says({ speaking: answer(12, "Two failed, both in Calls.") });
  await expect.poll(() => calls(page)).toEqual(["Checking the last run.", "Two failed, both in Calls."]);
  await page.evaluate(() => { voice.start(); voice.end(); });
  await expect.poll(s.heard).toEqual([[11, true], [11, false], [12, true], [12, false]]);
  s.says(over("read", {}, 12));
  await expect(voiceLine(page)).toBeHidden();
  // Two minutes with no next part: the server says so with a state of nothing.
  s.says(between(21));
  await expect(voiceLine(page)).toContainText("working on it");
  s.says({});
  await expect(voiceLine(page)).toBeHidden();
});

test("Don't read between two parts stops what would follow, for everyone", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says(between());
  await row(page).getByRole("button", { name: "Don't read @backend's answer aloud" }).click();
  await expect.poll(() => s.signal.sent("meeting_voice_stop")).toEqual([{ t: "meeting_voice_stop", room: s.room, message: 11 }]);
  s.says(over("stopped", { by: s.me.name }));
  await expect(voiceLine(page)).toHaveText("stopped by you");
  // One that went unread with nothing after it is still announced.
  s.says(over("unread", {}, 21));
  await expect(page.locator("#meetingAnnounce")).toHaveText("@backend answered in writing.");
});

const TOPIC = "Tests are green: 214 passed, 3 skipped.";
const raised = (message = 11, topic = TOPIC, agent = BOT) => ({ ...answer(message, "", agent), topic });
const word = page => row(page).getByRole("button", { name: "Let @backend speak" });
// Everything the agent's line says from now on, in order: what stands there for two seconds only is not missed.
const linesFrom = page => page.evaluate(id => {
  const line = document.querySelector(`#meetingPanel .meeting-agent[data-agent="${id}"] .meeting-agentvoice`);
  window.lines = [];
  new MutationObserver(() => { if (line.textContent !== lines.at(-1)) lines.push(line.textContent); }).observe(line, { childList: true, characterData: true, subtree: true });
}, BOT.principal_id);
const lines = page => page.evaluate(() => window.lines);

test("an answer that came too late raises its agent's hand, and anyone gives it the word", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says({ hands: [raised()] });
  await expect(voiceLine(page).locator(":scope > span").first()).toHaveText(`Hand raised · ${TOPIC}`);
  await expect(row(page).locator(".meeting-handmark")).toBeVisible();
  // It may be up for an hour: whether the agent is there is still said.
  await expect(presence(page)).toHaveText("away");
  await expect(row(page)).toHaveAttribute("aria-label", `@backend, away, hand raised, ${TOPIC}`);
  await expect(page.locator("#meetingAnnounce")).toHaveText("@backend raised its hand.");
  await expect(row(page, INFRA).locator(".meeting-handmark")).toHaveCount(0);
  // The key that takes its place would undo it: a second Enter must not press that.
  await word(page).focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => s.signal.sent("meeting_voice_word")).toEqual([{ t: "meeting_voice_word", room: s.room, message: 11 }]);
  s.says({ waiting: [answer(11, "")] });
  await expect(voiceLine(page)).toContainText("answers next");
  await expect(row(page).locator(".meeting-handmark")).toHaveCount(0);
  await expect(row(page)).toBeFocused();
  await page.keyboard.press("Enter");
  expect(s.signal.sent("meeting_voice_stop")).toEqual([]);
  // Read as any answer is.
  await speaks(page, s);
  await expect(stop(page)).toBeVisible();
  expect(await calls(page)).toEqual([WORDS]);
});

test("a hand is lowered for everyone, and the agent's next one takes its place", async ({ page, request }) => {
  const s = await seated(page, request);
  // Third in line: the frame that ends the waiting raises the hand. Nobody is told that it is in writing only.
  s.says({ ...over("unread"), hands: [raised(), raised(31, "<b>Disk</b> at 91%", INFRA), raised(21, "The notes are up.")] });
  await expect(voiceLine(page)).toContainText("1 more after it");
  await expect(voiceLine(page, INFRA)).toContainText("Hand raised · <b>Disk</b> at 91%");
  await expect(page.locator("#meetingAnnounce")).not.toContainText("answered in writing");
  await row(page).getByRole("button", { name: "Lower the hand of @backend" }).click();
  await expect.poll(() => s.signal.sent("meeting_voice_stop")).toEqual([{ t: "meeting_voice_stop", room: s.room, message: 11 }]);
  // Its row says so first: the next hand's keys in that place would take the second click of a double one.
  await linesFrom(page);
  s.says({ ...over("lowered", { by: "kerem" }), hands: [raised(31, "Disk", INFRA), raised(21, "The notes are up.")] });
  await expect(page.locator("#meetingAnnounce")).toHaveText("@kerem lowered the hand of @backend.");
  await expect.poll(() => lines(page)).toEqual(["hand lowered by @kerem", "Hand raised · The notes are up.Let it speakLower"]);
  await word(page).click();
  await expect.poll(() => s.signal.last("meeting_voice_word").message).toBe(21);
  s.says({ speaking: answer(21, "") });
  await expect(voiceLine(page)).toContainText("speaking");
  s.says(over("read", {}, 21));
  await expect(voiceLine(page)).toBeHidden();
});

test("whoever does not hear the agents sees no hand, and who comes in sees one without being told of it", async ({ page, request }) => {
  const s = await seated(page, request);
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  s.says({ hands: [raised()] });
  s.list();
  await expect(voiceLine(page)).toContainText("Hand raised");
  await expect(page.locator("#meetingAnnounce")).not.toContainText("raised its hand");
  await hear(page).click();
  await expect(voiceLine(page)).toBeHidden();
  await expect(row(page).locator(".meeting-handmark")).toHaveCount(0);
  // Told that it is in writing when it was not read, and nothing of the hand: not of its going either.
  s.says({ ...over("unread", {}, 21), hands: [raised(31, "Disk", INFRA), raised(21)] });
  await expect(page.locator("#meetingAnnounce")).toHaveText("@backend answered in writing.");
  s.says({ ended: { ...answer(31, "", INFRA), why: "lowered", by: "kerem" }, hands: [raised(21)] });
  s.says({ speaking: answer(41, "", INFRA) });
  await expect(voiceLine(page, INFRA)).toContainText("speaking");
  await expect(voiceLine(page)).toBeHidden();
  await expect(page.locator("#meetingAnnounce")).toHaveText("@backend answered in writing.");
});

test("Stop is one key through the parts of an answer, and a hand waits behind the answer its agent works on", async ({ page, request }) => {
  const s = await seated(page, request), hands = [raised(9)];
  s.says({ speaking: answer(11, "Checking the last run."), hands });
  await stop(page).focus();
  s.says({ ...between(), hands });
  const unread = row(page).getByRole("button", { name: "Don't read @backend's answer aloud" });
  await expect(voiceLine(page)).toContainText("working on it");
  await expect(unread).toBeFocused();
  s.says({ speaking: answer(12, "Two failed, both in Calls."), hands });
  await expect(stop(page)).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => s.signal.sent("meeting_voice_stop")).toEqual([{ t: "meeting_voice_stop", room: s.room, message: 12 }]);
  await linesFrom(page);
  s.says({ ...over("stopped", { by: s.me.name }, 12), hands });
  await expect.poll(() => lines(page)).toEqual(["stopped by you", `Hand raised · ${TOPIC}Let it speakLower`]);
});

test("a part is read only as far as the time left for it reaches", async ({ page, request }) => {
  const s = await seated(page, request);
  // Three seconds of thirty: forty characters of four hundred, to the end of a sentence.
  s.says({ speaking: { ...answer(11, "Checking the last run of it. Then the one before it, and the logs of both."), limit_ms: 3000 } });
  await expect.poll(() => calls(page)).toEqual(["Checking the last run of it."]);
  await page.evaluate(() => { voice.start(); voice.end(); });
  await expect.poll(s.heard).toEqual([[11, true], [11, false]]);
  s.says(over("read"));
  await expect(voiceLine(page)).toHaveText("the rest is in the answer");
});

test("whoever does not hear the agents is not told that one works on its next part", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says(between());
  await expect(voiceLine(page)).toContainText("working on it");
  await hear(page).click();
  await expect(voiceLine(page)).toBeHidden();
  await expect(presence(page)).toHaveText("away");
  // Told that the agent answered in writing once: for the answer, not for the parts before it.
  s.says({ speaking: answer(12) });
  await expect(voiceLine(page)).toContainText("not read here");
  s.says(between(12));
  await expect(voiceLine(page)).toBeHidden();
  await expect(page.locator("#meetingAnnounce")).not.toContainText("answered in writing");
  s.says({ speaking: answer(13) });
  s.says(over("read", {}, 13));
  await expect(page.locator("#meetingAnnounce")).toHaveText("@backend answered in writing.");
});

test("a page that comes back to silence between two parts shows no agent at work", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says(between());
  await expect(voiceLine(page)).toContainText("working on it");
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  s.list();
  await expect(voiceLine(page)).toBeHidden();
});

test("Hear agents is on until its person turns it off, and only for them", async ({ page, request }) => {
  const s = await seated(page, request);
  await expect(hear(page)).toBeChecked();
  const note = page.locator(".meeting-voicenote");
  await expect(note).toHaveText("Read with your browser's voice. Some voices use an online service and may send the answer's text to it.");
  await speaks(page, s);
  await expect(note).toBeHidden();
  await hear(page).click();
  await expect(hear(page)).not.toBeChecked();
  expect(await cancels(page)).toBe(1);
  await expect.poll(s.heard).toEqual([[11, true], [11, false]]);
  await expect(voiceLine(page)).toContainText("speaking · not read here: agents' voices are off for you");
  s.says({ speaking: answer(21) });
  await expect.poll(s.heard).toEqual([[11, true], [11, false], [21, false]]);
  expect(await calls(page)).toHaveLength(1);
  s.says(over("read", {}, 21));
  await expect(page.locator("#meetingAnnounce")).toHaveText("@backend answered in writing.");
  expect(await page.evaluate(id => JSON.parse(localStorage.getItem("loca-meeting-voices-off")).includes(id), s.me.id)).toBe(true);
});

test("where it cannot be read the row says why, and the server is told at once", async ({ page, request }) => {
  const s = await seated(page, request, { voices: [VOICES[0]] });
  const refused = async (message, text, why, act = async () => {}) => {
    s.says({ speaking: answer(message, text) });
    await act();
    await expect(voiceLine(page)).toContainText(`not read here: ${why}`);
    await expect.poll(() => s.heard().at(-1)).toEqual([message, false]);
  };
  const failing = (count, error) => async () => {
    await expect.poll(() => calls(page)).toHaveLength(count);
    await page.evaluate(error => voice.fail(error), error);
  };
  await refused(11, "Derleme bu sabahtan beri yeşil, birleştirebilirsin.", "no Turkish voice in this browser");
  await refused(12, "```\ncargo test\n```", "there is nothing in it to read");
  await refused(13, WORDS, "press anywhere to hear the next answer", failing(1, "not-allowed"));
  await refused(14, WORDS, "press anywhere to hear the next answer");
  await page.locator("#meetingPanel .meeting-elapsed").click();
  await refused(15, WORDS, "this browser could not read it", failing(2, "network"));
  await page.locator('#meetingPanel [data-meeting="hear"]').click();
  await refused(16, WORDS, "their sound is off for you");
  await page.locator('#meetingPanel [data-meeting="hear"]').click();
  await refused(17, WORDS, "reading was stopped", async () => {
    await expect.poll(() => calls(page)).toHaveLength(3);
    await page.evaluate(() => cancelSpeechOutput());
  });
  await page.evaluate(() => $("voiceBtn").classList.add("listening"));
  await refused(18, WORDS, "your browser is listening to you");
});

test("a browser that does not read aloud says so and still shows who speaks", async ({ page, request }) => {
  const s = await seated(page, request, { voices: null });
  s.says({ speaking: answer() });
  await expect(voiceLine(page)).toContainText("not read here: this browser does not read aloud");
  await expect.poll(s.heard).toEqual([[11, false]]);
  await expect(stop(page)).toBeVisible();
});

test("a page that comes in the middle reads nothing, and one that comes back to silence shows none", async ({ page, request }) => {
  const s = await seated(page, request);
  s.says({ speaking: answer(11, "") });
  await expect(voiceLine(page)).toContainText("speaking");
  // Another loca's voice is not this meeting's.
  s.signal.send({ t: "meeting_voice", room: "elsewhere", speaking: answer(99, WORDS, INFRA) });
  s.says({ speaking: answer(11, ""), waiting: [answer(21, "", INFRA)] });
  await expect(voiceLine(page, INFRA)).toContainText("answers next");
  expect(await calls(page)).toEqual([]);
  // Seated again, and the server said nothing of a voice before its roster.
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  s.list();
  await expect(voiceLine(page)).toBeHidden();
});

test("a server that has no voice for agents shows no control for it", async ({ page, request }) => {
  await seated(page, request, { features: ["meeting"] });
  await expect(page.locator(".meeting-hear")).toBeHidden();
  await expect(page.locator(".meeting-voicenote")).toBeHidden();
  await expect(voiceLine(page)).toBeHidden();
});

test("a microphone that hears the loudspeaker waits, its person is not shown muted, and talking over the voice stops it", async ({ page, request }) => {
  const s = await seated(page, request);
  expect(await sends(page)).toBe(true);
  await waits(page, s);
  await expect(page.locator('#meetingPanel [data-meeting="mute"]')).toHaveAttribute("aria-label", "Mute microphone");
  expect(s.signal.sent("meeting_mute")).toEqual([]);
  // The loudspeaker lights nobody's face and stops nobody.
  await expect(page.locator(`#meetingPanel [data-person="${s.me.id}"]`)).toHaveCount(1);
  expect(await lit(page, s)).toBe(false);
  expect(s.talk()).toEqual([]);
  await mic(page, LOUD);
  await expect.poll(() => sends(page)).toBe(true);
  await expect.poll(s.talk).toEqual([true]);
  expect(await cancels(page)).toBe(1);
  s.says(over("talk"));
  await expect(voiceLine(page)).toHaveText("stopped: someone was talking");
  await mic(page, QUIET);
  await expect.poll(s.talk).toEqual([true, false]);
});

// Whatever ends the voice, the microphone comes back.
const anew = s => {
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  s.list();
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp() });
};
const ENDS = {
  "the voice finished": page => page.evaluate(() => voice.end()),
  "the server ended it": async (page, s) => s.says(over("limit")),
  "the agent left": async (page, s) => s.says(over("left")),
  "another answer took its place": async (page, s) => s.says({ speaking: answer(21, "", INFRA) }),
  "the voice failed": page => page.evaluate(() => voice.fail("network")),
  "the browser refused it": page => page.evaluate(() => voice.fail("not-allowed")),
  "Stop was pressed": page => stop(page).click(),
  "Hear agents was turned off": page => hear(page).click(),
  "Their sound was turned off": page => page.locator('#meetingPanel [data-meeting="hear"]').click(),
  "voice typing began": page => page.evaluate(() => { $("voiceBtn").classList.add("listening"); }),
  "the page cancelled its reading": page => page.evaluate(() => cancelSpeechOutput()),
  "the audio channel was lost": (page, s) => s.signal.connections.at(-1).close(),
  "the browser stopped its audio and reads no level": page => mic(page, null),
  "the level is measured no more": page => page.evaluate(() => meetingMock.pcs.at(-1).state("failed")),
  "the page is back in the same seat": async (page, s) => {
    const joins = s.signal.sent("meeting_join").length;
    s.signal.connections.at(-1).close();
    await expect.poll(() => s.signal.sent("meeting_join").length).toBeGreaterThan(joins);
    s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
    s.list();
  },
  "the seat is given anew and nobody speaks": async (page, s) => anew(s),
};
for (const [what, act] of Object.entries(ENDS)) {
  test(`the microphone is sent again: ${what}`, async ({ page, request }) => {
    const s = await seated(page, request);
    await waits(page, s);
    await act(page, s);
    await expect.poll(() => sends(page)).toBe(true);
    await expect(held(page)).toBeHidden();
  });
}
test("a new connection or another microphone while it waits carries it once the voice is over", async ({ page, request }) => {
  const s = await seated(page, request);
  await waits(page, s);
  await page.evaluate(() => locaMeeting.press("device", "usb"));
  await expect.poll(() => page.evaluate(() => meetingMock.requests.length)).toBe(2);
  await expect.poll(() => sends(page)).toBe(false);
  await page.evaluate(() => voice.end());
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.transceivers[0].sender.track?.label)).toBe("usb");
  // The connection is rebuilt under the voice: the new one carries the microphone.
  await quietAWhile(page);
  s.says({ speaking: answer(21) });
  await expect.poll(() => calls(page)).toHaveLength(2);
  await startWith(page, ECHO);
  await expect.poll(() => sends(page)).toBe(false);
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp() });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.length)).toBe(2);
  await expect.poll(() => sends(page)).toBe(true);
});

test("the person's own mute is theirs: muted under the voice stays muted after it, unmuted is sent at once", async ({ page, request }) => {
  const s = await seated(page, request);
  await waits(page, s);
  const mute = page.locator('#meetingPanel [data-meeting="mute"]');
  await mute.click();
  await expect(mute).toHaveAttribute("aria-label", "Unmute microphone");
  await expect(held(page)).toBeHidden();
  await page.evaluate(() => voice.end());
  await expect.poll(s.heard).toEqual([[11, true], [11, false]]);
  expect(await sends(page)).toBe(false);
  await mic(page, QUIET);
  await speaks(page, s, 21);
  await mute.click();
  await expect.poll(() => sends(page)).toBe(true);
  // Unmuted under the voice, it does not wait for the rest of this answer.
  await mic(page, ECHO);
  await expect.poll(() => page.evaluate(() => locaMeetingVoice.settled())).toBe(true);
  expect(await sends(page)).toBe(true);
  // Its next part is the same answer; another answer of the agent is not.
  for (const [message, anew] of [[22, false], [31, true]]) {
    await page.evaluate(() => voice.end());
    s.says(anew ? over("read", {}, 22) : between(21));
    await quietAWhile(page);
    s.says({ speaking: answer(message) });
    await expect.poll(() => calls(page)).toHaveLength(message === 22 ? 3 : 4);
    await startWith(page, ECHO);
    await expect.poll(() => page.evaluate(() => locaMeetingVoice.settled())).toBe(true);
    await expect.poll(() => sends(page)).toBe(!anew);
  }
});

test("with headphones nothing waits: a word of assent goes on, a sentence stops the agent", async ({ page, request }) => {
  const s = await seated(page, request);
  await speaks(page, s);
  await expect.poll(() => page.evaluate(() => locaMeetingVoice.settled())).toBe(true);
  expect(await sends(page)).toBe(true);
  await expect(held(page)).toBeHidden();
  // Eight tenths of a second, then quiet: the quiet after it is not counted to it.
  await mic(page, { lead: LOUD.loop.slice(0, 8), loop: [QUIET] });
  await expect.poll(() => lit(page, s)).toBe(true);
  await expect.poll(() => lit(page, s)).toBe(false);
  expect(s.talk()).toEqual([]);
  expect(await cancels(page)).toBe(0);
  await mic(page, LOUD);
  await expect.poll(s.talk).toEqual([true]);
  expect(await cancels(page)).toBe(1);
});

test("a sound that begins beside the voice is sent all along and stops nobody, unless it grows louder", async ({ page, request }) => {
  const s = await seated(page, request);
  // A person with headphones, or a loudspeaker that starts late: it cannot be told which.
  const late = [0.05, 0.06, 0.04, 0.055];
  await speaks(page, s, 11, { text: TWO, sound: { lead: [QUIET, QUIET, QUIET, QUIET], loop: late } });
  expect(await sentAllAlong(page, 1500)).toEqual([true]);
  // The gap was too short for a quiet reading.
  await page.evaluate(() => { voice.end(); voice.start(); });
  expect(await sentAllAlong(page, 2000)).toEqual([true]);
  expect(s.talk()).toEqual([]);
  expect(await cancels(page)).toBe(0);
  await mic(page, LOUD);
  await expect.poll(s.talk).toEqual([true]);
  expect(await cancels(page)).toBe(1);
  await mic(page, QUIET);
  // Somebody who was talking before the voice began here.
  await mic(page, LOUD);
  await expect.poll(() => lit(page, s)).toBe(true);
  await speaks(page, s, 21, { text: TWO });
  expect(await sentAllAlong(page, 1500)).toEqual([true]);
});

test("one who does not hear the agents talks it down like any other", async ({ page, request }) => {
  const s = await seated(page, request);
  await hear(page).click();
  s.says({ speaking: answer() });
  await expect(voiceLine(page)).toContainText("not read here");
  await mic(page, speech(0.2, [QUIET, 0.02, 0.05]));
  await expect.poll(s.talk).toEqual([true]);
});

test("a loudspeaker that falls silent between two sentences goes on waiting", async ({ page, request }) => {
  const s = await seated(page, request);
  await waits(page, s, { text: TWO });
  await page.evaluate(sound => { hears(sound); voice.end(); setTimeout(() => voice.start(), 150); }, speech(0.06, [QUIET, QUIET, QUIET]));
  expect(await sentAllAlong(page, 1000)).toEqual([false]);
});

test("one who begins to talk in the same moment as the voice waits no longer than its first sentence", async ({ page, request }) => {
  const s = await seated(page, request);
  await waits(page, s, { text: TWO, sound: speech(0.2, [QUIET]) });
  await page.evaluate(() => { voice.end(); voice.start(); });
  await expect.poll(() => sends(page)).toBe(true);
  await expect(held(page)).toBeHidden();
});

test("a loudspeaker whose later words are louder does not stop its own agent", async ({ page, request }) => {
  const s = await seated(page, request);
  await waits(page, s);
  // Louder word by word, as speech is: one that jumps past the limit at once is taken for a person.
  await mic(page, speech(0.17, [0.09, 0.1, 0.11, 0.12]));
  expect(await sentAllAlong(page, 2500)).toEqual([false]);
  expect(s.talk()).toEqual([]);
  expect(await cancels(page)).toBe(0);
});

for (const [who, begins, lead] of [["with headphones", speaks, [0.025, 0.04, 0.06, 0.1, 0.15, 0.2, 0.3]], ["over the loudspeaker", waits, [0.05, 0.1, 0.2, 0.3]]]) {
  test(`a person who starts softly ${who} is heard and stops the agent`, async ({ page, request }) => {
    const s = await seated(page, request);
    await begins(page, s);
    await expect.poll(() => page.evaluate(() => locaMeetingVoice.settled())).toBe(true);
    await mic(page, { lead, loop: LOUD.loop });
    await expect.poll(s.talk).toEqual([true]);
    expect(await sends(page)).toBe(true);
    expect(await cancels(page)).toBe(1);
  });
}

test("a hidden page measures as soon as an answer waits", async ({ page, request }) => {
  const s = await seated(page, request);
  await page.evaluate(() => Object.defineProperty(document, "hidden", { configurable: true, get: () => true }));
  const nextRead = () => page.evaluate(() => new Promise(done => {
    const before = reads, from = performance.now();
    const look = () => (reads > before ? done(performance.now() - from) : setTimeout(look, 5));
    look();
  }));
  // Its second between two readings has begun.
  await expect.poll(nextRead).toBeGreaterThan(700);
  const read = nextRead();
  s.says({ waiting: [answer(11, "")] });
  expect(await read).toBeLessThan(500);
});

test("while an answer waits the page says at once that its person talks, and when they stop", async ({ page, request }) => {
  const s = await seated(page, request);
  // Nobody's voice is waited for: nothing is said of a person's talk.
  await mic(page, LOUD);
  await expect.poll(() => lit(page, s)).toBe(true);
  expect(s.talk()).toEqual([]);
  s.says({ waiting: [answer(11, "")] });
  await expect.poll(s.talk).toEqual([true]);
  await mic(page, QUIET);
  await expect.poll(s.talk).toEqual([true, false]);
});

test("on a phone the pill says who speaks, with a Stop a thumb can hit", async ({ page, request }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  const s = await seated(page, request);
  await waits(page, s);
  await page.locator('#meetingPanel [data-meeting="minimize"]').click();
  const pill = page.locator("#meetingPanel.minimized");
  await expect(pill.locator(".meeting-pillsays")).toHaveText("@backend is speaking · your microphone waits");
  await expect(pill.locator(".meeting-pillname")).toBeHidden();
  // Read whole, not cut: it is the one place here that says the microphone waits.
  expect(await pill.locator(".meeting-pillsays").evaluate(el => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight)).toBe(true);
  const button = pill.getByRole("button", { name: "Stop @backend speaking" });
  const box = await button.boundingBox();
  expect(box.width).toBeGreaterThanOrEqual(44);
  expect(box.height).toBeGreaterThanOrEqual(44);
  expect(box.x + box.width).toBeLessThanOrEqual(320);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320);
  await button.click();
  await expect.poll(() => s.signal.sent("meeting_voice_stop")).toHaveLength(1);
  // Stop does not open the panel under the thumb.
  await expect(pill).toBeVisible();
});

test("a line left out as an agent's echo says what it was", async ({ page, request }) => {
  const s = await seated(page, request);
  const started = Date.now() - 60_000, at = Date.now() - 5000;
  await page.route("**/rooms/*/transcript**", route => route.fulfill({ json: { room: s.room, started_at: started, ended: false, keep_until: started + 30 * 86400e3, cursor: 0, more: false, lines: [] } }));
  s.signal.send({ ...roster(s.room, 50, [[s.me.name, s.me.id, 1], KEREM]), started_at: started, agents: [BOT, INFRA], transcript: { state: "on", by: "kerem", left_out: [], transcriber: "up" } });
  await page.locator("#meetingPanel").getByRole("tab", { name: "Text" }).click();
  s.signal.send({ t: "meeting_text", room: s.room, started_at: started, lines: [{ id: 9, started_at: started, kind: "gap", from: at, to: at + 900, text: "echo" }] });
  await expect(page.locator('#meetingPanel [data-line="9"]')).toContainText("it sounded like an agent's answer read aloud");
});
