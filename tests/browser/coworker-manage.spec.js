// Building › Coworker's management (coworkermanage.js): the Master gives the
// agents with no coworker to people, several at once after a confirm that
// says what happens, or one by one; changes a person's agent and takes it
// back; a person hands an agent back and asks for one with no coworker,
// which the Master approves; the person an agent asks is asked once how its
// messages go out, in the tab and in the notice, and a request answered in
// the notice leaves the tab behind it; the Master's Approve of an agent's
// join request names its coworker, and drops one who can no longer be one. A
// refusal is the server's own sentence where the button was. Runs on the suite's invite-only server
// (playwright.config.js), whose door proves every writer, with the coworker
// rules on: off there is no such tab (coworker-off.spec.js). They are turned
// off again after each test, and a test that sets floors or agents' requests
// first turns them off meanwhile. Every name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { doorEmail } = require("./support/door");
const { askCoworker, setRules, rulesOffAfterEach } = require("./support/rules");
const { agentCard, openAgentWindowOf, landed } = require("./support/agentwindow");

const MASTER = { "x-admin-token": "MASTER" };
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

test.use({ baseURL: process.env.INVITE_ONLY_URL });
rulesOffAfterEach(test);
test.beforeEach(async ({ request }) => { await setRules(request, true); });

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const context = await browser.newContext();
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  return page;
}

async function admit(request, name, kind) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  return (await admitted.json()).token;
}

// A person signed in at the door: the page, and their session's header.
async function personPage(browser, request, name) {
  const token = await admit(request, name, "user");
  const context = await browser.newContext();
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  // Signed in, with a session of their own (the notices come on their own poll).
  await landed(page);
  page.h = { "x-session-token": await page.evaluate(() => state.session) };
  return page;
}

// A Smaster signed in with their own key: the page, and their session's header.
async function smasterPage(browser, request, name) {
  const made = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  const info = await (await request.post("/sessions", { headers: { "x-admin-token": made.token }, data: { name, kind: "user" } })).json();
  const context = await browser.newContext();
  const page = await context.newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("smaster");
  page.h = { "x-session-token": info.session_token };
  return page;
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

// An agent admitted and signed in: its id and its session's header.
async function agent(request, name) {
  const token = await admit(request, name, "agent");
  const info = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json();
  return { id: await principalOf(request, name), h: { "x-session-token": info.session_token } };
}

async function coworkerOf(request, agentId) {
  return (await (await request.get(`/people/${agentId}/coworker`, { headers: MASTER })).json()).coworker;
}

// The Master's Building › Coworker, read again now.
async function masterDesk(page) {
  await page.evaluate(() => switchTab("people"));
  await finished(page, () => fetchPeople());
  await finished(page, () => fetchCoworkerDesk());
  await page.locator("#btabCoworker").click();
  await expect(page.locator("#cwDesk .cwfilters")).toBeVisible(TICK);
  return page.locator("#coworkerPane");
}
async function personDesk(page) {
  await finished(page, () => fetchCoworkerDesk());
  await page.locator("#tabPeople").click();
  await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true", TICK);
  return page.locator("#coworkerPane");
}
async function openCard(page, id) {
  await finished(page, () => fetchGroups(false));
  await expect.poll(() => page.evaluate(id => !!personIdentityById(id), id)).toBe(true);
  await finished(page, id => openPersonCardById(id), id);
  await expect(page.locator("#personCard")).toBeVisible();
}
const card = (pane, name) => agentCard(pane.page(), name);
// Set, Change and Hand back: in the agent's window, on its Coworker tab.
const coworkerTab = (pane, name) => openAgentWindowOf(pane.page(), name, "Coworker");
const closeWindow = async pane => {
  await pane.page().keyboard.press("Escape");
  await expect(pane.page().locator("#agentWindow")).toBeHidden();
};

test("the Master ticks agents with no coworker, is told what Set does, and gives them to one person at once", async ({ browser, request }) => {
  const t = tag();
  const ada = `ada-${t}`, build = `build-${t}`, docs = `docs-${t}`;
  await admit(request, ada, "user");
  const adaId = await principalOf(request, ada);
  const b = await agent(request, build);
  const d = await agent(request, docs);
  const master = await masterPage(browser, request);
  try {
    const pane = await masterDesk(master);
    await expect(pane.locator("[data-cw-filter=none]")).toHaveAttribute("aria-pressed", "true");
    await expect(pane.locator(".cwnudge")).toContainText("no coworker");
    await expect(card(pane, build)).toBeVisible();

    await card(pane, build).locator("[data-cw-tick]").check();
    await card(pane, docs).locator("[data-cw-tick]").check();
    const bar = pane.locator(".cwbulk");
    await expect(bar).toContainText("2 selected:");
    await expect(bar.locator("[data-cw-bulk=ask]")).toBeDisabled();
    await bar.locator("#cwBulkTo").selectOption({ label: `@${ada}` });
    await bar.locator("[data-cw-bulk=ask]").click();

    // The confirm says what happens before anything is done.
    const confirm = pane.locator(".cwconfirm");
    await expect(confirm.locator("b")).toHaveText(`@${ada} becomes the coworker of @${build} and @${docs}.`);
    await expect(confirm.locator("li")).toHaveText([
      `Each agent's Outbox keeps its policy, check step and rules; what waits for you now waits for @${ada}.`,
      `@${ada} and both agents are told. Seats stay where they are.`,
    ]);
    expect((await coworkerOf(request, b.id)).master).toBe(true);
    await confirm.locator("[data-cw-bulk=set]").click();
    await expect(pane.locator("#cwNotice")).toHaveText(new RegExp(`^@${ada} is the coworker of @(${build} and @${docs}|${docs} and @${build}) now\\.$`));
    await expect(card(pane, build)).toHaveCount(0);
    expect((await coworkerOf(request, b.id)).principal_id).toBe(adaId);
    expect((await coworkerOf(request, d.id)).principal_id).toBe(adaId);

    // Works with others lists them under the person.
    await pane.locator("[data-cw-filter=everyone]").click();
    const theirs = pane.locator(".cwlabel", { hasText: `Works with @${ada}` });
    await expect(theirs).toBeVisible();
    await expect(theirs.locator("+ .awcards .cwagent")).toHaveCount(2);
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
  }
});

// The page keeps the list it has, whatever it reads, until it writes a
// coworker: what changes meanwhile it learns from the write's answer.
async function keepsItsList(page) {
  let list = await page.evaluate(() => JSON.stringify(cwView));
  await page.route(/\/coworker\/agents(\?|$)/, route => (list ? route.fulfill({ contentType: "application/json", body: list }) : route.continue()));
  await page.route("**/coworker/assign", route => { list = null; return route.continue(); });
  return async () => { list = await page.evaluate(() => JSON.stringify(cwView)); };
}

test("Set on one card, and a refusal is the server's own sentence there; one refusal in several changes none", async ({ browser, request }) => {
  const t = tag();
  const mert = `mert-${t}`, gone = `gone-${t}`, help = `help-${t}`, held = `held-${t}`;
  await admit(request, mert, "user");
  await admit(request, gone, "user");
  const mertId = await principalOf(request, mert);
  const h = await agent(request, help);
  await agent(request, held);
  const master = await masterPage(browser, request);
  try {
    const pane = await masterDesk(master);
    // The person leaves after the page read the list: Set says why it did nothing.
    const keepAgain = await keepsItsList(master);
    const residents = await (await request.get("/residents", { headers: MASTER })).json();
    const membership = residents.find(r => r.name === gone).membership_id;
    expect((await request.delete(`/members/${encodeURIComponent(membership)}`, { headers: MASTER })).ok()).toBeTruthy();
    const helpCard = card(pane, help);
    let win = await coworkerTab(pane, help);
    await expect(win.locator("[data-cw-set]")).toBeDisabled();
    await win.locator("[data-cw-pick]").selectOption({ label: `@${gone}` });
    await win.locator("[data-cw-set]").click();
    await expect(win.locator(".cwsaid.bad")).toHaveText("nobody in this Building has that principal id");
    expect((await coworkerOf(request, h.id)).master).toBe(true);
    await closeWindow(pane);

    // Several at once, one of them suspended meanwhile: nothing changes.
    await finished(master, () => fetchCoworkerDesk());
    await keepAgain();
    await helpCard.locator("[data-cw-tick]").check();
    await card(pane, held).locator("[data-cw-tick]").check();
    await pane.locator("#cwBulkTo").selectOption({ label: `@${mert}` });
    const suspendedId = (await (await request.get("/residents", { headers: MASTER })).json()).find(r => r.name === held).membership_id;
    expect((await request.post(`/members/${encodeURIComponent(suspendedId)}/suspension`, { headers: MASTER, data: { suspended: true } })).ok()).toBeTruthy();
    await pane.locator("[data-cw-bulk=ask]").click();
    await pane.locator("[data-cw-bulk=set]").click();
    // The server's answer for a suspended agent, in the bar the button was in.
    await expect(pane.locator("[data-cw-said=bulk]")).toHaveText(`@${held} is suspended: no coworker is set for it until it is back`);
    expect((await coworkerOf(request, h.id)).master).toBe(true);

    // One agent, one person: done.
    win = await coworkerTab(pane, help);
    await win.locator("[data-cw-pick]").selectOption({ label: `@${mert}` });
    await win.locator("[data-cw-set]").click();
    await expect(pane.locator("#cwNotice")).toHaveText(`@${mert} is the coworker of @${help} now.`);
    expect((await coworkerOf(request, h.id)).principal_id).toBe(mertId);
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
  }
});

test("under Works with others the Master changes a person's agent, after a line that says what goes with it, and takes one back", async ({ browser, request }) => {
  const t = tag();
  const ada = `ada-${t}`, mert = `mert-${t}`, atlas = `atlas-${t}`;
  const adaPage = await personPage(browser, request, ada);
  await admit(request, mert, "user");
  const adaId = await principalOf(request, ada);
  const mertId = await principalOf(request, mert);
  const a = await agent(request, atlas);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [a.id], principal_id: adaId } })).ok()).toBeTruthy();
  const rule = await request.put(`/people/${a.id}/outbox-policy`, { headers: adaPage.h, data: { rules: ["Only about the release."] } });
  expect(rule.ok(), await rule.text()).toBeTruthy();
  const master = await masterPage(browser, request);
  try {
    const pane = await masterDesk(master);
    await pane.locator("[data-cw-filter=everyone]").click();
    await expect(card(pane, atlas).locator(".awfacts")).toContainText(`@${ada}`);
    const atlasCard = await coworkerTab(pane, atlas);
    await expect(atlasCard.locator("[data-cw-pick]")).toHaveValue(adaId);
    await expect(atlasCard.locator("[data-cw-change]")).toBeDisabled();
    await atlasCard.locator("[data-cw-pick]").selectOption(mertId);
    // Another person's agent: the Master reads neither count, and the parts are named.
    await expect(atlasCard.locator(".cwfoot")).toHaveText(`Changing to @${mert}: its waiting messages and its Outbox (policy, check step and rules) go with it to @${mert}; ` +
      `@${ada}, @${mert} and @${atlas} are told; seats @${ada}'s pass gave end, other seats stay.`);
    await atlasCard.locator("[data-cw-change]").click();
    await expect(pane.locator("#cwNotice")).toHaveText(`@${mert} is the coworker of @${atlas} now.`);
    await expect(pane.locator(".cwlabel", { hasText: `Works with @${mert}` })).toBeVisible();
    expect((await coworkerOf(request, a.id)).principal_id).toBe(mertId);

    await atlasCard.locator("[data-cw-back]").click();
    await expect(pane.locator("#cwNotice")).toHaveText(`@${atlas} has no coworker now: you approve its Outbox.`);
    await closeWindow(pane);
    expect((await coworkerOf(request, a.id)).master).toBe(true);
    // Its rules went with it, and came back: the Master approves it now.
    const own = { "x-session-token": await master.evaluate(() => state.session) };
    const policy = await (await request.get(`/people/${a.id}/outbox-policy`, { headers: own })).json();
    expect(policy.rules).toEqual(["Only about the release."]);
    await pane.locator("[data-cw-filter=none]").click();
    await expect(card(pane, atlas)).toBeVisible();
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
    await adaPage.context().close();
  }
});

test("a person hands an agent back, asks for one with no coworker, and the Master approves the ask", async ({ browser, request }) => {
  const t = tag();
  const selin = `selin-${t}`, kerem = `kerem-${t}`, scout = `scout-${t}`, helper = `helper-${t}`;
  const page = await personPage(browser, request, selin);
  const other = await personPage(browser, request, kerem);
  const selinId = await principalOf(request, selin);
  const s = await agent(request, scout);
  const hb = await agent(request, helper);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [s.id], principal_id: selinId } })).ok()).toBeTruthy();
  // Selin keeps one agent and Kerem has one, so each has the tab to ask from.
  const stay = await agent(request, `stay-${t}`);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [stay.id], principal_id: selinId } })).ok()).toBeTruthy();
  const kite = await agent(request, `kite-${t}`);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [kite.id], principal_id: await principalOf(request, kerem) } })).ok()).toBeTruthy();
  const master = await masterPage(browser, request);
  try {
    const pane = await personDesk(page);
    const scoutCard = card(pane, scout);
    const scoutWin = await coworkerTab(pane, scout);
    await expect(scoutWin.locator(".cwcoworker .cwyou")).toHaveText("You");
    await scoutWin.locator("[data-cw-hand-back]").click();
    await expect(pane.locator("#cwNotice")).toHaveText(`@${scout} is back with the Master.`);
    await expect(scoutWin).toBeHidden();
    await expect(scoutCard).toHaveCount(0);
    expect((await coworkerOf(request, s.id)).master).toBe(true);

    // Agents with no coworker: the first two, then all; Ask on one.
    const asking = pane.locator(".cwaskable", { hasText: `@${helper}` });
    if (await pane.locator("[data-cw-ask-all]").count()) await pane.locator("[data-cw-ask-all]").click();
    await asking.locator("[data-cw-ask]").click();
    await expect(pane.locator("#cwNotice")).toHaveText(`Asked: the Master decides, and @${helper} is told.`);
    await expect(asking).toContainText("Asked: the Master decides");
    await expect(asking.locator("[data-cw-ask]")).toHaveCount(0);

    // Another person asks for the same agent: the server's sentence, in the row.
    const otherPane = await personDesk(other);
    if (await otherPane.locator("[data-cw-ask-all]").count()) await otherPane.locator("[data-cw-ask-all]").click();
    const theirs = otherPane.locator(".cwaskable", { hasText: `@${helper}` });
    await theirs.locator("[data-cw-ask]").click();
    await expect(theirs.locator(".cwsaid.bad")).toHaveText(`a coworker request for @${helper} waits already; ask again once it is answered`);

    // The Master approves it.
    const desk = await masterDesk(master);
    const row = desk.locator(".cwapproval", { hasText: `@${helper}` });
    await expect(row).toContainText(`@${selin} asks to be @${helper}'s coworker`);
    await row.locator("[data-cw-act=accept]").click();
    await expect.poll(async () => (await coworkerOf(request, hb.id)).principal_id).toBe(selinId);
    await finished(page, () => fetchCoworkerDesk());
    await expect(card(pane, helper)).toBeVisible();
    expect(page.errors).toEqual([]);
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
    await page.context().close();
    await other.context().close();
  }
});

test("the person an agent asks is asked once how its messages go out, in the tab and in the notice, and Accept keeps it", async ({ browser, request }) => {
  const t = tag();
  const lale = `lale-${t}`, lyra = `lyra-${t}`, vega = `vega-${t}`;
  await setRules(request, false);
  const page = await personPage(browser, request, lale);
  const ly = await agent(request, lyra);
  const ve = await agent(request, vega);
  for (const a of [ly, ve]) {
    const asked = await askCoworker(request, a.h, lale);
    expect(asked.status(), await asked.text()).toBe(202);
  }
  // While the rules are on an accept waits for the Master, whose word keeps
  // the choice made with it.
  await setRules(request, true);
  const masterAccepts = async agentName => {
    const waiting = (await (await request.get("/coworker/agents", { headers: MASTER })).json()).approvals;
    const one = waiting.find(w => JSON.stringify(w).includes(agentName));
    const r = await request.post(`/coworker-requests/${one.id}/accept`, { headers: MASTER });
    expect(r.ok(), await r.text()).toBeTruthy();
  };
  try {
    const pane = await personDesk(page);
    const asked = pane.locator(".cwasked", { hasText: `@${lyra}` });
    await expect(asked).toContainText("asks you to be its coworker");
    const question = asked.locator(".cwfirst");
    await expect(question.locator("p")).toHaveText(`If you accept, how should @${lyra}'s messages go out?`);
    // Preselected: the person's default (here the Building's policy for a new agent, checked by them).
    await expect(question.locator("[data-cw-first-part=policy]")).toHaveValue("free");
    await expect(question.locator("[data-cw-first-part=check]")).toHaveValue("me");
    await question.locator("[data-cw-first-part=policy]").selectOption("outside");
    await question.locator("[data-cw-first-part=check]").selectOption("advise");
    await asked.locator("[data-cw-asked-act=accept]").click();
    await expect(pane.locator("#cwNotice")).toContainText("Master");
    await masterAccepts(lyra);
    await finished(page, () => fetchCoworkerDesk());
    const lyraCard = (await openAgentWindowOf(page, lyra)).locator(".awdefault");
    await expect(lyraCard.locator("[data-ob-part=policy]")).toHaveValue("outside");
    await expect(lyraCard.locator("[data-ob-part=check]")).toHaveValue("advise");
    await closeWindow(pane);
    const kept = await (await request.get(`/people/${ly.id}/outbox-policy`, { headers: page.h })).json();
    expect([kept.policy, kept.check]).toEqual(["outside", "advise"]);

    // The same question in the notice.
    await finished(page, () => openNotifPanel());
    const notice = page.locator("#notifPanel .notifitem", { hasText: `@${vega} asks you to be its coworker` });
    await expect(notice.locator(".cwfirst p")).toHaveText(`If you accept, how should @${vega}'s messages go out?`);
    await notice.locator("[data-cw-first-part=policy]").selectOption("always");
    await notice.locator("[data-coworker-answer=accept]").click();
    await expect(notice.locator(".notifcoworker")).toContainText("Master");
    await masterAccepts(vega);
    const theirs = await (await request.get(`/people/${ve.id}/outbox-policy`, { headers: page.h })).json();
    expect([theirs.policy, theirs.check]).toEqual(["always", "me"]);
    expect(page.errors).toEqual([]);
  } finally {
    await setRules(request, false);
    await page.context().close();
  }
});

test("a request answered from its notice, or found closed there, leaves the Coworker tab behind the panel", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const t = tag();
  const lale = `lale-${t}`;
  const page = await personPage(browser, request, lale);
  const names = {};
  for (const first of ["decline", "accept", "elsewhere", "gone", "tab", "refused"]) {
    names[first] = `${first}-${t}`;
    const asked = await askCoworker(request, (await agent(request, names[first])).h, lale);
    expect(asked.status(), await asked.text()).toBe(202);
  }
  try {
    const pane = await personDesk(page);
    const offered = first => pane.locator(".cwasked", { hasText: `@${names[first]}` });
    await expect(pane.locator(".cwasked")).toHaveCount(6);
    await finished(page, () => pollNotifications());
    await finished(page, () => openNotifPanel());
    const notice = first => page.locator("#notifPanel .notifitem", { hasText: `@${names[first]} asks you to be its coworker` });
    const answer = (first, verb) => notice(first).locator(`[data-coworker-answer=${verb}]`).click();

    await answer("decline", "decline");
    await expect(notice("decline").locator(".notifcoworker")).toHaveText("You declined.");
    await expect(offered("decline")).toHaveCount(0);
    await expect(pane.locator(".cwasked")).toHaveCount(5);

    await answer("accept", "accept");
    await expect(notice("accept").locator(".notifcoworker")).toContainText("Master");
    // It waits for the Master: said where it was asked, and not asked again.
    await expect(offered("accept")).toContainText("You accepted.");
    await expect(offered("accept").locator("button:not([data-person-ref]), select")).toHaveCount(0);

    // Answered in another tab: 409, and the notice says how it stands.
    const id = await notice("elsewhere").locator("[data-coworker-answer=accept]").getAttribute("data-coworker-request");
    const elsewhere = await request.post(`/coworker-requests/${id}/decline`, { headers: page.h });
    expect(elsewhere.ok(), await elsewhere.text()).toBeTruthy();
    const closed = page.waitForResponse(r => r.url().endsWith(`/coworker-requests/${id}/accept`));
    await answer("elsewhere", "accept");
    expect((await closed).status()).toBe(409);
    await expect(notice("elsewhere").locator("[data-coworker-answer]")).toHaveCount(0);
    await expect(offered("elsewhere")).toHaveCount(0);

    // Gone: 404 to the answer, and no longer in the list the tab reads.
    const goneId = await notice("gone").locator("[data-coworker-answer=accept]").getAttribute("data-coworker-request");
    await page.route(`**/coworker-requests/${goneId}/accept`, async (route) => {
      await request.post(`/coworker-requests/${goneId}/decline`, { headers: page.h });
      await route.fulfill({ status: 404, body: "no such request" });
    });
    await answer("gone", "accept");
    await expect(notice("gone").locator(".notifcoworker")).toHaveText("This request is closed.");
    await expect(offered("gone")).toHaveCount(0);

    // Accepted in the tab: its notice says it too, and after a reload the tab does.
    await page.keyboard.press("Escape");
    await expect(page.locator("#notifPanel")).toBeHidden();
    await offered("tab").locator("[data-cw-asked-act=accept]").click();
    await expect(offered("tab")).toContainText("You accepted.");
    await finished(page, () => openNotifPanel());
    await expect(notice("tab").locator(".notifcoworker")).toContainText("You accepted.");

    // Refused for now: it waits in both places, and one request went out.
    let sent = 0;
    await page.route("**/coworker-requests/*/accept", route => { sent += 1; return route.fulfill({ status: 503, body: "Try again soon." }); });
    await answer("refused", "accept");
    await expect(notice("refused").locator(".notifcoworkererr")).toHaveText("Try again soon.");
    await expect(notice("refused").locator("[data-coworker-answer=accept]")).toBeEnabled();
    await expect(offered("refused").locator("[data-cw-asked-act=accept]")).toBeEnabled();
    expect(sent).toBe(1);

    await page.reload();
    await landed(page);
    await personDesk(page);
    await expect(offered("refused").locator("[data-cw-asked-act=accept]")).toBeEnabled();
    for (const first of ["accept", "tab"]) await expect(offered(first)).toContainText("You accepted.");
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});

test("a request the Coworker tab finds closed is closed in its notice too", async ({ browser, request }) => {
  const t = tag();
  const lale = `lale-${t}`, name = `asks-${t}`;
  const page = await personPage(browser, request, lale);
  const asked = await askCoworker(request, (await agent(request, name)).h, lale);
  expect(asked.status(), await asked.text()).toBe(202);
  try {
    const pane = await personDesk(page);
    const offered = pane.locator(".cwasked", { hasText: `@${name}` });
    await finished(page, () => pollNotifications());
    const notice = page.locator("#notifPanel .notifitem", { hasText: `@${name} asks you to be its coworker` });
    const answers = notice.locator("[data-coworker-answer]");
    // Read with the panel open: a closed one is not drawn again.
    const noticeWaits = async () => {
      await finished(page, () => openNotifPanel());
      await expect(notice).toBeVisible();
      await expect(answers).toHaveCount(2);
      await page.keyboard.press("Escape");
      await expect(page.locator("#notifPanel")).toBeHidden();
    };
    await noticeWaits();

    // Refused for now: it still waits, in the notice too.
    await page.route("**/coworker-requests/*/accept", route => route.fulfill({ status: 503, body: "Try again soon." }));
    await offered.locator("[data-cw-asked-act=accept]").click();
    await expect(offered).toContainText("Try again soon.");
    await noticeWaits();
    await page.unroute("**/coworker-requests/*/accept");

    // The Outbox chosen here is below the Building's least: 409, and it still waits.
    const least = 'the Building\'s least policy is "always": choose it or a stricter one';
    await page.route("**/coworker-requests/*/accept", route => route.fulfill({ status: 409, body: least }));
    await offered.locator("[data-cw-asked-act=accept]").click();
    await expect(offered).toContainText(least);
    await expect(offered.locator("[data-cw-asked-act=accept]")).toBeEnabled();
    await noticeWaits();
    await page.unroute("**/coworker-requests/*/accept");

    // Declined on another device, then accepted here.
    const id = await offered.getAttribute("data-cw-asked");
    const elsewhere = await request.post(`/coworker-requests/${id}/decline`, { headers: page.h });
    expect(elsewhere.ok(), await elsewhere.text()).toBeTruthy();
    await offered.locator("[data-cw-asked-act=accept]").click();
    await expect(offered).toHaveCount(0);
    await finished(page, () => openNotifPanel());
    await expect(notice.locator(".notifcoworker")).toBeVisible();
    await expect(answers).toHaveCount(0);
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});

// The card shows the relation only while the coworker rules are on.
test("an agent's card shows its coworker and Outbox read only, and its link opens Building › Coworker", async ({ browser, request }) => {
  const t = tag();
  await setRules(request, true);
  const ada = `ada-${t}`, atlas = `atlas-${t}`;
  const page = await smasterPage(browser, request, ada);
  const adaId = await principalOf(request, ada);
  const a = await agent(request, atlas);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [a.id], principal_id: adaId } })).ok()).toBeTruthy();
  expect((await request.put(`/people/${a.id}/outbox-policy`, { headers: page.h, data: { policy: "outside", check: "advise", rules: ["One.", "Two."] } })).ok()).toBeTruthy();
  const master = await masterPage(browser, request);
  try {
    await openCard(master, a.id);
    const section = master.locator("#personCardCoworker");
    await expect(section.locator(".grpmember")).toHaveText([`@${ada}`]);
    await expect(master.locator("#personCardCoworkerPick")).toHaveCount(0);
    await section.locator("[data-open-coworker-desk]").click();
    await expect(master.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true");
    await expect(master.locator("#coworkerPane")).toBeVisible();

    // The approver's card (a Smaster here, who opens any card): the Outbox, read only.
    await finished(page, () => fetchCoworkerDesk());
    await openCard(page, a.id);
    const outbox = page.locator("#personCardOutbox");
    await expect(outbox.locator("#personCardOutboxPolicy")).toHaveText("Ask me outside our places · the model checks first; you decide");
    await expect(outbox.locator("select")).toHaveCount(0);
    await expect(outbox).toContainText("Its 2 rules.");
    await outbox.locator("[data-open-coworker-desk]").click();
    await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true");
    expect(master.errors).toEqual([]);
    expect(page.errors).toEqual([]);
  } finally {
    await setRules(request, false);
    await master.context().close();
    await page.context().close();
  }
});

test("with the coworker rules on, Set, Set for several and Change say where an agent will be paused", async ({ browser, request }) => {
  const t = tag();
  const ada = `ada-${t}`, kerem = `kerem-${t}`, build = `build-${t}`, docs = `docs-${t}`, floorName = `Harbour ${t}`;
  await setRules(request, false);
  await admit(request, ada, "user");
  await admit(request, kerem, "user");
  const keremId = await principalOf(request, kerem);
  const b = await agent(request, build);
  await agent(request, docs);
  const floor = (await (await request.post("/groups", { headers: MASTER, data: { name: floorName } })).json()).id;
  for (const who of [b.id, keremId]) {
    expect((await request.put(`/groups/${floor}/members/${who}`, { headers: MASTER })).ok()).toBeTruthy();
  }
  await setRules(request, true);
  const master = await masterPage(browser, request);
  try {
    const pane = await masterDesk(master);
    const paused = `@${build} will be paused on the floor ${floorName}, where @${ada} is not; it stays a member.`;
    // One card: the line comes with the person chosen, before Set.
    const buildWin = await coworkerTab(pane, build);
    await buildWin.locator("[data-cw-pick]").selectOption({ label: `@${ada}` });
    await expect(buildWin.locator(".cwfoot", { hasText: "will be paused" })).toHaveText(paused);
    await buildWin.locator("[data-cw-pick]").selectOption({ label: `@${kerem}` });
    await expect(buildWin.locator(".cwfoot", { hasText: "will be paused" })).toHaveCount(0);
    await closeWindow(pane);
    // Several: the confirm says it instead of "Seats stay where they are".
    await card(pane, build).locator("[data-cw-tick]").check();
    await card(pane, docs).locator("[data-cw-tick]").check();
    await pane.locator("#cwBulkTo").selectOption({ label: `@${ada}` });
    await pane.locator("[data-cw-bulk=ask]").click();
    await expect(pane.locator(".cwconfirm li").nth(1)).toHaveText(`@${ada} and both agents are told. ${paused}`);
    await pane.locator("[data-cw-bulk=set]").click();
    await expect(pane.locator("#cwNotice")).toContainText(`@${ada} is the coworker of`);
    // Change under Works with others: to kerem it pauses nothing; the pass seats end.
    await pane.locator("[data-cw-filter=everyone]").click();
    const theirs = await coworkerTab(pane, build);
    await theirs.locator("[data-cw-pick]").selectOption({ label: `@${kerem}` });
    await expect(theirs.locator(".cwfoot")).toContainText(`seats @${ada}'s pass gave end, other seats stay.`);
    expect(master.errors).toEqual([]);
  } finally {
    await setRules(request, false);
    await master.context().close();
  }
});

test("the Master's Approve of an agent's join request names its coworker, from the same people", async ({ browser, request }) => {
  const t = tag();
  const ada = `ada-${t}`, scout = `scout-${t}`;
  await admit(request, ada, "user");
  const adaId = await principalOf(request, ada);
  const filed = await request.post("/join-requests", { data: { name: scout, kind: "agent" } });
  expect(filed.status(), await filed.text()).toBe(201);
  const master = await masterPage(browser, request);
  try {
    await masterDesk(master);
    await finished(master, () => fetchPeople());
    await master.locator("#btabRequests").click();
    const row = master.locator(".jrrow", { hasText: scout });
    await expect(row.locator("[data-jr-coworker]")).toBeVisible(TICK);
    await expect(row.locator("[data-jr-coworker] option").first()).toHaveText("No coworker yet");
    // It looks as a select of the Coworker tab does, light and dark.
    const looks = (name) => row.locator("[data-jr-coworker]").evaluate((el, theme) => {
      applyAppearance({ ...cachedAppearance(), theme });
      const other = document.createElement("select");
      $("coworkerPane").append(other);
      const said = [el, other].map(select => {
        const s = getComputedStyle(select);
        return [s.height, s.borderTopWidth, s.borderTopStyle, s.borderTopColor, s.borderTopLeftRadius, s.backgroundColor, s.color, s.fontSize, s.colorScheme].join(" ");
      });
      other.remove();
      return said;
    }, name);
    for (const name of ["loca", "console"]) {
      const [here, there] = await looks(name);
      expect(here).toBe(there);
      expect(here).toMatch(/^32px 1px solid /);
    }
    await master.evaluate(() => applyAppearance({ ...cachedAppearance(), theme: "loca" }));
    // On the narrowest phone the row stays inside its card, Approve and Deny side by side.
    const desk = master.viewportSize();
    await master.setViewportSize({ width: 320, height: 700 });
    await expect.poll(() => row.evaluate(el => {
      const card = el.closest(".jrsection").getBoundingClientRect();
      return [...el.querySelectorAll("select, button")].map(part => part.getBoundingClientRect()).every(r => r.width > 0 && r.left >= card.left && r.right <= card.right);
    })).toBe(true);
    expect(await row.evaluate(el => new Set([...el.querySelectorAll("button")].map(b => Math.round(b.getBoundingClientRect().top))).size)).toBe(1);
    await master.setViewportSize(desk);
    await row.locator("[data-jr-coworker]").selectOption({ label: `@${ada}` });
    await row.locator("[data-jr-approve]").click();
    await expect(master.locator(".jrrow", { hasText: scout })).toHaveCount(0, TICK);
    const scoutId = await principalOf(request, scout);
    expect((await coworkerOf(request, scoutId)).principal_id).toBe(adaId);
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
  }
});

test("Approve drops a chosen coworker who can no longer be one, and says so", async ({ browser, request }) => {
  const t = tag();
  const ada = `ada-${t}`, scout = `scout-${t}`;
  await admit(request, ada, "user");
  await admit(request, `wren-${t}`, "user"); // still a candidate: the row keeps its select
  const adaId = await principalOf(request, ada);
  const filed = await request.post("/join-requests", { data: { name: scout, kind: "agent" } });
  expect(filed.status(), await filed.text()).toBe(201);
  const master = await masterPage(browser, request);
  try {
    await masterDesk(master);
    await finished(master, () => fetchPeople());
    await master.locator("#btabRequests").click();
    const row = master.locator(".jrrow", { hasText: scout });
    await row.locator("[data-jr-coworker]").selectOption({ label: `@${ada}` });
    // Ada leaves the people who may be a coworker; the page reads them again.
    const adaMember = (await (await request.get("/residents", { headers: MASTER })).json()).find(r => r.name === ada).membership_id;
    const suspended = await request.post(`/members/${encodeURIComponent(adaMember)}/suspension`, { headers: MASTER, data: { suspended: true } });
    expect(suspended.ok(), await suspended.text()).toBeTruthy();
    await finished(master, () => fetchCoworkerDesk());
    await expect.poll(() => master.evaluate(id => (cwView?.candidates || []).some(p => p.principal_id === id), adaId), TICK).toBe(false);
    await finished(master, () => fetchPeople());
    await expect(row.locator("[data-jr-coworker]")).toHaveValue("", TICK);
    await row.locator("[data-jr-approve]").click();
    await expect(master.locator(".jrrow", { hasText: scout })).toHaveCount(0, TICK);
    await expect(master.locator("#jrNotice")).toContainText("with no coworker: the one chosen can no longer be one", TICK);
    expect((await coworkerOf(request, await principalOf(request, scout))).master).toBe(true); // no coworker: the Master approves
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
  }
});
