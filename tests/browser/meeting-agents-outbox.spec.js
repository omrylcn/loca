// An Ask answered through the agent's Outbox: the meeting's card says the answer waits for its approver, then shows it once approved, or says it was not sent.
//
// The Outbox holds only where every writer is proven: the suite's
// invite-only server (playwright.config.js INVITE_ONLY_URL). The agent's
// coworker asks to see its messages outside their places (`outside`), so its
// answer in a Ground loca is held; the loca shows only the wordless line,
// and the meeting's card reads that line. The audio channel is the test's
// (support/meeting.js); every name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { askCoworker, setRules, rulesOffAfterEach } = require("./support/rules");
const { MASTER, openAs, fakeChannel, fakeMedia, roster, joinAndConnect, principalOf } = require("./support/meeting");
const { agentInvite } = require("./support/lobby");

const BASE = process.env.INVITE_ONLY_URL;
test.use({ baseURL: BASE });
rulesOffAfterEach(test);
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);

let pageErrors = [];
test.beforeEach(({ page }) => { pageErrors = []; page.on("pageerror", e => pageErrors.push(e.message)); });
test.afterEach(() => expect(pageErrors).toEqual([]));

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}
async function sessionOf(request, key, name, kind, extra = {}) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind, ...extra } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return r.json();
}
// The approver (the agent's coworker, policy `outside`), the agent seated in a Ground loca, and Ada seated there.
async function stage(request) {
  const t = tag();
  const names = { approver: `mo-oya-${t}`, agent: `mo-backend-${t}`, ada: `mo-ada-${t}`, room: `mo-room-${t}` };
  const approverKey = await admit(request, names.approver, "user");
  const agentKey = await admit(request, names.agent, "agent");
  const approverH = { "x-session-token": (await sessionOf(request, approverKey, names.approver, "user")).session_token };
  const agentH = { "x-session-token": (await sessionOf(request, agentKey, names.agent, "agent")).session_token };
  const asked = await askCoworker(request, agentH, names.approver);
  expect(asked.status(), await asked.text()).toBe(202);
  const accepted = await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: approverH });
  expect(accepted.ok(), await accepted.text()).toBeTruthy();
  const made = await request.post("/rooms", { headers: MASTER, data: { name: names.room } });
  expect(made.status(), await made.text()).toBe(201);
  const invited = await request.post(`/rooms/${names.room}/invites`, { headers: MASTER, data: { name: names.agent } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const invite = await agentInvite(BASE, agentKey, names.room);
  const agentLoca = { "x-session-token": (await sessionOf(request, invite, names.agent, "agent", { loca: names.room })).session_token };
  const agentId = await principalOf(request, names.agent);
  await setRules(request, true);
  const set = await request.put(`/people/${agentId}/outbox-policy`, { headers: approverH, data: { policy: "outside" } });
  expect(set.ok(), await set.text()).toBeTruthy();
  const adaKey = await admit(request, names.ada, "user");
  const adaInvite = await request.post(`/rooms/${names.room}/invites`, { headers: MASTER, data: { name: names.ada, kind: "user" } });
  expect(adaInvite.ok(), await adaInvite.text()).toBeTruthy();
  const ada = { name: names.ada, session: await sessionOf(request, adaKey, names.ada, "user"), id: await principalOf(request, names.ada) };
  return { names, approverH, agentLoca, agent: { id: agentId, name: names.agent }, ada };
}
// Ada in the loca's running meeting with the agent brought in, the Ask's box typed (no recogniser here).
async function askInMeeting(page, request) {
  const s = await stage(request);
  await page.addInitScript(() => { delete window.SpeechRecognition; delete window.webkitSpeechRecognition; });
  await fakeMedia(page);
  const signal = await fakeChannel(page, s.ada);
  await openAs(page, s.ada, s.names.room);
  const people = [[s.ada.name, s.ada.id, 1], ["ece", "p-ece", 2]];
  signal.send({ t: "meetings", rooms: [{ room: s.names.room, count: 2, started_at: Date.now() - 60_000, full: false, agents: 1 }] });
  await joinAndConnect(page, signal, s.names.room, { people });
  signal.send({ ...roster(s.names.room, 2, people), agents: [{ principal_id: s.agent.id, name: s.agent.name, added_by: s.ada.name }] });
  const row = page.locator(`#meetingPanel .meeting-agent[data-agent="${s.agent.id}"]`);
  await row.getByRole("button", { name: `Ask @${s.agent.name}` }).click();
  await row.getByRole("textbox", { name: `Type to @${s.agent.name}` }).fill("is the release tagged");
  const sent = page.waitForResponse(r => r.request().method() === "POST" && r.url().endsWith(`/rooms/${s.names.room}/messages`));
  await row.getByRole("button", { name: "Send", exact: true }).click();
  const askId = (await (await sent).json()).id;
  await expect(row.locator(".meeting-agentstate")).toHaveText("asked · waiting");
  return { ...s, row, askId };
}
async function heldAnswer(request, s, text) {
  const r = await request.post(`/rooms/${s.names.room}/messages`, {
    headers: s.agentLoca, data: { sender: s.names.agent, sender_type: "agent", text, reply_to: s.askId } });
  expect(r.status(), await r.text()).toBe(202);
  return (await r.json()).hold_id;
}

test("a held answer shows as waiting for its approver, never its words, and the approved one replaces it", async ({ page, request }) => {
  const s = await askInMeeting(page, request);
  const words = `Yes, v0.9 is tagged ${tag()}.`;
  const hold = await heldAnswer(request, s, words);
  await expect(s.row.locator(".meeting-agentstate")).toHaveText(`answered · waiting for @${s.names.approver}`);
  const card = s.row.locator(".meeting-answer");
  await expect(card).toHaveText(new RegExp(`Answered · waiting for @${s.names.approver}`));
  await expect(card).not.toContainText(words);
  await expect(card.getByRole("button", { name: "Open in chat" })).toHaveCount(0);
  await expect(page.locator("#feed")).not.toContainText(words);

  const approved = await request.post(`/outbox/${hold}/approve`, { headers: s.approverH });
  expect(approved.ok(), await approved.text()).toBeTruthy();
  await expect(card.locator(".meeting-answertext")).toHaveText(words);
  await expect(card.getByRole("button", { name: "Open in chat" })).toBeVisible();
  await expect(s.row.locator(".meeting-agentstate")).not.toContainText("waiting");
  await expect(page.locator("#feed .row", { hasText: words })).toBeVisible();
});

test("a held answer that is discarded says the answer was not sent", async ({ page, request }) => {
  const s = await askInMeeting(page, request);
  const hold = await heldAnswer(request, s, `Not telling ${tag()}.`);
  await expect(s.row.locator(".meeting-agentstate")).toHaveText(`answered · waiting for @${s.names.approver}`);
  const discarded = await request.post(`/outbox/${hold}/discard`, { headers: s.approverH });
  expect(discarded.ok(), await discarded.text()).toBeTruthy();
  await expect(s.row.locator(".meeting-answer")).toHaveText(/Answer not sent\./);
  await expect(s.row.locator(".meeting-agentstate")).toHaveText(/^(ready|away)$/);
});

test("an answer held after its first part went out shows as waiting, not that part as the answer", async ({ page, request }) => {
  const s = await askInMeeting(page, request);
  const outbox = async policy => expect((await request.put(`/people/${s.agent.id}/outbox-policy`, { headers: s.approverH, data: { policy } })).ok()).toBe(true);
  const card = s.row.locator(".meeting-answer"), first = `Checking ${tag()}.`;
  await outbox("free");
  // The mark `more` is kept where the loca's Meeting is on.
  expect((await request.put(`/rooms/${s.names.room}/extensions/meeting`, { headers: MASTER })).ok()).toBe(true);
  const part = await request.post(`/rooms/${s.names.room}/messages`, {
    headers: s.agentLoca, data: { sender: s.names.agent, sender_type: "agent", text: first, reply_to: s.askId, more: true } });
  expect(part.status(), await part.text()).toBe(201);
  await expect(card.locator(".meeting-answertext")).toHaveText(first);
  await outbox("outside");
  const hold = await heldAnswer(request, s, "Two failed.");
  await expect(s.row.locator(".meeting-agentstate")).toHaveText(`answered · waiting for @${s.names.approver}`);
  await expect(card).toHaveText(new RegExp(`Answered · waiting for @${s.names.approver}`));
  expect((await request.post(`/outbox/${hold}/approve`, { headers: s.approverH })).ok()).toBe(true);
  await expect(card.locator(".meeting-answertext")).toHaveText("Two failed.");
});
