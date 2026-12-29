// While the coworker rules are off (a Building's setting until its Master
// turns them on), nothing in the page leads to them but their switch in
// Settings › Coworker: no Coworker tab for anyone, no coworker offered as a
// join request is approved, no link to the tab. What was asked before is
// answered from its notification. The one exception: a message held before
// the switch went off still waits, and its approver has the tab with that
// message alone until they answer it. Turned on, the tab is there at once.
// Runs on the suite's invite-only server, whose door lets the rules go on.
// Every name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { agentInvite } = require("./support/lobby");
const { askCoworker, setRules, rulesOffAfterEach } = require("./support/rules");
const { admit, principalOf, personPage, masterPage, nothingWaits } = require("./support/agentwindow");

const MASTER = { "x-admin-token": "MASTER" };
const BASE = process.env.INVITE_ONLY_URL;
const TICK = { timeout: 15_000 };
const SHOTS = process.env.COWORKER_OFF_SHOTS;
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);
test.use({ baseURL: BASE });
rulesOffAfterEach(test);
test.beforeEach(async ({ request }) => { await setRules(request, false); });

const readable = page => page.evaluate(() => document.body.innerText);
// What the page says to anyone: its text, and the words of what is shown that
// only a pointer or a screen reader meets.
const spoken = page => page.evaluate(() => [document.body.innerText,
  ...[...document.querySelectorAll("[title], [aria-label], [placeholder]")].filter(el => el.getClientRects().length)
    .flatMap(el => ["title", "aria-label", "placeholder"].map(name => el.getAttribute(name) || ""))].join("\n"));
async function shot(page, name) {
  if (!SHOTS) return;
  for (const [width, height] of [[1280, 900], [390, 844]]) {
    await page.setViewportSize({ width, height });
    await page.screenshot({ path: `${SHOTS}/${name}-${width}.png`, animations: "disabled" });
  }
  await page.setViewportSize({ width: 1280, height: 900 });
}
async function agentSession(request, name) {
  const key = await admit(request, name, "agent");
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind: "agent" } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return { key, id: await principalOf(request, name), h: { "x-session-token": (await r.json()).session_token } };
}
const coworkerOf = async (request, id) => (await (await request.get(`/people/${id}/coworker`, { headers: MASTER })).json()).coworker;
// The page's notices read now, and the panel open.
async function notices(page) {
  await finished(page, () => pollNotifications());
  await finished(page, () => openNotifPanel());
  return page.locator("#notifPanel");
}

test("off, nobody has a Coworker tab and nothing leads there; an agent's request is answered from its notification", async ({ browser, request }) => {
  const t = tag();
  const human = `off-ada-${t}`, name = `off-atlas-${t}`;
  const humanKey = await admit(request, human, "user");
  const atlas = await agentSession(request, name);
  expect((await askCoworker(request, atlas.h, human)).status()).toBe(202);
  const page = await personPage(browser, human, humanKey);
  const master = await masterPage(browser, request);
  await nothingWaits(request, master);

  // Someone who is no rank has no Building button for it, asked or not.
  await finished(page, () => fetchCoworkerDesk());
  await expect(page.locator("#tabPeople")).toBeHidden();
  const panel = await notices(page);
  const asked = panel.locator(".notifitem", { hasText: `@${name} asks you to be its coworker` });
  await asked.locator("[data-coworker-answer=accept]").click();
  await expect(asked.locator(".notifcoworker")).toHaveText("You accepted: you are its coworker.");
  expect((await coworkerOf(request, atlas.id)).name).toBe(human);
  await finished(page, () => fetchCoworkerDesk());
  await expect(page.locator("#tabPeople")).toBeHidden();
  await finished(page, () => openCoworkerDesk());
  await expect(page.locator("#coworkerPane")).toBeHidden();

  // The Master: every other tab, and no way to this one.
  const stood = await master.evaluate(() => state.tab);
  expect(stood).not.toBe("people");
  await finished(master, () => openCoworkerDesk());
  expect(await master.evaluate(() => state.tab), "nothing opens").toBe(stood);
  await master.evaluate(() => switchTab("people"));
  await finished(master, () => fetchCoworkerDesk());
  await expect(master.locator("#btabSettings")).toBeVisible();
  await expect(master.locator("#btabCoworker")).toBeHidden();
  await finished(master, () => fetchPeople());
  await expect(master.locator("#peopleList")).toContainText(name);
  await expect(master.locator("#peopleList .pcoworker")).toHaveCount(0);
  await shot(master, "master-building-rules-off");
  await finished(master, () => openCoworkerDesk());
  await expect(master.locator("#btabCoworker")).toBeHidden();
  await master.locator("#btabSettings").click();
  for (const section of ["general", "agents", "coworker", "data", "server"]) {
    await master.locator(`#buildingSettings [data-st="${section}"]`).click();
    expect(await readable(master), section).not.toContain("Building › Coworker");
  }
  await finished(master, async id => { await fetchPeople(); openPersonCardById(id); }, atlas.id);
  await expect(master.locator("#personCard")).toBeVisible();
  // Its Coworker section, once the relation is read: nothing.
  await finished(master, id => renderPersonCardCoworker(id, true), atlas.id);
  await expect(master.locator("#personCardCoworker")).toBeEmpty();
  expect([...page.errors, ...master.errors]).toEqual([]);
  for (const one of [page, master]) await one.context().close();
});

test("off, a person's My loca, its Agents and the Overview name no coworker and no Outbox, and Remove ends the relation", async ({ browser, request }) => {
  const t = tag();
  const human = `off-nil-${t}`, alone = `off-can-${t}`, name = `off-tern-${t}`;
  const humanKey = await admit(request, human, "user");
  const aloneKey = await admit(request, alone, "user");
  const tern = await agentSession(request, name);
  const personH = { "x-session-token": (await (await request.post("/sessions", { headers: { "x-room-token": humanKey }, data: { name: human, kind: "user" } })).json()).session_token };
  // The agent asks and the person accepts: only that seats it in My loca.
  const pair = async () => {
    const asked = await askCoworker(request, tern.h, human);
    expect(asked.status(), await asked.text()).toBe(202);
    const r = await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: personH });
    expect(r.ok(), await r.text()).toBeTruthy();
  };
  await pair();
  const told = async h => (await (await request.get("/notifications", { headers: h })).json()).notifications.map(n => n.title);

  for (const [who, key] of [[human, humanKey], [alone, aloneKey]]) {
    const page = await personPage(browser, who, key);
    await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
    await page.locator("#homeLink").click();
    await expect(page.locator("#roomNote")).toContainText(who === human ? `only you and @${name} read this` : "Only you read this. No agents yet: add one on the Agents tab.");
    expect(await spoken(page), `${who}: My loca`).not.toMatch(/coworker|outbox/i);
    await page.locator("#tabAgents").click();
    await expect(page.locator("#mlAgentsHere")).toContainText(who === human ? "works with you" : "No agent is here yet.");
    expect(await spoken(page), `${who}: Agents`).not.toMatch(/coworker|outbox/i);
    if (who === human) {
      const agentTold = await told(tern.h);
      await shot(page, "my-loca-agents-rules-off");
      const row = page.locator(`#mlAgentsHere [data-ml-row="${name}"]`);
      await row.getByRole("button", { name: `Remove ${name}` }).click();
      await expect(page.locator("#mlAgentsStatus")).toHaveText(`@${name} left your loca.`);
      await expect(row).toHaveCount(0);
      expect((await coworkerOf(request, tern.id)).master).toBe(true);
      expect(await told(tern.h), "nobody is told").toEqual(agentTold);
      expect(await spoken(page), "removed").not.toMatch(/coworker|outbox/i);
    }
    // My loca, opened once, is what the Overview continues. The notice of the
    // relation made above keeps its words there: the page's own are asked.
    await page.addStyleTag({ content: "#homeNotifs { display: none !important; }" });
    await page.evaluate(() => openOverview());
    await expect(page.locator("#overviewContinue")).toContainText("Your own loca: only you and the agents in it read it.");
    expect(await spoken(page), `${who}: Overview`).not.toMatch(/coworker|outbox/i);
    expect(page.errors).toEqual([]);
    await page.context().close();
  }

  // On, it is handed back in Building › Coworker, and stays here.
  await pair();
  await setRules(request, true);
  const page = await personPage(browser, human, humanKey);
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  await page.locator("#homeLink").click();
  await page.locator("#tabAgents").click();
  const kept = page.locator(`#mlAgentsHere [data-ml-row="${name}"]`);
  await expect(kept).toContainText("always here");
  await expect(kept.locator("button.mlagentbtn")).toHaveCount(0);
  await page.context().close();
});

test("the switch has its own section in Settings, and the tab comes and goes with it, with no reload", async ({ browser, request }) => {
  const master = await masterPage(browser, request);
  await nothingWaits(request, master);
  await master.evaluate(() => switchTab("people"));
  await expect(master.locator("#btabCoworker")).toBeHidden();
  await master.locator("#btabSettings").click();
  const pane = master.locator("#buildingSettings");
  const sections = pane.locator(".stnav button:visible");
  await expect(sections).toHaveText(["General", "Agents", "Coworker", "Data", "Server"], TICK);
  await pane.locator('[data-st="agents"]').click();
  await expect(pane.locator("#cwRules")).toBeHidden();
  await pane.locator('[data-st="coworker"]').click();
  await expect(pane.locator("#stTitle")).toHaveText("Coworker");
  await expect(pane.locator("#stIntro")).toHaveText("The person each agent works with. Turning the rules on adds the Coworker tab to Building.");
  await shot(master, "settings-coworker-off");

  await pane.locator("#cwRules").click();
  await expect(pane.locator("#cwRulesNote")).toHaveText("Coworker rules are on.");
  await expect(master.locator("#btabCoworker")).toBeVisible();
  await expect(sections).toHaveText(["General", "Agents", "Coworker", "Outbox", "Data", "Server"]);
  await shot(master, "settings-coworker-on");
  await master.locator("#btabCoworker").click();
  await expect(master.locator("#cwDesk .cwfilters")).toBeVisible(TICK);

  // Turned off while the tab is open: the page goes back to Members.
  await setRules(request, false);
  await finished(master, () => fetchCoworkerDesk());
  await expect(master.locator("#btabCoworker")).toBeHidden();
  await expect(master.locator("#btabPeople")).toHaveAttribute("aria-selected", "true");
  await expect(master.locator("#coworkerPane")).toBeHidden();
  expect(master.errors).toEqual([]);
  await master.context().close();
});

test("off, approving a join request offers no coworker, and one picked before is not sent", async ({ browser, request }) => {
  const t = tag();
  const human = `off-mert-${t}`, name = `off-scout-${t}`;
  await admit(request, human, "user");
  await setRules(request, true);
  expect((await request.post("/join-requests", { data: { name, kind: "agent" } })).status()).toBe(201);
  const master = await masterPage(browser, request);
  await master.evaluate(() => switchTab("people"));
  await finished(master, () => fetchCoworkerDesk());
  await finished(master, () => fetchPeople());
  await master.locator("#btabRequests").click();
  const row = master.locator(".jrrow", { hasText: name });
  await row.locator("[data-jr-coworker]").selectOption({ label: `@${human}` });

  await setRules(request, false);
  // It goes as the switch is read, not with the next read of the people: no
  // other read answers until it is gone.
  const held = [];
  let holding = true;
  const others = url => url.origin === new URL(BASE).origin && !url.pathname.startsWith("/coworker/agents");
  await master.route(others, route => (holding ? void held.push(route) : route.continue()));
  await finished(master, () => fetchCoworkerDesk());
  await expect(row).toBeVisible();
  await expect(row.locator("[data-jr-coworker]")).toHaveCount(0);
  await expect(row).not.toContainText(/coworker/i);
  holding = false;
  for (const route of held) await route.continue();
  await shot(master, "join-request-rules-off");
  const sent = master.waitForRequest(r => r.url().endsWith("/approve"));
  await row.locator("[data-jr-approve]").click();
  expect((await sent).postData()).toBeNull();
  await expect(row).toHaveCount(0, TICK);
  expect((await coworkerOf(request, await principalOf(request, name))).master).toBe(true);
  expect(master.errors).toEqual([]);
  await master.context().close();
});

test("a message held before the switch went off keeps the tab, with it alone, until it is answered", async ({ browser, request }) => {
  const t = tag();
  const human = `off-lale-${t}`, name = `off-quill-${t}`, room = `off-quay-${t}`, words = `the draft ${t}`;
  const humanKey = await admit(request, human, "user");
  const quill = await agentSession(request, name);
  const humanId = await principalOf(request, human);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [quill.id], principal_id: humanId } })).ok()).toBeTruthy();
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  for (const who of [human, name]) expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: who } })).ok()).toBeTruthy();
  const invite = await agentInvite(BASE, quill.key, room);
  const seat = await (await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name, kind: "agent", loca: room } })).json();
  await setRules(request, true);
  const page = await personPage(browser, human, humanKey);
  expect((await request.put(`/people/${quill.id}/outbox-policy`, { headers: page.h, data: { policy: "always" } })).ok()).toBeTruthy();
  const held = await request.post(`/rooms/${room}/messages`, { headers: { "x-session-token": seat.session_token }, data: { sender: name, sender_type: "agent", text: words } });
  expect(held.status(), await held.text()).toBe(202);
  await setRules(request, false);

  await finished(page, () => Promise.all([fetchCoworkerDesk(), outbox.load()]));
  // Its notice still opens it.
  const panel = await notices(page);
  await panel.locator(".notifitem", { hasText: `Outbox: @${name} waits` }).locator("[data-outbox-open]").click();
  await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true");
  const waiting = page.locator("#obxList .obxrow", { hasText: words });
  await expect(waiting).toBeVisible();
  await expect(page.locator("#cwHead")).toBeEmpty();
  await expect(page.locator("#cwDesk")).toBeEmpty();
  await finished(page, id => openAgentWindow(id), quill.id);
  await expect(page.locator("#agentWindow")).toHaveCount(0);

  // Answered, the tab goes, and the Building button of a person who is no rank with it.
  await waiting.locator("[data-outbox-act=approve]").click();
  await expect(page.locator("#tabPeople")).toBeHidden(TICK);
  await expect(page.locator("#coworkerPane")).toBeHidden();
  const said = await (await request.get(`/rooms/${room}/messages`, { headers: page.h })).json();
  expect(JSON.stringify(said)).toContain(words);
  await notices(page);
  await expect(page.locator("[data-outbox-open]")).toHaveCount(0);
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("off, Remove leaves a message held before to the Master, who hears of it and answers it", async ({ browser, request }) => {
  const t = tag();
  const human = `off-iris-${t}`, name = `off-rook-${t}`, room = `off-mole-${t}`, words = `the letter ${t}`;
  const humanKey = await admit(request, human, "user");
  const rook = await agentSession(request, name);
  const page = await personPage(browser, human, humanKey);
  const asked = await askCoworker(request, rook.h, human);
  expect((await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: page.h })).ok()).toBeTruthy();
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  for (const who of [human, name]) expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: who } })).ok()).toBeTruthy();
  const invite = await agentInvite(BASE, rook.key, room);
  const seat = await (await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name, kind: "agent", loca: room } })).json();
  await setRules(request, true);
  expect((await request.put(`/people/${rook.id}/outbox-policy`, { headers: page.h, data: { policy: "always" } })).ok()).toBeTruthy();
  const held = await request.post(`/rooms/${room}/messages`, { headers: { "x-session-token": seat.session_token }, data: { sender: name, sender_type: "agent", text: words } });
  expect(held.status(), await held.text()).toBe(202);
  await setRules(request, false);
  const master = await masterPage(browser, request);
  await nothingWaits(request, master);
  const panel = await notices(master);
  await finished(page, () => Promise.all([fetchCoworkerDesk(), outbox.load()]));
  await expect(page.locator("#tabPeople")).toBeVisible();

  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  await page.locator("#homeLink").click();
  await page.locator("#tabAgents").click();
  await page.locator(`#mlAgentsHere [data-ml-row="${name}"]`).getByRole("button", { name: `Remove ${name}` }).click();
  await expect(page.locator("#mlAgentsStatus")).toHaveText(`@${name} left your loca.`);
  await expect(page.locator("#tabPeople"), "nothing waits for the person now").toBeHidden(TICK);

  // It comes while their notifications are open, with the way to the message.
  await finished(master, () => pollNotifications());
  const told = panel.locator(".notifitem", { hasText: `A message of @${name} waits for you` });
  await expect(told).toHaveCount(1);
  await told.locator("[data-outbox-open]").click();
  const waiting = master.locator("#obxList .obxrow", { hasText: words });
  await waiting.locator("[data-outbox-act=approve]").click();
  await expect(master.locator("#btabCoworker")).toBeHidden(TICK);
  expect(JSON.stringify(await (await request.get(`/rooms/${room}/messages`, { headers: page.h })).json())).toContain(words);
  expect([...page.errors, ...master.errors]).toEqual([]);
  for (const one of [page, master]) await one.context().close();
});

test("a person's ask that waited for the Master is answered from the Master's notification with the rules off", async ({ browser, request }) => {
  const t = tag();
  const human = `off-kerem-${t}`, name = `off-heron-${t}`;
  const humanKey = await admit(request, human, "user");
  const heron = await agentSession(request, name);
  await setRules(request, true);
  const page = await personPage(browser, human, humanKey);
  const asked = await request.post(`/coworker/agents/${heron.id}/ask`, { headers: page.h });
  expect(asked.ok(), await asked.text()).toBeTruthy();
  await setRules(request, false);
  const master = await masterPage(browser, request);
  const panel = await notices(master);
  const notice = panel.locator(".notifitem", { hasText: `@${human} asks to be @${name}'s coworker` });
  await notice.locator("[data-coworker-answer=accept]").click();
  await expect(notice.locator(".notifcoworker")).toHaveText("The new coworker took effect.");
  expect((await coworkerOf(request, heron.id)).name).toBe(human);
  for (const one of [page, master]) await one.context().close();
});
