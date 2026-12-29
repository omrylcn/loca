// What an agent's window (agentwindow.js, agentlocas.js) does when something
// is in its way: a write refused or lost is sent once, says why and leaves
// the window as the server has it; a second press sends nothing more; a loca
// deleted, an agent someone else's now, or the rules turned off under the open
// window; a person who signed out while a write waited; an older read that
// comes after a newer answer; a card's counts after its default changed,
// whoever changed it; names that look like HTML; and what each role is
// offered. Runs on the suite's invite-only server, whose coworker rules are
// turned off again after each test. Every name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { setRules, rulesOffAfterEach } = require("./support/rules");
const { agentInvite } = require("./support/lobby");
const { agentCard, openAgentWindowOf, admit, principalOf, personPage, masterPage } = require("./support/agentwindow");

const MASTER = { "x-admin-token": "MASTER" };
const BASE = process.env.INVITE_ONLY_URL;
const TICK = { timeout: 15_000 };
const MODES = [401, 409, 503, "offline"];
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);
test.use({ baseURL: BASE });
rulesOffAfterEach(test);

async function ok(response) {
  expect(response.ok(), await response.text()).toBeTruthy();
  return response;
}

// A person and their agent: a Ground loca both sit in, a floor with two
// locas both are on, and a Ground loca the person is not told of. Every one
// is to choose once the rules are on.
async function stage(browser, request, floorName) {
  const t = tag();
  const n = { ada: `aw-ada-${t}`, atlas: `aw-atlas-${t}`, desk: `aw-desk-${t}`, vault: `aw-vault-${t}`, decks: [`aw-bow-${t}`, `aw-aft-${t}`], floor: floorName || `Deck ${t}` };
  await setRules(request, false);
  const adaKey = await admit(request, n.ada, "user");
  const atlasKey = await admit(request, n.atlas, "agent");
  const adaId = await principalOf(request, n.ada);
  const atlasId = await principalOf(request, n.atlas);
  await ok(await request.put("/coworker/assign", { headers: MASTER, data: { agents: [atlasId], principal_id: adaId } }));
  const floor = (await (await ok(await request.post("/groups", { headers: MASTER, data: { name: n.floor } }))).json()).id;
  for (const who of [adaId, atlasId]) await ok(await request.put(`/groups/${floor}/members/${who}`, { headers: MASTER }));
  for (const room of n.decks) await ok(await request.post("/rooms", { headers: MASTER, data: { name: room, group: floor } }));
  for (const [room, people] of [[n.desk, [n.ada, n.atlas]], [n.vault, [n.atlas]]]) {
    await ok(await request.post("/rooms", { headers: MASTER, data: { name: room } }));
    for (const name of people) await ok(await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } }));
  }
  await setRules(request, true);
  const page = await personPage(browser, n.ada, adaKey);
  return { t, n, page, adaId, atlasId, atlasKey, floor };
}

const locasOf = async (request, s) => (await (await request.get(`/coworker/agents/${s.atlasId}/outbox/locas`, { headers: s.page.h })).json()).locas;

async function openWindow(s, tab = "") {
  await finished(s.page, () => fetchCoworkerDesk());
  await finished(s.page, () => openCoworkerDesk());
  const w = await openAgentWindowOf(s.page, s.n.atlas, tab);
  if (!tab || tab === "Locas") await expect(w.locator(".awloca")).toHaveCount(5, TICK);   // the Lobby too
  return w;
}
const rowOf = (w, room) => w.locator(".awloca", { hasText: room });

// Answer `method` requests whose path ends with `end` as `mode` says; what was sent.
async function refuse(page, method, end, mode, said) {
  const seen = [];
  const matcher = url => new URL(url).pathname.endsWith(end);
  await page.route(matcher, route => {
    if (route.request().method() !== method) return route.continue();
    seen.push(route.request().url());
    if (mode === "offline") return route.abort("internetdisconnected");
    return route.fulfill({ status: mode, contentType: "text/plain", body: said });
  });
  return { seen, off: () => page.unroute(matcher) };
}

test("each write of the window refused is sent once, says why, and leaves what the server has", async ({ browser, request }) => {
  test.setTimeout(180_000);
  const s = await stage(browser, request);
  const { page, n } = s;
  await ok(await request.put(`/coworker/agents/${s.atlasId}/outbox/locas/${n.desk}`, { headers: page.h, data: { level: "me" } }));
  const w = await openWindow(s);
  const desk = rowOf(w, n.desk), bow = rowOf(w, n.decks[0]);
  const deck = w.locator(".awgroup", { hasText: n.floor });
  await expect(desk.locator("[data-aw-level]")).toHaveValue("me");
  const writes = [
    ["a level", "PUT", `/outbox/locas/${n.decks[0]}`, () => bow.locator("[data-aw-level]").selectOption("me"), bow.locator("[data-aw-said]"), () => expect(bow.locator("[data-aw-level]")).toHaveValue("")],
    ["the default kept there", "DELETE", `/outbox/locas/${n.decks[0]}`, () => bow.locator("[data-aw-level]").selectOption("default"), bow.locator("[data-aw-said]"), () => expect(bow.locator("[data-aw-level]")).toHaveValue("")],
    ["Reset", "DELETE", `/outbox/locas/${n.desk}`, () => desk.locator("[data-aw-reset]").click(), desk.locator("[data-aw-said]"), () => expect(desk.locator("[data-aw-level]")).toHaveValue("me")],
    ["Keep for all", "POST", "/outbox/locas/keep-default", () => w.locator(".awtochoose [data-aw-keep]").click(), w.locator("[data-aw-said=keep]"), () => expect(w.locator(".awtochoose [data-aw-keep]")).toBeEnabled()],
    ["Keep on the floor", "POST", "/outbox/locas/keep-default", () => deck.locator("[data-aw-keep]").click(), deck.locator("[data-aw-said^='floor:']"), () => expect(deck.locator("[data-aw-keep]")).toBeEnabled()],
    ["Take out", "POST", `/coworker/agents/${s.atlasId}/leave`, () => desk.locator("[data-cw-act=leave]").click(), page.locator("#agentWindowNotice"), () => expect(desk.locator("[data-cw-act=leave]")).toBeEnabled()],
  ];
  for (const [what, method, end, act, place, back] of writes) {
    for (const mode of MODES) {
      const said = mode === "offline" ? /^Could not reach the (server|Building)\. Nothing was changed\.$/ : `refused: ${what}`;
      const route = await refuse(page, method, end, mode, said);
      // Twice, the same words: what was not saved never stays on a select.
      for (const times of [1, 2]) {
        await act();
        await expect.poll(() => route.seen.length, `${what} ${mode}`).toBe(times);
        await expect(place, `${what} ${mode}`).toHaveText(said);
        await back();
      }
      await expect(page.locator("#agentWindowClose")).toBeEnabled();
      await finished(page, () => fetchCoworkerDesk());
      expect(route.seen.length, `${what} ${mode}: one request each`).toBe(2);
      await route.off();
    }
  }
  // Opened again, it says nothing of what was refused before.
  await expect(w.locator("[data-aw-said]").first()).toBeVisible();
  await page.keyboard.press("Escape");
  await openAgentWindowOf(page, n.atlas);
  await expect(w.locator(".awloca")).toHaveCount(5);
  await expect(w.locator("[data-aw-said]")).toHaveCount(0);
  const now = await locasOf(request, s);
  expect(now.filter(l => l.to_choose).length).toBe(3);
  expect(now.find(l => l.loca === n.desk)).toMatchObject({ chosen: true, level: "me" });
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("Keep pressed twice is sent once and says what it did after its box is gone", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  const w = await openWindow(s);
  const sent = [];
  page.on("request", r => { if (r.url().includes("/keep-default")) sent.push(r.url()); });
  await w.locator(".awtochoose [data-aw-keep]").evaluate(b => { b.click(); b.click(); });
  await expect(w.locator(".awtochoose")).toHaveCount(0);
  await expect(w.locator("[data-aw-said=keep]")).toHaveText("It follows its default in 4 locas, also when the default changes later.");
  await expect(w.locator(".awchoose")).toHaveCount(0);
  await expect(rowOf(w, n.desk).locator(".awmeta")).toHaveText(new RegExp(`^follows the default · kept by @${n.ada}`));
  await page.evaluate(() => awLocaQueue);
  expect(sent.length).toBe(1);
  // The card's badge goes with it.
  await page.keyboard.press("Escape");
  await expect(agentCard(page, n.atlas).locator(".awbadge.choose")).toHaveCount(0);
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("a loca deleted while the window is open: the choice says so and the row goes", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  const w = await openWindow(s);
  await ok(await request.put(`/rooms/${n.desk}/settings`, { headers: MASTER, data: { archived: true } }));
  await ok(await request.delete(`/rooms/${n.desk}`, { headers: MASTER }));
  await rowOf(w, n.desk).locator("[data-aw-level]").selectOption("me");
  await expect(page.locator("#agentWindowNotice")).toHaveText("no such loca, floor or agent here: it may have been deleted meanwhile");
  await expect(rowOf(w, n.desk)).toHaveCount(0);
  await expect(w.locator(".awtochoose")).toContainText("3 locas to choose.");
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("an agent given to someone else under the open window: the write is refused, the window closes and the tab says why", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  const w = await openWindow(s);
  const kerem = `aw-kerem-${s.t}`;
  await admit(request, kerem, "user");
  const other = await admit(request, `aw-second-${s.t}`, "agent");
  expect(other).toBeTruthy();
  // Ada keeps another agent, so her tab stays.
  await ok(await request.put("/coworker/assign", { headers: MASTER, data: { agents: [await principalOf(request, `aw-second-${s.t}`)], principal_id: s.adaId } }));
  // The page has not heard yet: its notices are held back.
  await page.route("**/notifications*", route => route.abort());
  await ok(await request.put("/coworker/assign", { headers: MASTER, data: { agents: [s.atlasId], principal_id: await principalOf(request, kerem) } }));
  await rowOf(w, n.desk).locator("[data-aw-level]").selectOption("me");
  await expect(w).toBeHidden(TICK);
  await expect(page.locator("#cwNotice")).toHaveText("only the agent's coworker (the Master, when it has none) sets this");
  await expect(agentCard(page, n.atlas)).toHaveCount(0);
  await finished(page, id => openAgentWindow(id), s.atlasId);
  await expect(page.locator("#cwNotice")).toHaveText("That agent is not in your list now.");
  await expect(w).toBeHidden();
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("an older read of the locas never takes the place of a newer answer, and a loca it comes into is listed", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  const w = await openWindow(s);
  let release;
  const held = new Promise(resolve => { release = resolve; });
  let reading = 0;
  await page.route(`**/coworker/agents/${s.atlasId}/outbox/locas`, async (route) => {
    const answer = await route.fetch();   // read before the choice
    reading += 1;
    if (reading === 1) await held;
    await route.fulfill({ response: answer });
  });
  await page.evaluate(id => { awReadLocas(id, true); }, s.atlasId);
  await expect.poll(() => reading).toBe(1);
  await rowOf(w, n.desk).locator("[data-aw-level]").selectOption("me");
  await expect(rowOf(w, n.desk).locator("[data-aw-level]")).toHaveValue("me");
  const read = page.evaluate(id => awReadLocas(id), s.atlasId);
  release();
  await read;
  await expect(rowOf(w, n.desk).locator("[data-aw-level]")).toHaveValue("me");
  // Called into one more: the tab's count says the list changed.
  const den = `aw-den-${s.t}`;
  await ok(await request.post("/rooms", { headers: MASTER, data: { name: den } }));
  for (const name of [n.ada, n.atlas]) await ok(await request.post(`/rooms/${den}/call`, { headers: MASTER, data: { name } }));
  await finished(page, () => fetchCoworkerDesk());
  await expect(rowOf(w, den).locator(".awchoose")).toHaveText("to choose");
  expect(page.errors).toEqual([]);
  await page.context().close();
});

// How the agent's locas stand, as its card says them, from the server's own list.
async function standing(request, s) {
  const here = (await locasOf(request, s)).filter(l => l.present);
  const free = here.filter(l => l.in_force === "free").length;
  return { ask: here.length - free, free, says: `${here.length} locas: ${here.length - free} ask · ${free} free` };
}
// Every read of the agent's locas from now on.
function locaReads(s) {
  const reads = [];
  s.page.on("request", r => { if (r.method() === "GET" && r.url().endsWith(`/coworker/agents/${s.atlasId}/outbox/locas`)) reads.push(r.url()); });
  return reads;
}
async function deskOf(s) {
  await finished(s.page, () => fetchCoworkerDesk());
  await finished(s.page, () => openCoworkerDesk());
  await expect(s.page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true", TICK);
  return agentCard(s.page, s.n.atlas).locator(".awfacts");
}

test("a card counts its locas under the default that holds now, whichever way the default changed", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page } = s;
  const facts = await deskOf(s);
  const free = await standing(request, s);
  expect(free.ask).toBe(0);
  await expect(facts).toContainText(free.says);
  const reads = locaReads(s);

  // Apply to all: read once for it, and never again while nothing changes.
  await page.locator("#obAllPolicy").selectOption("always");
  await page.locator("#obAllApply").click();
  await expect(facts).toContainText("Default: I check");
  const always = await standing(request, s);
  expect(always.free).toBe(0);
  await expect(facts).toContainText(always.says);
  for (let i = 0; i < 3; i++) await finished(page, () => fetchCoworkerDesk());
  expect(reads).toHaveLength(1);
  // A loca it is paused in is not in the list: a pause that begins or ends asks for it again.
  expect(await page.evaluate((id) => {
    const agent = cwView.agents.find(a => a.id === id);
    const paused = { ...agent, seats: agent.seats.map((s, i) => ({ ...s, held: i === 0 })) };
    return [awFollows(agent, cwView) === awFollows({ ...agent }, cwView), awFollows(agent, cwView) === awFollows(paused, cwView)];
  }, s.atlasId)).toEqual([true, false]);

  // One agent's default, in its window.
  const w = await openAgentWindowOf(page, s.n.atlas);
  await w.locator(`#obPolicy-${s.atlasId}`).selectOption("free");
  await expect(page.locator("#agentWindowSub")).toContainText("Default: Free");
  await page.keyboard.press("Escape");
  await expect(facts).toContainText(free.says);

  // The Building's least policy, raised by the Master: the page hears it by a
  // notice (one that came with the first poll is no news).
  await finished(page, () => pollNotifications());
  await expect.poll(() => page.evaluate(() => state.notif.loaded)).toBe(true);
  try {
    await ok(await request.put("/building/outbox", { headers: MASTER, data: { least_policy: "always" } }));
    await finished(page, () => pollNotifications());
    await expect(facts).toContainText("Default: I check", TICK);
    await expect(facts).toContainText(always.says);
  } finally {
    await ok(await request.put("/building/outbox", { headers: MASTER, data: { least_policy: "free" } }));
  }
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("the Building's least policy above a level chosen for a loca changes the card's counts, the default the same", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  await ok(await request.put(`/people/${s.atlasId}/outbox-policy`, { headers: page.h, data: { policy: "always" } }));
  await ok(await request.put(`/coworker/agents/${s.atlasId}/outbox/locas/${n.desk}`, { headers: page.h, data: { level: "free" } }));
  const facts = await deskOf(s);
  const before = await standing(request, s);
  expect(before.free).toBe(1);
  await expect(facts).toContainText(before.says);
  try {
    await ok(await request.put("/building/outbox", { headers: MASTER, data: { least_policy: "outside" } }));
    await finished(page, () => fetchCoworkerDesk());
    const raised = await standing(request, s);
    expect(raised.free).toBe(0);
    await expect(facts).toContainText(raised.says);
  } finally {
    await ok(await request.put("/building/outbox", { headers: MASTER, data: { least_policy: "free" } }));
  }
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("a default changed back while its first change is still being read, and a read that fails, leave no old counts", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page } = s;
  const facts = await deskOf(s);
  const free = await standing(request, s);
  await expect(facts).toContainText(free.says);
  let mode = "hold", release, reading = 0;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(`**/coworker/agents/${s.atlasId}/outbox/locas`, async (route) => {
    reading += 1;
    if (mode === "fail") { await route.fulfill({ status: 503, body: "Not now." }); return; }
    const answer = await route.fetch();
    if (mode === "hold") { mode = "through"; await held; }
    await route.fulfill({ response: answer });
  });
  await page.locator("#obAllPolicy").selectOption("always");
  await page.locator("#obAllApply").click();
  await expect(facts).toContainText("Default: I check");
  await expect.poll(() => reading).toBe(1);
  // What was read before is of another default: not said of this one.
  await expect(facts).not.toContainText("ask ·");
  await page.locator("#obAllPolicy").selectOption("free");
  await page.locator("#obAllApply").click();
  await expect(facts).toContainText("Default: Free");
  release();
  await expect.poll(() => reading).toBe(2);
  await expect(facts).toContainText(free.says);
  mode = "fail";
  await page.locator("#obAllPolicy").selectOption("always");
  await page.locator("#obAllApply").click();
  await expect.poll(() => reading).toBe(3);
  await expect(facts).toContainText("Default: I check");
  await expect(facts).not.toContainText("ask ·");
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("an agent handed back and given to the Master again is counted anew, not as the Master last saw it", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  // Nothing is left to choose, so no count of it tells the two times apart.
  await ok(await request.post(`/coworker/agents/${s.atlasId}/outbox/locas/keep-default`, { headers: page.h }));
  const master = await masterPage(browser, request);
  await ok(await request.post(`/coworker/agents/${s.atlasId}/hand-back`, { headers: page.h }));
  await master.evaluate(() => switchTab("people"));
  await finished(master, () => fetchCoworkerDesk());
  await master.locator("#btabCoworker").click();
  await master.locator("[data-cw-filter=none]").click();
  const facts = agentCard(master, n.atlas).locator(".awfacts");
  await expect(facts).toContainText("0 ask ·");
  // Its coworker for a while: a loca set to check; then the Master's again.
  await ok(await request.put("/coworker/assign", { headers: MASTER, data: { agents: [s.atlasId], principal_id: s.adaId } }));
  await finished(master, () => fetchCoworkerDesk());
  await expect(agentCard(master, n.atlas)).toHaveCount(0);
  await ok(await request.put(`/coworker/agents/${s.atlasId}/outbox/locas/${n.desk}`, { headers: page.h, data: { level: "me" } }));
  await ok(await request.post(`/coworker/agents/${s.atlasId}/hand-back`, { headers: page.h }));
  await finished(master, () => fetchCoworkerDesk());
  await master.locator("[data-cw-filter=none]").click();
  await expect(facts).toContainText("1 ask ·");
  expect(master.errors).toEqual([]);
  await master.context().close();
  await page.context().close();
});

test("the rules turned off under the open window: it closes, and the tab goes with it", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page } = s;
  await openWindow(s, "Check & rules");
  const lone = `aw-lone-${s.t}`;
  await admit(request, lone, "agent");
  const loneId = await principalOf(request, lone);
  const master = await masterPage(browser, request);
  await finished(master, () => openCoworkerDesk());
  await master.locator("[data-cw-filter=none]").click();
  await openAgentWindowOf(master, lone);

  await setRules(request, false);
  for (const [who, id] of [[page, s.atlasId], [master, loneId]]) {
    // Said just before: nothing of the desk may stay under it.
    await who.evaluate(() => cwSay("That request was declined.", true));
    await finished(who, () => fetchCoworkerDesk());
    await expect(who.locator("#agentWindow")).toBeHidden();
    await expect(who.locator("#btabCoworker")).toBeHidden();
    await expect(who.locator("#cwDesk")).toBeEmpty();
    await finished(who, one => openAgentWindow(one), id);
    await expect(who.locator("#agentWindow")).toBeHidden();
    expect(who.errors).toEqual([]);
    await who.context().close();
  }
});

test("signed out with the window open: it goes with all it held, and a write that waited is not sent for the next person", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  const w = await openWindow(s);
  const puts = [];
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route("**/outbox/locas/*", async (route) => {
    puts.push(route.request().url());
    await held;
    await route.abort();
  });
  await rowOf(w, n.desk).locator("[data-aw-level]").selectOption("me");
  await rowOf(w, n.decks[0]).locator("[data-aw-level]").selectOption("me");
  await expect.poll(() => puts.length).toBe(1);
  const queue = page.evaluate(() => { const q = awLocaQueue; clearBuildingData(); return q; });
  release();
  await queue;
  expect(puts.length).toBe(1);
  await expect(page.locator("#agentWindow")).toHaveCount(0);
  expect(await page.evaluate(() => [awAt, awLocas.size, awLocaSaid.size])).toEqual([null, 0, 0]);
  await expect(page.locator("#cwDesk")).toBeEmpty();
  await expect(page.locator("#cwHead")).toBeEmpty();
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("names that look like HTML are text in the cards and the window", async ({ browser, request }) => {
  const s = await stage(browser, request, `<img src=x onerror=pwned()> ${tag()}`);
  const { page, n } = s;
  const title = `<b onclick=pwned()>Loft</b> & "co" ${s.t}`;
  await ok(await request.put(`/rooms/${n.decks[0]}/settings`, { headers: MASTER, data: { title } }));
  await ok(await request.put(`/people/${s.atlasId}/outbox-policy`, { headers: page.h, data: { rules: [`<img src=x onerror=pwned()> no "keys"`] } }));
  const w = await openWindow(s);
  await expect(w.locator(".awgroupname", { hasText: n.floor })).toHaveText(n.floor);
  await expect(w.locator(".awlocaname", { hasText: "Loft" })).toHaveText(`#${title}`);
  await w.getByRole("tab", { name: "Check & rules" }).click();
  await expect(w.locator(".cwrules")).toContainText(`<img src=x onerror=pwned()> no "keys"`);
  await expect(w.locator("img, b[onclick]")).toHaveCount(0);
  expect(page.errors).toEqual([]);
  await page.context().close();
});

test("each role is offered its own part of an agent's window, and a person with no agent none", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const s = await stage(browser, request);
  const t = s.t;
  // A Smaster is a coworker as any person is.
  const deputy = `aw-kite-${t}`, theirs = `aw-merlin-${t}`, lone = `aw-lone-${t}`;
  const minted = await (await ok(await request.post("/smasters", { headers: MASTER, data: { name: deputy } }))).json();
  const info = await (await ok(await request.post("/sessions", { headers: { "x-admin-token": minted.token }, data: { name: deputy, kind: "user" } }))).json();
  for (const name of [theirs, lone]) await admit(request, name, "agent");
  await ok(await request.put("/coworker/assign", { headers: MASTER, data: { agents: [await principalOf(request, theirs)], principal_id: await principalOf(request, deputy) } }));
  const smaster = await (await browser.newContext()).newPage();
  await smaster.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name: deputy });
  await smaster.goto("/");
  await expect.poll(() => smaster.evaluate(() => state.profile?.building_role)).toBe("smaster");
  await finished(smaster, () => openCoworkerDesk());
  const all = ["Locas", "Check & rules", "Waiting", "Coworker"];
  let w = await openAgentWindowOf(smaster, theirs);
  await expect(w.getByRole("tab")).toHaveText(all);
  await expect(agentCard(smaster, s.n.atlas)).toHaveCount(0);

  const master = await masterPage(browser, request);
  await finished(master, () => openCoworkerDesk());
  await master.locator("[data-cw-filter=everyone]").click();
  w = await openAgentWindowOf(master, s.n.atlas);
  await expect(w.getByRole("tab")).toHaveText(["Locas", "Coworker"]);
  await expect(w.locator("[data-aw-level], [data-aw-keep], [data-ob-agent]")).toHaveCount(0);
  await expect(w.locator(".awnote").first()).toContainText(`@${s.n.ada} chooses its Outbox in each loca`);
  // Told as its coworker's, with nothing the server would refuse the Master.
  await expect(w.locator(".cwhidden .awlocaname")).toHaveText(`a loca @${s.n.ada} cannot see`);
  await expect(w).not.toContainText(/\byou\b/);
  // An agent works with a person; it is never said to be theirs.
  await expect(master.locator("#cwDesk .cwlabel", { hasText: `Works with @${s.n.ada}` })).toBeVisible();
  await finished(s.page, () => openCoworkerDesk());
  await expect(agentCard(s.page, s.n.atlas)).toBeVisible(TICK);
  for (const one of [master, s.page]) {
    await expect(one.locator("#coworkerPane")).not.toContainText(/'s agents|\byour agents?\b|\bmine\b|\byours\b/i);
  }
  await expect(w.locator("[data-cw-act=leave], [data-cw-act=join]")).toHaveCount(0);
  await expect(rowOf(w, s.n.desk).locator("[data-cw-open]")).toBeVisible();
  await master.keyboard.press("Escape");
  await master.locator("[data-cw-filter=none]").click();
  w = await openAgentWindowOf(master, lone);
  await expect(w.getByRole("tab")).toHaveText(all);
  await expect(master.locator("#agentWindowSub")).toContainText("No coworker: you approve it");

  const heron = `aw-heron-${t}`;
  const person = await personPage(browser, heron, await admit(request, heron, "user"));
  await expect(person.locator("#tabPeople")).toBeHidden();
  await finished(person, id => openAgentWindow(id), s.atlasId);
  await expect(person.locator("#agentWindow")).toHaveCount(0);
  for (const page of [smaster, master, person, s.page]) await page.context().close();
});

test("a message waiting in a loca with its own level is not said to be unchecked by the default's model", async ({ browser, request }) => {
  const s = await stage(browser, request);
  const { page, n } = s;
  await ok(await request.put(`/people/${s.atlasId}/outbox-policy`, { headers: page.h, data: { policy: "always", check: "advise" } }));
  await ok(await request.put(`/coworker/agents/${s.atlasId}/outbox/locas/${n.desk}`, { headers: page.h, data: { level: "me" } }));
  const invite = await agentInvite(BASE, s.atlasKey, n.desk);
  const seated = await (await ok(await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name: n.atlas, kind: "agent", loca: n.desk } }))).json();
  const said = await request.post(`/rooms/${n.desk}/messages`, { headers: { "x-session-token": seated.session_token }, data: { sender: n.atlas, sender_type: "agent", text: "a draft for the desk" } });
  expect(said.status(), await said.text()).toBe(202);
  await finished(page, () => outbox.load());
  const w = await openWindow(s);
  await w.getByRole("tab", { name: "Waiting" }).click();
  const row = w.locator(".obxrow", { hasText: "a draft for the desk" });
  await expect(row).toBeVisible(TICK);
  // Its parts begin at the row's edge, one under the other.
  const gap = part => row.evaluate((el, sel) => el.querySelector(sel).getBoundingClientRect().left - el.getBoundingClientRect().left, part);
  expect(await gap(".obxhead")).toBeLessThan(20);
  expect(await gap(".obxtext")).toBeLessThan(45);
  await expect(row).not.toContainText("Not checked");
  await expect(agentCard(page, n.atlas).locator(".awbadge.wait")).toHaveText("1 waiting");
  // The next section stands under the waiting messages as each does under the one before it.
  await page.keyboard.press("Escape");
  const space = (above, heading) => page.evaluate(([a, h]) => {
    const head = [...document.querySelectorAll("#cwDesk .cwlabel")].find(el => el.textContent === h);
    return head.getBoundingClientRect().top - document.querySelector(a).getBoundingClientRect().bottom;
  }, [above, heading]);
  const under = await space("#obxList", "Agents");
  expect(Math.abs(under - await space("#cwDesk .awcards", "All the agents you work with, at once"))).toBeLessThanOrEqual(4);
  expect(page.errors).toEqual([]);
  await page.context().close();
});
