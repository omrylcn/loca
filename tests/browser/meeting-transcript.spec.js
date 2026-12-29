// A Meeting's transcript in the page: Turn on, the banner, the strip, People | Text and its lines, Strike, the end line's Text and Summarize.
//
// The audio channel is the test's (support/meeting.js fakeChannel): it sees
// meeting_transcript and meeting_leave_out and answers with rosters that
// carry `transcript` and with `meeting_text`. The stored text
// (GET and DELETE /rooms/:id/transcript) is answered by the test as the
// server answers for a meeting it ran (page.route), since no meeting runs on
// the file's server; Summarize posts to that server. Names are made per test.
const { test, expect } = require("./support/suite")(__filename);
const { MASTER, stage, openAs, fakeChannel, fakeMedia, roster, joinAndConnect, principalOf } = require("./support/meeting");

let sockets = [], pageErrors = [];
test.beforeEach(({ page }) => {
  sockets = []; pageErrors = [];
  page.on("pageerror", error => pageErrors.push(error.message));
});
test.afterEach(() => {
  for (const socket of sockets) socket.close();
  expect(pageErrors).toEqual([]);
});

// The start every roster of the support's meeting carries.
const STARTED = roster("x", 0, []).started_at;
const panel = page => page.locator("#meetingPanel");
const banner = page => panel(page).locator(".meeting-transcript");
const textList = page => panel(page).locator(".meeting-text .meeting-textlist");
const tones = page => page.evaluate(() => __soundLog.filter(x => x.kind === "transcript").length);
const turnOnExtension = page => page.evaluate(() => {
  state.settings = { ...state.settings, extensions: [...new Set([...(state.settings.extensions || []), "transcript"])] }; renderSettings();
});

// The stored text, as the server would give it. `pages`: the GET answers, one a request, in order; `seen` keeps each request.
async function storedText(page, { pages = [], strike = null, refuse = 0 } = {}) {
  const seen = [];
  await page.route(url => url.pathname.endsWith("/transcript"), async route => {
    const request = route.request(), url = new URL(request.url());
    seen.push({ method: request.method(), query: Object.fromEntries(url.searchParams) });
    if (refuse) { await route.fulfill({ status: refuse, contentType: "text/plain", body: "this extension is off in this loca: transcript (Transcript)" }); return; }
    if (request.method() === "DELETE") { await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ line: strike(Number(url.searchParams.get("line"))) }) }); return; }
    const body = pages.length > 1 ? pages.shift() : pages[0];
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  });
  return seen;
}
// Ada seated in a running meeting of her loca with Ece; the loca's transcript extension on unless `extension` is false.
async function inMeeting(page, request, { extension = true, transcript = { state: "off" } } = {}) {
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  const signal = await fakeChannel(page, me);
  await openAs(page, me, s.room);
  if (extension) await turnOnExtension(page);
  const people = [[me.name, me.id, 1], ["ece", "p-ece", 2]];
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: STARTED, full: false }] });
  await joinAndConnect(page, signal, s.room, { people });
  let rev = 1;
  const send = (t, extra = {}) => signal.send({ ...roster(s.room, ++rev, people), transcript: { left_out: [], transcriber: "up", ...t }, ...extra });
  send(transcript);
  const lines = list => signal.send({ t: "meeting_text", room: s.room, started_at: STARTED, lines: list });
  return { ...s, me, signal, send, lines };
}
const line = (id, kind, from, extra = {}) => ({ id, started_at: STARTED, kind, from, to: from + 2000, text: "", ...extra });
const said = (id, who, from, text, extra = {}) => line(id, "said", from, { principal_id: who.id, name: who.name, text, ...extra });

test("Turn on transcript, then the banner tells everyone who, for how long and that sound is never kept, with Pause and Leave me out", async ({ page, request }) => {
  const s = await inMeeting(page, request);
  await expect(banner(page)).toContainText("Transcript");
  await expect(banner(page)).toContainText("off");
  await expect(panel(page).locator(".meeting-tabs")).toBeHidden();
  await banner(page).getByRole("button", { name: "Turn on transcript" }).click();
  await expect.poll(() => s.signal.sent("meeting_transcript")).toEqual([{ t: "meeting_transcript", room: s.room, on: true }]);

  // The roster says it is on: the banner, the tone once, the tabs; no Turn on any more.
  const before = await tones(page);
  s.send({ state: "on", by: s.me.name });
  await expect.poll(() => tones(page)).toBe(before + 1);
  await expect(banner(page).locator(".meeting-txhead")).toHaveText(`Transcript on · turned on by @${s.me.name}`);
  await expect(banner(page).locator(".meeting-txbody")).toHaveText("Text is kept in this loca for 30 days for everyone in it (people seated later too), and the Master and Smasters "
    + "read it as they read messages; backups hold it until they roll over. Agents in the meeting read it and keep what they read; a summary is an ordinary message. "
    + "Sound is never kept.");
  await expect(banner(page).getByRole("button", { name: "Turn on transcript" })).toHaveCount(0);
  await expect(panel(page).getByRole("tab", { name: "People" })).toHaveAttribute("aria-selected", "true");
  await expect(panel(page).getByRole("tab", { name: "Text" })).toHaveAttribute("aria-selected", "false");

  // Pause, for everyone; the banner says who paused it and offers Resume; no tone for a pause.
  await banner(page).getByRole("button", { name: "Pause" }).click();
  await expect.poll(() => s.signal.sent("meeting_transcript").at(-1)).toEqual({ t: "meeting_transcript", room: s.room, on: false });
  s.send({ state: "paused", by: "ece" });
  await expect(banner(page).locator(".meeting-txhead")).toHaveText("Transcript paused · by @ece");
  await banner(page).getByRole("button", { name: "Resume" }).click();
  await expect.poll(() => s.signal.sent("meeting_transcript").at(-1)).toEqual({ t: "meeting_transcript", room: s.room, on: true });
  s.send({ state: "on", by: "ece" });
  await expect.poll(() => tones(page)).toBe(before + 2);

  // Leave me out: the roster's left_out names me; my face says so, and the banner offers Put me back.
  await banner(page).getByRole("button", { name: "Leave me out" }).click();
  await expect.poll(() => s.signal.sent("meeting_leave_out")).toEqual([{ t: "meeting_leave_out", room: s.room, out: true }]);
  s.send({ state: "on", by: "ece", left_out: [s.me.id] });
  const mine = panel(page).locator(`.meeting-tile[data-person="${s.me.id}"]`);
  await expect(mine.locator(".meeting-badges")).toHaveText("not transcribed");
  await expect(panel(page).locator('.meeting-tile[data-person="p-ece"] .meeting-badges')).toHaveText("");
  await banner(page).getByRole("button", { name: "Put me back" }).click();
  await expect.poll(() => s.signal.sent("meeting_leave_out").at(-1)).toEqual({ t: "meeting_leave_out", room: s.room, out: false });

  // An agent in the meeting reads it; the transcriber gone says so; a refusal is said in the banner.
  s.send({ state: "on", by: "ece", transcriber: "down" }, { agents: [{ principal_id: "p-backend", name: "backend", added_by: s.me.name }] });
  await expect(panel(page).locator('.meeting-agent[data-agent="p-backend"] .meeting-agentreads')).toHaveText("reads the transcript");
  await expect(banner(page).locator(".meeting-txnote")).toHaveText("Paused: the transcriber is unavailable. It goes on by itself when it is back.");
  s.signal.send({ t: "meeting_error", room: s.room, code: "rate", for: "meeting_transcript" });
  await expect(banner(page).getByRole("alert")).toHaveText("Wait a moment, then try again.");
  // Paused by the server: the reason comes from its line, and anyone may resume.
  s.lines([line(9, "paused", Date.now(), { text: "restart" })]);
  s.send({ state: "paused" });
  await expect(banner(page).locator(".meeting-txhead")).toHaveText("Transcript paused · the server restarted; anyone may resume");
  await expect(banner(page).getByRole("button", { name: "Resume" })).toBeVisible();
});

// MEET-9: the page never says a protection is in force before the transcriber confirmed it; the roster
// says what waits (leaving_out, pausing) and the button says so, and cannot be pressed again meanwhile.
test("Leave me out and Pause show a pending state until the roster says they are in force", async ({ page, request }) => {
  const s = await inMeeting(page, request, { transcript: { state: "on", by: "ece" } });
  const mine = panel(page).locator(`.meeting-tile[data-person="${s.me.id}"] .meeting-badges`);
  await banner(page).getByRole("button", { name: "Leave me out" }).click();
  await expect.poll(() => s.signal.sent("meeting_leave_out")).toEqual([{ t: "meeting_leave_out", room: s.room, out: true }]);
  s.send({ state: "on", by: "ece", leaving_out: [s.me.id] });
  const leaving = banner(page).getByRole("button", { name: "Leaving you out…" });
  await expect(leaving).toBeDisabled();
  await expect(banner(page).getByRole("button", { name: "Put me back" })).toHaveCount(0);
  await expect(mine).toHaveText("");
  s.send({ state: "on", by: "ece", left_out: [s.me.id] });
  await expect(banner(page).getByRole("button", { name: "Put me back" })).toBeEnabled();
  await expect(leaving).toHaveCount(0);
  await expect(mine).toHaveText("not transcribed");

  await banner(page).getByRole("button", { name: "Pause" }).click();
  await expect.poll(() => s.signal.sent("meeting_transcript")).toEqual([{ t: "meeting_transcript", room: s.room, on: false }]);
  s.send({ state: "on", by: s.me.name, left_out: [s.me.id], pausing: true });
  await expect(banner(page).getByRole("button", { name: "Pausing…" })).toBeDisabled();
  await expect(banner(page).locator(".meeting-txhead")).toContainText("Transcript on");
  await expect(banner(page).getByRole("button", { name: "Resume" })).toHaveCount(0);
  s.send({ state: "paused", by: s.me.name, left_out: [s.me.id] });
  await expect(banner(page).locator(".meeting-txhead")).toHaveText(`Transcript paused · by @${s.me.name}`);
  await expect(banner(page).getByRole("button", { name: "Pausing…" })).toHaveCount(0);
  await expect(banner(page).getByRole("button", { name: "Resume" })).toBeEnabled();
});

test("Turn on is offered only where the extension is on and a transcriber is there, and the strip says Transcript on before Join", async ({ page, request }) => {
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  const signal = await fakeChannel(page, me);
  await openAs(page, me, s.room);
  await turnOnExtension(page);
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: STARTED, full: false, agents: 1, transcript: true }] });
  const strip = page.locator("#meetingStrip");
  await expect(strip).toContainText("Transcript on");
  await expect(strip).toContainText("1 agent");
  await expect(strip.getByRole("button", { name: "Join" })).toBeVisible();
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: STARTED, full: false }] });
  await expect(strip).not.toContainText("Transcript on");

  const people = [[me.name, me.id, 1], ["ece", "p-ece", 2]];
  await joinAndConnect(page, signal, s.room, { people });
  signal.send({ ...roster(s.room, 2, people), transcript: { state: "off", left_out: [], transcriber: "down" } });
  await expect(banner(page)).toBeHidden();
  signal.send({ ...roster(s.room, 3, people), transcript: { state: "off", left_out: [], transcriber: "up" } });
  await expect(banner(page).getByRole("button", { name: "Turn on transcript" })).toBeVisible();
  // The extension switched off: nothing to turn on.
  await page.evaluate(() => { state.settings = { ...state.settings, extensions: state.settings.extensions.filter(x => x !== "transcript") }; renderSettings(); });
  signal.send({ ...roster(s.room, 4, people), transcript: { state: "off", left_out: [], transcriber: "up" } });
  await expect(banner(page)).toBeHidden();
  // Call information says what is kept.
  await panel(page).getByText("Call information").click();
  await expect(panel(page).locator(".meeting-details")).toContainText("Sound is never kept. If someone turns on the transcript, speech is turned into text by a speech service the Building's operator runs");
  await expect(panel(page).locator(".meeting-details")).toContainText("the Master and Smasters read it as they read messages, and backups hold it until they roll over");
  await expect(panel(page).locator(".meeting-details")).toContainText("Agents in the meeting keep what they read of it.");
});

test("the Text tab reads the stored lines page by page, then follows live ones in spoken order, with event and gap lines and the chip", async ({ page, request }) => {
  const t0 = Date.now() - 50_000;
  const s = await inMeeting(page, request, { transcript: { state: "on", by: "ece" } });
  const ece = { id: "p-ece", name: "ece" };
  const seen = await storedText(page, { pages: [
    { room: s.room, started_at: STARTED, ended: false, keep_until: STARTED + 30 * 86400e3, cursor: 2, more: true,
      lines: [line(1, "on", t0, { principal_id: "p-ece", name: "ece" }), said(2, ece, t0 + 1000, "Shall we ship on Friday?")] },
    { room: s.room, started_at: STARTED, ended: false, keep_until: STARTED + 30 * 86400e3, cursor: 3, more: false,
      lines: [said(3, s.me, t0 + 4000, "If the review lands.")] },
  ] });
  s.send({ state: "on", by: "ece" }, { agents: [{ principal_id: "p-backend", name: "backend", added_by: s.me.name }] });
  await panel(page).getByRole("tab", { name: "Text" }).click();
  await expect(panel(page).getByRole("tab", { name: "Text" })).toHaveAttribute("aria-selected", "true");
  await expect(panel(page).locator(".meeting-grid")).toBeHidden();
  await expect.poll(() => seen.map(r => `${r.method} ${r.query.meeting} ${r.query.after}`)).toEqual([`GET ${STARTED} 0`, `GET ${STARTED} 2`]);
  await expect(textList(page).locator("li")).toHaveText([
    /Transcript turned on by @ece$/, /ece Shall we ship on Friday\?$/, new RegExp(`${s.me.name} If the review lands\\.$`)]);

  // Live lines, out of order: shown by when they were said; a line that called an agent carries its chip.
  s.lines([said(5, ece, t0 + 9000, "Then @backend, is it green?", { named: ["backend"] })]);
  s.lines([said(4, s.me, t0 + 6000, "I will check."), line(6, "agent_in", t0 + 5000, { principal_id: "p-backend", name: "backend" })]);
  s.lines([line(7, "paused", t0 + 10_000, { principal_id: "p-ece", name: "ece" }), line(8, "resumed", t0 + 11_000, { principal_id: "p-ece", name: "ece" }),
    line(9, "gap", t0 + 12_000, { text: "busy" }), line(10, "agent_out", t0 + 20_000, { name: "backend" })]);
  await expect(textList(page).locator("li")).toHaveText([
    /Transcript turned on by @ece$/, /Shall we ship on Friday\?$/, /If the review lands\.$/, new RegExp(`@${s.me.name} added @backend$`),
    /I will check\.$/, /Then @backend, is it green\?\s*→ @backend$/, /Paused by @ece$/, /Resumed by @ece$/,
    /–.* not transcribed \(transcriber busy\)$/, /@backend left$/]);
  await expect(textList(page).locator('[data-line="5"] .meeting-named')).toHaveText("→ @backend");
  await expect(textList(page).locator('[data-line="9"]')).toHaveClass(/gap/);
  await expect(textList(page).locator('[data-line="7"]')).toHaveClass(/event/);
  // The same line again replaces it; nothing is listed twice.
  s.lines([said(4, s.me, t0 + 6000, "I will check now.")]);
  await expect(textList(page).locator('[data-line="4"]')).toContainText("I will check now.");
  await expect(textList(page).locator("li")).toHaveCount(10);
  // People again, by the arrow key as in any tab list: the faces, and no lines in the page.
  await panel(page).getByRole("tab", { name: "Text" }).focus();
  await page.keyboard.press("ArrowLeft");
  await expect(panel(page).getByRole("tab", { name: "People" })).toBeFocused();
  await expect(panel(page).getByRole("tab", { name: "People" })).toHaveAttribute("aria-selected", "true");
  await expect(panel(page).locator(".meeting-grid")).toBeVisible();
  await expect(textList(page).locator("li")).toHaveCount(0);
});

test("Strike is offered on one's own words of the last day only, asked once more, and leaves removed by speaker", async ({ page, request }) => {
  const s = await inMeeting(page, request, { transcript: { state: "on", by: "ece" } });
  const ece = { id: "p-ece", name: "ece" }, now = Date.now();
  const seen = await storedText(page, {
    pages: [{ room: s.room, started_at: STARTED, ended: false, keep_until: 0, cursor: 0, more: false, lines: [] }],
    strike: id => said(id, s.me, now - 5000, "", { struck: true }),
  });
  await panel(page).getByRole("tab", { name: "Text" }).click();
  s.lines([said(21, s.me, now - 25 * 3600e3, "Old words."), said(22, ece, now - 8000, "Her words."), said(23, s.me, now - 5000, "Words to take back.")]);
  await expect(textList(page).locator("li")).toHaveCount(3);
  await expect(textList(page).locator('[data-line="21"] .meeting-strike')).toHaveCount(0);
  await expect(textList(page).locator('[data-line="22"] .meeting-strike')).toHaveCount(0);
  const mine = textList(page).locator('[data-line="23"]');
  await mine.hover();
  await mine.getByRole("button", { name: /Remove your words/ }).click();
  await expect(mine.getByRole("group", { name: "Remove these words?" })).toBeVisible();
  await expect(mine.getByRole("group")).toContainText("Remove these words from the transcript? Agents that already read them, and summaries, keep their copy.");
  await mine.getByRole("button", { name: "Cancel" }).click();
  await expect(mine.getByRole("group")).toHaveCount(0);
  expect(seen.filter(r => r.method === "DELETE")).toEqual([]);
  await mine.hover();
  await mine.getByRole("button", { name: /Remove your words/ }).click();
  await mine.getByRole("button", { name: "Remove", exact: true }).click();
  await expect.poll(() => seen.filter(r => r.method === "DELETE").map(r => r.query.line)).toEqual(["23"]);
  await expect(mine).toContainText("removed by speaker");
  await expect(mine).not.toContainText("Words to take back.");
  // Another's line struck comes again live, and says the same.
  s.lines([said(22, ece, now - 8000, "", { struck: true })]);
  await expect(textList(page).locator('[data-line="22"]')).toContainText("removed by speaker");
});

// An agent of the Building seated in `room` by invite, connected by its own socket.
async function seatAgent(page, request, room, first) {
  const name = `${first}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`.replace(/\d/g, d => "abcdefghij"[d]);
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const session = (await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json()).session_token;
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${encodeURIComponent(room)}&name=${name}&type=agent`, ["loca.v1", `loca.session.${session}`]);
  sockets.push(socket);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  await expect.poll(() => page.evaluate(n => state.members.some(p => p.name === n && p.principal_id), name)).toBe(true);
  return { name, session, id: await principalOf(request, name), room };
}

test("the end line of a transcribed meeting opens its text read-only with its deletion date, and Summarize asks the agent picked", async ({ page, request }) => {
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  await fakeChannel(page, me);
  await openAs(page, me, s.room);
  await turnOnExtension(page);
  const agent = await seatAgent(page, request, s.room, "backend");
  const ended = Date.now() - 60_000, keep = STARTED + 30 * 86400e3;
  const seen = await storedText(page, { pages: [{ room: s.room, started_at: STARTED, ended: true, keep_until: keep, cursor: 2, more: false,
    lines: [line(1, "on", STARTED + 1000, { principal_id: me.id, name: me.name }), said(2, me, STARTED + 3000, "Next week the queue limits.")] }] });
  await page.evaluate(([started, ts]) => {
    addMsg({ id: 990001, kind: "call", sender: "loca", text: "Meeting · 3 people · 4 min", ts: ts - 600_000 });
    addMsg({ id: 990002, kind: "call", sender: "loca", text: "Meeting · 4 people · 32 min", ts, meeting: started });
  }, [STARTED, ended]);
  // A meeting without a transcript: its line as before.
  await expect(page.locator('#feed [data-id="990001"] .meetingline-btn')).toHaveCount(0);
  // A transcribed meeting of one leaves its line too, in the singular, as the server writes it.
  await page.evaluate(started => addMsg({ id: 990003, kind: "call", sender: "loca", text: "Meeting · 1 person · 2 min", ts: Date.now() - 30_000, meeting: started + 1 }), STARTED);
  await expect(page.locator('#feed [data-id="990003"]')).toHaveClass(/meetingline/);
  await expect(page.locator('#feed [data-id="990003"]').getByRole("button", { name: "Text" })).toBeVisible();
  const end = page.locator('#feed [data-id="990002"]');
  const textButton = end.getByRole("button", { name: "Text" }), summarize = end.getByRole("button", { name: "Summarize" });
  await expect(textButton).toBeVisible();
  await expect(summarize).toBeVisible();
  for (const button of [textButton, summarize]) expect((await button.boundingBox()).height).toBeGreaterThanOrEqual(32);

  // Text: the meeting's text, read-only, with the day it is deleted; Close gives the focus back to Text.
  await textButton.click();
  const view = page.locator("#meetingTextView");
  await expect(view).toBeVisible();
  await expect(view.getByRole("heading")).toHaveText(`Transcript · # ${s.room}`);
  const day = await page.evaluate(k => new Date(k).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" }), keep);
  await expect(view.locator(".meeting-viewkeep")).toHaveText(`Read-only · deleted on ${day}`);
  await expect(view.locator(".meeting-viewmeta")).toContainText("Meeting · 4 people · 32 min · ended ");
  await expect(view.locator(".meeting-textlist li")).toHaveText([new RegExp(`Transcript turned on by @${me.name}$`), /Next week the queue limits\.$/]);
  await expect(view.locator(".meeting-strike")).toHaveCount(0);
  expect(seen[0].query).toMatchObject({ meeting: String(STARTED), after: "0" });
  await page.keyboard.press("Escape");
  await expect(view).toBeHidden();
  await expect(textButton).toBeFocused();

  // Summarize: pick the agent; the person's own message names the meeting by its start.
  const posts = [];
  page.on("request", r => { if (r.method() === "POST" && new URL(r.url()).pathname === `/rooms/${s.room}/messages`) posts.push(r.postDataJSON()); });
  await summarize.click();
  const picker = end.getByRole("menu", { name: "Who writes the summary?" });
  await expect(picker).toBeVisible();
  await picker.getByRole("menuitem", { name: `@${agent.name}` }).click();
  await expect.poll(() => posts.length).toBe(1);
  expect(posts[0]).toMatchObject({ target: agent.name, meeting: STARTED, sender_type: "user" });
  expect(posts[0].text).toMatch(new RegExp(`^@${agent.name} please summarize the meeting of .+–.+$`));
  await expect(picker).toBeHidden();
  await expect(end.locator(".meetingline-summary")).toHaveText(`Asked @${agent.name} to summarize…`);
  // The answer to a Summarize (the server marks it `summarize`) names its message: "Summary by" under the line, and Open goes to it.
  // A late Ask of the same meeting, not marked, is no Summarize: its answer does not count.
  await page.evaluate(([started, who, name]) => {
    addMsg({ id: 990008, sender: who, sender_type: "user", target: name, text: `@${name} one more thing`, ts: Date.now(), meeting: started });
    addMsg({ id: 990009, sender: name, sender_type: "agent", text: "A late answer", ts: Date.now(), reply_to: 990008 });
  }, [STARTED, me.name, agent.name]);
  await expect(page.locator('#feed [data-id="990009"]')).toBeVisible();
  await expect(end.locator(".meetingline-summary")).toHaveText(`Asked @${agent.name} to summarize…`);
  await expect(page.locator('#feed [data-id="990008"] .meetingsaid')).toHaveText("said in the meeting");
  await page.evaluate(([started, who, name]) => {
    addMsg({ id: 990010, sender: who, sender_type: "user", target: name, text: `@${name} please summarize`, ts: Date.now(), meeting: started, summarize: true });
    addMsg({ id: 990011, sender: name, sender_type: "agent", text: "Meeting summary", ts: Date.now(), reply_to: 990010 });
  }, [STARTED, me.name, agent.name]);
  await expect(end.locator(".meetingline-summary")).toHaveText(`Summary by @${agent.name} · Open`);
  // The Summarize message is marked as about the meeting, not said in it.
  await expect(page.locator('#feed [data-id="990010"] .meetingsaid')).toHaveText("about the meeting");
  await end.locator(".meetingline-summary").getByRole("button", { name: "Open" }).click();
  await expect(page.locator('#feed [data-id="990011"]')).toBeInViewport();
});

test("the read-only view says so when the loca's transcript extension is off", async ({ page, request }) => {
  const s = await stage(request, { members: ["ada"] });
  await fakeMedia(page);
  await fakeChannel(page, s.people.ada);
  await openAs(page, s.people.ada, s.room);
  await storedText(page, { refuse: 403 });
  await page.evaluate(started => addMsg({ id: 990101, kind: "call", sender: "loca", text: "Meeting · 2 people · 3 min", ts: Date.now(), meeting: started }), STARTED);
  await page.locator('#feed [data-id="990101"]').getByRole("button", { name: "Text" }).click();
  await expect(page.locator("#meetingTextView .meeting-textempty")).toHaveText("The Transcript extension is off in this loca. Its text is kept, and shows again when it is turned back on.");
  await page.locator("#meetingTextView").getByRole("button", { name: "Close the transcript" }).click();
  await expect(page.locator("#meetingTextView")).toHaveCount(0);
});

for (const size of [{ width: 1440, height: 900 }, { width: 400, height: 800 }]) {
  test(`at ${size.width} px the panel's middle scrolls a long Text and the keys stay in view`, async ({ page, request }) => {
    await page.setViewportSize(size);
    const s = await inMeeting(page, request, { transcript: { state: "on", by: "ece" } });
    await storedText(page, { pages: [{ room: s.room, started_at: STARTED, ended: false, keep_until: 0, cursor: 0, more: false, lines: [] }] });
    await panel(page).getByRole("tab", { name: "Text" }).click();
    const t0 = Date.now() - 600_000;
    s.lines(Array.from({ length: 40 }, (_, i) => said(100 + i, { id: "p-ece", name: "ece" }, t0 + i * 5000, `Line ${i} of a long talk about the release train and its checks.`)));
    await expect(textList(page).locator("li")).toHaveCount(40);
    const middle = panel(page).locator(".meeting-middle");
    await expect.poll(() => middle.evaluate(el => el.scrollHeight > el.clientHeight)).toBe(true);
    // The newest line is in view, and so are the keys under the list.
    await expect(textList(page).locator('[data-line="139"]')).toBeInViewport();
    for (const name of ["Mute microphone", "Leave meeting"]) await expect(panel(page).getByRole("button", { name })).toBeInViewport();
    const pause = banner(page).getByRole("button", { name: "Pause" });
    expect((await pause.boundingBox()).height).toBeGreaterThanOrEqual(size.width <= 600 ? 44 : 32);
    if (size.width <= 600) expect((await panel(page).boundingBox()).width).toBe(400);
  });
}
