// Every write Building › Settings › Outbox and Building › Coworker send, refused: answered 401, 409
// and 503 by a stand-in route, or lost (offline). Each sends exactly one request, shows the
// server's own sentence (or that the Building could not be reached) where it was made, and leaves
// the page usable: what a redraw puts back never sends it again. Runs on the suite's invite-only
// server; the Building's Outbox is put back after each test. Every name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { setRules, rulesOffAfterEach } = require("./support/rules");
const { doorEmail } = require("./support/door");
const { agentInvite } = require("./support/lobby");
const { startFakeModel, OUTBOX_RESTING } = require("./support/fakemodel");
const { openAgentWindowOf, landed } = require("./support/agentwindow");

const MASTER = { "x-admin-token": "MASTER" };
const BASE = process.env.INVITE_ONLY_URL;
test.use({ baseURL: BASE });
rulesOffAfterEach(test);
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);
const MODES = [401, 409, 503, "offline"];

let fake = null;
test.beforeAll(async () => { fake = await startFakeModel(); });
test.afterAll(async () => { await fake.close(); });
test.afterEach(async ({ request }) => {
  // A key saved clears a pause and the failures counted (a key is saved for an address); then none is left.
  await request.put("/building/outbox", { headers: MASTER, data: { address: fake.address } });
  await request.put("/building/outbox/key", { headers: MASTER, data: { key: "rest-key-part-one" } });
  await request.delete("/building/outbox/key", { headers: MASTER });
  const r = await request.put("/building/outbox", { headers: MASTER, data: OUTBOX_RESTING });
  expect(r.ok(), await r.text()).toBeTruthy();
});

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}
async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}
async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage();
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
async function personPage(browser, name, key) {
  const page = await (await browser.newContext({ viewport: { width: 1280, height: 860 } })).newPage();
  page.errors = [];
  page.on("pageerror", error => page.errors.push(String(error)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await landed(page);
  page.h = { "x-session-token": await page.evaluate(() => state.session) };
  return page;
}

// Answer every `method` request whose path ends with `path` as `mode` says, counting them.
async function refuse(page, method, path, mode, said) {
  const seen = [];
  const matcher = url => new URL(url).pathname.endsWith(path);
  await page.route(matcher, route => {
    if (route.request().method() !== method) return route.continue();
    seen.push(route.request().postData());
    if (mode === "offline") return route.abort("internetdisconnected");
    return route.fulfill({ status: mode, contentType: "text/plain", body: said });
  });
  return { seen, off: () => page.unroute(matcher) };
}
// The sentence a refusal shows: the server's own, or that it could not be reached.
const shown = (mode, said) => (mode === "offline" ? /Could not reach the (server|Building)\. (Nothing was changed|Try again)\./ : said);

test("Settings › Outbox: each write refused sends one request and says why", async ({ browser, request }) => {
  await setRules(request, true);
  test.setTimeout(240_000);
  const r = await request.put("/building/outbox", { headers: MASTER, data: { kind: "decision", address: fake.address, model: "fake/judge-1" } });
  expect(r.ok(), await r.text()).toBeTruthy();
  const page = await masterPage(browser, request);
  try {
    await page.evaluate(() => switchTab("people"));
    await page.locator("#btabSettings").click();
    await page.locator('#buildingSettings [data-st="outbox"]').click();
    const card = page.locator("#boCard");
    await expect(card.locator(".strow").first()).toBeVisible(TICK);
    const said = key => card.locator(`[data-bo-said="${key}"]`);
    const writes = [
      ["the least policy", "PUT", "/building/outbox", "least_policy", () => card.locator("#boLeast").selectOption("always"), () => expect(card.locator("#boLeast")).toHaveValue("free")],
      ["the kind", "PUT", "/building/outbox", "model", () => card.locator("#boKind").selectOption("chat"), () => expect(card.locator("#boKind")).toHaveValue("decision")],
      ["a switch", "PUT", "/building/outbox", "may_send", () => card.locator("#boMaySend").evaluate(el => el.click()), () => expect(card.locator("#boMaySend")).not.toBeChecked()],
      ["the address", "PUT", "/building/outbox", "model", async () => { await card.locator("#boAddress").fill(`${fake.address}/other`); await card.locator("#boAddress").press("Tab"); }, null],
      ["a rule", "PUT", "/building/outbox", "rules", async () => { await card.locator("#boRuleNew").fill("Polite."); await card.locator("#boRuleNew").press("Enter"); }, null],
      ["the key", "PUT", "/building/outbox/key", "model", async () => { await card.locator("#boKey").fill(["sk", "fake", tag()].join("-")); await card.locator("#boKeySave").click(); }, () => expect(card.locator("#boKey")).toHaveValue("")],
    ];
    for (const [what, method, path, key, act, back] of writes) {
      for (const mode of MODES) {
        const words = `refused ${what} ${mode} ${tag()}`;
        const route = await refuse(page, method, path, mode, words);
        await act();
        await expect(said(key), `${what} ${mode}`).toHaveText(shown(mode, words));
        if (back) await back();
        // A full read and draw of the section: anything a redraw would send again is sent by then.
        await finished(page, () => fetchBuildingOutbox());
        await finished(page, () => fetchBuildingOutbox());
        expect(route.seen.length, `${what} ${mode}: one request`).toBe(1);
        await route.off();
        // The page is usable: the field is put back as the Building keeps it.
        await finished(page, () => fetchBuildingOutbox());
        // The address typed and refused stays typed: put back, it is the Building's and is not sent.
        if (what === "the address") { await card.locator("#boAddress").fill(fake.address); await card.locator("#boAddress").press("Tab"); }
      }
    }
    const view = await (await request.get("/building/outbox", { headers: MASTER })).json();
    expect([view.least_policy, view.kind, view.may_send, view.rules, view.key_set]).toEqual(["free", "decision", false, [], false]);
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});

test("Building › Coworker: each Outbox write refused sends one request and says why where it was made", async ({ browser, request }) => {
  test.setTimeout(240_000);
  const t = tag();
  const ada = `rf-ada-${t}`, atlas = `rf-atlas-${t}`, room = `rf-room-${t}`;
  const page = await personPage(browser, ada, await admit(request, ada, "user"));
  const adaId = await principalOf(request, ada);
  const agentKey = await admit(request, atlas, "agent");
  const atlasId = await principalOf(request, atlas);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [atlasId], principal_id: adaId } })).ok()).toBeTruthy();
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: atlas } })).ok()).toBeTruthy();
  const invite = await agentInvite(BASE, agentKey, room);
  const seated = await (await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name: atlas, kind: "agent", loca: room } })).json();
  await setRules(request, true);
  expect((await request.put(`/people/${atlasId}/outbox-policy`, { headers: page.h, data: { policy: "always", check: "advise" } })).ok()).toBeTruthy();
  // A message whose check failed, for Check again.
  const r = await request.put("/building/outbox", { headers: MASTER, data: { enabled: true, kind: "decision", address: fake.address, model: "fake/judge-1", rules: ["Polite."] } });
  expect(r.ok(), await r.text()).toBeTruthy();
  fake.mode = "500";
  const words = `status ${t}`;
  expect((await request.post(`/rooms/${room}/messages`, { headers: { "x-session-token": seated.session_token }, data: { sender: atlas, sender_type: "agent", text: words } })).status()).toBe(202);
  try {
    await finished(page, () => fetchCoworkerDesk());
    await page.locator("#tabPeople").click();
    await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true", TICK);
    const pane = page.locator("#coworkerPane");
    const w = page.locator("#agentWindow");
    const row = () => w.locator(".awdefault");
    const rules = () => w.locator(".awrules");
    // Ada is not in the agent's loca: a row she cannot see, written by its seat handle.
    const listed = await (await request.get(`/coworker/agents/${atlasId}/outbox/locas`, { headers: page.h })).json();
    const handle = listed.locas.find(l => l.hidden).seat;
    const loca = () => w.locator(".awloca.cwhidden");
    const held = () => page.locator("#obxList .obxrow", { hasText: words });
    await finished(page, () => outbox.load());
    await expect(held().locator("[data-ob-check]")).toBeVisible(TICK);
    // The agent's own writes are made in its window, on their tab; the rest on the tab under it.
    const inWindow = tab => async () => {
      if (!(await w.isVisible())) await openAgentWindowOf(page, atlas);
      await w.getByRole("tab", { name: tab }).click();
    };
    const onTab = async () => { if (await w.isVisible()) await page.keyboard.press("Escape"); await expect(w).toBeHidden(); };
    const writes = [
      ["its policy", "PUT", `/people/${atlasId}/outbox-policy`, inWindow("Locas"), () => row().locator(".cwsaid"), () => row().locator("[data-ob-part=policy]").selectOption("outside"), () => expect(row().locator("[data-ob-part=policy]")).toHaveValue("always")],
      ["its check step", "PUT", `/people/${atlasId}/outbox-policy`, inWindow("Locas"), () => row().locator(".cwsaid"), () => row().locator("[data-ob-part=check]").selectOption("me"), () => expect(row().locator("[data-ob-part=check]")).toHaveValue("advise")],
      ["a loca's level", "PUT", `/outbox/locas/${encodeURIComponent(handle)}`, inWindow("Locas"), () => loca().locator(".cwsaid"), () => loca().locator("[data-aw-level]").selectOption("me"), () => expect(loca().locator("[data-aw-level]")).toHaveValue("")],
      ["a rule", "PUT", `/people/${atlasId}/outbox-policy`, inWindow("Check & rules"), () => rules().locator(".cwsaid"), async () => {
        await rules().locator("[data-ob-new]").fill("No dates.");
        await rules().locator("[data-ob-new]").press("Enter");
      }, null],
      ["Apply to all", "PUT", "/coworker/outbox", onTab, () => pane.locator(".cwbulk", { hasText: "Outbox of all" }).locator(".cwsaid"), () => pane.locator("#obAllApply").click(), null],
      ["later agents", "PUT", "/coworker/outbox-default", onTab, () => pane.locator(".cwbulk", { hasText: "Agents you become the coworker of later" }).locator(".cwsaid"), () => pane.locator("#obLaterPolicy").selectOption("always"), null],
      ["Check again", "POST", "/check", onTab, () => held().locator(".cwsaid"), () => held().locator("[data-ob-check]").click(), null],
    ];
    for (const [what, method, path, where, place, act, back] of writes) {
      for (const mode of MODES) {
        await where();
        const refusal = `refused ${what} ${mode} ${tag()}`;
        const route = await refuse(page, method, path, mode, refusal);
        await act();
        await expect(place(), `${what} ${mode}`).toHaveText(shown(mode, refusal));
        if (back) await back();
        await finished(page, () => fetchCoworkerDesk());
        await finished(page, () => outbox.load());
        await finished(page, () => fetchCoworkerDesk());
        expect(route.seen.length, `${what} ${mode}: one request`).toBe(1);
        await route.off();
      }
    }
    const kept = await (await request.get(`/people/${atlasId}/outbox-policy`, { headers: page.h })).json();
    expect([kept.policy, kept.check, kept.rules]).toEqual(["always", "advise", []]);
    const level = await (await request.get(`/coworker/agents/${atlasId}/outbox/locas`, { headers: page.h })).json();
    expect(level.locas.find(l => l.hidden)).toMatchObject({ chosen: false });
    expect(page.errors).toEqual([]);
  } finally {
    fake.mode = "kept";
    await page.context().close();
  }
});

test("Building › Coworker: each relation write refused sends one request and says why", async ({ browser, request }) => {
  test.setTimeout(240_000);
  const t = tag();
  const ada = `rf-ada-${t}`;
  await admit(request, ada, "user");
  const agents = [];
  for (const first of ["helper", "nova"]) {
    const name = `rf-${first}-${t}`;
    await admit(request, name, "agent");
    agents.push({ name, id: await principalOf(request, name) });
  }
  await setRules(request, true);
  const page = await masterPage(browser, request);
  try {
    await page.evaluate(() => switchTab("people"));
    await finished(page, () => fetchCoworkerDesk());
    await page.locator("#btabCoworker").click();
    const pane = page.locator("#coworkerPane");
    await expect(pane.locator("#cwDesk .cwfilters")).toBeVisible(TICK);
    await pane.locator("[data-cw-filter=none]").click();
    await openAgentWindowOf(page, agents[0].name, "Coworker");
    const card = () => page.locator("#agentWindow");
    for (const mode of MODES) {
      const refusal = `refused Set ${mode} ${tag()}`;
      const route = await refuse(page, "PUT", "/coworker/assign", mode, refusal);
      await card().locator("[data-cw-pick]").selectOption({ label: `@${ada}` });
      await card().locator("[data-cw-set]").click();
      await expect(card().locator(".cwsaid"), `Set ${mode}`).toHaveText(shown(mode, refusal));
      await expect(card().locator("[data-cw-set]")).toBeEnabled();
      await finished(page, () => fetchCoworkerDesk());
      await finished(page, () => fetchCoworkerDesk());
      expect(route.seen.length, `Set ${mode}: one request`).toBe(1);
      await route.off();
    }
    expect((await (await request.get(`/people/${agents[0].id}/coworker`, { headers: MASTER })).json()).coworker.master).toBe(true);
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});
