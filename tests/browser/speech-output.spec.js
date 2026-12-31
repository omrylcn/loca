const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { finished } = require("./support/finished");
const { closePagesAfterEach } = require("./support/pages");
const { personKnown, inLoca } = require("./support/ready");
closePagesAfterEach(test);
const MASTER = { "x-admin-token": "MASTER" };
let room, otherRoom, sockets;

// Deterministic browser synthesis stub. These are not real voice/device tests.
async function installSpeech(page, { unsupported = false, voices: given = null } = {}) {
  await page.addInitScript(({ unsupported, given }) => {
    localStorage.setItem("loca-gs-seen", "1");
    window.speechCalls = [];
    window.speechCancelCount = 0;
    const voices = given || [
      { voiceURI: "stub-tr", name: "Turkish local voice", lang: "tr-TR", localService: true },
      { voiceURI: "stub-en", name: "English online voice", lang: "en-US", localService: false },
    ];
    const synth = {
      getVoices: () => voices,
      addEventListener() {},
      resume() {},
      // A voice starts at once unless a case holds it back (speechHoldStart).
      speak(utterance) {
        window.speechCalls.push({ utterance, text: utterance.text, lang: utterance.lang, voice: utterance.voice?.voiceURI });
        if (!window.speechHoldStart) utterance.onstart?.();
      },
      cancel() {
        window.speechCancelCount++;
        window.speechCalls.at(-1)?.utterance.onerror?.({ error: "canceled" });
      },
    };
    Object.defineProperty(window, "speechSynthesis", { configurable: true, value: unsupported ? undefined : synth });
    Object.defineProperty(window, "SpeechSynthesisUtterance", {
      configurable: true, value: unsupported ? undefined : class { constructor(text) { this.text = text; } },
    });
  }, { unsupported, given });
}
// An agent at the table of `at`: the speaker shows only where one is.
async function agent(request, suffix = "a", at = room) {
  const name = `speak-${Date.now().toString(36)}-${suffix}`;
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  expect((await request.post(`/rooms/${at}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  const sessionResponse = await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } });
  expect(sessionResponse.ok(), await sessionResponse.text()).toBeTruthy();
  const { session_token: session } = await sessionResponse.json();
  const who = { name, session, socket: null, room: at };
  await connect(who);
  return who;
}
// The agent at the table (again): a socket of its session in `who.room`.
async function connect(who) {
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${encodeURIComponent(who.room)}&name=${who.name}&type=agent`, ["loca.v1", `loca.session.${who.session}`]);
  sockets.push(socket);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  who.socket = socket;
}
async function post(request, who, text) {
  const response = await request.post(`/rooms/${encodeURIComponent(who.room)}/messages`, {
    headers: { "x-session-token": who.session }, data: { sender: who.name, sender_type: "agent", text },
  });
  expect(response.ok(), await response.text()).toBeTruthy();
  return response.json();
}
async function signIn(page, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairing_code);
  // A message's menu offers Pin for everyone once the page has read who may.
  const pinRead = page.waitForResponse(answer => answer.url().endsWith(`/rooms/${room}/pin`));
  await page.evaluate(room => window.doConnect(room), room);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await inLoca(page, room);
  await (await pinRead).finished();
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await expect(page.locator("#speechBtn")).toBeVisible();
}
const row = (page, id) => page.locator(`#feed .row[data-id="${id}"]`);
// The bar's own read-aloud button: shown only while its message is read, as Stop.
const button = (page, id) => row(page, id).locator(".lineacts > [data-speech-id]");
const more = (page, id) => row(page, id).locator("[data-msg-more]");
// Listen is an item of the message's ⋯ menu (msgactions.js).
const menuListen = page => page.locator("#msgMenu [data-speech-id]");
// Listen is the action itself: it never opens the settings dialog.
async function listen(page, id) {
  await row(page, id).hover();
  await more(page, id).click();
  await menuListen(page).click();
  await expect(page.locator("#msgMenu")).toHaveCount(0);
  await expect(page.locator("#speechPanel")).toBeHidden();
}
// Another person, seated in the loca by an invitation, on the same page.
async function seatPerson(page, request) {
  const name = `listener-${Date.now().toString(36)}`;
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "user" } })).ok()).toBeTruthy();
  const { token } = await (await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name, kind: "user" } })).json();
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.evaluate(room => window.doConnect(room), room);
  await inLoca(page, room);
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  return page.evaluate(() => state.principalId);
}
async function enableAuto(page, who) {
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name && !!p.principal_id), who.name)).toBe(true);
  const principal = await page.evaluate(name => state.members.find(p => p.name === name).principal_id, who.name);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await page.locator(`[data-speech-agent="${principal}"]`).check();
  await page.locator("#speechAuto").check();
  await page.locator("#speechClose").click();
  return principal;
}
const count = page => page.evaluate(() => speechCalls.length);
const atTable = (page, who, present = true) => expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(present);
const choices = page => page.evaluate(() => localStorage.getItem("loca-speech-choices"));
const finish = page => page.evaluate(() => speechCalls.at(-1).utterance.onend?.());
// A long reply is spoken a few sentences at a time: end the pieces until
// the one that closes with `ending` is being said.
async function finishUntil(page, ending) {
  const said = () => page.evaluate(() => speechCalls.at(-1).text);
  for (let i = 0; i < 60 && !(await said()).endsWith(ending); i++) await finish(page);
  expect(await said()).toContain(ending);
}

test.beforeEach(async ({ request }, info) => {
  room = `speech-${Date.now().toString(36)}-${info.testId.slice(-5).replace(/[^a-z0-9]/gi, "a")}`;
  otherRoom = `${room}-other`;
  sockets = [];
  await provisionRooms(request, [room, otherRoom]);
});
test.afterEach(() => { for (const socket of sockets) socket.close(); });

test("reading is explicit by default, uses the selected voice/language, and Stop invalidates late callbacks", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const message = await post(request, who, "**Merhaba**, çalışıyorum.");
  await signIn(page, request);
  await expect(more(page, message.id)).toBeAttached();
  // Not reading: the bar has no read-aloud button, the menu has Listen.
  await expect(button(page, message.id)).toBeHidden();
  expect(await count(page)).toBe(0);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await expect(page.locator("#speechDisclosure")).toContainText("may send message text");
  await page.locator("#speechLanguage").selectOption("tr-TR");
  await page.locator("#speechVoice").selectOption("stub-tr");
  await page.screenshot({ path: test.info().outputPath("read-aloud-settings.png") });
  await page.locator("#speechClose").click();
  let posts = 0;
  page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
  await listen(page, message.id);
  // While it reads, Stop is on the bar, and in the menu.
  await expect(button(page, message.id)).toBeVisible();
  await expect(button(page, message.id)).toHaveText("■ Stop");
  await page.mouse.move(1, 1);
  for (const [look, file] of [["dark", "dark"], ["loca", "light"]]) {
    await page.evaluate(look => applyAppearance({ ...cachedAppearance(), theme: look }), look);
    await page.screenshot({ path: test.info().outputPath(`bar-reading-${file}.png`) });
  }
  await more(page, message.id).click();
  await expect(menuListen(page)).toHaveText("■ Stop");
  await page.keyboard.press("Escape");
  expect(await page.evaluate(() => ({ text: speechCalls[0].text, lang: speechCalls[0].lang, voice: speechCalls[0].voice })))
    .toEqual({ text: "Merhaba, çalışıyorum.", lang: "tr-TR", voice: "stub-tr" });
  await button(page, message.id).click();
  await expect(button(page, message.id)).toHaveText("▶ Listen");
  await expect(button(page, message.id)).toBeHidden();
  expect(await page.evaluate(() => speechCancelCount)).toBe(1);
  await finish(page);
  expect(await count(page)).toBe(1);
  expect(posts).toBe(0);
});

test("Listen reads at once; the first time, a note under the message names the speech service, once per person", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const first = await post(request, who, "private reply to read");
  const second = await post(request, who, "second reply to read");
  // Another person's mark on this device does not count for this one.
  await page.addInitScript(() => localStorage.setItem("loca-speech-notice", "pr_someone_else"));
  await signIn(page, request);
  // Deliberately do not open Read aloud settings before the message action.
  await listen(page, first.id);
  expect(await count(page)).toBe(1);
  expect(await page.evaluate(() => speechCalls[0].text)).toBe("private reply to read");
  await expect(button(page, first.id)).toHaveText("■ Stop");
  const firstNote = row(page, first.id).locator("[data-speech-note]");
  await expect(firstNote).toBeVisible();
  await expect(firstNote).toContainText("may send the message text");
  await page.screenshot({ path: test.info().outputPath("listen-first-note.png") });
  // Both people stay noticed: taking turns on a device shows it to neither again.
  const me = await page.evaluate(() => state.principalId);
  expect(await page.evaluate(() => JSON.parse(localStorage.getItem("loca-speech-notice")))).toEqual([me, "pr_someone_else"]);
  await finish(page);
  await listen(page, second.id);
  expect(await count(page)).toBe(2);
  await expect(row(page, second.id).locator("[data-speech-note]")).toBeHidden();
  // The notice stays in the settings dialog, which opens only from its own button.
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechPanel")).toBeVisible();
  await expect(page.locator("#speechDisclosure")).toContainText("may send message text");
  await page.screenshot({ path: test.info().outputPath("read-aloud-settings-panel.png") });
});

test("automatic reading and its agents are remembered per person and loca, through reload and a new sign-in; another person gets none", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const who = await agent(request);
  await signIn(page, request);
  const me = await page.evaluate(() => state.principalId);
  const principal = await enableAuto(page, who);
  const reopened = async () => {
    await page.locator("#speechBtn").click();
    await expect(page.locator("#speechAuto")).toBeChecked();
    await expect(page.locator(`[data-speech-agent="${principal}"]`)).toBeChecked();
    await page.locator("#speechClose").click();
  };
  // A reloaded page has not been used: what a real browser says then (the
  // test browser counts the harness's own input as use).
  await page.addInitScript(() => Object.defineProperty(navigator, "userActivation", {
    configurable: true, value: { hasBeenActive: false, isActive: false },
  }));
  await page.reload();
  await personKnown(page);
  // The remembered choice is this person's: it is there once the page knows who that is.
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await page.evaluate(room => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await atTable(page, who);
  // History is still never read; a new reply is, without asking again. A
  // reloaded page has not been used yet, so the browser would refuse to
  // speak: the reply waits for the next key press, and reading stays on.
  expect(await count(page)).toBe(0);
  const waiting = await post(request, who, "read after reload");
  await expect(row(page, waiting.id).locator("[data-speech-note]")).toContainText("click or press a key");
  expect(await count(page)).toBe(0);
  expect(await page.evaluate(() => $("speechAuto").checked)).toBe(true);
  await page.keyboard.press("Shift");
  await expect.poll(() => count(page)).toBe(1);
  expect(await page.evaluate(() => speechCalls[0].text)).toBe("read after reload");
  await finish(page);
  await reopened();
  // Another loca has its own choice; coming back restores this one.
  const there = await agent(request, "there", otherRoom);
  await page.evaluate(other => joinRoom(other), otherRoom);
  await expect(page.locator("#curRoom")).toHaveText(otherRoom);
  await atTable(page, there);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await page.locator("#speechClose").click();
  await page.evaluate(room => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(true);
  // Restored with its agent: the status does not ask to select one.
  await expect(page.locator("#speechStatus")).toHaveText("Automatic reading is on for the selected agents' new replies in this loca.");
  await reopened();
  // Signing out and in again as the same person keeps it.
  await page.evaluate(() => signOutHere());
  await signIn(page, request);
  expect(await page.evaluate(() => state.principalId)).toBe(me);
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(true);
  await reopened();
  // Another person on this device inherits nothing.
  await page.evaluate(() => signOutHere());
  const other = await seatPerson(page, request);
  expect(other).not.toBe(me);
  await expect.poll(() => page.evaluate(name => state.members.some(p => p.name === name), who.name)).toBe(true);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await expect(page.locator(`[data-speech-agent="${principal}"]`)).not.toBeChecked();
  await page.locator("#speechClose").click();
  const before = await count(page);
  const quiet = await post(request, who, "not for the other person");
  await expect(row(page, quiet.id)).toBeVisible();
  expect(await count(page)).toBe(before);
});

// What a real browser says of a page not yet used after loading (the test
// browser counts the harness's own input as use).
async function unusedAfterLoad(page) {
  await page.addInitScript(() => Object.defineProperty(navigator, "userActivation", {
    configurable: true, value: { hasBeenActive: false, isActive: false },
  }));
}
async function reloadInto(page, who) {
  await page.reload();
  await personKnown(page);
  // The remembered choice is this person's: it is there once the page knows who that is.
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await page.evaluate(room => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await atTable(page, who);
}

test("a reply waiting for the page to be used is read once by its own Listen, by pointer or Enter; another Listen reads first", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const who = await agent(request);
  await signIn(page, request);
  await enableAuto(page, who);
  await unusedAfterLoad(page);
  const waitFor = async text => {
    const reply = await post(request, who, text);
    await expect(row(page, reply.id).locator("[data-speech-note]")).toContainText("click or press a key");
    return reply;
  };
  // Pointer on the waiting reply's own Listen. A pointerdown alone (what a
  // touch gives first) does not count as using the page.
  await reloadInto(page, who);
  const first = await waitFor("waiting for a pointer");
  await page.evaluate(() => $("feed").dispatchEvent(new PointerEvent("pointerdown", { bubbles: true })));
  expect(await count(page)).toBe(0);
  await listen(page, first.id);
  await expect(button(page, first.id)).toHaveText("■ Stop");
  expect(await page.evaluate(() => speechCalls.map(call => call.text))).toEqual(["waiting for a pointer"]);
  await finish(page);
  // Enter on the waiting reply's own Listen: opening its menu and moving in
  // it by keyboard does not read the reply yet; Enter on Listen does.
  await reloadInto(page, who);
  const second = await waitFor("waiting for Enter");
  // The Master signed in here may also pin it for everyone, once the page has read that.
  await expect.poll(() => page.evaluate(id => locaPin.menuItemHtml({ id, sender: "" }), second.id)).toContain("Pin for everyone");
  await more(page, second.id).focus();
  await page.keyboard.press("Enter");
  await expect(page.locator("#msgMenu [data-pin]")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(page.locator("#msgMenu [data-loca-pin]")).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(menuListen(page)).toBeFocused();
  expect(await count(page)).toBe(0);
  await page.keyboard.press("Enter");
  await expect(button(page, second.id)).toHaveText("■ Stop");
  expect(await page.evaluate(() => speechCalls.map(call => call.text))).toEqual(["waiting for Enter"]);
  await finish(page);
  // Listen on another message: that one first, the waiting reply after it.
  await reloadInto(page, who);
  await waitFor("waiting behind a Listen");
  await listen(page, first.id);
  expect(await page.evaluate(() => speechCalls.map(call => call.text))).toEqual(["waiting for a pointer"]);
  await finish(page);
  await expect.poll(() => count(page)).toBe(2);
  expect(await page.evaluate(() => speechCalls.at(-1).text)).toBe("waiting behind a Listen");
});

test("entering a loca counts as using its choice: the cap drops the loca least recently entered", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  await signIn(page, request);
  await enableAuto(page, who);
  // Forty-nine other locas, each used more recently than this one.
  await page.evaluate(() => {
    const map = JSON.parse(localStorage.getItem("loca-speech-choices"));
    for (const entry of Object.values(map)) entry.at = 0;
    for (let i = 1; i <= 49; i++) map[`old${i}`] = { auto: false, agents: [], at: i };
    localStorage.setItem("loca-speech-choices", JSON.stringify(map));
  });
  await page.evaluate(other => joinRoom(other), otherRoom);
  await expect(page.locator("#curRoom")).toHaveText(otherRoom);
  await page.evaluate(room => joinRoom(room), room);
  await atTable(page, who);
  // A fifty-first loca's choice now pushes out the oldest of the others.
  const there = await agent(request, "there", otherRoom);
  await page.evaluate(other => joinRoom(other), otherRoom);
  await expect(page.locator("#curRoom")).toHaveText(otherRoom);
  await atTable(page, there);
  await page.locator("#speechBtn").click();
  await page.locator("#speechAuto").check();
  await page.locator("#speechClose").click();
  const map = JSON.parse(await choices(page));
  expect(Object.keys(map)).toHaveLength(50);
  expect(Object.keys(map)).not.toContain("old1");
  expect(Object.values(map).filter(entry => entry.agents.length)).toHaveLength(1);
});

test("an agent that is away stays chosen: only unticking removes it, and a loca with nobody connected erases nothing", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const a = await agent(request, "a");
  const b = await agent(request, "b");
  await signIn(page, request);
  const principalA = await enableAuto(page, a);
  const principalB = await page.evaluate(name => state.members.find(p => p.name === name).principal_id, b.name);
  // A goes away; the choice is written while it is away.
  a.socket.close();
  await atTable(page, a, false);
  await page.locator("#speechBtn").click();
  await page.locator(`[data-speech-agent="${principalB}"]`).check();
  await page.locator("#speechClose").click();
  // Nobody is connected; reading is switched off and on again.
  b.socket.close();
  await atTable(page, b, false);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAgents")).toContainText("No verified agents");
  await page.locator("#speechAuto").uncheck();
  await page.locator("#speechAuto").check();
  await page.locator("#speechClose").click();
  await page.reload();
  await personKnown(page);
  // The remembered choice is this person's: it is there once the page knows who that is.
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await page.evaluate(room => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await connect(a);
  await atTable(page, a);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).toBeChecked();
  await expect(page.locator(`[data-speech-agent="${principalA}"]`)).toBeChecked();
  await page.locator("#speechClose").click();
  await post(request, a, "A is back and read");
  await expect.poll(() => count(page)).toBe(1);
  expect(await page.evaluate(() => speechCalls[0].text)).toBe("A is back and read");
  await finish(page);
  // Unticking is what removes it.
  await page.locator("#speechBtn").click();
  await page.locator(`[data-speech-agent="${principalA}"]`).uncheck();
  await page.locator("#speechClose").click();
  await post(request, a, "A is no longer chosen");
  await page.waitForTimeout(300);
  expect(await count(page)).toBe(1);
  await connect(b);
  await atTable(page, b);
  await page.locator("#speechBtn").click();
  await expect(page.locator(`[data-speech-agent="${principalB}"]`)).toBeChecked();
  await expect(page.locator(`[data-speech-agent="${principalA}"]`)).not.toBeChecked();
});

test("the choices are one item of hashed keys, at most fifty, with no loca name in it", async ({ page, request }) => {
  await installSpeech(page);
  // Sixty older entries from other locas.
  await page.addInitScript(() => {
    if (localStorage.getItem("loca-speech-choices")) return;
    const old = {};
    for (let i = 1; i <= 60; i++) old[`old${i}`] = { auto: true, agents: [], at: i };
    localStorage.setItem("loca-speech-choices", JSON.stringify(old));
  });
  const who = await agent(request);
  await signIn(page, request);
  await enableAuto(page, who);
  const raw = await choices(page);
  expect(raw).not.toContain(room);
  const map = JSON.parse(raw);
  expect(Object.keys(map)).toHaveLength(50);
  // The oldest went; this loca's choice is in.
  expect(Object.keys(map)).not.toContain("old11");
  expect(Object.keys(map)).toContain("old12");
  expect(Object.values(map).filter(entry => entry.agents.length)).toHaveLength(1);
  expect(await page.evaluate(() => Object.keys(localStorage).filter(key => key.startsWith("loca-speech-reading")))).toEqual([]);
});

for (const [kind, value] of [["corrupted", "{not json"], ["foreign", "[1,2,3]"], ["foreign entries", '{"x":"y","z":{"auto":"yes"}}']]) {
  test(`${kind} remembered choices leave the page working with nothing remembered`, async ({ page, request }) => {
    await installSpeech(page);
    await page.addInitScript(value => localStorage.setItem("loca-speech-choices", value), value);
    const who = await agent(request);
    const message = await post(request, who, "still readable");
    await signIn(page, request);
    await page.locator("#speechBtn").click();
    await expect(page.locator("#speechAuto")).not.toBeChecked();
    await page.locator("#speechClose").click();
    await listen(page, message.id);
    expect(await count(page)).toBe(1);
    await finish(page);
    await enableAuto(page, who);
    const map = JSON.parse(await choices(page));
    expect(Object.values(map)).toHaveLength(1);
  });
}

test("unavailable storage leaves read-aloud working and remembers nothing", async ({ page, request }) => {
  await installSpeech(page);
  await page.addInitScript(() => {
    const get = Storage.prototype.getItem, set = Storage.prototype.setItem;
    const refused = key => /^loca-(speech|voice)/.test(String(key));
    Storage.prototype.getItem = function (key) { if (refused(key)) throw new DOMException("denied", "SecurityError"); return get.call(this, key); };
    Storage.prototype.setItem = function (key, value) { if (refused(key)) throw new DOMException("denied", "SecurityError"); return set.call(this, key, value); };
  });
  const who = await agent(request);
  const message = await post(request, who, "read without storage");
  await signIn(page, request);
  await listen(page, message.id);
  expect(await count(page)).toBe(1);
  await expect(row(page, message.id).locator("[data-speech-note]")).toContainText("may send the message text");
  await finish(page);
  await enableAuto(page, who);
  await post(request, who, "read in this visit");
  await expect.poll(() => count(page)).toBe(2);
  await finish(page);
  await page.reload();
  await personKnown(page);
  // The remembered choice is this person's: it is there once the page knows who that is.
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await page.evaluate(room => joinRoom(room), room);
  await atTable(page, who);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
});

test("the speech note counts as shown only once a voice started, and an error comes after it", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const first = await post(request, who, "first try fails");
  const second = await post(request, who, "second reply");
  await signIn(page, request);
  await page.evaluate(() => { window.speechHoldStart = true; });
  await listen(page, first.id);
  await page.evaluate(() => speechCalls[0].utterance.onerror({ error: "network" }));
  const note = row(page, first.id).locator("[data-speech-note]");
  await expect(note).toContainText("may send the message text");
  await expect(note).toContainText("could not connect");
  expect(await page.evaluate(() => localStorage.getItem("loca-speech-notice"))).toBeNull();
  await page.evaluate(() => { window.speechHoldStart = false; });
  await listen(page, first.id);
  await expect(note).toContainText("may send the message text");
  await finish(page);
  await listen(page, second.id);
  await expect(row(page, second.id).locator("[data-speech-note]")).toBeHidden();
});

test("Listen in a direct message reads at once, and its automatic reading is remembered there", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  await signIn(page, request);
  await finished(page, name => openDm(name), who.name);
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
  const dm = await page.evaluate(() => state.room);
  const direct = { ...who, room: dm };
  await connect(direct);
  await atTable(page, direct);
  const message = await post(request, direct, "said in private");
  await listen(page, message.id);
  expect(await page.evaluate(() => speechCalls.at(-1).text)).toBe("said in private");
  await finish(page);
  await enableAuto(page, direct);
  await page.evaluate(other => joinRoom(other), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await page.evaluate(dm => joinRoom(dm), dm);
  await atTable(page, direct);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).toBeChecked();
});

test("Listen during an audio call explains itself and reads nothing", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const message = await post(request, who, "not during a call");
  await signIn(page, request);
  // The call itself is audio-calls.spec.js's; here only its "busy" answer.
  await page.evaluate(() => { window.locaAudioCall = { ...window.locaAudioCall, busy: () => true }; });
  await listen(page, message.id);
  await expect(row(page, message.id).locator("[data-speech-note]")).toContainText("End the audio call");
  expect(await count(page)).toBe(0);
});

test("only selected verified agents' new live replies auto-read; history, namesakes and duplicates do not", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const other = await agent(request, "b");
  const old = await post(request, who, "history stays quiet");
  await signIn(page, request);
  const principal = await enableAuto(page, who);
  await page.evaluate(({ old, room }) => {
    onFrame({ t: "history", messages: [{ ...old, id: old.id + 1000000, room, text: "late history stays quiet" }] });
    onFrame({ t: "msg", message: { ...old, id: old.id + 1000001, room, sender_principal: undefined, text: "same label, no verified writer" } });
    onFrame({ t: "msg", message: { ...old, id: old.id + 1000002, room, sender_principal: "pr_unknown", text: "same label, different principal" } });
  }, { old, room });
  await post(request, other, "unselected agent stays quiet");
  expect(await count(page)).toBe(0);
  const live = await post(request, who, "new selected reply");
  await expect.poll(() => count(page)).toBe(1);
  expect(live.sender_principal).toBe(principal);
  expect(await page.evaluate(() => speechCalls[0].text)).toBe("new selected reply");
  await page.evaluate(message => onFrame({ t: "msg", message }), live);
  await finish(page);
  expect(await count(page)).toBe(1);
});

test("reading bounds long replies and the queue, and explicitly shows skipped/shortened messages", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  await signIn(page, request);
  await enableAuto(page, who);
  const sentences = Array.from({ length: 90 }, (_, i) => `This is the long reply, sentence ${i + 1}.`);
  const long = await post(request, who, sentences.join(" "));
  await expect.poll(() => count(page)).toBe(1);
  const second = await post(request, who, "queued second");
  await post(request, who, "queued third");
  const skipped = await post(request, who, "queue overflow");
  await expect(row(page, long.id).locator("[data-speech-note]")).toContainText("first 2,000 characters");
  expect(await page.evaluate(() => speechCalls[0].text)).toMatch(/^This is the long reply, sentence 1\. This is .* sentence \d+\.$/);
  await expect(row(page, skipped.id).locator("[data-speech-note]")).toContainText("queue is full");
  // The reply is handed to the voice a few whole sentences at a time, stops
  // at a sentence end within the limit, and says where the rest is.
  await finishUntil(page, "More in chat.");
  const spoken = await page.evaluate(() => speechCalls.map(call => call.text));
  expect(spoken.length).toBeGreaterThan(10);
  expect(spoken.every(text => text.length <= 160 && /[.]$/.test(text))).toBe(true);
  expect(spoken.join(" ").length).toBeLessThanOrEqual(2000 + " More in chat.".length);
  expect(spoken.join(" ")).toMatch(/^This is the long reply, sentence 1\. .* sentence \d+\. More in chat\.$/);
  const said = spoken.length;
  await finish(page);
  await expect.poll(() => count(page)).toBe(said + 1);
  expect(await page.evaluate(() => speechCalls.at(-1).text)).toBe("queued second");
  await button(page, second.id).click();
  await finish(page);
  expect(await count(page)).toBe(said + 1);
});

test("code, tables, quotations and links are not spelled out, and a message is read in its own language", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const turkish = await post(request, who, [
    "Kapı **yeşil**, sürüm hazır.", "", "```bash", "cargo test --workspace", "```", "",
    "| ad | durum |", "|---|---|", "| kapı | yeşil |", "", "> eski bir alıntı", "",
    "Ayrıntı: https://example.com/a/very/long/path?x=1 ve [sürüm notları](https://example.com/notes).",
  ].join("\n"));
  const english = await post(request, who, "The gate is green and the release is ready.");
  await signIn(page, request);
  await listen(page, turkish.id);
  expect(await page.evaluate(() => speechCalls.map(call => [call.text, call.lang, call.voice]))).toEqual([
    ["Kapı yeşil, sürüm hazır. kod bloğu, sohbette. Ayrıntı: bağlantı ve sürüm notları.", "tr-TR", "stub-tr"],
  ]);
  await finish(page);
  await expect(button(page, turkish.id)).toHaveText("▶ Listen");
  await listen(page, english.id);
  expect(await page.evaluate(() => [speechCalls.at(-1).lang, speechCalls.at(-1).voice])).toEqual(["en-US", "stub-en"]);
});

test("a chosen voice reads the messages of its own language and no others", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const turkish = await post(request, who, "Sürüm hazır, kapı yeşil.");
  const english = await post(request, who, "Ömer, the gate is green and the release is done.");
  await signIn(page, request);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechLanguage")).toHaveValue("");
  await page.locator("#speechVoice").selectOption("stub-en");
  await page.locator("#speechClose").click();
  await listen(page, english.id);
  expect(await page.evaluate(() => [speechCalls.at(-1).lang, speechCalls.at(-1).voice])).toEqual(["en-US", "stub-en"]);
  await finish(page);
  await listen(page, turkish.id);
  expect(await page.evaluate(() => [speechCalls.at(-1).lang, speechCalls.at(-1).voice])).toEqual(["tr-TR", "stub-tr"]);
});

test("a message in a language this browser has no voice for is not read with another language's voice", async ({ page, request }) => {
  await installSpeech(page, { voices: [{ voiceURI: "stub-de", name: "German voice", lang: "de-DE", localService: false }] });
  const who = await agent(request);
  const message = await post(request, who, "Sürüm hazır, kapı yeşil.");
  await signIn(page, request);
  await listen(page, message.id);
  expect(await count(page)).toBe(0);
  await expect(row(page, message.id).locator("[data-speech-note]")).toContainText("no Turkish voice");
  await expect(button(page, message.id)).toHaveText("▶ Listen");
  await page.locator("#speechBtn").click();
  await page.locator("#speechLanguage").selectOption("tr-TR");
  await expect(page.locator("#speechVoiceHint")).toContainText("no Turkish voice");
});

test("the language, voice and whom to read are remembered in this browser; Listen does not ask again", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const message = await post(request, who, "remember my voice");
  await signIn(page, request);
  await enableAuto(page, who);
  await page.locator("#speechBtn").click();
  await page.locator("#speechLanguage").selectOption("en-US");
  await page.locator("#speechVoice").selectOption("stub-en");
  await page.locator("#speechClose").click();
  await page.evaluate(other => joinRoom(other), otherRoom);
  await expect(page.locator("#curRoom")).toHaveText(otherRoom);
  await page.evaluate(room => joinRoom(room), room);
  await expect(row(page, message.id)).toBeVisible();
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechLanguage")).toHaveValue("en-US");
  await expect(page.locator("#speechVoice")).toHaveValue("stub-en");
  await expect(page.locator("#speechAuto")).toBeChecked();
  await expect(page.locator("#speechAgents input:checked")).toHaveCount(1);
  await page.locator("#speechClose").click();
  await listen(page, message.id);
  expect(await page.evaluate(() => speechCalls.at(-1).voice)).toBe("stub-en");
});

test("room, identity, other-view and sign-out changes cancel output and discard old queues; a hidden tab does not", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const who = await agent(request);
  const message = await post(request, who, "manual lifecycle reply");
  await signIn(page, request);
  await listen(page, message.id);
  await page.evaluate(() => switchTab("people"));
  await expect.poll(() => page.evaluate(() => speechCancelCount)).toBe(1);
  await finish(page);
  await page.evaluate(() => switchTab("chat"));
  await listen(page, message.id);
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  // A reply is read so that its reader can look elsewhere: hiding the tab
  // neither stops this reading nor drops what arrives meanwhile.
  expect(await page.evaluate(() => speechCancelCount)).toBe(1);
  await expect(button(page, message.id)).toHaveText("■ Stop");
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await page.evaluate(() => moveBuildingOn());
  expect(await page.evaluate(() => speechCancelCount)).toBe(2);
  await enableAuto(page, who);
  await post(request, who, "live before leaving");
  await expect.poll(() => count(page)).toBe(3);
  await post(request, who, "queued before leaving");
  const there = await agent(request, "there", otherRoom);
  await page.evaluate(other => joinRoom(other), otherRoom);
  await expect(page.locator("#curRoom")).toHaveText(otherRoom);
  expect(await page.evaluate(() => speechCancelCount)).toBe(3);
  await finish(page);
  expect(await count(page)).toBe(3);
  await atTable(page, there);
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await page.locator("#speechClose").click();
  await page.evaluate(room => joinRoom(room), room);
  await expect(row(page, message.id)).toBeVisible();
  await listen(page, message.id);
  await page.evaluate(() => signOutHere());
  expect(await page.evaluate(() => speechCancelCount)).toBe(4);
  await finish(page);
  expect(await count(page)).toBe(4);
});

test("automatic reading stays quiet during dictation and explicit Listen stops the microphone first", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  await signIn(page, request);
  await enableAuto(page, who);
  await page.evaluate(() => $("voiceBtn").classList.add("listening"));
  const message = await post(request, who, "keep the microphone quiet");
  await expect(row(page, message.id)).toBeVisible();
  expect(await count(page)).toBe(0);
  await listen(page, message.id);
  await expect(page.locator("#voiceBtn")).not.toHaveClass(/listening/);
  expect(await count(page)).toBe(1);
});

test("unsupported synthesis explains the limitation and browser failures permit a deliberate retry", async ({ browser, request }) => {
  const who = await agent(request);
  const message = await post(request, who, "available as text");
  const unsupportedContext = await browser.newContext();
  const unsupported = await unsupportedContext.newPage();
  await installSpeech(unsupported, { unsupported: true });
  await signIn(unsupported, request);
  await listen(unsupported, message.id);
  // The explanation is a note under the message, not the dialog.
  await expect(row(unsupported, message.id).locator("[data-speech-note]")).toContainText("does not support reading aloud");
  await unsupported.locator("#speechBtn").click();
  await expect(unsupported.locator("#speechStatus")).toContainText("does not support reading aloud");
  await expect(unsupported.locator("#speechAuto")).toBeDisabled();
  await expect(row(unsupported, message.id)).toContainText("available as text");
  await unsupportedContext.close();

  const context = await browser.newContext();
  const page = await context.newPage();
  await installSpeech(page);
  await signIn(page, request);
  await enableAuto(page, who);
  const failure = await post(request, who, "browser may reject this");
  await expect.poll(() => count(page)).toBe(1);
  // Refused once until the page is used: reading stays on, the reply waits
  // under its note and is read at the next key press.
  await page.evaluate(() => speechCalls[0].utterance.onerror({ error: "not-allowed" }));
  await expect(row(page, failure.id).locator("[data-speech-note]")).toContainText("click or press a key");
  expect(await page.evaluate(() => $("speechAuto").checked)).toBe(true);
  expect(await count(page)).toBe(1);
  await page.keyboard.press("Shift");
  await expect.poll(() => count(page)).toBe(2);
  expect(await page.evaluate(() => speechCalls[1].text)).toBe("browser may reject this");
  await finish(page);
  await expect(button(page, failure.id)).toHaveText("▶ Listen");
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).toBeChecked();
  await context.close();
});

test("during a meeting nothing is read aloud: Listen says why, automatic reading waits until the meeting is left", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const message = await post(request, who, "not during a meeting");
  await signIn(page, request);
  await enableAuto(page, who);
  // The meeting itself is meeting.spec.js's; here only its "seated" answer.
  await page.evaluate(() => { window.seatedNow = true; locaMeeting.seated = () => window.seatedNow; });
  await listen(page, message.id);
  await expect(row(page, message.id).locator("[data-speech-note]")).toContainText("Leave the meeting before reading aloud.");
  await post(request, who, "a private reply during the meeting");
  const marker = await post(request, who, "and another");
  await expect(row(page, marker.id)).toBeVisible();
  expect(await count(page)).toBe(0);
  await page.evaluate(() => { window.seatedNow = false; });
  await post(request, who, "after the meeting");
  await expect.poll(() => count(page)).toBe(1);
  expect(await page.evaluate(() => speechCalls[0].text)).toBe("after the meeting");
});
