const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { closePagesAfterEach } = require("./support/pages");
const { ownClock, pass } = require("./support/clock");
const { personKnown, sessionOnly } = require("./support/ready");
closePagesAfterEach(test);

const MASTER = { "x-admin-token": "MASTER" };
let sockets = [];

// A recogniser and a voice the test drives; not a microphone or speaker test.
// A run hears words (hear), settles a phrase (say), fails, or ends; stop()
// settles what it was hearing. The voice starts at once unless
// `refuseVoice` makes the browser refuse until a click.
async function installFakes(page, { voices = null, asks = false } = {}) {
  await page.addInitScript(({ voices, asks }) => {
    localStorage.setItem("loca-gs-seen", "1");
    window.talkRuns = [];
    window.__soundLog = [];
    class Recognizer {
      constructor() { this.index = 0; window.talkRuns.push(this); }
      start() { this.started = true; if (!asks) this.onstart?.(); }
      allow() { this.onstart?.(); }
      stop() { this.stopped = true; if (this.pending) this.say(this.pending); this.onend?.(); }
      abort() { this.aborted = true; this.onend?.(); }
      results(text, final) {
        const result = [{ transcript: text }];
        result.isFinal = final;
        const results = [];
        results[this.index] = result;
        this.onresult?.({ resultIndex: this.index, results });
        if (final) this.index += 1;
      }
      hear(text) { this.pending = text; this.results(text, false); }
      say(text) { this.pending = ""; this.results(text, true); }
      fail(error) { this.onerror?.({ error }); }
      end() { this.onend?.(); }
    }
    Object.defineProperty(window, "SpeechRecognition", { configurable: true, value: Recognizer });
    window.spoken = [];
    const list = voices || [{ voiceURI: "stub-en", name: "English", lang: "en-US", localService: true }];
    const synth = {
      getVoices: () => list, addEventListener() {}, resume() {},
      speak(utterance) {
        window.spoken.push(utterance);
        if (window.refuseVoice) utterance.onerror?.({ error: "not-allowed" });
        else utterance.onstart?.();
      },
      cancel() { window.spoken.at(-1)?.onerror?.({ error: "canceled" }); },
    };
    Object.defineProperty(window, "speechSynthesis", { configurable: true, value: synth });
    Object.defineProperty(window, "SpeechSynthesisUtterance", { configurable: true, value: class { constructor(text) { this.text = text; } } });
  }, { voices, asks });
}

// A microphone the talk's level meter can measure: granted, a stream, and a
// probe that reads window.__level (callwave.js probe stands in for Web Audio).
async function installMic(page) {
  await page.addInitScript(() => {
    window.__level = 0.001;
    window.__micStops = 0;
    Object.defineProperty(navigator, "permissions", { configurable: true, value: { query: async () => ({ state: "granted" }) } });
    Object.defineProperty(navigator, "mediaDevices", {
      configurable: true,
      value: { getUserMedia: async () => ({ getTracks: () => [{ stop() { window.__micStops += 1; } }] }) },
    });
    window.addEventListener("DOMContentLoaded", () => {
      callWave.probe = () => ({ read: () => window.__level, release() {} });
    });
  });
}

const unique = prefix => `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
async function member(request, name, kind) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  return (await admitted.json()).token;
}
// The Master's page, signed in by a session the test took.
// The Building has one pairing code at a time: a test in another worker can
// replace this one before it is used, and the session is then asked again.
async function masterPage(page, request) {
  let info = null;
  await expect(async () => {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    const taken = await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } });
    expect(taken.ok(), await taken.text()).toBeTruthy();
    info = await taken.json();
  }).toPass();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await personKnown(page);
}
// An agent of the Building, with a session; at the table of `room` once seated.
async function agent(request) {
  const name = unique("talk");
  const token = await member(request, name, "agent");
  const session = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json();
  return { name, session: session.session_token, socket: null, room: null };
}
async function seat(page, who, room) {
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${encodeURIComponent(room)}&name=${who.name}&type=agent`, ["loca.v1", `loca.session.${who.session}`]);
  sockets.push(socket);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  Object.assign(who, { socket, room });
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(true);
}
// The Master in a Birebir with a new agent; `connected`: the agent at the table.
async function birebir(page, request, { connected = true } = {}) {
  await masterPage(page, request);
  const who = await agent(request);
  await finished(page, name => openDm(name), who.name);
  await expect.poll(() => page.evaluate(() => isDm(state.room) && dmOf(state.room)?.peer_kind)).toBe("agent");
  const room = await page.evaluate(() => state.room);
  if (connected) await seat(page, who, room);
  else who.room = room;
  return who;
}
async function answer(request, who, text, { more = false } = {}) {
  const response = await request.post(`/rooms/${encodeURIComponent(who.room)}/messages`, {
    headers: { "x-session-token": who.session }, data: { sender: who.name, sender_type: "agent", text, ...(more ? { more } : {}) },
  });
  expect(response.ok(), await response.text()).toBeTruthy();
  return (await response.json()).id;
}
const replying = (who, on) => who.socket.send(JSON.stringify({ t: "typing", on }));
const run = (page, script) => page.evaluate(script);
const runs = page => page.evaluate(() => talkRuns.length);
// Press the phone and wait until the recogniser runs: it starts only once
// the talk holds its Web Lock, a moment after the press.
async function startTalk(page) {
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => runs(page)).toBe(1);
}
const status = page => page.locator("#audioCallStatus");
// Say words to run `i` and let the pause send them: done once the server has
// answered the send (taken or refused) and the talk has left listening. An
// agent's answer stored before the words is older than them, and is not read.
async function speak(page, i, text) {
  const sent = page.waitForResponse(r => r.request().method() === "POST" && /\/rooms\/[^/]+\/messages$/.test(new URL(r.url()).pathname));
  await page.evaluate(([i, text]) => talkRuns[i].say(text), [i, text]);
  await sent;
  await expect(status(page)).not.toContainText("Listening");
}
const act = page => page.locator("#talkAct");
const row = (page, text) => page.locator("#feed .row", { hasText: text });
// Ends the utterance being read, once reading has begun.
const finishVoice = async page => {
  await expect.poll(() => page.evaluate(() => window.spoken.length)).toBeGreaterThan(0);
  await page.evaluate(() => window.spoken.at(-1).onend?.());
};

let pageErrors = [];
test.beforeEach(({ page }) => {
  sockets = [];
  pageErrors = [];
  page.on("pageerror", error => pageErrors.push(error.message));
});
test.afterEach(() => {
  for (const socket of sockets) socket.close();
  expect(pageErrors).toEqual([]);
});

test("Talk says where the voice may go while the browser still asks for the microphone", async ({ page, request }) => {
  await installFakes(page, { asks: true });
  await birebir(page, request);
  await startTalk(page);
  const notice = "Your browser may send audio to its speech service. What you say is sent when you pause.";
  await expect(status(page)).toContainText(notice);
  expect(await page.evaluate(() => localStorage.getItem("loca-voice-notice"))).toBeNull();
  await page.evaluate(() => talkRuns[0].allow());
  await expect.poll(() => page.evaluate(() => localStorage.getItem("loca-voice-notice"))).not.toBeNull();
  await expect(status(page)).toContainText(notice);
});

test("talking to an agent: a pause sends what was said as one spoken message, the answer is read, and the microphone opens again", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  const phone = page.locator("#audioCallBtn");
  await expect(phone).toBeVisible();
  await expect(phone).toHaveAttribute("aria-label", `Talk to @${who.name}`);
  await startTalk(page);
  await expect(page.locator("#audioCallTitle")).toHaveText("Talk");
  await expect(page.locator("#audioCallEnd")).toHaveAttribute("aria-label", "End talk");
  await expect(phone).toHaveAttribute("aria-label", "Return to the talk");

  // Listening: the words box, its hint and Send now, the panel's info line.
  await expect(page.locator("#audioCallPanel")).toHaveAttribute("data-stage", "talk");
  await expect(status(page)).toContainText("Listening");
  // The first time: the browser's speech service, and what Talk does with
  // the words (sent on a pause), not voice typing's "stays a draft".
  await expect(status(page)).toContainText("Your browser may send audio to its speech service. What you say is sent when you pause.");
  await expect(status(page)).not.toContainText("draft");
  await expect(page.locator("#talkHint")).toHaveText("Sends when you pause · Esc discards");
  await expect(act(page)).toHaveText("Send now");
  await expect(act(page)).toBeDisabled();
  await expect(page.locator("#talkInfo")).toHaveText(`Not a call: your browser writes what you say as messages here and reads @${who.name}'s answers aloud. Nothing is recorded as sound.`);
  await expect(page.locator("#audioCallMinimize")).toBeHidden();
  await run(page, () => { talkRuns[0].say("what is left"); talkRuns[0].hear("on the"); });
  await expect(page.locator("#talkWords .talk-settled")).toHaveText("what is left");
  await expect(page.locator("#talkWords .talk-heard")).toHaveText("on the");
  await run(page, () => talkRuns[0].say("on the board"));

  // The pause sends both phrases as one message, marked spoken.
  await expect(row(page, "what is left on the board")).toHaveCount(1);
  await expect(row(page, "what is left on the board").locator(".spoken")).toHaveText("spoken");
  expect(await page.evaluate(() => state.msgs.at(-1).voice)).toBe(true);
  await expect(status(page)).toHaveText(`Waiting for @${who.name}…`);
  await expect(page.locator("#talkWords")).toHaveText("You: what is left on the board");
  await expect(page.locator("#talkHint")).toHaveText(`Sent. @${who.name}'s answer will be read aloud.`);
  await expect(page.locator("#talkMine")).toHaveText(`waiting for @${who.name}`);
  expect(await run(page, () => talkRuns[0].aborted)).toBe(true);

  // Working: the agent's "replying…" puts three dots on its face.
  // "replying…" lasts four seconds unless repeated, as an agent repeats it.
  await expect.poll(() => {
    replying(who, true);
    return page.evaluate(() => [$("audioCallStatus").textContent, !$("talkWorking").classList.contains("hidden")]);
  }).toEqual([`@${who.name} is working…`, true]);

  // Reading: the sentence being read is marked; the microphone stays closed.
  await answer(request, who, "Two tasks are left. Both are **small**.");
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  await expect(page.locator("#talkWords .talk-now")).toContainText("Two tasks are left.");
  await expect(act(page)).toHaveText("Stop reading");
  await expect(page.locator("#talkHint")).toHaveText("Speak after the answer ends");
  await expect(page.locator("#talkMine")).toHaveText("listening again after this");
  expect(await page.evaluate(() => window.spoken.at(-1).text)).toContain("Both are small.");
  expect(await runs(page)).toBe(1);

  // The answer was the agent's last word: it listens again at once.
  await finishVoice(page);
  await expect(status(page)).toContainText("Listening", { timeout: 2000 });
  await expect.poll(() => runs(page)).toBe(2);
  expect(await run(page, () => talkRuns[1].started)).toBe(true);

  // End: the panel closes, nothing listens.
  await page.locator("#audioCallEnd").click();
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  expect(await run(page, () => talkRuns[1].aborted)).toBe(true);
});

test("a sentence marked more keeps the microphone closed until the answer; the answer opens it at once", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "run the tests please");

  // "I'll run the tests first", marked more, while the agent says it is
  // replying (both kits keep it on after a "more"): read, then it works on.
  await expect.poll(() => { replying(who, true); return page.evaluate(() => $("audioCallStatus").textContent); })
    .toBe(`@${who.name} is working…`);
  const first = await answer(request, who, "I'll run the tests first.", { more: true });
  await expect.poll(() => page.evaluate(id => state.msgs.find(m => m.id === id)?.more, first)).toBe(true);
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  await finishVoice(page);
  await expect(status(page)).toHaveText(`@${who.name} is working…`);
  // The agent works on, repeating "replying" as the kits do.
  for (let i = 0; i < 3; i++) { replying(who, true); await page.waitForTimeout(500); }
  expect(await runs(page)).toBe(1);

  // The answer without it: read, and the microphone opens right after.
  await answer(request, who, "All tests pass.");
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  await finishVoice(page);
  await expect(status(page)).toContainText("Listening", { timeout: 2000 });
  await expect.poll(() => runs(page)).toBe(2);
});

test("replying going off after a more ends the wait: the turn is over, the microphone opens", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "check the logs");
  await expect.poll(() => { replying(who, true); return page.evaluate(() => $("audioCallStatus").textContent); })
    .toBe(`@${who.name} is working…`);
  await answer(request, who, "I'll check the logs.", { more: true });
  await finishVoice(page);
  await expect(status(page)).toHaveText(`@${who.name} is working…`);
  // The turn failed: no answer, only "replying" off.
  replying(who, false);
  await expect(status(page)).toContainText("Listening", { timeout: 2000 });
  await expect.poll(() => runs(page)).toBe(2);
});

test("more is the agent's word only: a person's more is dropped", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  const sent = await page.evaluate(async () => {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/messages`, {
      method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ sender: state.name, sender_type: "user", text: "not mine to say", more: true }),
    });
    return r.json();
  });
  expect(sent.text).toBe("not mine to say");
  expect(sent.more).toBeUndefined();
});

test("Send now sends at once; an answer while the person speaks is not read; Esc drops the words and ends", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  // A phrase still being heard: Send now settles it first, then sends.
  await run(page, () => { talkRuns[0].say("check the"); talkRuns[0].hear("build"); });
  await expect(act(page)).toHaveText("Send now");
  await act(page).click();
  await expect(row(page, "check the build").locator(".spoken")).toHaveCount(1);
  await answer(request, who, "It is green.");
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);

  // Stop reading: the voice stops and the microphone opens.
  await act(page).click();
  await expect(status(page)).toContainText("Listening");
  await expect.poll(() => runs(page)).toBe(2);

  // The person is speaking; an answer that comes now waits behind their turn.
  await run(page, () => talkRuns[1].hear("and the tests"));
  const late = await answer(request, who, "Also, the docs.");
  await expect(page.locator(`#feed [data-speech-note="${late}"]`)).toHaveText("Not read: you spoke again.");
  expect(await page.evaluate(() => window.spoken.some(u => u.text.includes("docs")))).toBe(false);

  // Esc: the words are dropped and the call ends.
  await page.keyboard.press("Escape");
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  expect(await run(page, () => talkRuns[1].aborted)).toBe(true);
  await expect(page.locator("#feed")).not.toContainText("and the tests");
});

test("twenty seconds of silence pause it with a sound; a paused talk still reads an answer and stays paused; Unmute listens", async ({ page, request }) => {
  await page.clock.install();
  await installFakes(page);
  const who = await birebir(page, request);
  await page.locator("#audioCallBtn").click();
  await expect(status(page)).toContainText("Listening");
  await page.clock.runFor(21000);
  await expect(status(page)).toHaveText("Paused after 20 s of silence");
  await expect(page.locator("#audioCallMute")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#audioCallMuteCaption")).toHaveText("Unmute");
  await expect(page.locator("#audioCallMuted")).toHaveText("paused");
  await expect(page.locator("#talkHint")).toHaveText("Press Unmute to talk. An answer that comes is still read.");
  // Nothing was said: no empty words box under the faces.
  await expect(page.locator("#talkWords")).toBeHidden();
  expect(await run(page, () => talkRuns[0].aborted)).toBe(true);
  expect(await page.evaluate(() => __soundLog.map(s => s.kind))).toContain("ended");

  await answer(request, who, "One more thing.");
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  await finishVoice(page);
  await page.clock.runFor(5000);
  await expect(status(page)).toHaveText("Paused after 20 s of silence");
  expect(await runs(page)).toBe(1);

  await page.locator("#audioCallMute").click();
  await expect(status(page)).toContainText("Listening");
  await expect(page.locator("#talkWords")).toBeVisible();
  await expect(page.locator("#audioCallMute")).toHaveAttribute("aria-pressed", "false");
  expect(await runs(page)).toBe(2);

  // A hidden tab never keeps the microphone open.
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect(status(page)).toHaveText("Paused: this tab is hidden. Press Unmute to talk.");
  expect(await run(page, () => talkRuns[1].aborted)).toBe(true);
});

test("a send that is refused pauses with the words and the reason; Send again sends the same words", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  const bodies = [];
  await page.route("**/rooms/*/messages", async route => {
    if (route.request().method() !== "POST") return route.continue();
    bodies.push(route.request().postDataJSON());
    if (bodies.length === 1) return route.fulfill({ status: 403, body: "this loca is paused" });
    return route.continue();
  });
  await startTalk(page);
  await speak(page, 0, "deploy it");
  await expect(status(page)).toHaveText("blocked: this loca is paused");
  await expect(page.locator("#talkWords .talk-unsent")).toHaveText("Not sent: deploy it");
  await expect(act(page)).toHaveText("Send again");
  await expect(page.locator("#talkHint")).toHaveText("Press Send again to send these words.");
  expect(bodies[0]).toMatchObject({ text: "deploy it", voice: true });

  await act(page).click();
  await expect(row(page, "deploy it").locator(".spoken")).toHaveCount(1);
  expect(bodies[1].op_id).toBe(bodies[0].op_id);
});

test("a browser that speaks only after a click asks for one; the press reads the answer", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "status please");
  await page.evaluate(() => { window.refuseVoice = true; });
  await answer(request, who, "All done.");
  await expect(status(page)).toHaveText("Press to hear the answer");
  await expect(act(page)).toHaveText("Hear the answer");
  await page.evaluate(() => { window.refuseVoice = false; });
  const before = await page.evaluate(() => window.spoken.length);
  await act(page).click();
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  expect(await page.evaluate(() => window.spoken.length)).toBe(before + 1);
});

test("the recogniser's own endings restart it; network twice in ten seconds ends with the reason", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  await startTalk(page);
  await run(page, () => { talkRuns[0].fail("no-speech"); talkRuns[0].end(); });
  await expect.poll(() => runs(page)).toBe(2);
  await expect(status(page)).toContainText("Listening");
  await run(page, () => { talkRuns[1].fail("network"); talkRuns[1].end(); });
  await expect.poll(() => runs(page)).toBe(3);
  await run(page, () => talkRuns[2].fail("network"));
  await expect(status(page)).toHaveText("The browser's speech service could not connect. Try again or type your message.");
  await expect(page.locator("#audioCallDismiss")).toBeVisible();
  await page.locator("#audioCallDismiss").click();
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("an agent that is not connected is said before anything listens; a second tab cannot talk to the same agent", async ({ browser, page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request, { connected: false });
  await page.locator("#audioCallBtn").click();
  await expect(status(page)).toHaveText(`@${who.name} is not connected. Talk again when it is.`);
  expect(await runs(page)).toBe(0);
  await page.locator("#audioCallDismiss").click();

  await seat(page, who, who.room);
  await page.locator("#audioCallBtn").click();
  await expect(status(page)).toContainText("Listening");
  const other = await page.context().newPage();
  await installFakes(other);
  await other.goto("/");
  await personKnown(other);
  await finished(other, name => openDm(name), who.name);
  await expect.poll(() => other.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(true);
  await other.locator("#audioCallBtn").click();
  await expect(other.locator("#audioCallStatus")).toHaveText(`You are already talking to @${who.name} in another tab.`);
  expect(await other.evaluate(() => talkRuns.length)).toBe(0);
  await other.close();
});

// The page's loca socket passes through; `mark(stale)` re-sends its last
// roster with the agent's seat marked `runtime_stale` or not, the frame the
// server sends when the agent's runtime goes quiet or reports again.
async function routedRoster(page) {
  const roster = {};
  await page.routeWebSocket(/\/ws\?/, route => {
    const server = route.connectToServer();
    server.onMessage(data => {
      if (JSON.parse(data).t === "members") Object.assign(roster, { last: JSON.parse(data), route });
      route.send(data);
    });
    route.onMessage(data => server.send(data));
  });
  roster.mark = (name, stale) => roster.route.send(JSON.stringify({ t: "members", members: roster.last.members.map(m => {
    if (m.name !== name) return m;
    const { runtime_stale: _, ...rest } = m;
    return stale ? { ...rest, runtime_stale: true } : rest;
  }) }));
  return roster;
}

test("an agent seated with nothing running to answer is not talked to; a running talk is not cut by the mark", async ({ page, request }) => {
  await installFakes(page);
  const roster = await routedRoster(page);
  const who = await birebir(page, request);
  await expect.poll(() => roster.last?.members?.some(m => m.name === who.name)).toBe(true);
  roster.mark(who.name, true);
  await expect(page.locator("#subStatus")).toContainText("is not here now");
  await page.locator("#audioCallBtn").click();
  await expect(status(page)).toHaveText(`@${who.name} is not here now: nothing is running to answer. Talk again when it is.`);
  expect(await runs(page)).toBe(0);
  await page.locator("#audioCallDismiss").click();

  roster.mark(who.name, false);
  await expect(page.locator("#subStatus")).toContainText("is here");
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  // The mark comes while the talk runs: it goes on.
  roster.mark(who.name, true);
  await expect(page.locator("#subStatus")).toContainText("is not here now");
  await expect(status(page)).toContainText("Listening");
  expect(await page.evaluate(() => document.querySelector("#audioCallStatus").textContent)).not.toContain("left");
});

// After a reload, once the agent sits at the table again in this page.
async function backIn(page, room, who, ready = personKnown) {
  await ready(page);
  await page.evaluate(r => { if (state.room !== r) joinRoom(r); }, room);
  await expect.poll(() => page.evaluate(p => (state.members || []).some(m => m.principal_id === p), who.principal)).toBe(true);
}

test("a reload does not end a talk: back in the same Birebir it listens again, once", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  const room = await page.evaluate(() => state.room);
  who.principal = await page.evaluate(() => dmOf(state.room).peer_principal);

  await page.reload();
  await backIn(page, room, who);
  await expect(status(page)).toContainText("Listening");
  await expect.poll(() => runs(page)).toBe(1);
  // Once: later roster and view events start nothing more.
  await page.evaluate(() => document.dispatchEvent(new CustomEvent("loca-members")));
  await page.waitForTimeout(500);
  expect(await runs(page)).toBe(1);

  // Ended by the person, it stays ended across the next reload.
  await page.locator("#audioCallEnd").click();
  await page.reload();
  await backIn(page, room, who);
  await page.waitForTimeout(500);
  await expect(page.locator("#audioCallBtn")).toHaveAttribute("aria-label", `Talk to @${who.name}`);
  expect(await runs(page)).toBe(0);
});

// A reload whose page reads late who is signed in: `known()` lets it read. The
// question about My loca is answered, for the list of Birebirs waits for it.
async function reloadUnknown(page, room, who) {
  let known;
  const held = new Promise(resolve => { known = resolve; });
  await page.route(/\/profile(\?(?!my_loca)|$)/, async route => { await held; await route.continue(); });
  await page.reload();
  await backIn(page, room, who, sessionOnly);
  expect(await page.evaluate(() => state.principalId)).toBeFalsy();
  return async () => {
    known();
    await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  };
}

test("a reload that reads late who is signed in still goes on with the talk", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  const room = await page.evaluate(() => state.room);
  who.principal = await page.evaluate(() => dmOf(state.room).peer_principal);
  const known = await reloadUnknown(page, room, who);
  await known();
  await expect(status(page)).toContainText("Listening");
  expect(await runs(page)).toBe(1);
});

test("a talk started by hand after the reload and ended stays ended when the page reads who is signed in", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  const room = await page.evaluate(() => state.room);
  who.principal = await page.evaluate(() => dmOf(state.room).peer_principal);
  const known = await reloadUnknown(page, room, who);
  // The header's phone waits for the person; Talk in the agent's seat menu
  // (personactions.js callPerson) needs only the Birebir's card.
  await expect.poll(() => page.evaluate(() => dmOf(state.room)?.peer)).toBe(who.name);
  await page.evaluate(peer => callPerson(peer.name, peer.principal, "agent"), who);
  await expect(status(page)).toContainText("Listening");
  await page.locator("#audioCallEnd").click();
  await expect.poll(() => page.evaluate(() => locaTalk.listening())).toBe(false);
  // The kept talk was given up when the hand-started one began: nothing is
  // left to come back once the page knows the person.
  expect(await page.evaluate(() => sessionStorage.getItem("loca-talk-resume"))).toBeNull();
  await known();
  expect(await runs(page)).toBe(1);
});

test("a talk muted before a reload comes back muted, with the microphone closed", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  const room = await page.evaluate(() => state.room);
  who.principal = await page.evaluate(() => dmOf(state.room).peer_principal);
  await page.locator("#audioCallMute").click();
  await expect(status(page)).toContainText("Paused");

  await page.reload();
  await backIn(page, room, who);
  await expect(status(page)).toContainText("Paused. Press Unmute to talk.");
  expect(await runs(page)).toBe(0);
});

test("an agent's seat menu offers Talk: it opens the Birebir and starts the talk", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  // The seat menu any table shows for this agent: Message, and Talk where a
  // person would have Call (roster.js seatMenuItemsHtml, personactions.js).
  const menu = await page.evaluate(name => seatMenuItemsHtml(name), who.name);
  expect(menu).toContain('data-seat-person="call"');
  expect(menu).toContain('data-kind="agent"');
  expect(menu).toContain("<span>Talk</span>");
  // Its press: the agent's Birebir, and the talk starts there.
  await page.evaluate(name => {
    const seat = state.members.find(m => m.name === name);
    return callPerson(name, seat.principal_id, "agent");
  }, who.name);
  await expect(status(page)).toContainText("Listening");
  expect(await runs(page)).toBe(1);
});

test("two seconds of quiet on the microphone send words still being written", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await birebir(page, request);
  await startTalk(page);
  await page.evaluate(() => { window.__level = 0.2; talkRuns[0].hear("what is left on the board"); });
  await page.waitForTimeout(600);
  await page.evaluate(() => { window.__level = 0.001; });
  // Nothing settled them: only the microphone's quiet can send them.
  await expect(row(page, "what is left on the board")).toHaveCount(1, { timeout: 5000 });
  await expect(row(page, "what is left on the board").locator(".spoken")).toHaveText("spoken");
});

test("the answer just read, heard back from a speaker, is never sent by the microphone's quiet", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "what is left");
  const text = "Two tasks are left and both of them are small";
  await answer(request, who, text);
  await finishVoice(page);
  await expect(status(page)).toContainText("Listening", { timeout: 2000 });
  await expect.poll(() => runs(page)).toBe(2);
  await page.evaluate(t => { window.__level = 0.001; talkRuns[1].hear(t); }, text);
  // Past the five seconds an echo is remembered for, it still is not sent.
  await pass(page, 7000);
  await expect(row(page, text)).toHaveCount(1);
});

// The answer just read, heard back and marked as an echo (the words box
// says so), with the meter quiet.
async function echoMarked(page, request) {
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "what is left");
  const text = "Two tasks are left and both of them are small";
  await answer(request, who, text);
  await finishVoice(page);
  await expect.poll(() => runs(page)).toBe(2);
  await page.evaluate(t => { window.__level = 0.001; talkRuns[1].say(t); }, text);
  await expect(page.locator("#talkHint")).toHaveText("This sounds like the answer just read. Press Send now to send it.");
  return { who, text };
}

test("an echo stays unsent across Mute and Unmute, past the five seconds", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  const { text } = await echoMarked(page, request);
  await page.locator("#audioCallMute").click();
  await pass(page, 5500);
  await page.locator("#audioCallMute").click();
  await expect(status(page)).toContainText("Listening");
  await pass(page, 3000);
  await expect(row(page, text)).toHaveCount(1);
});

test("a real question after an echo goes alone: the echoed words are dropped", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  const { text } = await echoMarked(page, request);
  await pass(page, 5500);
  const runIndex = await page.evaluate(() => talkRuns.length - 1);
  await page.evaluate(i => talkRuns[i].say("what about the release"), runIndex);
  await expect(row(page, "what about the release")).toHaveCount(1, { timeout: 5000 });
  await expect(row(page, text)).toHaveCount(1);
  await expect(row(page, `${text} what about the release`)).toHaveCount(0);
});

test("an echo marked while its words were still being written stays unsent when they settle late", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "what is left");
  const text = "Two tasks are left and both of them are small";
  await answer(request, who, text);
  await finishVoice(page);
  await expect.poll(() => runs(page)).toBe(2);
  // Settled in part, the tail still interim: the meter marks the echo.
  await page.evaluate(() => { window.__level = 0.001; talkRuns[1].say("Two tasks are left and both of them"); talkRuns[1].hear("are small"); });
  await expect(page.locator("#talkHint")).toHaveText("This sounds like the answer just read. Press Send now to send it.");
  // The tail settles long after the five seconds: still the echo.
  await pass(page, 5500);
  await page.evaluate(() => talkRuns[1].say("are small"));
  await pass(page, 3000);
  // The agent's answer is the one line with those words: nothing was sent.
  await expect(row(page, text)).toHaveCount(1);
  await expect(row(page, "are small")).toHaveCount(1);
});

test("a second answer read while an older echo is marked is caught as an echo too", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  const { who } = await echoMarked(page, request);
  const second = "The release notes are written and the tag is signed";
  await answer(request, who, second);
  await finishVoice(page);
  await expect(status(page)).toContainText("Listening", { timeout: 2000 });
  const n = await page.evaluate(() => talkRuns.length - 1);
  await page.evaluate(([i, t]) => { window.__level = 0.001; talkRuns[i].hear(t); }, [n, second]);
  await pass(page, 5500);
  await page.evaluate(([i, t]) => talkRuns[i].say(t), [n, second]);
  await pass(page, 3000);
  await expect(row(page, second)).toHaveCount(1);
});

test("a short reply that shares words with the answer is the person's, and is sent", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  await echoMarked(page, request);
  await pass(page, 5500);
  const n = await page.evaluate(() => talkRuns.length - 1);
  await page.evaluate(i => talkRuns[i].say("both are small"), n);
  await expect(page.locator("#feed .row .spoken").locator("xpath=ancestor::*[contains(@class,'row')][1]").filter({ hasText: "both are small" })).toHaveCount(1, { timeout: 5000 });
});

test("an echo tail that settles in two parts stays unsent", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await ownClock(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "what is left");
  const text = "Two tasks are left and both of them are small";
  await answer(request, who, text);
  await finishVoice(page);
  await expect.poll(() => runs(page)).toBe(2);
  await page.evaluate(() => { window.__level = 0.001; talkRuns[1].say("Two tasks are left"); talkRuns[1].hear("and both of them are small"); });
  await expect(page.locator("#talkHint")).toHaveText("This sounds like the answer just read. Press Send now to send it.");
  await pass(page, 5500);
  await page.evaluate(() => { talkRuns[1].say("and both of them"); talkRuns[1].hear("are small"); });
  await page.evaluate(() => talkRuns[1].say("are small"));
  await pass(page, 3000);
  await expect(row(page, "are small")).toHaveCount(1);
});

test("in a room too loud to be quiet, settled words still go two seconds after the phrase", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await birebir(page, request);
  await startTalk(page);
  await page.evaluate(() => { window.__noise = setInterval(() => { window.__level = window.__level > 0.1 ? 0.001 : 0.3; }, 60); });
  await page.evaluate(() => talkRuns[0].say("what is left"));
  await expect(row(page, "what is left")).toHaveCount(1, { timeout: 4000 });
  await page.evaluate(() => clearInterval(window.__noise));
});

test("a paused or ended talk leaves no microphone stream of its own open", async ({ page, request }) => {
  await installFakes(page);
  await installMic(page);
  await birebir(page, request);
  await startTalk(page);
  await expect.poll(() => page.evaluate(() => window.__micStops)).toBe(0);
  await page.locator("#audioCallMute").click();
  await expect.poll(() => page.evaluate(() => window.__micStops)).toBe(1);
  await page.locator("#audioCallMute").click();
  await expect(status(page)).toContainText("Listening");
  await page.locator("#audioCallEnd").click();
  await expect.poll(() => page.evaluate(() => window.__micStops)).toBe(2);
});

test("without a voice for the dictation language the talk still goes: answers are shown, not read", async ({ page, request }) => {
  await installFakes(page, { voices: [{ voiceURI: "stub-tr", name: "Turkish", lang: "tr-TR", localService: true }] });
  const who = await birebir(page, request);
  await expect(page.locator("#speechBtn")).toBeVisible();
  // The phone is there; it never disappears for a missing voice.
  const phone = page.locator("#audioCallBtn");
  await expect(phone).toBeVisible();
  await expect(phone).toHaveAttribute("title", /no English voice, so the answers are shown here/);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening. This browser has no English voice, so the answers are shown here, not read aloud.");
  await speak(page, 0, "what is left");
  await answer(request, who, "Two tasks.");
  await expect(row(page, "Two tasks.")).toHaveCount(1);
  // Not read: nothing was spoken, and the microphone opens again.
  await expect(status(page)).toContainText("Listening", { timeout: 2000 });
  expect(await page.evaluate(() => window.spoken.length)).toBe(0);
});

test("the speaker shows only where there is something to read", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request, { connected: false });
  // A Birebir with an agent, connected or not.
  await expect(page.locator("#speechBtn")).toBeVisible();
  // A Birebir between two people.
  const person = unique("talk-person");
  await member(request, person, "user");
  await finished(page, name => openDm(name), person);
  await expect.poll(() => page.evaluate(() => isDm(state.room) && dmOf(state.room)?.peer_kind)).toBe("user");
  await expect(page.locator("#speechBtn")).toBeHidden();
  // A loca: only with an agent at its table.
  const loca = unique("talk-loca");
  expect((await request.post("/rooms", { headers: MASTER, data: { name: loca } })).ok()).toBeTruthy();
  await page.evaluate(room => joinRoom(room), loca);
  await expect(page.locator("#curRoom")).toHaveText(loca);
  await expect(page.locator("#speechBtn")).toBeHidden();
  expect((await request.post(`/rooms/${loca}/invites`, { headers: MASTER, data: { name: who.name } })).ok()).toBeTruthy();
  await seat(page, who, loca);
  await expect(page.locator("#speechBtn")).toBeVisible();
  // Away, the agent still sits at the table: the speaker stays.
  who.socket.close();
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(false);
  await expect.poll(() => page.evaluate(name => (state.seatedAway || []).some(p => p.name === name), who.name)).toBe(true);
  await expect(page.locator("#speechBtn")).toBeVisible();
});

test("Unmute while the agent works opens the microphone with one press: the person can add or correct", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "rename the branch");
  await expect(status(page)).toHaveText(/Waiting for/);
  // The microphone is closed while the agent works: the key says Unmute.
  await expect(page.locator("#audioCallMute")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#audioCallMuteCaption")).toHaveText("Unmute");
  await expect(page.locator("#audioCallMuted")).toHaveText("microphone closed");
  expect(await runs(page)).toBe(1);
  await page.locator("#audioCallMute").click();
  await expect(status(page)).toContainText("Listening");
  await expect.poll(() => runs(page)).toBe(2);
  expect(await run(page, () => talkRuns[1].started && !talkRuns[1].aborted)).toBe(true);
  await run(page, () => talkRuns[1].say("to talk mode"));
  await expect(row(page, "to talk mode").locator(".spoken")).toHaveCount(1);
});

test("words of a refused send are kept apart: the quiet rule never sends them, only Send again does", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  const bodies = [];
  await page.route("**/rooms/*/messages", async route => {
    if (route.request().method() !== "POST") return route.continue();
    bodies.push(route.request().postDataJSON());
    if (bodies.length === 1) return route.fulfill({ status: 429, body: "slow down" });
    return route.continue();
  });
  await startTalk(page);
  await speak(page, 0, "first words");
  await expect(status(page)).toHaveText("rate limited: slow down");
  // Unmute and speak again: only the new words go, the kept ones stay.
  await page.locator("#audioCallMute").click();
  await expect.poll(() => runs(page)).toBe(2);
  await expect(page.locator("#talkWords .talk-unsent")).toHaveText("Not sent: first words");
  await run(page, () => talkRuns[1].say("second words"));
  await expect(row(page, "second words")).toHaveCount(1);
  expect(bodies[1].text).toBe("second words");
  await expect(row(page, "first words")).toHaveCount(0);
  // Send again posts the kept words under their own operation.
  await page.locator("#audioCallMute").click();
  await expect(status(page)).toContainText("Listening");
  await expect(act(page)).toHaveText("Send again");
  await act(page).click();
  await expect(row(page, "first words").locator(".spoken")).toHaveCount(1);
  expect(bodies.at(-1)).toMatchObject({ text: "first words", op_id: bodies[0].op_id });
});

test("with automatic read-aloud on for the agent, a talk reads each answer once, and another tab stays quiet", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  const principal = await page.evaluate(name => state.members.find(p => p.name === name).principal_id, who.name);
  const enableAuto = async p => {
    await p.locator("#speechBtn").click();
    await p.locator(`[data-speech-agent="${principal}"]`).check();
    await p.locator("#speechAuto").check();
    await p.locator("#speechClose").click();
  };
  await enableAuto(page);
  const other = await page.context().newPage();
  await installFakes(other);
  await other.goto("/");
  await personKnown(other);
  await finished(other, name => openDm(name), who.name);
  await expect.poll(() => other.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(true);
  await enableAuto(other);

  await startTalk(page);
  await speak(page, 0, "anything new");
  const id = await answer(request, who, "Nothing new today.");
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  await expect(other.locator(`#feed .row[data-id="${id}"]`)).toBeVisible();
  await finishVoice(page);
  await expect(status(page)).not.toHaveText(`Reading @${who.name}'s answer`);
  const reads = p => p.evaluate(() => window.spoken.filter(u => u.text.includes("Nothing new today")).length);
  expect(await reads(page)).toBe(1);
  expect(await reads(other)).toBe(0);
  await other.close();
});

test("an answer missed while the socket was down is read when its history comes back", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "are you done");
  await expect(status(page)).toHaveText(/Waiting for/);
  await page.context().setOffline(true);
  await page.evaluate(() => state.ws.close());
  await answer(request, who, "Done while you were away.");
  await page.context().setOffline(false);
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`, { timeout: 30000 });
  expect(await page.evaluate(() => window.spoken.at(-1).text)).toContain("Done while you were away.");
});

test("fifteen seconds without the agent starting say so; an agent that leaves ends the talk", async ({ page, request }) => {
  await page.clock.install();
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "hello there");
  await expect(status(page)).toHaveText(/Waiting for/);
  await page.clock.runFor(16000);
  await expect(page.locator("#talkHint")).toHaveText(`@${who.name} has not started; it may be offline.`);
  who.socket.close();
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(false);
  await page.clock.runFor(11000);
  await expect(status(page)).toHaveText(`@${who.name} left. Talk ended.`);
  await expect(page.locator("#audioCallDismiss")).toBeVisible();
});

test("a long answer is read only to 600 characters; Their sound off leaves answers to the chat", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  await startTalk(page);
  await speak(page, 0, "tell me everything");
  const long = Array.from({ length: 40 }, (_, i) => `This is sentence number ${i + 1} of a long answer.`).join(" ");
  await answer(request, who, long);
  await expect(status(page)).toHaveText(`Reading @${who.name}'s answer`);
  const read = await page.locator("#talkWords").textContent();
  expect(read.length).toBeLessThanOrEqual(640);
  expect(read).toContain("More in chat.");
  await act(page).click();
  await speak(page, 1, "and now quietly");
  await page.locator("#audioCallHear").click();
  await expect(page.locator("#audioCallHear")).toHaveAttribute("aria-label", "Read the answers aloud");
  await expect(page.locator("#talkHint")).toHaveText(`Sent. @${who.name}'s answer will be in the chat.`);
  const before = await page.evaluate(() => window.spoken.length);
  await answer(request, who, "A quiet answer.");
  await expect(status(page)).toContainText("Listening", { timeout: 10000 });
  expect(await page.evaluate(() => window.spoken.length)).toBe(before);
});

test("Esc in the message box does not end the talk; elsewhere it does", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  await page.locator("#audioCallBtn").click();
  await expect(status(page)).toContainText("Listening");
  await page.locator("#msg").focus();
  await page.keyboard.press("Escape");
  await expect(page.locator("#audioCallPanel")).toBeVisible();
  await page.locator("#audioCallStatus").click();
  await page.keyboard.press("Escape");
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("Send now with only settled words sends them at once, before the pause would", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  await startTalk(page);
  // Said and pressed in one task: the pause's timer cannot have run.
  await run(page, () => {
    talkRuns[0].say("merge the docs branch");
    if ($("talkAct").disabled || $("talkAct").textContent !== "Send now") throw new Error("Send now is not offered");
    $("talkAct").click();
  });
  await expect(row(page, "merge the docs branch").locator(".spoken")).toHaveCount(1);
  await expect(status(page)).toHaveText(/Waiting for/);
  expect(await run(page, () => talkRuns[0].aborted)).toBe(true);
});

test("words that were not sent go to the message box when the talk ends, never sent; away from the Birebir they wait for the return", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  const bodies = [];
  await page.route("**/rooms/*/messages", async route => {
    if (route.request().method() !== "POST") return route.continue();
    bodies.push(route.request().postDataJSON());
    return route.fulfill({ status: 403, body: "this loca is paused" });
  });
  await startTalk(page);
  await speak(page, 0, "ship the fix");
  await expect(page.locator("#talkWords .talk-unsent")).toHaveText("Not sent: ship the fix");
  await page.locator("#audioCallEnd").click();
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#msg")).toHaveValue("ship the fix");
  await expect(page.locator("#feed .sysline", { hasText: "Talk ended: the words that were not sent are in the message box. Nothing was sent." })).toHaveCount(1);
  expect(bodies).toHaveLength(1);

  // Leaving the Birebir ends the talk; its words come back on the return.
  await page.locator("#msg").fill("");
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => runs(page)).toBe(2);
  await speak(page, 1, "tag the release");
  await expect(page.locator("#talkWords .talk-unsent")).toHaveText("Not sent: tag the release");
  const loca = unique("talk-away");
  expect((await request.post("/rooms", { headers: MASTER, data: { name: loca } })).ok()).toBeTruthy();
  await page.evaluate(room => joinRoom(room), loca);
  await expect(page.locator("#curRoom")).toHaveText(loca);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#msg")).toHaveValue("");
  await finished(page, name => openDm(name), who.name);
  await expect.poll(() => page.evaluate(room => state.room === room, who.room)).toBe(true);
  await expect(page.locator("#msg")).toHaveValue("tag the release");
  // The line is written once the Birebir's history is back in the feed.
  await expect(row(page, "tag the release")).toHaveCount(0);
  await expect(page.locator("#feed .sysline", { hasText: KEPT_LINE })).toHaveCount(1);
  expect(bodies).toHaveLength(2);
});

const KEPT_LINE = "Talk ended: the words that were not sent are in the message box. Nothing was sent.";
// A talk whose one send the server refuses: its words are kept as not sent.
async function refusedTalk(page, text) {
  const bodies = [];
  await page.route("**/rooms/*/messages", async route => {
    if (route.request().method() !== "POST") return route.continue();
    bodies.push(route.request().postDataJSON());
    return route.fulfill({ status: 403, body: "this loca is paused" });
  });
  await startTalk(page);
  await speak(page, 0, text);
  await expect(page.locator("#talkWords .talk-unsent")).toHaveText(`Not sent: ${text}`);
  return bodies;
}

test("kept words never land in another loca's message box: Birebir, then People, then a loca, then back", async ({ page, request }) => {
  await installFakes(page);
  const who = await birebir(page, request);
  const bodies = await refusedTalk(page, "rotate the keys");
  const loca = unique("talk-other");
  expect((await request.post("/rooms", { headers: MASTER, data: { name: loca } })).ok()).toBeTruthy();
  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await page.evaluate(room => joinRoom(room), loca);
  await expect(page.locator("#curRoom")).toHaveText(loca);
  await expect(page.locator("#msg")).toHaveValue("");
  await expect(page.locator("#feed .sysline", { hasText: KEPT_LINE })).toHaveCount(0);
  await finished(page, name => openDm(name), who.name);
  await expect.poll(() => page.evaluate(room => state.room === room, who.room)).toBe(true);
  await expect(page.locator("#msg")).toHaveValue("rotate the keys");
  await expect(page.locator("#feed .sysline", { hasText: KEPT_LINE })).toHaveCount(1);
  expect(bodies).toHaveLength(1);
});

test("kept words given back by the Chat tab write their line once, also across a reconnect", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  const bodies = await refusedTalk(page, "pin the version");
  // Every time the line is written into the feed, whatever clears it later.
  await page.evaluate(line => {
    window.keptLines = 0;
    new MutationObserver(records => {
      for (const record of records) for (const node of record.addedNodes) {
        if (node.classList?.contains("sysline") && node.textContent === line) window.keptLines += 1;
      }
    }).observe($("feed"), { childList: true });
  }, KEPT_LINE);
  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await page.evaluate(() => switchTab("chat"));
  await expect(page.locator("#msg")).toHaveValue("pin the version");
  await expect(page.locator("#feed .sysline", { hasText: KEPT_LINE })).toHaveCount(1);
  // A reconnect rebuilds the feed from the history: no second line.
  await run(page, () => { window.lostWs = state.ws; state.ws.close(); });
  await expect.poll(() => run(page, () => state.ws !== window.lostWs && state.ws?.readyState === 1 && $("feed").children.length > 0), { timeout: 10000 }).toBe(true);
  expect(await run(page, () => window.keptLines)).toBe(1);
  expect(bodies).toHaveLength(1);
});

test("Esc discards what was not sent and says so once; nothing goes to the message box", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  const bodies = await refusedTalk(page, "drop the table");
  await page.locator("#audioCallStatus").click();
  await page.keyboard.press("Escape");
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await expect(page.locator("#feed .sysline", { hasText: "Discarded what was not sent." })).toHaveCount(1);
  await expect(page.locator("#msg")).toHaveValue("");
  await expect(page.locator("#feed .sysline", { hasText: KEPT_LINE })).toHaveCount(0);
  expect(bodies).toHaveLength(1);
});

test("a talk survives Chat, then Files, then Chat in its Birebir, and starts on Files too", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  // Files is the same Birebir: the talk goes on, also past the events that
  // check where the person is.
  await page.locator("#tabFiles").click();
  await expect(page.locator("#filesPanel")).toBeVisible();
  await run(page, () => { for (const type of ["loca-members", "loca-dms"]) document.dispatchEvent(new CustomEvent(type)); });
  await expect(page.locator("#audioCallPanel")).toBeVisible();
  await expect(status(page)).toContainText("Listening");
  expect(await run(page, () => locaTalk.holds() && !talkRuns[0].aborted)).toBe(true);
  await page.locator("#tabChat").click();
  await expect(status(page)).toContainText("Listening");
  expect(await run(page, () => locaTalk.holds() && !talkRuns[0].aborted)).toBe(true);
  // End, then a talk started from the header phone while Files is open.
  await page.locator("#audioCallEnd").click();
  await expect(page.locator("#audioCallPanel")).toBeHidden();
  await page.locator("#tabFiles").click();
  await page.locator("#audioCallBtn").click();
  await expect.poll(() => runs(page)).toBe(2);
  await expect(status(page)).toContainText("Listening");
  await run(page, () => { for (const type of ["loca-members", "loca-dms"]) document.dispatchEvent(new CustomEvent(type)); });
  await expect(status(page)).toContainText("Listening");
  expect(await run(page, () => locaTalk.holds() && !talkRuns[1].aborted)).toBe(true);
});

test("a page lock ends the talk at once", async ({ page, request }) => {
  await installFakes(page);
  await birebir(page, request);
  await startTalk(page);
  await expect(status(page)).toContainText("Listening");
  // At once: not on whatever event happens to come next.
  expect(await run(page, () => { setLocked(true); return talkRuns[0].aborted === true && !locaTalk.holds(); })).toBe(true);
  await expect(page.locator("#audioCallPanel")).toBeHidden();
});

test("a talk that ends while it waits for its Web Lock lets the lock go", async ({ page, request }) => {
  await page.clock.install();
  await installFakes(page);
  const who = await birebir(page, request);
  // The lock is granted only when the test opens the gate.
  await run(page, () => {
    const request = navigator.locks.request.bind(navigator.locks);
    window.lockGate = new Promise(open => { window.openLockGate = open; });
    navigator.locks.request = (name, options, callback) => window.lockGate.then(() =>
      request(name, options, lock => { window.lockGranted = !!lock; return callback(lock); }));
  });
  await page.locator("#audioCallBtn").click();
  await expect(status(page)).toHaveText("Starting the microphone…");
  who.socket.close();
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(false);
  await page.clock.runFor(11000);
  await expect(status(page)).toHaveText(`@${who.name} left. Talk ended.`);
  await run(page, () => window.openLockGate());
  await expect.poll(() => run(page, () => window.lockGranted)).toBe(true);
  const held = () => run(page, async () => (await navigator.locks.query()).held.some(lock => lock.name.startsWith("loca-talk:")));
  await expect.poll(held).toBe(false);
  expect(await runs(page)).toBe(0);
});
