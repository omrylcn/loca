const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { finished } = require("./support/finished");

const MASTER = { "x-admin-token": "MASTER" };
let ROOM;

// This is a deterministic speech-service stub, not a microphone/device test.
// `graceful` adds the real engines' stop(): it settles what was being heard
// (`pending`) as a last result and then ends, where abort() discards it.
// `asks`: the browser first asks for the microphone; listening starts only
// at allow() (or fails at fail("not-allowed")).
async function installSpeech(page, { unsupported = false, prefixed = false, graceful = false, asks = false } = {}) {
  await page.addInitScript(({ unsupported, prefixed, graceful, asks }) => {
    localStorage.setItem("loca-gs-seen", "1");
    window.speechRuns = [];
    class SpeechStub {
      constructor() { this.aborted = false; window.speechRuns.push(this); }
      start() { this.started = true; if (!asks) this.onstart?.(); }
      allow() { this.onstart?.(); }
      abort() { this.aborted = true; this.onend?.(); }
      // `index` is the phrase's place in the session: a later phrase has a later one.
      result(text, final = true, index = 0) {
        const result = [{ transcript: text }];
        result.isFinal = final;
        const results = [];
        results[index] = result;
        this.onresult?.({ resultIndex: index, results });
      }
      fail(error) { this.onerror?.({ error }); }
    }
    if (graceful) {
      SpeechStub.prototype.stop = function () {
        this.stopped = true;
        if (this.pending) this.result(this.pending, true, this.pendingIndex || 0);
        if (!this.hangs) this.onend?.();
      };
    }
    Object.defineProperty(window, "SpeechRecognition", { configurable: true, value: unsupported || prefixed ? undefined : SpeechStub });
    Object.defineProperty(window, "webkitSpeechRecognition", { configurable: true, value: unsupported ? undefined : SpeechStub });
  }, { unsupported, prefixed, graceful, asks });
}

async function seated(page, request) {
  const name = `voice-${Date.now().toString(36)}`;
  await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  const { token } = await (await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name, kind: "user" } })).json();
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.evaluate(room => window.doConnect(room), ROOM);
  await expect(page.locator("#curRoom")).toHaveText(ROOM);
  await expect(page.locator("#composer")).toBeVisible();
}

// Press the microphone for longer than a tap; `during` runs while it is down.
async function holdButton(page, during) {
  const box = await page.locator("#voiceBtn").boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.waitForTimeout(450);
  if (during) await during();
  await page.mouse.up();
}
const noticed = page => page.evaluate(() => JSON.parse(localStorage.getItem("loca-voice-notice") || "[]"));

async function listen(page) {
  await page.locator("#voiceSettingsBtn").click();
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceStatus")).toContainText("Listening…");
}

async function recipient(request, prefix, room = ROOM) {
  const name = `${prefix}-${Date.now().toString(36)}`;
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": token }, data: { name, kind: "agent" },
  })).json();
  const headers = { "x-session-token": session.session_token };
  const profile = await (await request.get("/profile", { headers })).json();
  expect((await request.put("/profile/card", { headers, data: { full_name: "Ömer Yılmaz" } })).ok()).toBeTruthy();
  const base = new URL(test.info().project.use.baseURL);
  // At a table (again): a socket of the same session, by default in its loca.
  const join = async (at = room) => {
    const socket = new WebSocket(`ws://${base.host}/ws?room=${encodeURIComponent(at)}&name=${name}&type=agent`,
      ["loca.v1", `loca.session.${session.session_token}`]);
    const frames = [];
    socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
    await expect.poll(() => frames.includes("history")).toBe(true);
    return socket;
  };
  const who = { name, id: profile.principal.id, socket: await join() };
  who.rejoin = async at => { who.socket = await join(at); };
  return who;
}

// The Master, signed in by a pairing code: the same person again after a
// sign-out, which an invitation's seat is not.
async function signIn(page, request, room = ROOM) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairing_code);
  await page.evaluate(room => window.doConnect(room), room);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await sit(page);
  return page.evaluate(() => state.principalId);
}
// The Master watches a loca from the door until taking a seat there.
async function sit(page) {
  const seat = page.getByRole("button", { name: "Take a seat", exact: true });
  await expect.poll(async () => await seat.isVisible() || await page.locator("#msg").isEnabled()).toBe(true);
  if (await seat.isVisible()) await seat.click();
  await expect(page.locator("#msg")).toBeEnabled();
}
async function enter(page, room) {
  await page.evaluate(room => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(new RegExp(`^${room}$`, "i"));
  await expect(page.locator("#composer")).toBeVisible();
  await sit(page);
}
async function reloadInto(page, room = ROOM) {
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  // The remembered choice is this person's: it is there once the page knows who that is.
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await enter(page, room);
}
const atTable = (page, who, present = true) =>
  expect.poll(() => page.evaluate(id => state.members.some(m => m.principal_id === id), who.id)).toBe(present);
// The loca's roster as the page hears it. From `says(change)` on, every
// members frame the server sends is changed before the page reads it, and
// one changed frame goes out at once: a frame of the page's own join that
// lands late cannot put back whom a test took off the table. Set up before
// the page connects.
async function roster(page) {
  let change = null;
  let latest = null;   // the newest table socket and the last roster the server sent on it
  await page.routeWebSocket(/\/ws\?room=/, ws => {
    const server = ws.connectToServer();
    const line = { ws, members: null };
    latest = line;
    server.onMessage(message => {
      let frame = null;
      try { frame = JSON.parse(message); } catch (e) { frame = null; }
      if (frame?.t === "members") {
        line.members = frame.members;
        if (change) message = JSON.stringify({ ...frame, members: change(frame.members) });
      }
      ws.send(message);
    });
  });
  return {
    async says(next) {
      change = next;
      expect(latest?.members, "the page has heard its roster").toBeTruthy();
      latest.ws.send(JSON.stringify({ t: "members", members: next(latest.members) }));
    },
  };
}
// `who` replaced at the table by a namesake with another identity.
const namesake = (who, id, name = who.name) =>
  members => members.map(m => m.principal_id === who.id ? { name, type: "agent", principal_id: id } : m);
const hears = (page, id) =>
  expect.poll(() => page.evaluate(id => state.members.some(m => m.principal_id === id), id)).toBe(true);
// One tap of the microphone, one settled phrase, then stop: the draft it
// leaves. Nothing about recipients is shown or asked on the way.
async function dictate(page, words) {
  const runs = await page.evaluate(() => speechRuns.length);
  await page.locator("#voiceBtn").click();
  await expect.poll(() => page.evaluate(() => speechRuns.length)).toBe(runs + 1);
  await expect(page.locator("#voicePanel")).toBeHidden();
  await page.evaluate(words => speechRuns.at(-1).result(words), words);
  await page.keyboard.press("Escape");
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "false");
  return page.locator("#msg").inputValue();
}
async function choose(page, who) {
  await page.locator("#voiceSettingsBtn").click();
  await page.locator(`#voiceRecipientList input[value="${who.id}"]`).check();
  await page.locator("#voiceClose").click();
  await page.locator("#msg").fill("");
}
async function sendDraft(page) {
  const response = page.waitForResponse(r => r.request().method() === "POST" && /\/messages$/.test(r.url()));
  await page.locator("#sendBtn").click();
  const posted = await response;
  expect(posted.ok(), await posted.text()).toBeTruthy();
  await expect(page.locator("#msg")).toHaveValue("");
  return (await posted.json()).text;
}
const remembered = page => page.evaluate(() => Object.values(JSON.parse(localStorage.getItem("loca-speech-choices") || "{}")));

test.beforeEach(async ({ request }) => {
  // Seats survive browser closure: each case needs its own room rather than
  // exhausting the seven seats while unrelated speech cases run.
  ROOM = `voice-input-${Date.now().toString(36)}`;
  await provisionRooms(request, [ROOM]);
});

test("the first microphone tap listens at once, with the service notice once in the strip; settings stay separate and nothing sends", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  let posts = 0;
  page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
  // Another person's mark on this device does not count for this one.
  await page.evaluate(() => localStorage.setItem("loca-voice-notice", "pr_someone_else"));
  // The settings chevron's arrow stays inside the microphone's group, on
  // the microphone's right.
  const placed = await page.evaluate(() => {
    const group = document.querySelector(".composer .voicegroup").getBoundingClientRect();
    const arrow = document.querySelector("#voiceSettingsBtn svg").getBoundingClientRect();
    const mic = document.querySelector("#voiceBtn").getBoundingClientRect();
    return { inside: arrow.left >= group.left && arrow.right <= group.right, right: arrow.left >= mic.right };
  });
  expect(placed).toEqual({ inside: true, right: true });
  await page.locator("#voiceBtn").click();
  await expect.poll(() => page.evaluate(() => speechRuns.length)).toBe(1);
  // No panel, no language question, nothing about recipients.
  await expect(page.locator("#voicePanel")).toBeHidden();
  await expect(page.locator("#voiceRecipients")).toBeHidden();
  expect(await page.evaluate(() => speechRuns[0].lang === navigator.language)).toBe(true);
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#voiceLive")).toContainText("Listening");
  await expect(page.locator("#voiceLive")).toContainText("may send audio");
  await page.screenshot({ path: test.info().outputPath("microphone-first-tap.png") });
  await page.evaluate(() => { speechRuns[0].pending = "Tek dokunuşla çalışıyorum"; });
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#msg")).toHaveValue("Tek dokunuşla çalışıyorum");
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "false");
  // Shown once: the next tap only listens.
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLive")).toContainText("Listening");
  await expect(page.locator("#voiceLive")).not.toContainText("may send audio");
  await page.keyboard.press("Escape");
  await page.locator("#voiceSettingsBtn").click();
  await expect(page.locator("#voicePanel")).toBeVisible();
  await expect(page.locator("#voiceDisclosure")).toContainText("may send audio");
  await page.locator("#voiceLanguage").selectOption("tr-TR");
  await page.screenshot({ path: test.info().outputPath("microphone-settings-panel.png") });
  await page.locator("#voiceClose").click();
  await page.locator("#voiceBtn").click();
  expect(await page.evaluate(() => speechRuns[2].lang)).toBe("tr-TR");
  await page.keyboard.press("Escape");
  expect(await page.evaluate(() => speechRuns[2].aborted)).toBe(true);
  await expect(page.locator("#msg")).toHaveValue("Tek dokunuşla çalışıyorum");
  expect(posts).toBe(0);
});

test("dictation is explicit, inserts final Turkish text at the caret, and never sends commands", async ({ page, request }) => {
  await installSpeech(page);
  await seated(page, request);
  let posts = 0;
  page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
  await page.locator("#msg").fill("Before after");
  await page.locator("#msg").evaluate(input => input.setSelectionRange(7, 7));
  await page.locator("#voiceSettingsBtn").click();
  await expect(page.locator("#voiceDisclosure")).toBeVisible();
  await expect(page.locator("#voiceDisclosure")).toContainText("may send audio");
  expect(await page.evaluate(() => speechRuns.length)).toBe(0);
  await page.locator("#voiceLanguage").selectOption("tr-TR");
  await page.locator("#voiceStart").click();
  expect(await page.evaluate(() => speechRuns[0].lang)).toBe("tr-TR");
  await page.evaluate(() => speechRuns[0].result("çalışıyorum", false));
  await expect(page.locator("#msg")).toHaveValue("Before after");
  await page.evaluate(() => speechRuns[0].result("çalışıyorum /stop"));
  await expect(page.locator("#msg")).toHaveValue("Before çalışıyorum /stop after");
  // Repeated cumulative result events must not duplicate final text.
  await page.evaluate(() => speechRuns[0].result("çalışıyorum /stop"));
  await expect(page.locator("#msg")).toHaveValue("Before çalışıyorum /stop after");
  expect(posts).toBe(0);
  await page.locator("#voiceStart").click();
  expect(await page.evaluate(() => speechRuns[0].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[0].result("late words"));
  await expect(page.locator("#msg")).toHaveValue("Before çalışıyorum /stop after");
});

test("prefixed browser API works and uses the browser language by default", async ({ page, request }) => {
  await installSpeech(page, { prefixed: true });
  await seated(page, request);
  await page.locator("#msg").fill("replace this");
  await page.locator("#msg").evaluate(input => input.setSelectionRange(8, 12));
  await listen(page);
  expect(await page.evaluate(() => speechRuns[0].lang === navigator.language)).toBe(true);
  await page.evaluate(() => speechRuns[0].result("that"));
  await expect(page.locator("#msg")).toHaveValue("replace that");
  await page.evaluate(() => speechRuns[0].onend());
  await expect(page.locator("#voiceStart")).toHaveText("Start listening");
  await expect(page.locator("#voiceStatus")).toContainText("Listening ended");
});

test("unsupported browsers explain the limitation and retain ordinary text entry", async ({ page, request }) => {
  await installSpeech(page, { unsupported: true });
  await seated(page, request);
  // The tap explains it in the strip; the panel opens only from settings.
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voicePanel")).toBeHidden();
  await expect(page.locator("#voiceLive")).toContainText("does not support voice typing");
  await page.locator("#voiceSettingsBtn").click();
  await expect(page.locator("#voiceStatus")).toContainText("does not support voice typing");
  await expect(page.locator("#voiceStart")).toBeDisabled();
  await page.locator("#msg").fill("Typed without speech");
  await page.locator("#sendBtn").click();
  await expect(page.locator("#feed .row[data-id]", { hasText: "Typed without speech" })).toBeVisible();
});

test("permission and network failures stop recording and allow a deliberate retry", async ({ page, request }) => {
  await installSpeech(page);
  await seated(page, request);
  await page.locator("#msg").fill("my draft");
  await listen(page);
  await page.evaluate(() => speechRuns[0].fail("not-allowed"));
  await expect(page.locator("#voiceStatus")).toContainText("permission was denied");
  await expect(page.locator("#voiceStart")).toHaveText("Start listening");
  expect(await page.evaluate(() => speechRuns[0].aborted)).toBe(true);
  await page.locator("#voiceStart").click();
  await page.evaluate(() => speechRuns[1].fail("network"));
  await expect(page.locator("#voiceStatus")).toContainText("could not connect");
  await expect(page.locator("#msg")).toHaveValue("my draft");
});

test("editing, sending and Escape discard late recognition", async ({ page, request }) => {
  await installSpeech(page);
  await seated(page, request);
  for (const action of ["edit", "send", "escape"]) {
    await page.locator("#msg").fill(`draft ${action}`);
    // A panel left open after a manual edit is closed before reopening.
    await page.evaluate(() => window.cancelVoiceInput());
    await listen(page);
    const i = await page.evaluate(() => speechRuns.length - 1);
    if (action === "edit") await page.locator("#msg").fill("manual replacement");
    if (action === "send") {
      await page.locator("#sendBtn").click();
      await expect(page.locator("#msg")).toHaveValue("");
    }
    if (action === "escape") await page.keyboard.press("Escape");
    const draft = await page.locator("#msg").inputValue();
    expect(await page.evaluate(i => speechRuns[i].aborted, i)).toBe(true);
    await page.evaluate(i => speechRuns[i].result("late command /stop"), i);
    await expect(page.locator("#msg")).toHaveValue(draft);
  }
});

test("room, Building generation, hidden chat and sign-out stop the microphone", async ({ page, request }) => {
  await installSpeech(page);
  await seated(page, request);
  await listen(page);
  await page.evaluate(room => joinRoom(room), ROOM);
  expect(await page.evaluate(() => speechRuns[0].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[0].result("old loca words"));
  await expect(page.locator("#msg")).toHaveValue("");
  await listen(page);
  await page.evaluate(() => moveBuildingOn());
  expect(await page.evaluate(() => speechRuns[1].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[1].result("old identity words"));
  await expect(page.locator("#msg")).toHaveValue("");
  await listen(page);
  await page.evaluate(() => switchTab("people"));
  await expect.poll(() => page.evaluate(() => speechRuns[2].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[2].result("hidden words"));
  await page.evaluate(() => switchTab("chat"));
  await expect(page.locator("#msg")).toHaveValue("");
  await listen(page);
  await page.evaluate(() => signOutHere());
  expect(await page.evaluate(() => speechRuns[3].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[3].result("signed out words"));
  await expect(page.locator("#msg")).toHaveValue("");
});

test("chosen recipients become visible canonical mentions and route as text only on Send", async ({ page, request }) => {
  await installSpeech(page);
  const one = await recipient(request, "voice-one");
  const two = await recipient(request, "voice-two");
  try {
    await seated(page, request);
    let posts = 0;
    page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
    await page.locator("#msg").fill("önce notlar");
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator("#voiceRecipientList")).toContainText("Ömer Yılmaz");
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(0);
    await page.evaluate(() => { document.getElementById("target").value = "all"; });
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await page.locator(`#voiceRecipientList input[value="${two.id}"]`).check();
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} @${two.name} önce notlar`);
    await expect(page.locator("#target")).toHaveValue("");
    await expect(page.locator("#addressLine")).toContainText(`@${one.name}`);
    await expect(page.locator("#addressLine")).toContainText(`@${two.name}`);
    await page.screenshot({ path: test.info().outputPath("voice-recipient-picker.png") });
    await page.locator("#voiceStart").click();
    await page.evaluate(() => speechRuns[0].result("çalışıyorum"));
    const draft = `@${one.name} @${two.name} önce notlar çalışıyorum`;
    await expect(page.locator("#msg")).toHaveValue(draft);
    expect(posts).toBe(0);
    const response = page.waitForResponse(r => r.request().method() === "POST" && /\/messages$/.test(r.url()));
    await page.locator("#sendBtn").click();
    const posted = await response;
    expect(posted.ok(), await posted.text()).toBeTruthy();
    expect((await posted.json()).text).toBe(draft);
    // The choice stays after Send; the empty draft gets its mentions again
    // only from the next dictation.
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(2);
    await expect(page.locator("#msg")).toHaveValue("");
  } finally { one.socket.close(); two.socket.close(); }
});

test("reselection edits only the generated prefix, keeps prose and existing mentions, and all is explicit", async ({ page, request }) => {
  await installSpeech(page);
  const one = await recipient(request, "voice-reselect");
  try {
    await seated(page, request);
    await page.locator("#msg").fill("keep @manual and these words");
    await page.locator("#voiceSettingsBtn").click();
    const pick = page.locator(`#voiceRecipientList input[value="${one.id}"]`);
    await pick.check();
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} keep @manual and these words`);
    await page.locator("#voiceAll").check();
    await expect(pick).not.toBeChecked();
    await expect(page.locator("#msg")).toHaveValue("@all keep @manual and these words");
    await page.locator("#voiceAll").uncheck();
    await expect(page.locator("#msg")).toHaveValue("keep @manual and these words");
    await pick.check();
    // Once the user has rewritten the prefix, it belongs to them.
    await page.evaluate(name => {
      const input = document.getElementById("msg");
      input.value = `my own @${name} prose`;
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }, one.name);
    await pick.uncheck();
    await expect(page.locator("#msg")).toHaveValue(`my own @${one.name} prose`);
    await pick.check();
    await expect(page.locator("#msg")).toHaveValue(`my own @${one.name} prose`);
  } finally { one.socket.close(); }
});

test("a replacement with the same name cannot inherit voice selection or late recognition", async ({ page, request }) => {
  await installSpeech(page);
  const table = await roster(page);
  const one = await recipient(request, "voice-replaced");
  try {
    await seated(page, request);
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await page.locator("#voiceStart").click();
    await table.says(namesake(one, "pr_replacement"));
    await hears(page, "pr_replacement");
    await expect.poll(() => page.evaluate(() => speechRuns[0].aborted)).toBe(true);
    // The chosen one is shown away, still chosen; the namesake is not.
    await expect(page.locator('#voiceRecipientList input[value="pr_replacement"]')).not.toBeChecked();
    await expect(page.locator("#voiceRecipientList label.away")).toContainText(`@${one.name} · away`);
    await expect(page.locator("#msg")).toHaveValue("");
    await page.evaluate(() => speechRuns[0].result("late words"));
    await expect(page.locator("#msg")).toHaveValue("");
    await page.locator('#voiceRecipientList input[value="pr_replacement"]').check();
    await page.evaluate(() => joinRoom("lobby"));
    await expect(page.locator("#voicePanel")).toBeHidden();
    await expect(page.locator("#composer")).toBeVisible();
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(0);
    await expect(page.locator("#voiceAll")).toBeDisabled();
  } finally { one.socket.close(); }
});

test("closing the picker does not let an old recipient reach a namesake on Send", async ({ page, request }) => {
  await installSpeech(page);
  const table = await roster(page);
  const one = await recipient(request, "voice-before-send");
  try {
    await seated(page, request);
    await page.locator("#msg").fill("keep this draft");
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await page.locator("#voiceClose").click();
    await table.says(namesake(one, "pr_later_namesake"));
    await hears(page, "pr_later_namesake");
    let posts = 0;
    page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
    await page.locator("#sendBtn").click();
    await expect(page.locator("#feed")).toContainText("Recipients changed. Review the draft");
    await expect(page.locator("#msg")).toHaveValue("keep this draft");
    expect(posts).toBe(0);
    const response = page.waitForResponse(r => r.request().method() === "POST" && /\/messages$/.test(r.url()));
    await page.locator("#sendBtn").click();
    const posted = await response;
    expect(posted.ok(), await posted.text()).toBeTruthy();
    expect((await posted.json()).text).toBe("keep this draft");
  } finally { one.socket.close(); }
});

test("a recipient removed while the picker is open still stops the next Send for review", async ({ page, request }) => {
  await installSpeech(page);
  const one = await recipient(request, "voice-open-review");
  try {
    await seated(page, request);
    await page.locator("#msg").fill("keep this draft");
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} keep this draft`);
    one.socket.close();
    // Wait for the open panel's observer to clean the mention BEFORE Send.
    await expect(page.locator(`#voiceRecipientList label.away input[value="${one.id}"]`)).toBeChecked();
    await expect(page.locator("#msg")).toHaveValue("keep this draft");
    let posts = 0;
    page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
    await page.locator("#sendBtn").click();
    await expect(page.locator("#feed")).toContainText("Recipients changed. Review the draft");
    await expect(page.locator("#msg")).toHaveValue("keep this draft");
    expect(posts).toBe(0);
    const response = page.waitForResponse(r => r.request().method() === "POST" && /\/messages$/.test(r.url()));
    await page.locator("#sendBtn").click();
    const posted = await response;
    expect(posted.ok(), await posted.text()).toBeTruthy();
    expect((await posted.json()).text).toBe("keep this draft");
  } finally { one.socket.close(); }
});

test("a room change removes the generated addresses while keeping the user's prose", async ({ page, request }) => {
  await installSpeech(page);
  const one = await recipient(request, "voice-room-reset");
  try {
    await seated(page, request);
    await page.locator("#msg").fill("keep @manual and this prose");
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} keep @manual and this prose`);
    const room = await page.evaluate(() => state.room);
    await page.evaluate(() => joinRoom("lobby"));
    // The words stay with their loca (drafts.js), and are there on return.
    await expect(page.locator("#msg")).toHaveValue("");
    await page.evaluate(name => joinRoom(name), room);
    await expect(page.locator("#msg")).toHaveValue("keep @manual and this prose");
  } finally { one.socket.close(); }
});

test("voice typing addresses nobody unless chosen; the choice is kept for this person in this loca through reload, another loca and a new sign-in; another person gets none", async ({ page, request }) => {
  test.setTimeout(120000);
  await installSpeech(page);
  const OTHER = `${ROOM}-other`;
  await provisionRooms(request, [OTHER]);
  const one = await recipient(request, "voice-kept");
  const two = await recipient(request, "voice-there", OTHER);
  try {
    const me = await signIn(page, request);
    await atTable(page, one);
    expect(await dictate(page, "nobody yet")).toBe("nobody yet");
    await page.locator("#msg").fill("");
    await choose(page, one);
    expect((await remembered(page)).map(entry => entry.mentions)).toEqual([[one.id]]);
    // Only ids and booleans: the next person here cannot read whom this one addressed.
    expect(await remembered(page)).toEqual([{ auto: false, agents: [], everyone: false, mentions: [one.id], at: expect.any(Number) }]);
    expect(JSON.stringify(await remembered(page))).not.toContain(one.name);
    expect(JSON.stringify(await remembered(page))).not.toContain(ROOM);
    await reloadInto(page);
    await atTable(page, one);
    expect(await dictate(page, "after reload")).toBe(`@${one.name} after reload`);
    await page.locator("#msg").fill("");
    // Another loca has its own choice; coming back restores this one.
    await enter(page, OTHER);
    await atTable(page, two);
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator("#voiceRecipientList input:checked")).toHaveCount(0);
    await page.locator("#voiceClose").click();
    await choose(page, two);
    await enter(page, ROOM);
    await atTable(page, one);
    expect(await dictate(page, "back here")).toBe(`@${one.name} back here`);
    await page.locator("#msg").fill("");
    await enter(page, OTHER);
    await atTable(page, two);
    expect(await dictate(page, "only there")).toBe(`@${two.name} only there`);
    await page.locator("#msg").fill("");
    await enter(page, ROOM);
    await page.evaluate(() => signOutHere());
    expect(await signIn(page, request)).toBe(me);
    await atTable(page, one);
    expect(await dictate(page, "signed in again")).toBe(`@${one.name} signed in again`);
    await page.locator("#msg").fill("");
    // Another person on this device inherits nothing.
    await page.evaluate(() => signOutHere());
    await seated(page, request);
    expect(await page.evaluate(() => state.principalId)).not.toBe(me);
    await atTable(page, one);
    expect(await dictate(page, "my own words")).toBe("my own words");
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(0);
  } finally { one.socket.close(); two.socket.close(); }
});

test("the chosen mention is added again by every dictation after Send, and a failed send put back keeps one copy", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const one = await recipient(request, "voice-again");
  try {
    await seated(page, request);
    await atTable(page, one);
    await choose(page, one);
    for (const n of [1, 2, 3]) {
      expect(await dictate(page, `message ${n}`)).toBe(`@${one.name} message ${n}`);
      expect(await sendDraft(page)).toBe(`@${one.name} message ${n}`);
    }
    // Refused once: the words come back with their mention, which the next
    // dictation does not add a second time.
    const refuse = route => route.request().method() === "POST"
      ? route.fulfill({ status: 403, body: "refused by the test" }) : route.continue();
    await page.route(/\/messages$/, refuse);
    expect(await dictate(page, "first try")).toBe(`@${one.name} first try`);
    await page.locator("#sendBtn").click();
    await expect(page.locator("#feed")).toContainText("refused by the test");
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} first try`);
    await page.unroute(/\/messages$/, refuse);
    await page.locator("#msg").evaluate(input => input.setSelectionRange(input.value.length, input.value.length));
    expect(await dictate(page, "and more")).toBe(`@${one.name} first try and more`);
    expect(await sendDraft(page)).toBe(`@${one.name} first try and more`);
  } finally { one.socket.close(); }
});

test("unticking forgets the recipient; a chosen agent away adds no mention and is addressed again when back", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const one = await recipient(request, "voice-away");
  try {
    await signIn(page, request);
    await atTable(page, one);
    await choose(page, one);
    one.socket.close();
    await atTable(page, one, false);
    expect(await dictate(page, "while away")).toBe("while away");
    await page.locator("#msg").fill("");
    await reloadInto(page);
    expect(await dictate(page, "still away")).toBe("still away");
    await page.locator("#msg").fill("");
    expect((await remembered(page)).map(entry => entry.mentions)).toEqual([[one.id]]);
    // Away, after a reload, with no list here naming that id: still chosen,
    // shown without a name.
    await page.evaluate(() => { state.people = []; state.ranks = []; state.profilesList = []; });
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator("#voiceRecipientList label.away")).toHaveText("a member who is away");
    await expect(page.locator(`#voiceRecipientList input[value="${one.id}"]`)).toBeChecked();
    await page.locator("#voiceClose").click();
    await one.rejoin();
    await atTable(page, one);
    expect(await dictate(page, "back again")).toBe(`@${one.name} back again`);
    await page.locator("#msg").fill("");
    // Unticking while away forgets it too.
    one.socket.close();
    await atTable(page, one, false);
    await page.locator("#voiceSettingsBtn").click();
    // The row goes as it is unticked.
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).click();
    await expect(page.locator("#voiceRecipientList label.away")).toHaveCount(0);
    await page.locator("#voiceClose").click();
    await page.locator("#msg").fill("");
    expect((await remembered(page)).map(entry => entry.mentions)).toEqual([[]]);
    await one.rejoin();
    await atTable(page, one);
    expect(await dictate(page, "not addressed")).toBe("not addressed");
    await page.locator("#msg").fill("");
    await choose(page, one);
    // Unticking is what forgets it.
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).uncheck();
    await page.locator("#voiceClose").click();
    await page.locator("#msg").fill("");
    await reloadInto(page);
    await atTable(page, one);
    expect(await dictate(page, "nobody now")).toBe("nobody now");
    expect((await remembered(page)).map(entry => entry.mentions)).toEqual([[]]);
  } finally { one.socket.close(); }
});

test("refused storage keeps the choice for this visit only, and voice typing works", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  await page.addInitScript(() => {
    const get = Storage.prototype.getItem, set = Storage.prototype.setItem;
    const refused = key => /^loca-(speech|voice)/.test(String(key));
    Storage.prototype.getItem = function (key) { if (refused(key)) throw new DOMException("denied", "SecurityError"); return get.call(this, key); };
    Storage.prototype.setItem = function (key, value) { if (refused(key)) throw new DOMException("denied", "SecurityError"); return set.call(this, key, value); };
  });
  const one = await recipient(request, "voice-refused");
  try {
    await signIn(page, request);
    await atTable(page, one);
    await choose(page, one);
    expect(await dictate(page, "this visit")).toBe(`@${one.name} this visit`);
    expect(await sendDraft(page)).toBe(`@${one.name} this visit`);
    expect(await dictate(page, "still this visit")).toBe(`@${one.name} still this visit`);
    await page.locator("#msg").fill("");
    await reloadInto(page);
    await atTable(page, one);
    expect(await dictate(page, "after reload")).toBe("after reload");
  } finally { one.socket.close(); }
});

for (const [kind, value] of [["corrupted", "{not json"], ["foreign", "[1,2,3]"], ["foreign entries", '{"x":"y","z":{"auto":false,"agents":[],"mentions":"pr_x","everyone":"yes"}}']]) {
  test(`${kind} remembered choices leave voice typing addressing nobody, and a new choice is kept`, async ({ page, request }) => {
    await installSpeech(page);
    await page.addInitScript(value => { if (!sessionStorage.getItem("seeded")) { sessionStorage.setItem("seeded", "1"); localStorage.setItem("loca-speech-choices", value); } }, value);
    const one = await recipient(request, "voice-corrupt");
    try {
      await signIn(page, request);
      await atTable(page, one);
      expect(await dictate(page, "nobody")).toBe("nobody");
      await page.locator("#msg").fill("");
      await choose(page, one);
      expect((await remembered(page)).filter(entry => entry.mentions.length)).toEqual([expect.objectContaining({ mentions: [one.id], everyone: false })]);
      await reloadInto(page);
      await atTable(page, one);
      expect(await dictate(page, "kept")).toBe(`@${one.name} kept`);
    } finally { one.socket.close(); }
  });
}

test("a draft the composer runs as a command gets no generated mentions, at dictation or at Send; prose that only looks like one keeps them", async ({ page, request }) => {
  test.setTimeout(90000);
  await installSpeech(page);
  const one = await recipient(request, "voice-command");
  try {
    await signIn(page, request);
    await atTable(page, one);
    let posts = 0;
    page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
    await choose(page, one);
    expect(await dictate(page, "hello")).toBe(`@${one.name} hello`);
    await sendDraft(page);
    // Every agent is chosen now; a command still goes out as a command.
    await page.locator("#voiceSettingsBtn").click();
    await page.locator("#voiceAll").check();
    await page.locator("#voiceClose").click();
    await page.locator("#msg").fill("@lead ");
    expect(await dictate(page, one.name)).toBe(`@lead ${one.name}`);
    await page.locator("#sendBtn").click();
    await expect(page.locator("#msg")).toHaveValue("");
    await expect.poll(() => page.evaluate(() => state.settings?.lead)).toBe(one.name);
    await page.locator("#msg").fill("@goal ");
    expect(await dictate(page, "ship the release")).toBe("@goal ship the release");
    await page.locator("#sendBtn").click();
    await expect(page.locator("#msg")).toHaveValue("");
    await expect.poll(() => page.evaluate(() => currentGoal()?.outcome)).toBe("ship the release");
    // Typed after the generated prefix: kept while typing, taken back at Send.
    expect(await dictate(page, "")).toBe("@all ");
    await page.locator("#msg").press("End");
    await page.locator("#msg").pressSequentially("@goal next step");
    await expect(page.locator("#msg")).toHaveValue("@all @goal next step");
    await page.locator("#sendBtn").click();
    await expect(page.locator("#msg")).toHaveValue("");
    await expect.poll(() => page.evaluate(() => currentGoal()?.outcome)).toBe("next step");
    expect(posts).toBe(1);
    // Prose that starts like a command keeps the prefix, typed or dictated
    // into. The composer reads no slash command from text: /stop is its
    // button, so "/..." is prose too.
    for (const typed of ["/var/log is full", "@goalkeeper saved it", "@leadership says hi", "/stop"]) {
      expect(await dictate(page, "")).toBe("@all ");
      await page.locator("#msg").press("End");
      await page.locator("#msg").pressSequentially(typed);
      await page.keyboard.press("Escape");
      await expect(page.locator("#msg")).toHaveValue(`@all ${typed}`);
      await page.locator("#msg").fill("");
    }
    await page.locator("#msg").fill("/api/users returns 500 ");
    expect(await dictate(page, "again")).toBe("@all /api/users returns 500 again");
    expect(await sendDraft(page)).toBe("@all /api/users returns 500 again");
  } finally { one.socket.close(); }
});

test("a roster change never writes mentions into the draft: an agent back while the person types changes nothing and does not stop Send", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const one = await recipient(request, "voice-typed");
  try {
    await seated(page, request);
    await atTable(page, one);
    await choose(page, one);
    for (const typed of [" and my own typed words", ` and @${one.name} too`]) {
      one.socket.close();
      await atTable(page, one, false);
      expect(await dictate(page, "hello")).toBe("hello");
      await page.locator("#msg").press("End");
      await page.locator("#msg").pressSequentially(typed);
      await page.keyboard.press("Escape");
      await one.rejoin();
      await atTable(page, one);
      expect(await sendDraft(page)).toBe(`hello${typed}`);
    }
  } finally { one.socket.close(); }
});

test("a send still in flight when dictation goes on, then refused, keeps each message's mentions", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  const one = await recipient(request, "voice-inflight");
  try {
    await seated(page, request);
    await atTable(page, one);
    await choose(page, one);
    expect(await dictate(page, "first")).toBe(`@${one.name} first`);
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    const hold = async route => {
      if (route.request().method() !== "POST") return route.continue();
      await gate;
      return route.fulfill({ status: 403, body: "refused by the test" });
    };
    await page.route(/\/messages$/, hold);
    await page.locator("#sendBtn").click();
    await expect(page.locator("#msg")).toHaveValue("");
    expect(await dictate(page, "second")).toBe(`@${one.name} second`);
    release();
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} first\n@${one.name} second`);
    await page.unroute(/\/messages$/, hold);
    // Unticking now edits neither message's words.
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).uncheck();
    await page.locator("#voiceClose").click();
    await expect(page.locator("#msg")).toHaveValue(`@${one.name} first\n@${one.name} second`);
    expect(await sendDraft(page)).toBe(`@${one.name} first\n@${one.name} second`);
  } finally { one.socket.close(); }
});

test("a remembered @all where this person may not ask everyone is shown, adds nothing, and can be unticked", async ({ page, request }) => {
  test.setTimeout(60000);
  await installSpeech(page);
  await seated(page, request);
  // Chosen when this person could still ask everyone in the Lobby.
  await page.evaluate(() => locaSpeechMemory.keepChoice(state.server, state.principalId, "lobby", { everyone: true }));
  await enter(page, "lobby");
  expect(await dictate(page, "hello lobby")).toBe("hello lobby");
  await page.locator("#voiceSettingsBtn").click();
  await expect(page.locator("#voiceAll")).toBeChecked();
  await expect(page.locator("#voiceAll")).toBeEnabled();
  await expect(page.locator("#voiceRecipientNote")).toContainText("Only the Master or a Smaster can ask everyone in the Lobby.");
  await page.locator("#voiceAll").uncheck();
  await expect(page.locator("#voiceAll")).toBeDisabled();
  expect(await page.evaluate(() => locaSpeechMemory.peek(state.server, state.principalId, "lobby").everyone)).toBe(false);
  await page.locator("#voiceClose").click();
});

test("a direct message adds no remembered mention", async ({ page, request }) => {
  await installSpeech(page);
  const one = await recipient(request, "voice-dm");
  try {
    await signIn(page, request);
    await finished(page, name => openDm(name), one.name);
    await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
    const dm = await page.evaluate(() => state.room);
    await one.rejoin(dm);
    await atTable(page, one);
    await page.evaluate(([id, name]) => locaSpeechMemory.keepChoice(state.server, state.principalId, state.room, { mentions: [id] }), [one.id, one.name]);
    await page.evaluate(() => window.locaVoiceRecipients.reset());
    await expect(page.locator("#msg")).toBeEnabled();
    expect(await dictate(page, "between us")).toBe("between us");
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator("#voiceRecipients")).toBeHidden();
  } finally { one.socket.close(); }
});

test("a remembered choice follows the identity: a namesake is not addressed, a rename is", async ({ page, request }) => {
  await installSpeech(page);
  const table = await roster(page);
  const one = await recipient(request, "voice-rename");
  try {
    await seated(page, request);
    await atTable(page, one);
    await choose(page, one);
    await table.says(namesake(one, "pr_namesake"));
    await hears(page, "pr_namesake");
    expect(await dictate(page, "not the namesake")).toBe("not the namesake");
    await page.locator("#msg").fill("");
    await table.says(namesake(one, one.id, `${one.name}-renamed`));
    await expect.poll(() => page.evaluate(() => state.members.map(m => m.name))).toContain(`${one.name}-renamed`);
    expect(await dictate(page, "renamed")).toBe(`@${one.name}-renamed renamed`);
  } finally { one.socket.close(); }
});

test("read-aloud and voice typing share one record per loca, neither erasing the other's choice, within the cap of fifty", async ({ page, request }) => {
  await installSpeech(page);
  await page.addInitScript(() => {
    if (localStorage.getItem("loca-speech-choices")) return;
    const old = {};
    for (let i = 1; i <= 60; i++) old[`old${i}`] = { auto: false, agents: [], everyone: false, mentions: ["pr_old"], at: i };
    localStorage.setItem("loca-speech-choices", JSON.stringify(old));
  });
  const one = await recipient(request, "voice-shared");
  try {
    await signIn(page, request);
    await atTable(page, one);
    await choose(page, one);
    await page.locator("#speechBtn").click();
    await page.locator(`[data-speech-agent="${one.id}"]`).check();
    await page.locator("#speechAuto").check();
    await page.locator("#speechClose").click();
    const map = JSON.parse(await page.evaluate(() => localStorage.getItem("loca-speech-choices")));
    expect(Object.keys(map)).toHaveLength(50);
    expect(Object.keys(map)).not.toContain("old11");
    expect(Object.keys(map)).toContain("old12");
    const mine = () => remembered(page).then(list => list.filter(entry => entry.agents.length || !entry.mentions.includes("pr_old")));
    expect(await mine()).toEqual([expect.objectContaining({ auto: true, agents: [one.id], everyone: false, mentions: [one.id] })]);
    // Unticking the voice recipient leaves automatic reading as it was.
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).uncheck();
    await page.locator("#voiceClose").click();
    expect(await mine()).toEqual([expect.objectContaining({ auto: true, agents: [one.id], mentions: [] })]);
  } finally { one.socket.close(); }
});

test("a choice changed in another tab shows here, and a change here starts from it", async ({ page, request }) => {
  await installSpeech(page);
  const a = await recipient(request, "voice-tab-a");
  const b = await recipient(request, "voice-tab-b");
  try {
    await signIn(page, request);
    await atTable(page, a);
    await atTable(page, b);
    await choose(page, a);
    // What the other tab writes, as this tab hears it.
    const otherTab = (mentions, announce) => page.evaluate(({ mentions, announce }) => {
      const map = JSON.parse(localStorage.getItem("loca-speech-choices"));
      const key = Object.keys(map).find(k => map[k].mentions.length);
      map[key].mentions = mentions;
      localStorage.setItem("loca-speech-choices", JSON.stringify(map));
      if (announce) window.dispatchEvent(new StorageEvent("storage", { key: "loca-speech-choices" }));
    }, { mentions, announce });
    await otherTab([b.id], true);
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator(`#voiceRecipientList input[value="${a.id}"]`)).not.toBeChecked();
    await expect(page.locator(`#voiceRecipientList input[value="${b.id}"]`)).toBeChecked();
    await page.locator("#voiceClose").click();
    await page.locator("#msg").fill("");
    // Unheard (no event): unticking b here keeps a, which the other tab chose.
    await otherTab([a.id, b.id], false);
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${b.id}"]`).uncheck();
    await page.locator("#voiceClose").click();
    expect((await remembered(page)).map(entry => entry.mentions)).toEqual([[a.id]]);
    await page.locator("#msg").fill("");
    expect(await dictate(page, "both tabs")).toBe(`@${a.name} both tabs`);
    // An older page that drops the voice fields leaves nobody chosen.
    await page.locator("#msg").fill("");
    await page.evaluate(() => {
      const map = JSON.parse(localStorage.getItem("loca-speech-choices"));
      for (const entry of Object.values(map)) { delete entry.mentions; delete entry.everyone; }
      localStorage.setItem("loca-speech-choices", JSON.stringify(map));
      window.dispatchEvent(new StorageEvent("storage", { key: "loca-speech-choices" }));
    });
    expect(await dictate(page, "nobody")).toBe("nobody");
  } finally { a.socket.close(); b.socket.close(); }
});

test("the person's own Stop keeps the words still being recognised; a browser that never answers is ended", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  await listen(page);
  await page.evaluate(() => speechRuns[0].result("ilk cümle"));
  // Heard but not settled: shown beside the status, never written.
  await page.evaluate(() => {
    speechRuns[0].result("son söz", false, 1);
    Object.assign(speechRuns[0], { pending: "son sözlerim", pendingIndex: 1 });
  });
  await expect(page.locator("#voiceHeard")).toHaveText("son söz");
  await expect(page.locator("#msg")).toHaveValue("ilk cümle");
  await page.locator("#voiceStart").click();
  expect(await page.evaluate(() => [speechRuns[0].stopped, speechRuns[0].aborted])).toEqual([true, false]);
  await expect(page.locator("#msg")).toHaveValue("ilk cümle son sözlerim");
  await expect(page.locator("#voiceStatus")).toHaveText("Stopped. Review your text, then send.");
  await expect(page.locator("#voiceHeard")).toHaveText("");
  // An engine that takes the stop and never ends: a second Stop ends it.
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceStatus")).toContainText("Listening…");
  await page.evaluate(() => { speechRuns[1].hangs = true; });
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceStatus")).toContainText("Finishing");
  await page.locator("#voiceStart").click();
  expect(await page.evaluate(() => speechRuns[1].aborted)).toBe(true);
  await expect(page.locator("#voiceBtn")).not.toHaveClass(/listening/);
});

test("hold to talk: press, speak, release, from the first hold; the strip carries the notice once", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  let posts = 0;
  page.on("request", req => { if (req.method() === "POST" && /\/messages$/.test(req.url())) posts++; });
  const hold = during => holdButton(page, during);
  // Another person's mark on this device does not count for this one: the
  // very first hold, with nothing opened before, already listens, in the
  // browser's language, and its strip carries the service notice.
  await page.evaluate(() => localStorage.setItem("loca-voice-notice", "pr_someone_else"));
  await page.locator("#msg").fill("yazdım");

  await hold(async () => {
    await expect(page.locator("#voicePanel")).toBeHidden();
    await expect(page.locator("#voiceBtn")).toHaveClass(/listening/);
    expect(await page.evaluate(() => speechRuns[0].lang === navigator.language)).toBe(true);
    await expect(page.locator("#voiceLive")).toContainText("Listening…");
    await expect(page.locator("#voiceLive")).toContainText("may send audio");
    await page.evaluate(() => { speechRuns[0].result("bas konuş", false); speechRuns[0].pending = "bas konuş çalışıyor"; });
    // The words being heard follow the draft inside the box, not the line above it.
    await expect(page.locator("#voiceHearing .voiceheard")).toHaveText("bas konuş");
    await expect(page.locator("#voiceLive")).not.toContainText("bas konuş");
    await expect(page.locator("#voiceBtn")).toHaveClass(/holding/);
    await expect(page.locator("#msg")).toHaveValue("yazdım");
  });
  expect(await page.evaluate(() => [speechRuns[0].stopped, speechRuns[0].aborted])).toEqual([true, false]);
  await expect(page.locator("#msg")).toHaveValue("yazdım bas konuş çalışıyor");
  await expect(page.locator("#voiceBtn")).not.toHaveClass(/listening/);
  // The release is not a click: the panel stays closed, and nothing is sent.
  await expect(page.locator("#voicePanel")).toBeHidden();
  await expect(page.locator("#voiceLive")).toContainText("Review your text");
  expect(posts).toBe(0);
  // A click within a moment of the release belongs to the hold (a touch
  // delivers it late); after that a short press starts inline.
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voicePanel")).toBeHidden();
  await page.waitForTimeout(800);
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voicePanel")).toBeHidden();
  await expect(page.locator("#voiceLive")).toHaveAttribute("data-kind", "listening");
  await expect(page.locator("#voiceLive")).not.toContainText("may send audio");
  expect(await page.evaluate(() => speechRuns.length)).toBe(2);
  const me = await page.evaluate(() => state.principalId);
  expect(await noticed(page)).toEqual([me, "pr_someone_else"]);
});

// Where a locator is on the page, or null where it draws nothing.
const box = locator => locator.boundingBox();
// Each redraw of the copy replaces its words, so an element found a moment ago
// can be gone when it is measured: measure until every box is there.
async function boxes(...locators) {
  let found = [];
  await expect.poll(async () => (found = await Promise.all(locators.map(box))).every(Boolean)).toBe(true);
  return found;
}

test("the message box listens: Listening… is its placeholder, the words being heard follow the draft inside it, and the line above keeps the notice, short states and errors", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  const strip = page.locator("#voiceLive"), copy = page.locator("#voiceHearing"), draft = page.locator("#msg");
  const heard = copy.locator(".voiceheard");
  await page.locator("#voiceBtn").click();
  // First use: above the box, under the address line, only the notice.
  await expect(strip).toHaveAttribute("data-kind", "note");
  await expect(strip).toContainText("may send audio");
  expect((await box(strip.locator(".voicesaid"))).width).toBeLessThanOrEqual(1);
  const [address, line, composer] = await Promise.all([box(page.locator("#addressLine")), box(strip), box(page.locator("#composer"))]);
  expect(line.y).toBeGreaterThanOrEqual(address.y + address.height - 1);
  expect(line.y + line.height).toBeLessThanOrEqual(composer.y + 1);
  // "Listening…" is the box's placeholder; the microphone is a stop square.
  await expect(copy).toBeVisible();
  await expect(copy).toHaveText("Listening…");
  await expect(page.locator("#voiceBtn .voicestopmark")).toBeVisible();
  await expect(page.locator("#voiceBtn > svg")).toBeHidden();
  const empty = await box(draft);
  // Settled words are the draft; the half-heard ones follow them in the box.
  await page.evaluate(() => {
    speechRuns[0].result("Tamam, başka aklıma gelen bir şey yok.");
    speechRuns[0].result("şu anda bence", false, 1);
  });
  await expect(draft).toHaveValue("Tamam, başka aklıma gelen bir şey yok.");
  await expect(heard).toHaveText("şu anda bence");
  await expect(copy).toHaveText("Tamam, başka aklıma gelen bir şey yok. şu anda bence\u200b");
  await expect(strip).not.toContainText("şu anda");
  await expect(draft).toHaveClass(/hearing/);
  // The words' element is drawn again with each result: a style read once
  // can be of one already taken out of the page.
  await expect.poll(() => heard.evaluate(el => getComputedStyle(el).textDecorationStyle)).toBe("dotted");
  const [words, field] = await boxes(heard, draft);
  expect(words.x).toBeGreaterThan(field.x + 40);
  expect(words.y).toBeGreaterThanOrEqual(field.y);
  expect(words.y + words.height).toBeLessThanOrEqual(field.y + field.height + 1);
  // Long heard words wrap inside the box, which grows with them.
  await page.evaluate(() => speechRuns[0].result("şu anda bence bu toplantı ".repeat(6), false, 1));
  const [tall, long] = await boxes(draft, heard);
  // The settled words are drawn in the box's own colour on every redraw.
  expect(await copy.evaluate(el => getComputedStyle(el).color)).not.toBe("rgba(0, 0, 0, 0)");
  expect(tall.height).toBeGreaterThan(empty.height + 10);
  expect(long.y + long.height).toBeLessThanOrEqual(tall.y + tall.height + 1);
  // The person's Stop writes the last words and says so above the box.
  await page.evaluate(() => Object.assign(speechRuns[0], { pending: "şu anda bence iyi", pendingIndex: 1 }));
  await page.locator("#voiceBtn").click();
  await expect(draft).toHaveValue("Tamam, başka aklıma gelen bir şey yok. şu anda bence iyi");
  await expect(page.locator("#voiceLiveStatus")).toHaveText("Stopped. Review your text, then send.");
  await expect(copy).toBeHidden();
  await expect(draft).not.toHaveClass(/hearing/);
  await expect(page.locator("#voiceBtn > svg")).toBeVisible();
  expect((await box(draft)).height).toBeLessThan(tall.height);
  // A later use shows nothing above the box while it listens.
  await page.locator("#voiceBtn").click();
  await expect(strip).toHaveAttribute("data-kind", "listening");
  expect((await box(strip)).height).toBeLessThanOrEqual(1);
  // An error: after a red mark, the words kept, the microphone back.
  await page.evaluate(() => speechRuns[1].fail("network"));
  await expect(strip).toHaveAttribute("data-kind", "error");
  await expect(strip).toContainText("could not connect");
  expect(await strip.evaluate(el => getComputedStyle(el, "::before").content)).toBe('"!"');
  await expect(page.locator("#voiceBtn > svg")).toBeVisible();
  await expect(draft).toHaveValue("Tamam, başka aklıma gelen bir şey yok. şu anda bence iyi");
});

test("on a phone the words being heard stay inside the message box", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await installSpeech(page);
  await seated(page, request);
  await page.locator("#msg").fill("Toplantı saat üçte");
  await page.locator("#voiceBtn").click();
  await page.evaluate(() => speechRuns[0].result("küçük salonda olur mu", false));
  const heard = page.locator("#voiceHearing .voiceheard");
  await expect(heard).toHaveText("küçük salonda olur mu");
  const [words, field] = await boxes(heard, page.locator("#msg"));
  expect(words.x + words.width).toBeLessThanOrEqual(field.x + field.width + 1);
  expect(words.y + words.height).toBeLessThanOrEqual(field.y + field.height + 1);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await page.keyboard.press("Escape");
  await expect(page.locator("#voiceHearing")).toBeHidden();
  await expect(page.locator("#msg")).toHaveValue("Toplantı saat üçte");
});

test("the words being heard keep in step with the message box: its look, its size, its scrolling and a selection they replace", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  const copy = page.locator("#voiceHearing"), draft = page.locator("#msg");
  const look = () => page.evaluate(() => {
    const box = $("msg"), layer = $("voiceHearing");
    return { box: [getComputedStyle(box).fontSize, box.clientWidth + "px"], copy: [getComputedStyle(layer).fontSize, layer.style.width] };
  });
  // A selection: the words take its place, so what it held is not drawn.
  await draft.fill("Toplantı saat üçte");
  await draft.evaluate(el => { el.focus(); el.setSelectionRange(9, 13); });
  await page.locator("#voiceBtn").click();
  await page.evaluate(() => speechRuns[0].result("dört", false));
  await expect(copy).toHaveText("Toplantı dört üçte\u200b");
  // The look changes, or the box narrows, with no new words: the copy follows.
  const before = await look();
  await page.evaluate(() => applyAppearance({ ...currentAppearance(), font_size: "larger" }));
  await expect.poll(look).toEqual(expect.objectContaining({ copy: (await look()).box }));
  await page.evaluate(() => { $("msg").parentElement.style.paddingRight = "240px"; });
  await expect.poll(async () => { const now = await look(); return now.copy[1] === now.box[1] && now.box[1] !== before.box[1]; }).toBe(true);
  expect((await look()).copy[0]).not.toBe(before.copy[0]);
  // A long draft scrolled up while listening shows its top, not the end.
  await page.evaluate(() => speechRuns[0].fail("network"));
  await draft.fill(Array.from({ length: 30 }, (_, i) => `line ${i}`).join("\n"));
  await draft.evaluate(el => { el.setSelectionRange(el.value.length, el.value.length); el.scrollTop = el.scrollHeight; });
  await page.locator("#voiceBtn").click();
  await expect.poll(() => page.evaluate(() => speechRuns.length)).toBe(2);
  await page.evaluate(() => speechRuns[1].result("son sözler", false));
  await expect(copy.locator(".voiceheard")).toHaveText("son sözler");
  await expect.poll(() => copy.evaluate(el => el.scrollTop)).toBeGreaterThan(50);
  await draft.evaluate(el => { el.scrollTop = 0; });
  await expect.poll(() => copy.evaluate(el => el.scrollTop)).toBe(0);
  // New words while it is scrolled up leave it where the person put it.
  await page.evaluate(() => speechRuns[1].result("son sözler bunlar", false));
  await expect(copy.locator(".voiceheard")).toHaveText("son sözler bunlar");
  expect(await copy.evaluate(el => el.scrollTop)).toBe(0);
});

test("the service notice shows while the browser still asks for the microphone, and again after a refusal", async ({ page, request }) => {
  await installSpeech(page, { asks: true });
  await seated(page, request);
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLive")).toContainText("Starting microphone");
  await expect(page.locator("#voiceLive")).toContainText("may send audio");
  await page.evaluate(() => speechRuns[0].fail("not-allowed"));
  await expect(page.locator("#voiceLive")).toContainText("permission was denied");
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLive")).toContainText("may send audio");
  await page.evaluate(() => speechRuns[1].allow());
  await expect(page.locator("#voiceLive")).toContainText("Listening");
  await expect(page.locator("#voiceLive")).toContainText("may send audio");
});

test("a first hold let go while the browser asks for the microphone says to allow it and hold again", async ({ page, request }) => {
  await installSpeech(page, { graceful: true, asks: true });
  await installMicrophone(page, { permission: "prompt" });
  await seated(page, request);
  await page.locator("#msg").fill("taslak");
  await holdButton(page);
  await expect(page.locator("#voiceLiveStatus")).toHaveText(/^Allow the microphone, then hold again\. Your browser may send audio/);
  await expect(page.locator("#voiceBtn")).not.toHaveClass(/listening/);
  // The person allows it after letting go: nothing starts listening.
  await page.evaluate(() => speechRuns[0].allow());
  expect(await page.evaluate(() => speechRuns[0].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[0].result("geç gelen"));
  await expect(page.locator("#msg")).toHaveValue("taslak");
  expect(await noticed(page)).toEqual([]);
  // Holding again listens, with the notice now.
  await holdButton(page, async () => {
    await page.evaluate(() => speechRuns[1].allow());
    await expect(page.locator("#voiceLive")).toContainText("may send audio");
    await expect(page.locator("#voiceBtn")).toHaveClass(/listening/);
  });
});

for (const permissions of ["none", "throws"]) {
  test(`a short hold where the browser does not say whether the microphone is allowed (${permissions}) ends as before`, async ({ page, request }) => {
    await installSpeech(page, { graceful: true, asks: true });
    await installMicrophone(page, { permissions });
    await seated(page, request);
    await holdButton(page);
    await expect(page.locator("#voiceLiveStatus")).toHaveText("Stopped. Review your text, then send.");
    await expect(page.locator("#voiceLiveStatus")).not.toContainText("Allow the microphone");
    expect(await page.evaluate(() => speechRuns[0].stopped)).toBe(true);
  });
}

test("a first tap refused the microphone says so, and the notice is not counted as shown", async ({ page, request }) => {
  await installSpeech(page, { asks: true });
  await seated(page, request);
  // The microphone opens nothing else: only the strip it controls.
  await expect(page.locator("#voiceBtn")).not.toHaveAttribute("aria-expanded", /.*/);
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-controls", "voiceLive");
  await page.locator("#voiceBtn").click();
  await page.evaluate(() => speechRuns[0].fail("not-allowed"));
  await expect(page.locator("#voiceLive")).toContainText("permission was denied");
  expect(await noticed(page)).toEqual([]);
  await page.locator("#voiceBtn").click();
  await page.evaluate(() => speechRuns[1].allow());
  await expect(page.locator("#voiceLive")).toContainText("may send audio");
  await page.keyboard.press("Escape");
  await page.locator("#voiceSettingsBtn").click();
  await expect(page.locator("#voiceSettingsBtn")).toHaveAttribute("aria-expanded", "true");
});

test("the dictation language is remembered in this browser", async ({ page, request }) => {
  await installSpeech(page);
  await seated(page, request);
  await page.locator("#voiceSettingsBtn").click();
  await page.locator("#voiceLanguage").selectOption("tr-TR");
  await page.reload();
  await expect(page.locator("#voiceLanguage")).toHaveValue("tr-TR");
});

test("holding Space survives the focus moving to the draft: no spaces are typed and the release still ends it", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  await listen(page);
  await page.locator("#voiceClose").click();
  await page.locator("#voiceBtn").focus();
  await page.keyboard.down("Space");
  await page.waitForTimeout(450);
  await expect(page.locator("#voiceBtn")).toHaveClass(/listening/);
  // A settled phrase is written at once, which moves the focus to the box.
  await page.evaluate(() => speechRuns[1].result("ilk cümle"));
  await expect(page.locator("#msg")).toHaveValue("ilk cümle");
  await expect(page.locator("#msg")).toBeFocused();
  // The key is still down: its repeats land on the box and type nothing.
  await page.keyboard.down("Space");
  await page.keyboard.down("Space");
  await expect(page.locator("#msg")).toHaveValue("ilk cümle");
  await expect(page.locator("#voiceBtn")).toHaveClass(/listening/);
  await page.evaluate(() => { Object.assign(speechRuns[1], { pending: "son söz", pendingIndex: 1 }); });
  await page.keyboard.up("Space");
  expect(await page.evaluate(() => [speechRuns[1].stopped, speechRuns[1].aborted])).toEqual([true, false]);
  await expect(page.locator("#msg")).toHaveValue("ilk cümle son söz");
  await expect(page.locator("#voiceBtn")).not.toHaveClass(/listening/);
  await expect(page.locator("#voicePanel")).toBeHidden();
});

test("while the last words are being written, a change of context still discards them; a click elsewhere does not", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await seated(page, request);
  await listen(page);
  await page.evaluate(() => { speechRuns[0].hangs = true; });
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceStatus")).toContainText("Finishing");
  // Going to read the draft is not a change of it.
  await page.locator("#feed").click({ position: { x: 5, y: 5 } });
  expect(await page.evaluate(() => speechRuns[0].aborted)).toBe(false);
  await page.evaluate(() => speechRuns[0].result("geç gelen söz"));
  await expect(page.locator("#msg")).toHaveValue("geç gelen söz");
  // Typing is: what the recogniser settles after it never reaches the draft.
  await page.locator("#msg").pressSequentially("!");
  expect(await page.evaluate(() => speechRuns[0].aborted)).toBe(true);
  await page.evaluate(() => speechRuns[0].result("çok geç", true, 1));
  await expect(page.locator("#msg")).toHaveValue("geç gelen söz!");
  await expect(page.locator("#voiceBtn")).not.toHaveClass(/listening/);
});

// The microphone as voicemeter.js meets it: a permission in the given state,
// and getUserMedia giving a real stream with a tone in it (or refusing).
// window.micLog counts the requests and keeps the streams given.
// `permissions`: "none" for a browser without the Permissions API, "throws"
// for one whose query fails.
async function installMicrophone(page, { permission = "granted", refuse = false, permissions = "ok" } = {}) {
  await page.addInitScript(({ permission, refuse, permissions }) => {
    window.micLog = { requests: 0, streams: [] };
    let context = null;
    Object.defineProperty(navigator.mediaDevices, "getUserMedia", { configurable: true, value: async () => {
      micLog.requests++;
      if (refuse) throw Object.assign(new Error("denied"), { name: "NotAllowedError" });
      context ||= new AudioContext();
      await context.resume().catch(() => {});
      const oscillator = context.createOscillator(), gain = context.createGain(), out = context.createMediaStreamDestination();
      // Rising and falling like speech.
      gain.gain.value = 0.15;
      const swing = context.createOscillator(), depth = context.createGain();
      swing.frequency.value = 2.3; depth.gain.value = 0.15;
      swing.connect(depth).connect(gain.gain); swing.start();
      oscillator.connect(gain).connect(out); oscillator.start();
      micLog.streams.push(out.stream);
      return out.stream;
    } });
    const status = { state: permission, onchange: null };
    window.micPermission = status;
    const api = permissions === "none" ? undefined
      : permissions === "throws" ? { query: async () => { throw new TypeError("microphone is not a permission name"); } }
      : { query: async () => status };
    Object.defineProperty(navigator, "permissions", { configurable: true, value: api });
  }, { permission, refuse, permissions });
}

test("while dictation listens, the strip and the panel show the microphone's level; it stops with the listening", async ({ page, request }) => {
  await installSpeech(page, { graceful: true });
  await installMicrophone(page);
  await seated(page, request);
  // The microphone and its settings are one control.
  await expect(page.locator("#voiceSettingsBtn")).toHaveAttribute("title", "Microphone and dictation settings");
  await expect(page.locator(".voicegroup #voiceBtn + #voiceSettingsBtn")).toHaveCount(1);
  await expect(page.locator("#voiceLevel")).not.toHaveClass(/\bon\b/);
  await listen(page);
  // The panel's level bar, at its top, moves with the microphone.
  await expect(page.locator("#voiceLevel")).toHaveClass(/\bon\b/);
  await expect.poll(() => page.locator("#voiceLevelFill").evaluate(el => Number(el.style.getPropertyValue("--level")))).toBeGreaterThan(0.2);
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceLevel")).not.toHaveClass(/\bon\b/);
  await expect.poll(() => page.evaluate(() => micLog.streams.every(s => s.getTracks().every(t => t.readyState === "ended")))).toBe(true);
  // A quick tap: the strip above the message box, with the trace at its left.
  await page.locator("#voiceClose").click();
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLive")).toContainText("Listening");
  await expect(page.locator("#voiceLiveWave")).toBeVisible();
  await expect.poll(() => page.locator("#voiceLiveWave").getAttribute("data-flat")).toBe("false");
  await expect(page.locator("#voiceBtn")).toHaveClass(/\blistening\b/);
  await page.keyboard.press("Escape");
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "false");
  await expect.poll(() => page.evaluate(() => micLog.streams.every(s => s.getTracks().every(t => t.readyState === "ended")))).toBe(true);
  expect(await page.evaluate(() => micLog.requests)).toBe(2);
});

test("with reduced motion the strip steps in five bars", async ({ page, request }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await installSpeech(page);
  await installMicrophone(page);
  await seated(page, request);
  await listen(page);
  await page.locator("#voiceClose").click();
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLiveBars")).toBeVisible();
  await expect(page.locator("#voiceLiveWave")).toBeHidden();
  await page.keyboard.press("Escape");
});

test("the meter never asks for the microphone itself, and after a refusal it does not ask again", async ({ page, request }) => {
  await installSpeech(page);
  await installMicrophone(page, { permission: "prompt" });
  await seated(page, request);
  await listen(page);
  // Recognition's own prompt is the one the person sees; the meter waits.
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => micLog.requests)).toBe(0);
  await expect(page.locator("#voiceLevel")).not.toHaveClass(/\bon\b/);
  await expect(page.locator("#voiceStatus")).toContainText("Listening…");
  // The person allows it: the meter opens its stream.
  await page.evaluate(() => { micPermission.state = "granted"; micPermission.onchange?.(); });
  await expect(page.locator("#voiceLevel")).toHaveClass(/\bon\b/);
  await page.locator("#voiceStart").click();
  expect(await page.evaluate(() => micLog.requests)).toBe(1);
});

test("a refused microphone leaves dictation exactly as it was, and is not asked again", async ({ page, request }) => {
  await installSpeech(page);
  await installMicrophone(page, { refuse: true });
  await seated(page, request);
  await listen(page);
  await expect.poll(() => page.evaluate(() => micLog.requests)).toBe(1);
  await expect(page.locator("#voiceLevel")).not.toHaveClass(/\bon\b/);
  await expect(page.locator("#voiceStatus")).toHaveText("Listening… Speak, then stop and review your text.");
  await page.locator("#voiceStart").click();
  await page.locator("#voiceStart").click();
  await expect(page.locator("#voiceStatus")).toContainText("Listening…");
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => micLog.requests)).toBe(1);
  await page.locator("#voiceStart").click();
});

for (const permissions of ["none", "throws"]) {
  test(`without a known permission (Permissions API ${permissions === "none" ? "missing" : "failing"}) the meter opens nothing and dictation is as before`, async ({ page, request }) => {
    await installSpeech(page);
    await installMicrophone(page, { permissions });
    await seated(page, request);
    await listen(page);
    await page.waitForTimeout(400);
    expect(await page.evaluate(() => micLog.requests)).toBe(0);
    await expect(page.locator("#voiceLevel")).not.toHaveClass(/\bon\b/);
    await expect(page.locator("#voiceStatus")).toHaveText("Listening… Speak, then stop and review your text.");
    await page.locator("#voiceStart").click();
  });
}
