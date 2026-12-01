const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");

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

async function recipient(request, prefix) {
  const name = `${prefix}-${Date.now().toString(36)}`;
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const invited = await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": token }, data: { name, kind: "agent" },
  })).json();
  const headers = { "x-session-token": session.session_token };
  const profile = await (await request.get("/profile", { headers })).json();
  expect((await request.put("/profile/card", { headers, data: { full_name: "Ömer Yılmaz" } })).ok()).toBeTruthy();
  const base = new URL(test.info().project.use.baseURL);
  const socket = new WebSocket(`ws://${base.host}/ws?room=${ROOM}&name=${name}&type=agent`,
    ["loca.v1", `loca.session.${session.session_token}`]);
  const frames = [];
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  return { name, id: profile.principal.id, socket };
}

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

test("editing, sending, clearing and Escape discard late recognition", async ({ page, request }) => {
  await installSpeech(page);
  await seated(page, request);
  for (const action of ["edit", "send", "clear", "escape"]) {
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
    if (action === "clear") await page.locator("#clearBtn").click();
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
    await page.locator("#voiceSettingsBtn").click();
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(0);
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
  const one = await recipient(request, "voice-replaced");
  try {
    await seated(page, request);
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await page.locator("#voiceStart").click();
    await page.evaluate(({ id, name }) => {
      state.members = state.members.filter(m => m.principal_id !== id);
      state.members.push({ name, type: "agent", principal_id: "pr_replacement" });
      renderMembers();
    }, { id: one.id, name: one.name });
    await expect.poll(() => page.evaluate(() => speechRuns[0].aborted)).toBe(true);
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(0);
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
  const one = await recipient(request, "voice-before-send");
  try {
    await seated(page, request);
    await page.locator("#msg").fill("keep this draft");
    await page.locator("#voiceSettingsBtn").click();
    await page.locator(`#voiceRecipientList input[value="${one.id}"]`).check();
    await page.locator("#voiceClose").click();
    await page.evaluate(({ id, name }) => {
      state.members = state.members.filter(m => m.principal_id !== id);
      state.members.push({ name, type: "agent", principal_id: "pr_later_namesake" });
      renderMembers();
    }, { id: one.id, name: one.name });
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
    await expect(page.locator('#voiceRecipientList input:checked')).toHaveCount(0);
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
    await page.evaluate(() => joinRoom("lobby"));
    await expect(page.locator("#msg")).toHaveValue("keep @manual and this prose");
  } finally { one.socket.close(); }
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
  await expect(page.locator("#voiceStatus")).toContainText("Listening ended");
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
    await expect(page.locator("#voiceLiveHeard")).toHaveText("bas konuş");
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
  await expect(page.locator("#voiceLive")).toBeVisible();
  await expect(page.locator("#voiceLive")).not.toContainText("may send audio");
  expect(await page.evaluate(() => speechRuns.length)).toBe(2);
  const me = await page.evaluate(() => state.principalId);
  expect(await noticed(page)).toEqual([me, "pr_someone_else"]);
});

test("a first hold let go while the browser asks for the microphone says to allow it and hold again", async ({ page, request }) => {
  await installSpeech(page, { graceful: true, asks: true });
  await installMicrophone(page, { permission: "prompt" });
  await seated(page, request);
  await page.locator("#msg").fill("taslak");
  await holdButton(page);
  await expect(page.locator("#voiceLiveStatus")).toHaveText("Allow the microphone, then hold again.");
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
    await expect(page.locator("#voiceLiveStatus")).toContainText("Listening ended");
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
