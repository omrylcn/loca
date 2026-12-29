// The Coworker rules in the page (coworkerrules.js): the Master's one switch
// in Building settings, the Coworker tab that exists only while it is on,
// a request's Accept and Decline (and Ask the Master), and the coworker
// pass's Join and Take out, also of a seat the coworker may not be told
// of. The rules need an invite-only door, so these run on the suite's
// invite-only server (playwright.config.js); the Building-key refusal is in
// building-settings.spec.js. Every name is invented per test, and each test
// leaves the switch off.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { agentCard, openAgentWindowOf, nothingWaits, landed } = require("./support/agentwindow");
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { personKnown } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };
// A notification rides the 5 s health poll: allow a couple of ticks.
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

test.use({ baseURL: process.env.INVITE_ONLY_URL });

async function setRules(request, on) {
  const r = await request.put("/building/settings", { headers: MASTER, data: { coworker_rules: on } });
  expect(r.ok()).toBeTruthy();
}

async function rankPage(browser, info, name, viewport) {
  const context = await browser.newContext(viewport ? { viewport } : {});
  const page = await context.newPage();
  // Nothing here asks again: a dialog is recorded, dismissed and fails the test.
  page.dialogs = [];
  page.on("dialog", dialog => { page.dialogs.push(dialog.message()); dialog.dismiss().catch(() => {}); });
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await personKnown(page);
  return page;
}

async function masterPage(browser, request, viewport) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await rankPage(browser, info, "Master", viewport);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  return page;
}

/// A person the Master admits, signed in through the door with their key.
async function openPerson(browser, request, name, viewport) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const context = await browser.newContext(viewport ? { viewport } : {});
  const page = await context.newPage();
  // Nothing here asks again: a dialog is recorded, dismissed and fails the test.
  page.dialogs = [];
  page.on("dialog", dialog => { page.dialogs.push(dialog.message()); dialog.dismiss().catch(() => {}); });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await landed(page);
  await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
  return page;
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

/// An agent whose accepted coworker is `human` (the Master records it).
async function agentOf(request, name, human) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const set = await request.put(`/people/${await principalOf(request, name)}/coworker`, {
    headers: MASTER, data: { principal_id: await principalOf(request, human) },
  });
  expect(set.ok()).toBeTruthy();
}

async function openCoworkerTab(page) {
  await expect(page.locator("#tabPeople")).toBeVisible(TICK);
  await page.locator("#tabPeople").click();
  await page.locator("#btabCoworker").click();
  await expect(page.locator("#coworkerPane")).toBeVisible();
  return page.locator("#coworkerPane");
}

test("the switch: the Master turns it with one click, a Smaster sees it and cannot", async ({ browser, request }, testInfo) => {
  await setRules(request, false);
  const master = await masterPage(browser, request);
  try {
    await master.evaluate(() => switchTab("people"));
    await master.locator("#btabSettings").click();
    await master.locator('[data-st="coworker"]').click();
    const card = master.locator("#cwRulesCard");
    const rules = card.locator("#cwRules");
    await expect(card.locator("h3")).toHaveText("Coworker rules");
    await expect(rules).not.toBeChecked();
    await expect(rules).toBeEnabled();
    // One click turns it: no question, no panel.
    await rules.click();
    await expect(card.locator("#cwRulesNote")).toHaveText("Coworker rules are on.");
    await expect(rules).toBeChecked();
    expect((await (await request.get("/building/settings", { headers: MASTER })).json()).coworker_rules).toBe(true);
    await master.screenshot({ path: testInfo.outputPath("rules-switch-master-1280.png") });
    await rules.click();
    await expect(card.locator("#cwRulesNote")).toHaveText("Coworker rules are off.");
    await expect(rules).not.toBeChecked();
    expect(master.dialogs).toEqual([]);
    expect((await (await request.get("/building/settings", { headers: MASTER })).json()).coworker_rules).toBe(false);

    // A Smaster sees where it stands and cannot turn it; the server's own
    // sentence is what it says when asked anyway.
    const deputy = `cw-deputy-${tag()}`;
    const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json();
    const info = await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name: deputy, kind: "user" } })).json();
    const page = await rankPage(browser, info, deputy);
    await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("smaster");
    await page.evaluate(() => switchTab("people"));
    await page.locator("#btabSettings").click();
    await page.locator('[data-st="coworker"]').click();
    const theirs = page.locator("#cwRulesCard");
    await expect(theirs.locator("#cwRules")).toBeDisabled();
    await expect(theirs.locator("#cwRules")).not.toBeChecked();
    await expect(theirs).toContainText("Only the Master turns it.");
    await page.screenshot({ path: testInfo.outputPath("rules-switch-smaster-1280.png") });
    await page.evaluate(() => { $("cwRules").disabled = false; });
    await theirs.locator("#cwRules").click();
    await expect(theirs.locator("#cwRulesNote")).toHaveClass(/bad/);
    await expect(theirs.locator("#cwRulesNote")).not.toHaveText("");
    await expect(theirs.locator("#cwRules")).not.toBeChecked();
    expect((await (await request.get("/building/settings", { headers: MASTER })).json()).coworker_rules).toBe(false);
    await page.context().close();
  } finally {
    await setRules(request, false);
    await master.context().close();
  }
});

test("the Coworker tab is there while the rules are on, for a person with an agent and for the Master", async ({ browser, request }, testInfo) => {
  // Many steps on one page: 26 to 30 s on the two cores the gate uses. Each
  // step keeps its own limit; only their sum has more than the default 30 s.
  test.setTimeout(60_000);
  const t = tag();
  const human = `cw-plover-${t}`, name = `cw-dunlin-${t}`, none = `cw-knot-${t}`;
  await setRules(request, false);
  const page = await openPerson(browser, request, human);
  const plain = await openPerson(browser, request, none);
  await agentOf(request, name, human);
  const master = await masterPage(browser, request);
  try {
    // Off: neither the person with an agent nor the Master has it.
    await finished(page, () => fetchCoworkerDesk());
    await expect(page.locator("#tabPeople")).toBeHidden();
    await master.evaluate(() => switchTab("people"));
    await nothingWaits(request, master);
    await finished(master, () => fetchCoworkerDesk());
    await expect(master.locator("#btabCoworker")).toBeHidden();
    await expect(master.locator("#btabPeople")).toBeVisible();

    await setRules(request, true);
    // On: a person with no agent and nothing to answer has no Building button.
    await finished(plain, () => fetchCoworkerDesk());
    await expect(plain.locator("#tabPeople")).toBeHidden();
    // The person with an agent has the tab, and the Building button for it
    // alone, told of the switch by its notice.
    await openCoworkerTab(page);
    await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true");
    await expect(page.locator("#btabPeople")).toBeHidden();
    const card = agentCard(page, name);
    await expect(card).toContainText("offline");
    await expect(card.locator(".awkind")).toHaveText("agent");
    await page.screenshot({ path: testInfo.outputPath("coworker-tab-1280.png") });
    // Its window: where it sits (no seat but the Lobby's), and a way to message it.
    const w = await openAgentWindowOf(page, name);
    await expect(w.locator(".cwseat")).toHaveCount(0);
    await w.getByRole("tab", { name: "Coworker" }).click();
    await expect(w.locator("[data-cw-message]")).toBeVisible();
    await page.keyboard.press("Escape");
    // The Master has the tab too.
    await finished(master, () => fetchCoworkerDesk());
    await expect(master.locator("#btabCoworker")).toBeVisible();
  } finally {
    await setRules(request, false);
    await master.context().close();
    await page.context().close();
    await plain.context().close();
  }
});

test("a seat offers what the server says: Open, Join or neither, whatever locas the page has read", async ({ browser, request }) => {
  const page = await masterPage(browser, request);
  const offers = await page.evaluate(() => {
    const offer = seat => {
      const box = document.createElement("div");
      box.innerHTML = cwSeatParts({ id: "pr_a", name: "tern" }, { loca: "den-unread", loca_name: "den-unread", ...seat }).acts;
      return [...box.querySelectorAll("button")].map(b => b.textContent);
    };
    return [offer({ can_open: true, can_join: false }), offer({ can_open: false, can_join: true }),
      offer({ can_open: false, can_join: false, mentat: true }), offer({ can_open: true, coworker_present: true })];
  });
  expect(offers).toEqual([["Open", "Take out"], ["Join", "Take out"], ["Take out"], ["Take out"]]);
  await page.context().close();
});

test("Join takes a seat beside the agent and Take out ends the agent's seat", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-avocet-${t}`, name = `cw-stilt-${t}`, room = `cw-marsh-${t}`;
  await setRules(request, false);
  await provisionRooms(request, [room]);
  const page = await openPerson(browser, request, human);
  await agentOf(request, name, human);
  try {
    await setRules(request, true);
    // Let in by its coworker (the pass opens only that): the call waits,
    // the coworker accepts, both sit. Then the coworker's own seat ends,
    // so it sits where its coworker is not.
    const called = await request.post(`/rooms/${room}/call`, { headers: MASTER, data: { name } });
    expect(called.status()).toBe(202);
    const id = (await called.json()).request;
    const accepted = await finished(page, async id => (await requestJson("POST", `/coworker/entry-requests/${id}/accept`)).status, id);
    expect(accepted).toBe(200);
    const invites = await (await request.get(`/rooms/${room}/invites`, { headers: MASTER })).json();
    const own = invites.find(i => i.name === human);
    expect((await request.delete(`/rooms/${room}/invites/${own.id}`, { headers: MASTER })).ok()).toBeTruthy();
    const pane = await openCoworkerTab(page);
    const w = await openAgentWindowOf(page, name);
    const seat = w.locator(".cwseat", { hasText: `#${room}` });
    await expect(seat).toHaveClass(/attention/);
    await expect(seat).toContainText("Not with you");
    await expect(w.locator(".awgroup", { hasText: "Ground floor" }).locator(".cwseat", { hasText: `#${room}` })).toBeVisible();
    await expect(agentCard(page, name).locator(".awwarn")).toHaveText("1 loca to look at: paused, or not with you");
    await page.screenshot({ path: testInfo.outputPath("coworker-seat-attention-1280.png") });

    await seat.locator("[data-cw-act=join]").click();
    await expect(pane.locator("#cwNotice")).toHaveText("You have a seat beside it there.");
    await expect(seat).not.toHaveClass(/attention/);
    await expect(seat.locator("[data-cw-act=join]")).toHaveCount(0);
    await expect.poll(() => page.evaluate(room => (state.rooms || []).some(r => r.room === room), room)).toBe(true);
    // Its seat is open to them now: Open goes there, and back here the
    // row says they are in it.
    await seat.locator("[data-cw-open]").click();
    await expect(w).toBeHidden();
    await expect.poll(() => page.evaluate(() => state.room)).toBe(room);
    await page.locator("#tabPeople").click();
    await page.locator("#btabCoworker").click();
    await openAgentWindowOf(page, name);
    await expect(seat).toContainText("you are here", TICK);
    await expect(seat.locator("[data-cw-open]")).toHaveCount(0);

    await seat.locator("[data-cw-act=leave]").click();
    await expect(pane.locator("#cwNotice")).toHaveText("Taken out.");
    await expect(page.locator("#agentWindowNotice")).toHaveText("Taken out.");
    await expect(seat).toHaveCount(0);
    await expect(w.locator(".awloca", { hasText: `#${room}` })).toHaveCount(0);
  } finally {
    await setRules(request, false);
    await page.context().close();
  }
});

test("a mentat seat offers Take out and no Join; a seat held from before shows unnamed", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-sander-${t}`, name = `cw-knot-${t}`, oracle = `cw-oracle-${t}`, room = `cw-flat-${t}`;
  await setRules(request, false);
  await provisionRooms(request, [room]);
  const made = await request.post("/rooms", { headers: MASTER, data: { name: oracle, mentat: { topic: "the tide tables, in turn" } } });
  expect(made.status()).toBe(201);
  const page = await openPerson(browser, request, human);
  await agentOf(request, name, human);
  try {
    // Seated before the switch where its coworker is not: unnamed once on.
    expect((await request.post(`/rooms/${room}/call`, { headers: MASTER, data: { name } })).status()).toBe(201);
    await setRules(request, true);
    // The Master's own call into a mentat room lets the agent in.
    expect((await request.post(`/rooms/${oracle}/call`, { headers: MASTER, data: { name } })).status()).toBe(201);
    const pane = await openCoworkerTab(page);
    const w = await openAgentWindowOf(page, name);
    const seat = w.locator(".cwseat", { hasText: `#${oracle}` });
    await expect(seat.locator("[data-cw-act=leave]")).toBeVisible();
    await expect(seat.locator("[data-cw-act=join]")).toHaveCount(0);
    await expect(seat).not.toHaveClass(/attention/);
    const hidden = w.locator(".cwseat.cwhidden");
    await expect(hidden).toContainText("a loca you cannot see");
    await expect(w).not.toContainText(room);
    await expect(pane).not.toContainText(room);
    await page.screenshot({ path: testInfo.outputPath("coworker-mentat-seat-1280.png") });

    await seat.locator("[data-cw-act=leave]").click();
    await expect(pane.locator("#cwNotice")).toHaveText("Taken out.");
    await expect(seat).toHaveCount(0);
    await hidden.locator("[data-cw-act=leave]").click();
    await expect(w.locator(".cwseat")).toHaveCount(0, TICK);
    expect(page.dialogs).toEqual([]);
  } finally {
    await setRules(request, false);
    await page.context().close();
  }
});

test("an entry request: the coworker accepts one, declines one, and asks the Master about a third", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-curlew-${t}`, name = `cw-godwit-${t}`, deputy = `cw-kite-${t}`;
  const rooms = [`cw-firth-${t}`, `cw-strand-${t}`, `cw-saltings-${t}`];
  await setRules(request, false);
  await provisionRooms(request, rooms);
  const page = await openPerson(browser, request, human);
  await agentOf(request, name, human);
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json();
  const asker = { "x-session-token": (await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name: deputy, kind: "user" } })).json()).session_token };
  const master = await masterPage(browser, request);
  try {
    await setRules(request, true);
    // A call into a Ground loca its coworker is not in waits for the
    // coworker: the Master asks for two, a Smaster for the third.
    for (const [room, by] of [[rooms[0], MASTER], [rooms[1], MASTER], [rooms[2], asker]]) {
      const called = await request.post(`/rooms/${room}/call`, { headers: by, data: { name } });
      expect(called.status()).toBe(202);
      expect((await called.json()).pending).toBe("coworker");
    }
    const pane = await openCoworkerTab(page);
    const asks = pane.locator(".cwrequest");
    await expect(asks).toHaveCount(3);
    const ask = room => pane.locator(".cwrequest", { hasText: `#${room}` });
    await expect(ask(rooms[0]).locator("[data-cw-act=accept]")).toBeVisible();
    await expect(ask(rooms[0]).locator("[data-cw-act=decline]")).toBeVisible();
    // What the Master asked for never goes back to the Master.
    await expect(ask(rooms[0]).locator("[data-cw-act=ask-master]")).toHaveCount(0);
    await expect(ask(rooms[2]).locator("[data-cw-act=ask-master]")).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath("coworker-requests-1280.png") });

    await ask(rooms[0]).locator("[data-cw-act=accept]").click();
    await expect(pane.locator("#cwNotice")).toHaveText("Accepted: both are in.");
    await expect(ask(rooms[0])).toHaveCount(0);
    const w = await openAgentWindowOf(page, name);
    const accepted = w.locator(".cwseat", { hasText: `#${rooms[0]}` });
    await expect(accepted).not.toHaveClass(/attention/);
    await expect(accepted.locator("[data-cw-open]")).toBeVisible();
    await page.keyboard.press("Escape");

    await ask(rooms[1]).locator("[data-cw-act=decline]").click();
    await expect(pane.locator("#cwNotice")).toHaveText("Declined: neither enters.");
    await expect(ask(rooms[1])).toHaveCount(0);
    await openAgentWindowOf(page, name);
    await expect(w.locator(".cwseat", { hasText: `#${rooms[1]}` })).toHaveCount(0);
    await expect(w.locator(".cwseat", { hasText: `#${rooms[0]}` })).toBeVisible();
    await page.keyboard.press("Escape");

    // The Master answers only where someone asked it to.
    await master.evaluate(() => switchTab("people"));
    await finished(master, () => fetchCoworkerDesk());
    await master.locator("#btabCoworker").click();
    const theirs = master.locator("#coworkerPane .cwrequest", { hasText: `#${rooms[2]}` });
    await expect(master.locator("#coworkerPane")).toBeVisible();
    await expect(theirs).toHaveCount(0);
    await ask(rooms[2]).locator("[data-cw-act=ask-master]").click();
    await expect(pane.locator("#cwNotice")).toHaveText("The Master is asked to answer.");
    await expect(ask(rooms[2])).toContainText("The Master was asked to answer.");
    await expect(ask(rooms[2]).locator("[data-cw-act=ask-master]")).toHaveCount(0);
    await finished(master, () => fetchCoworkerDesk());
    await expect(theirs.locator("[data-cw-act=accept]")).toBeVisible();
    await master.screenshot({ path: testInfo.outputPath("coworker-requests-master-1280.png") });
    await theirs.locator("[data-cw-act=decline]").click();
    await expect(theirs).toHaveCount(0);

    // On a phone the rows fit the screen.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)).toBe(false);
    await page.screenshot({ path: testInfo.outputPath("coworker-tab-390.png") });
    expect(page.dialogs).toEqual([]);
  } finally {
    await setRules(request, false);
    await master.context().close();
    await page.context().close();
  }
});

test("the switch turns on over an agent on a floor without its coworker: it is paused there, and its coworker is given in Building › Coworker", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-sandpiper-${t}`, heron = `cw-heron-${t}`, name = `cw-knot-${t}`;
  const vaultName = `Vault ${t}`, shelfName = `Shelf ${t}`;
  await setRules(request, false);
  const page = await openPerson(browser, request, human);
  const other = await openPerson(browser, request, heron);
  await agentOf(request, name, human);
  const agentId = await principalOf(request, name);
  const heronId = await principalOf(request, heron);
  const vault = (await (await request.post("/groups", { headers: MASTER, data: { name: vaultName } })).json()).id;
  const shelf = (await (await request.post("/groups", { headers: MASTER, data: { name: shelfName } })).json()).id;
  for (const [floor, who] of [[vault, heronId], [vault, agentId], [shelf, agentId]]) {
    expect((await request.put(`/groups/${floor}/members/${who}`, { headers: MASTER })).ok()).toBeTruthy();
  }
  const master = await masterPage(browser, request);
  try {
    await master.evaluate(() => switchTab("people"));
    await master.locator("#btabSettings").click();
    await master.locator('[data-st="coworker"]').click();
    const card = master.locator("#cwRulesCard");
    await card.locator("#cwRules").click();
    await expect(card.locator("#cwRulesNote")).toHaveText("Coworker rules are on.");
    await expect(card.locator("#cwRules")).toBeChecked();
    const rows = card.locator("#cwPaused li");
    const inVault = rows.filter({ hasText: `@${name} on the floor ${vaultName}` });
    await expect(inVault).toContainText(`its coworker @${human} is not on this floor`, TICK);
    await expect(rows.filter({ hasText: `@${name} on the floor ${shelfName}` })).toBeVisible();
    // Let it stay is for an agent held for want of the Master's hand only;
    // a coworker is given in Building › Coworker, not here (design §13).
    await expect(inVault.locator("[data-cw-paused-act=stay]")).toHaveCount(0);
    await expect(inVault.locator("select")).toHaveCount(0);
    await master.screenshot({ path: testInfo.outputPath("rules-paused-1280.png") });
    await inVault.locator("[data-cw-paused-act=coworker]").click();
    await expect(master.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true", TICK);
    // Given there to heron: it works on Vault, and is paused on Shelf.
    expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [agentId], principal_id: heronId } })).ok()).toBeTruthy();
    await master.locator("#btabSettings").click();
    await master.locator('[data-st="coworker"]').click();
    await finished(master, () => fetchBuildingSettings());
    await expect(rows.filter({ hasText: `@${name} on the floor ${vaultName}` })).toHaveCount(0, TICK);
    // Still on Shelf, paused there now for want of heron: nothing takes it off.
    await expect(rows.filter({ hasText: `@${name} on the floor ${shelfName}` })).toContainText(`its coworker @${heron} is not on this floor`);
    const shelfNow = await (await request.get(`/groups/${shelf}`, { headers: MASTER })).json();
    expect(shelfNow.members.some(m => m.principal_id === agentId)).toBe(true);
    expect(master.dialogs).toEqual([]);
  } finally {
    await setRules(request, false);
    await master.context().close();
    await page.context().close();
    await other.context().close();
  }
});

test("a seat the coworker rules hold is marked Paused in its coworker's list, unnamed where the coworker cannot go", async ({ browser, request }, testInfo) => {
  const t = tag();
  const human = `cw-plover-${t}`, name = `cw-dunlin-${t}`, deputy = `cw-kite-${t}`, room = `cw-bay-${t}`;
  await setRules(request, false);
  await provisionRooms(request, [room]);
  const page = await openPerson(browser, request, human);
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } })).ok()).toBeTruthy();
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json();
  try {
    await setRules(request, true);
    // With no coworker, a rank's call seats it; once a human is its
    // coworker, that call no longer lets it in: it is held there.
    expect((await request.post(`/rooms/${room}/call`, { headers: { "x-admin-token": token }, data: { name } })).status()).toBe(201);
    const set = await request.put(`/people/${await principalOf(request, name)}/coworker`, {
      headers: MASTER, data: { principal_id: await principalOf(request, human) },
    });
    expect(set.ok()).toBeTruthy();
    const pane = await openCoworkerTab(page);
    const w = await openAgentWindowOf(page, name);
    const hidden = w.locator(".cwseat.cwhidden");
    await expect(hidden.locator(".pstatus")).toHaveText("Paused", TICK);
    await expect(hidden.locator("[data-cw-act=leave]")).toBeVisible();
    await expect(w).not.toContainText(room);
    await expect(pane).not.toContainText(room);
    await page.screenshot({ path: testInfo.outputPath("coworker-paused-seat-1280.png") });
    expect(page.dialogs).toEqual([]);
  } finally {
    await setRules(request, false);
    await page.context().close();
  }
});
