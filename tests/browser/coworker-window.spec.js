// Building › Coworker as cards and an agent's window (agentwindow.js,
// agentlocas.js): the tab shows one card per agent, marked an agent, with its
// default Outbox and how its locas stand; a card opens the agent's window,
// whose head and tabs stay put while its section scrolls. Locas lists every
// loca the agent is in by floor, each with its level in plain words: a
// change is saved for that loca and says who set it, Reset keeps the
// default there, and a loca the coworker may not be told of is "a loca you cannot
// see". Waiting holds the agent's own messages; Escape closes and the focus
// goes back to the card. Runs on the suite's invite-only server, whose door
// proves every writer; the coworker rules are turned off again after each
// test. Every name is invented per test.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { setRules, rulesOffAfterEach } = require("./support/rules");
const { agentInvite } = require("./support/lobby");
const { admit, principalOf, personPage, masterPage } = require("./support/agentwindow");

const MASTER = { "x-admin-token": "MASTER" };
const BASE = process.env.INVITE_ONLY_URL;
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7).replace(/\d/g, d => "abcdefghij"[d]);

test.use({ baseURL: BASE });
rulesOffAfterEach(test);

// A coworker and their agent in fifteen locas: five on each of two floors,
// four on the Ground floor (the agent seated in one of them), their
// Birebir, and one Ground loca the coworker is not in, so not told of.
async function stage(browser, request, viewport) {
  const t = tag();
  const n = {
    ada: `cwin-ada-${t}`, atlas: `cwin-atlas-${t}`, north: `North ${t}`, south: `South ${t}`,
    ground: [1, 2, 3].map(i => `cwin-g${i}-${t}`), seat: `cwin-desk-${t}`, hidden: `cwin-vault-${t}`,
  };
  await setRules(request, false);
  const adaKey = await admit(request, n.ada, "user");
  const atlasKey = await admit(request, n.atlas, "agent");
  const adaId = await principalOf(request, n.ada);
  const atlasId = await principalOf(request, n.atlas);
  expect((await request.put("/coworker/assign", { headers: MASTER, data: { agents: [atlasId], principal_id: adaId } })).ok()).toBeTruthy();
  const floors = {};
  for (const [key, name] of [["north", n.north], ["south", n.south]]) {
    const floor = (await (await request.post("/groups", { headers: MASTER, data: { name } })).json()).id;
    floors[key] = floor;
    for (const who of [adaId, atlasId]) expect((await request.put(`/groups/${floor}/members/${who}`, { headers: MASTER })).ok()).toBeTruthy();
    for (let i = 1; i <= 5; i++) {
      const made = await request.post("/rooms", { headers: MASTER, data: { name: `cwin-${key}${i}-${t}`, group: floor } });
      expect(made.status(), await made.text()).toBe(201);
    }
  }
  for (const room of [...n.ground, n.seat, n.hidden]) {
    expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).status()).toBe(201);
    const who = room === n.hidden ? [n.atlas] : [n.ada, n.atlas];
    for (const name of who) {
      const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
      expect(invited.ok(), await invited.text()).toBeTruthy();
    }
  }
  const invite = await agentInvite(BASE, atlasKey, n.seat);
  const seated = await request.post("/sessions", { headers: { "x-room-token": invite }, data: { name: n.atlas, kind: "agent", loca: n.seat } });
  expect(seated.ok(), await seated.text()).toBeTruthy();
  const page = await personPage(browser, n.ada, adaKey, viewport);
  const dm = await request.post("/birebirs", { headers: page.h, data: { name: n.atlas } });
  expect(dm.ok(), await dm.text()).toBeTruthy();
  await setRules(request, true);
  return { n, t, page, adaId, atlasId, floors, atlasH: { "x-session-token": (await seated.json()).session_token } };
}

async function desk(page) {
  await finished(page, () => fetchCoworkerDesk());
  await finished(page, () => openCoworkerDesk());
  await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true", TICK);
  return page.locator("#coworkerPane");
}
const cardOf = (page, name) => page.locator("#cwDesk .awcard", { has: page.locator(".grpname", { hasText: new RegExp(`^@${name}`) }) });

const win = page => page.locator("#agentWindow");
const rowOf = (page, text) => win(page).locator(".awloca", { hasText: text });
async function levelOf(request, s, match) {
  const list = await (await request.get(`/coworker/agents/${s.atlasId}/outbox/locas`, { headers: s.page.h })).json();
  return list.locas.find(match);
}

/// Is the element inside the viewport, and the one hit at its centre?
async function onTop(locator) {
  return locator.evaluate(el => {
    const box = el.getBoundingClientRect();
    const inside = box.height >= 20 && box.top >= 0 && box.left >= 0 && box.bottom <= innerHeight && box.right <= innerWidth;
    const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return inside && !!hit && (hit === el || el.contains(hit));
  });
}

test("a person's agent is a card; its window lists its locas by floor and sets the Outbox of each", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const s = await stage(browser, request);
  const { page, n } = s;
  try {
    await desk(page);
    const card = cardOf(page, n.atlas);
    await expect(card).toBeVisible(TICK);
    // An agent, said so; its default and how its locas stand, in words.
    await expect(card.locator(".awkind")).toHaveText("agent");
    await expect(card.locator(".awfacts")).toContainText("Default: Free");
    await expect(card.locator(".awfacts")).toContainText("0 ask · 17 free", TICK);
    // The server counts what is to choose: not the coworker's own Birebir with it.
    await expect(card.locator(".awbadge.choose")).toHaveText("15 to choose");
    await card.locator("[data-aw-open]").click();
    const w = win(page);
    await expect(w).toBeVisible();
    await expect(page.locator("#agentWindowTitle")).toContainText(`@${n.atlas}`);
    await expect(page.locator("#agentWindowTitle .awkind")).toHaveText("agent");
    await expect(w.getByRole("tab")).toHaveText(["Locas", "Check & rules", "Waiting", "Coworker"]);
    await expect(w.getByRole("tab", { name: "Locas" })).toHaveAttribute("aria-selected", "true");
    // Its default, where no level is set, on top; then each loca by floor.
    await expect(w.locator(`#obPolicy-${s.atlasId}`)).toHaveValue("free");
    await expect(w.locator(".awgroup h3 .awgroupname")).toHaveText(["Ground floor", n.north, n.south, "Birebirs and My loca", "Locas you cannot see"]);
    await expect(w.locator(".awgroup", { hasText: n.north }).locator(".awloca")).toHaveCount(5);
    await expect(w.locator(".awgroup", { hasText: "Ground floor" }).locator(".awloca")).toHaveCount(5);
    await expect(w.locator(".awlocaname .awlocamark").first()).toHaveText("#");
    await expect(w.locator(".awtochoose")).toContainText("15 locas to choose.");
    await expect(w.locator(".awgroup", { hasText: "Birebirs and My loca" }).locator(".awchoose")).toHaveCount(0);

    // A level for one loca: saved for that loca alone, and who set it.
    const north = rowOf(page, `cwin-north1-${s.t}`);
    await expect(north.locator(".awmeta")).toHaveText("the default holds until you choose");
    await expect(north.locator(".awchoose")).toHaveText("to choose");
    await expect(north.locator("[data-aw-level] option")).toHaveText(["To choose (default: Free)", "Keep the default", "Free", "I check", "Model advises me"]);
    await north.locator("[data-aw-level]").selectOption("me");
    await expect(north.locator(".awmeta")).toHaveText(new RegExp(`^set by @${n.ada} · `));
    await expect(north.locator("[data-aw-level]")).toHaveValue("me");
    await expect(north.locator(".awchoose")).toHaveCount(0);
    expect(await levelOf(request, s, l => l.loca === `cwin-north1-${s.t}`)).toMatchObject({ chosen: true, level: "me", in_force: "me" });
    await expect(rowOf(page, `cwin-north2-${s.t}`).locator(".awchoose")).toHaveText("to choose");
    // Reset: it follows the default, asked and answered; not to choose again.
    await north.locator("[data-aw-reset]").click();
    await expect(north.locator(".awmeta")).toHaveText(new RegExp(`^follows the default · kept by @${n.ada} · `));
    await expect(north.locator("[data-aw-level]")).toHaveValue("default");
    await expect(north.locator(".awchoose")).toHaveCount(0);
    expect(await levelOf(request, s, l => l.loca === `cwin-north1-${s.t}`)).toMatchObject({ chosen: false, level: null, kept_default: true, to_choose: false });
    // The default kept for one loca, from its select.
    const north2 = rowOf(page, `cwin-north2-${s.t}`);
    await north2.locator("[data-aw-level]").selectOption("default");
    await expect(north2.locator(".awmeta")).toHaveText(/^follows the default/);
    expect(await levelOf(request, s, l => l.loca === `cwin-north2-${s.t}`)).toMatchObject({ kept_default: true });
    // Their Birebir: the coworker's own place, named and never to choose.
    const birebir = w.locator(".awgroup", { hasText: "Birebirs and My loca" }).locator(".awloca", { hasText: "Birebir with" });
    await expect(birebir.locator(".awlocaname")).toHaveText(`your Birebir with @${n.atlas}`);
    await expect(birebir.locator(".awmeta")).toHaveText("default");
    // What may be chosen is each loca's own: a Birebir is never sent to a model.
    await expect(birebir.locator("[data-aw-level] option")).toHaveText(["Default: Free", "Free", "I check"]);

    // A loca the coworker may not be told of: unnamed, chosen by its handle.
    const hidden = w.locator(".awgroup", { hasText: "Locas you cannot see" }).locator(".awloca");
    await expect(hidden.locator(".awlocaname")).toHaveText("a loca you cannot see");
    await hidden.locator("[data-aw-level]").selectOption("me");
    await expect(hidden.locator(".awmeta")).toHaveText(new RegExp(`^set by @${n.ada}`));
    expect(await levelOf(request, s, l => l.hidden)).toMatchObject({ chosen: true, level: "me" });

    // Held where it was chosen: the message waits under Waiting, and on the card.
    await rowOf(page, n.seat).locator("[data-aw-level]").selectOption("me");
    await expect(rowOf(page, n.seat).locator(".awmeta")).toHaveText(new RegExp(`^set by @${n.ada}`));
    const said = await request.post(`/rooms/${n.seat}/messages`, { headers: s.atlasH, data: { sender: n.atlas, sender_type: "agent", text: "draft for the desk" } });
    expect(said.status(), await said.text()).toBe(202);
    await page.evaluate(() => { fetchCoworkerDesk(); outbox.load(); });
    await w.getByRole("tab", { name: "Waiting" }).click();
    const held = w.locator(".obxrow", { hasText: "draft for the desk" });
    await expect(held).toBeVisible(TICK);
    await held.locator("[data-outbox-act=approve]").click();
    await expect(held).toHaveCount(0, TICK);

    // Escape closes it, and the focus is back on the card.
    await page.keyboard.press("Escape");
    await expect(w).toBeHidden();
    await expect(card.locator("[data-aw-open]")).toBeFocused();
    await expect(card.locator(".awfacts")).toContainText("2 ask · 15 free", TICK);
    expect(page.errors).toEqual([]);
  } finally {
    await page.context().close();
  }
});

for (const [width, height] of [[1280, 860], [390, 844]]) {
  test(`the agent window fits a ${width}px screen: its head and tabs stay while a long list of locas scrolls`, async ({ browser, request }) => {
    test.setTimeout(120_000);
    const s = await stage(browser, request, { width, height });
    const { page, n } = s;
    try {
      await desk(page);
      const card = cardOf(page, n.atlas);
      await expect(card.locator(".awfacts")).toContainText("17 free", TICK);
      await card.locator("[data-aw-open]").focus();
      await page.keyboard.press("Enter");
      const w = win(page);
      await expect(w).toBeVisible();
      const body = page.locator("#agentWindowBody");
      await expect(body.locator(".awloca")).toHaveCount(17);
      await expect.poll(() => body.evaluate(el => el.scrollHeight > el.clientHeight + 100)).toBe(true);
      await body.evaluate(el => { el.scrollTop = el.scrollHeight; });
      await body.hover();
      await page.mouse.wheel(0, 4000);
      await expect.poll(() => body.evaluate(el => el.scrollTop > 0 && el.scrollTop + el.clientHeight >= el.scrollHeight - 2)).toBe(true);
      expect(await page.evaluate(() => document.scrollingElement.scrollTop)).toBe(0);
      await expect.poll(() => onTop(page.locator("#agentWindowClose"))).toBe(true);
      await expect.poll(() => onTop(page.locator("#agentWindowTitle"))).toBe(true);
      for (const tab of ["Locas", "Coworker"]) await expect.poll(() => onTop(w.getByRole("tab", { name: tab }))).toBe(true);
      // The last row's select is reachable, not cut by the window's edge.
      await expect.poll(() => onTop(body.locator(".awloca").last().locator("[data-aw-level]"))).toBe(true);
      await page.screenshot({ path: test.info().outputPath(`agent-window-${width}.png`) });
      await page.keyboard.press("Escape");
      await expect(w).toBeHidden();
      await expect(card.locator("[data-aw-open]")).toBeFocused();
      expect(page.errors).toEqual([]);
    } finally {
      await page.context().close();
    }
  });
}

test("the Master's card names the agent's coworker; its window offers only what the Master may do, and a card opens over it", async ({ browser, request }) => {
  test.setTimeout(120_000);
  const s = await stage(browser, request);
  const master = await masterPage(browser, request);
  try {
    await master.evaluate(() => switchTab("people"));
    await finished(master, () => fetchCoworkerDesk());
    await master.locator("#btabCoworker").click();
    await master.locator("[data-cw-filter=everyone]").click();
    const card = cardOf(master, s.n.atlas);
    await expect(card.locator(".awfacts")).toContainText(`Coworker @${s.n.ada}`, TICK);
    await card.locator("[data-aw-open]").click();
    const w = win(master);
    // Not the Master's to choose: its coworker approves its Outbox.
    await expect(w.getByRole("tab")).toHaveText(["Locas", "Coworker"]);
    await expect(w.locator(".awnote")).toContainText(`@${s.n.ada} chooses its Outbox`);
    await expect(w.locator("[data-aw-level]")).toHaveCount(0);
    await w.getByRole("tab", { name: "Coworker" }).click();
    await expect(w.locator("[data-cw-change]")).toBeVisible();
    await expect(w.locator("[data-cw-back]")).toBeVisible();
    // A name in the window opens its card over the window; Escape closes the card alone.
    await master.locator("#agentWindowTitle [data-person-ref]").click();
    const close = master.locator("#personCardClose");
    await expect(close).toBeVisible();
    await expect.poll(() => onTop(close)).toBe(true);
    await master.keyboard.press("Escape");
    await expect(master.locator("#personCard")).toBeHidden();
    await expect(w).toBeVisible();
    await master.keyboard.press("Escape");
    await expect(w).toBeHidden();
    expect(master.errors).toEqual([]);
  } finally {
    await master.context().close();
    await s.page.context().close();
  }
});
