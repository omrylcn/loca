const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");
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
      speak(utterance) { window.speechCalls.push({ utterance, text: utterance.text, lang: utterance.lang, voice: utterance.voice?.voiceURI }); },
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
async function agent(request, suffix = "a") {
  const name = `speak-${Date.now().toString(36)}-${suffix}`;
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  const sessionResponse = await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } });
  expect(sessionResponse.ok(), await sessionResponse.text()).toBeTruthy();
  const { session_token: session } = await sessionResponse.json();
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${room}&name=${name}&type=agent`, ["loca.v1", `loca.session.${session}`]);
  sockets.push(socket);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  return { name, session };
}
async function post(request, who, text) {
  const response = await request.post(`/rooms/${room}/messages`, {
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
  await page.evaluate(room => window.doConnect(room), room);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await expect(page.locator("#speechBtn")).toBeVisible();
}
const row = (page, id) => page.locator(`#feed .row[data-id="${id}"]`);
const button = (page, id) => row(page, id).locator("[data-speech-id]");
async function listen(page, id) {
  await row(page, id).hover();
  await button(page, id).click();
  if (await page.locator("#speechReadPending").isVisible()) {
    await expect(page.locator("#speechDisclosure")).toBeVisible();
    await page.locator("#speechReadPending").click();
  }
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
  await expect(button(page, message.id)).toBeVisible();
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
  await expect(button(page, message.id)).toHaveText("■ Stop");
  expect(await page.evaluate(() => ({ text: speechCalls[0].text, lang: speechCalls[0].lang, voice: speechCalls[0].voice })))
    .toEqual({ text: "Merhaba, çalışıyorum.", lang: "tr-TR", voice: "stub-tr" });
  await button(page, message.id).click();
  await expect(button(page, message.id)).toHaveText("▶ Listen");
  expect(await page.evaluate(() => speechCancelCount)).toBe(1);
  await finish(page);
  expect(await count(page)).toBe(1);
  expect(posts).toBe(0);
});

test("first manual Listen discloses the speech service and requires an explicit reading choice", async ({ page, request }) => {
  await installSpeech(page);
  const who = await agent(request);
  const message = await post(request, who, "private reply to read");
  await signIn(page, request);
  // Deliberately do not open Read aloud settings before the message action.
  await row(page, message.id).hover();
  await button(page, message.id).click();
  expect(await count(page)).toBe(0);
  await expect(page.locator("#speechPanel")).toBeVisible();
  await expect(page.locator("#speechDisclosure")).toContainText("may send message text");
  await page.locator("#speechClose").click();
  expect(await count(page)).toBe(0);
  await button(page, message.id).click();
  await page.locator("#speechVoice").selectOption("stub-en");
  await page.locator("#speechReadPending").click();
  expect(await count(page)).toBe(1);
  expect(await page.evaluate(() => speechCalls[0].voice)).toBe("stub-en");
  await expect(page.locator("#speechPanel")).toBeHidden();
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

test("the language and voice are remembered in this browser; the notice is not asked again; who is read is forgotten", async ({ page, request }) => {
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
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await expect(page.locator("#speechAgents input:checked")).toHaveCount(0);
  await page.locator("#speechClose").click();
  // The notice was read beside the automatic-reading switch: Listen reads at once.
  await row(page, message.id).hover();
  await button(page, message.id).click();
  await expect(page.locator("#speechPanel")).toBeHidden();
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
  await page.evaluate(other => joinRoom(other), otherRoom);
  await expect(page.locator("#curRoom")).toHaveText(otherRoom);
  expect(await page.evaluate(() => speechCancelCount)).toBe(3);
  await finish(page);
  expect(await count(page)).toBe(3);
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
  await expect(unsupported.locator("#speechPanel")).toBeVisible();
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
  await page.evaluate(() => speechCalls[0].utterance.onerror({ error: "not-allowed" }));
  await expect(row(page, failure.id).locator("[data-speech-note]")).toContainText("Press Listen");
  await page.locator("#speechBtn").click();
  await expect(page.locator("#speechAuto")).not.toBeChecked();
  await page.locator("#speechClose").click();
  await listen(page, failure.id);
  expect(await count(page)).toBe(2);
  await finish(page);
  await expect(button(page, failure.id)).toHaveText("▶ Listen");
  await context.close();
});
