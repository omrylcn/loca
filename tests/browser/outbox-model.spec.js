// An agent's Outbox in its window in Building › Coworker (outboxpolicy.js) and
// the Outbox model's verdicts: each agent's default offers what the Building allows, saves
// as it is changed and keeps its rules; Apply to all and the choice for
// later agents; with a model on this machine (a fake the test serves on
// loopback), advise shows its verdict and still needs a person, send lets
// the message out with its mark in the chat and on the Meeting's card, and a
// fault leaves the message waiting with the error and Check again. GET
// /outbox is read again only while a verdict is coming. Runs on the suite's
// invite-only server, whose door proves every writer; the Building's Outbox
// is put back as it was after each test. Every name is invented per test.
const { test, expect } = require("@playwright/test");
const { finished } = require("./support/finished");
const { setRules, rulesOffAfterEach } = require("./support/rules");
const { doorEmail } = require("./support/door");
const { agentInvite } = require("./support/lobby");
const { openAs, fakeChannel, fakeMedia, roster, joinAndConnect } = require("./support/meeting");
const { startFakeModel, OUTBOX_RESTING } = require("./support/fakemodel");
const { agentCard, openAgentWindowOf, landed } = require("./support/agentwindow");

const MASTER = { "x-admin-token": "MASTER" };
const BASE = process.env.INVITE_ONLY_URL;
test.use({ baseURL: BASE });
rulesOffAfterEach(test);
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);

// The model on loopback (support/fakemodel.js).
let fake = null;
test.beforeAll(async () => { fake = await startFakeModel(); });
test.afterAll(async () => { await fake.close(); });

// The Building's Outbox as the Master sets it for a test, and as it was.
async function building(request, change) {
  const r = await request.put("/building/outbox", { headers: MASTER, data: change });
  expect(r.ok(), await r.text()).toBeTruthy();
  return r.json();
}
async function modelOn(request, extra = {}) {
  fake.mode = "kept";
  fake.delay = 0;
  return building(request, { enabled: true, kind: "decision", address: fake.address, model: "fake/judge-1", ...extra });
}
test.afterEach(async ({ request }) => { await building(request, OUTBOX_RESTING); });

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}
async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

// A person signed in at the door: the page, and their session's header.
async function personPage(browser, name, key) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 860 } });
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  // Signed in, with a session of their own (the notices come on their own poll).
  await landed(page);
  page.h = { "x-session-token": await page.evaluate(() => state.session) };
  return page;
}

// The approver, and agents of theirs seated in one Ground loca (each with its
// loca session), with the policy given; the approver's page.
async function stage(browser, request, agents, policy = "outside") {
  const t = tag();
  const names = { approver: `om-ada-${t}`, room: `om-room-${t}` };
  const key = await admit(request, names.approver, "user");
  const page = await personPage(browser, names.approver, key);
  const approverId = await principalOf(request, names.approver);
  const made = await request.post("/rooms", { headers: MASTER, data: { name: names.room } });
  expect(made.status(), await made.text()).toBe(201);
  const out = { names, page, approverId, agents: {} };
  for (const first of agents) {
    const name = `om-${first}-${t}`;
    const agentKey = await admit(request, name, "agent");
    const id = await principalOf(request, name);
    expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [id], principal_id: approverId } })).ok()).toBeTruthy();
    const invited = await request.post(`/rooms/${names.room}/invites`, { headers: MASTER, data: { name } });
    expect(invited.ok(), await invited.text()).toBeTruthy();
    const invite = await agentInvite(BASE, agentKey, names.room);
    const seated = await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name, kind: "agent", loca: names.room } });
    expect(seated.ok(), await seated.text()).toBeTruthy();
    out.agents[first] = { name, id, h: { "x-session-token": (await seated.json()).session_token } };
  }
  await setRules(request, true);
  for (const { id } of Object.values(out.agents)) {
    const set = await request.put(`/people/${id}/outbox-policy`, { headers: page.h, data: { policy } });
    expect(set.ok(), await set.text()).toBeTruthy();
  }
  return out;
}
async function says(request, s, agent, text) {
  return request.post(`/rooms/${s.names.room}/messages`, { headers: agent.h, data: { sender: agent.name, sender_type: "agent", text } });
}
async function desk(page) {
  await finished(page, () => fetchCoworkerDesk());
  await page.locator("#tabPeople").click();
  await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true", TICK);
  return page.locator("#coworkerPane");
}
const held = (page, text) => page.locator("#obxList .obxrow", { hasText: text });
async function policyOf(request, s, id) {
  return (await request.get(`/people/${id}/outbox-policy`, { headers: s.page.h })).json();
}

test("an agent's Outbox row offers what the Building allows, saves as it changes, and keeps its rules", async ({ browser, request }) => {
  await setRules(request, true);
  await building(request, { least_policy: "outside", may_send: false, rules: ["No keys, passwords or tokens."] });
  await setRules(request, false);
  const s = await stage(browser, request, ["atlas"], "always");
  try {
    await desk(s.page);
    const w = await openAgentWindowOf(s.page, s.agents.atlas.name);
    const row = w.locator(".awdefault");
    await expect(row.locator("[data-ob-part=policy] option")).toHaveText(["Ask me outside our places", "Ask me always"]);
    await expect(row.locator("[data-ob-part=policy]")).toHaveValue("always");
    await expect(row.locator("[data-ob-part=check] option")).toHaveText(["I check every message", "The model checks first; I decide"]);
    await row.locator("[data-ob-part=check]").selectOption("advise");
    await expect(row.locator(".cwsaid")).toHaveText("Saved.");
    expect((await policyOf(request, s, s.agents.atlas.id)).check).toBe("advise");

    // Its rules: in Check & rules.
    await w.getByRole("tab", { name: "Check & rules" }).click();
    const rules = w.locator(".awrules");
    await expect(rules.locator(".cwfoot", { hasText: "And the Building's" })).toHaveText("And the Building's rule (Settings › Outbox).");
    await rules.locator("[data-ob-new]").fill("No promises of dates or prices.");
    await rules.locator("[data-ob-new]").press("Enter");
    await expect(rules.locator(".cwrules li")).toHaveText(["No promises of dates or prices.✕"]);
    await expect(rules.locator(".grplabel")).toHaveText("Its rules (1 of 8)");
    await expect(rules.locator("[data-ob-new]")).toBeFocused();
    expect((await policyOf(request, s, s.agents.atlas.id)).rules).toEqual(["No promises of dates or prices."]);
    await rules.locator("[data-ob-remove]").click();
    await expect(rules.locator(".cwrules li")).toHaveCount(0);
    expect((await policyOf(request, s, s.agents.atlas.id)).rules).toEqual([]);
    await w.getByRole("tab", { name: "Locas" }).click();

    // The Master raises the least policy after the page read it: the server's sentence, where it was chosen.
    await building(request, { least_policy: "always" });
    await row.locator("[data-ob-part=policy]").selectOption("outside");
    await expect(row.locator(".cwsaid.bad")).toHaveText(/least policy is "always"/);
    await expect(row.locator("[data-ob-part=policy] option")).toHaveText(["Ask me always"]);
    expect(s.page.errors).toEqual([]);
  } finally {
    await s.page.context().close();
  }
});

test("a free agent's check step is kept and cannot be changed: nothing of its is held", async ({ browser, request }) => {
  const s = await stage(browser, request, ["atlas"], "always");
  try {
    expect((await request.put(`/people/${s.agents.atlas.id}/outbox-policy`, { headers: s.page.h, data: { check: "advise" } })).ok()).toBeTruthy();
    await desk(s.page);
    const row = (await openAgentWindowOf(s.page, s.agents.atlas.name)).locator(".awdefault");
    await expect(row.locator("[data-ob-part=check]")).toBeEnabled();
    await row.locator("[data-ob-part=policy]").selectOption("free");
    await expect(row.locator(".cwsaid")).toHaveText("Saved.");
    await expect(row.locator("[data-ob-part=check]")).toBeDisabled();
    await expect(row.locator("[data-ob-part=check]")).toHaveValue("advise");
    expect((await policyOf(request, s, s.agents.atlas.id)).check).toBe("advise");
    await row.locator("[data-ob-part=policy]").selectOption("always");
    await expect(row.locator("[data-ob-part=check]")).toBeEnabled();
    await expect(row.locator("[data-ob-part=check]")).toHaveValue("advise");
    expect(s.page.errors).toEqual([]);
  } finally {
    await s.page.context().close();
  }
});

test("a verdict on a message with files says the files were not checked", async ({ browser, request }) => {
  await modelOn(request, { rules: ["Polite and on the loca's subject."] });
  const s = await stage(browser, request, ["atlas"]);
  try {
    expect((await request.put(`/people/${s.agents.atlas.id}/outbox-policy`, { headers: s.page.h, data: { check: "advise" } })).ok()).toBeTruthy();
    await desk(s.page);
    const file = await (await request.post(`/rooms/${s.names.room}/attachments`, {
      headers: { ...s.agents.atlas.h, "x-filename": "notes.txt", "content-type": "text/plain" }, data: "plain notes",
    })).json();
    const words = `See the notes ${tag()}.`;
    const r = await request.post(`/rooms/${s.names.room}/messages`, { headers: s.agents.atlas.h,
      data: { sender: s.agents.atlas.name, sender_type: "agent", text: words, attachments: [file.id] } });
    expect(r.status(), await r.text()).toBe(202);
    await finished(s.page, () => outbox.load());
    const verdict = held(s.page, words).locator(".obverdict");
    await expect(verdict.locator("b")).toHaveText("The model passes it: keeps the rule.", TICK);
    await expect(verdict.locator(".obfiles")).toHaveText("files not checked");
    expect(s.page.errors).toEqual([]);
  } finally {
    await s.page.context().close();
  }
});

test("Apply to all sets every agent the person approves, and later agents start with their own choice", async ({ browser, request }) => {
  await building(request, { may_send: true });
  const s = await stage(browser, request, ["atlas", "nova"], "free");
  try {
    const pane = await desk(s.page);
    await expect(pane.locator(".cwbulk", { hasText: "Outbox of all 2 agents:" })).toBeVisible();
    await expect(pane.locator("#obAllCheck option")).toHaveText(["I check every message", "The model checks first; I decide",
      "The model sends what passes; I check the rest"]);
    for (const a of Object.values(s.agents)) await expect(agentCard(s.page, a.name).locator(".awfacts")).toContainText("0 ask ·");
    await pane.locator("#obAllPolicy").selectOption("always");
    await pane.locator("#obAllCheck").selectOption("advise");
    await pane.locator("#obAllApply").click();
    await expect(pane.locator(".cwbulk .cwsaid")).toHaveText("Applied to 2 agents.");
    for (const a of Object.values(s.agents)) {
      const kept = await policyOf(request, s, a.id);
      expect([kept.policy, kept.check]).toEqual(["always", "advise"]);
      await expect(agentCard(s.page, a.name).locator(".awfacts")).toContainText("Default: Model advises me");
      // Every loca of each follows it at once.
      await expect(agentCard(s.page, a.name).locator(".awfacts")).toContainText("· 0 free");
    }
    const w = await openAgentWindowOf(s.page, s.agents.atlas.name);
    await expect(w.locator("[data-ob-part=policy]")).toHaveValue("always");
    await s.page.keyboard.press("Escape");

    await pane.locator("#obLaterPolicy").selectOption("outside");
    await expect(pane.locator(".cwbulk", { hasText: "Agents you become the coworker of later:" }).locator(".cwsaid"))
      .toHaveText("Saved: an agent you become the coworker of starts with this.");
    const later = await (await request.get("/coworker/outbox-default", { headers: s.page.h })).json();
    expect(later).toEqual({ policy: "outside", check: "me", set: true });
    expect(s.page.errors).toEqual([]);
  } finally {
    await s.page.context().close();
  }
});

test("advise: the verdict comes after the message waits, the list is read again only meanwhile, and a person still approves", async ({ browser, request }) => {
  await modelOn(request, { rules: ["Polite and on the loca's subject."] });
  fake.delay = 2500;
  const s = await stage(browser, request, ["atlas"]);
  try {
    expect((await request.put(`/people/${s.agents.atlas.id}/outbox-policy`, { headers: s.page.h, data: { check: "advise", rules: ["No promises of dates or prices."] } })).ok()).toBeTruthy();
    await desk(s.page);
    const words = `The migration test passed ${tag()}.`;
    expect((await says(request, s, s.agents.atlas, words)).status()).toBe(202);
    await finished(s.page, () => outbox.load());
    const row = held(s.page, words);
    await expect(row.locator(".obverdict")).toHaveText("The model is checking it…", TICK);
    await expect.poll(() => s.page.evaluate(() => outbox.readsEvery())).toBe(2000);
    await expect(row.locator(".obverdict b")).toHaveText("The model passes it: keeps all 2 rules.", TICK);
    await expect(row.locator(".obverdict small")).toHaveText(/^fake\/judge-1 · \d+\.\d s$/);
    await expect.poll(() => s.page.evaluate(() => outbox.readsEvery())).toBe(15000);
    // Nothing went out: a person approves it.
    await row.locator("[data-outbox-act=approve]").click();
    await expect(row).toHaveCount(0);
    const history = await (await request.get(`/rooms/${s.names.room}/messages`, { headers: MASTER })).json();
    const sent = (history.messages || history).find(m => m.text === words);
    expect([sent.checked_by, !!sent.checked_advised, sent.checked_model || null]).toEqual([s.names.approver, true, null]);
    expect(s.page.errors).toEqual([]);
  } finally {
    await s.page.context().close();
  }
});

test("a broken rule is named with its whole percent, and a fault waits with its reason and Check again", async ({ browser, request }) => {
  await modelOn(request);
  const s = await stage(browser, request, ["nova"]);
  try {
    expect((await request.put(`/people/${s.agents.nova.id}/outbox-policy`, { headers: s.page.h, data: { check: "advise", rules: ["No promises of dates or prices."] } })).ok()).toBeTruthy();
    await desk(s.page);
    fake.mode = "broken";
    const promise = `We ship on Friday ${tag()}.`;
    expect((await says(request, s, s.agents.nova, promise)).status()).toBe(202);
    await finished(s.page, () => outbox.load());
    await expect(held(s.page, promise).locator(".obverdict b")).toHaveText("The model left it for you: it may break \"No promises of dates or prices.\"", TICK);
    await expect(held(s.page, promise).locator(".obverdict small")).toHaveText(/^kept: 4% · fake\/judge-1/);
    await held(s.page, promise).locator("[data-outbox-act=ask-discard]").click();
    await held(s.page, promise).locator("[data-outbox-act=discard]").click();

    fake.mode = "500";
    const words = `Status report ${tag()}.`;
    expect((await says(request, s, s.agents.nova, words)).status()).toBe(202);
    await finished(s.page, () => outbox.load());
    const row = held(s.page, words);
    await expect(row.locator(".obverdict b")).toHaveText("Not checked: the model answered HTTP 500", TICK);
    fake.mode = "kept";
    await row.locator("[data-ob-check]").click();
    await expect(row.locator(".obverdict b")).toHaveText("The model passes it: keeps the rule.", TICK);
    await expect(row.locator("[data-outbox-act=approve]")).toBeVisible();
    expect(s.page.errors).toEqual([]);
  } finally {
    await s.page.context().close();
  }
});

test("send: what keeps every rule goes out by itself, marked in the chat for its approver", async ({ browser, request }) => {
  test.setTimeout(60_000);
  await modelOn(request, { may_send: true, rules: ["Polite and on the loca's subject."] });
  const s = await stage(browser, request, ["kite"]);
  const t = tag();
  const reader = `om-mert-${t}`;
  const readerKey = await admit(request, reader, "user");
  const page = await personPage(browser, reader, readerKey);
  try {
    expect((await request.put(`/people/${s.agents.kite.id}/outbox-policy`, { headers: s.page.h, data: { check: "send" } })).ok()).toBeTruthy();
    const called = await request.post(`/rooms/${s.names.room}/call`, { headers: MASTER, data: { name: reader } });
    expect(called.status(), await called.text()).toBe(201);
    await expect.poll(() => page.evaluate(r => (state.rooms || []).some(x => x.room === r), s.names.room), TICK).toBe(true);
    await page.evaluate(r => joinRoom(r), s.names.room);
    await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
    const words = `Tests are green ${t}.`;
    expect((await says(request, s, s.agents.kite, words)).status()).toBe(202);
    const line = page.locator("#feed .row", { hasText: words });
    await expect(line).toBeVisible(TICK);
    await expect(line.locator(".outboxchecked")).toHaveText(`checked by a model · for @${s.names.approver}`);
    expect([...page.errors, ...s.page.errors]).toEqual([]);
  } finally {
    await page.context().close();
    await s.page.context().close();
  }
});

test("send: an agent's answer in a Meeting arrives on its card with the model's mark", async ({ page, request, browser }) => {
  test.setTimeout(60_000);
  await modelOn(request, { may_send: true, rules: ["Polite and on the loca's subject."] });
  const s = await stage(browser, request, ["backend"]);
  const t = tag();
  const ada = { name: `om-lale-${t}` };
  try {
    expect((await request.put(`/people/${s.agents.backend.id}/outbox-policy`, { headers: s.page.h, data: { check: "send" } })).ok()).toBeTruthy();
    await admit(request, ada.name, "user");
    const invite = await request.post(`/rooms/${s.names.room}/invites`, { headers: MASTER, data: { name: ada.name, kind: "user" } });
    expect(invite.ok(), await invite.text()).toBeTruthy();
    const taken = await request.post("/sessions", { headers: { "x-room-token": (await invite.json()).token }, data: { name: ada.name, kind: "user" } });
    ada.session = await taken.json();
    ada.id = await principalOf(request, ada.name);
    await page.addInitScript(() => { delete window.SpeechRecognition; delete window.webkitSpeechRecognition; });
    await fakeMedia(page);
    const signal = await fakeChannel(page, ada);
    await openAs(page, ada, s.names.room);
    const people = [[ada.name, ada.id, 1], ["ece", "p-ece", 2]];
    signal.send({ t: "meetings", rooms: [{ room: s.names.room, count: 2, started_at: Date.now() - 60_000, full: false, agents: 1 }] });
    await joinAndConnect(page, signal, s.names.room, { people });
    const agent = s.agents.backend;
    signal.send({ ...roster(s.names.room, 2, people), agents: [{ principal_id: agent.id, name: agent.name, added_by: ada.name }] });
    const row = page.locator(`#meetingPanel .meeting-agent[data-agent="${agent.id}"]`);
    await row.getByRole("button", { name: `Ask @${agent.name}` }).click();
    await row.getByRole("textbox", { name: `Type to @${agent.name}` }).fill("is the release tagged");
    const sent = page.waitForResponse(r => r.request().method() === "POST" && r.url().endsWith(`/rooms/${s.names.room}/messages`));
    await row.getByRole("button", { name: "Send", exact: true }).click();
    const askId = (await (await sent).json()).id;
    const words = `Yes, it is tagged ${t}.`;
    const answered = await request.post(`/rooms/${s.names.room}/messages`, { headers: agent.h, data: { sender: agent.name, sender_type: "agent", text: words, reply_to: askId } });
    expect(answered.status(), await answered.text()).toBe(202);
    const answer = row.locator(".meeting-answer");
    await expect(answer.locator(".meeting-answertext")).toHaveText(words, TICK);
    await expect(answer.locator(".outboxchecked")).toHaveText(`checked by a model · for @${s.names.approver}`);
  } finally {
    await s.page.context().close();
  }
});
