const { test, expect } = require("@playwright/test");

// A floor has several owners. Home shows a board of floors; a card opens the
// floor's window, where an owner makes another Smaster on the floor an owner;
// that second owner then adds a person from its own window. The sidebar's
// floor picker narrows Your Locas to one floor and remembers it.

const MASTER = { "x-admin-token": "MASTER" };
// Every name is made for the run: the spec repeats on the suite's one server.
const T = Date.now().toString(36).slice(-5);

async function masterSession(request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
}

async function smasterSession(request, name) {
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function openAs(browser, info, name) {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  return page;
}

async function principalOf(request, as, name) {
  const profiles = await (await request.get("/profiles", { headers: as })).json();
  return profiles.find(p => p.display_name === name).id;
}

// The floors as drawn in the sidebar: [floor name, [loca names]].
async function floors(page) {
  return page.evaluate(() => [...document.querySelectorAll("#roomList details.floor")].map(d => [
    d.querySelector(":scope > summary .rgroupname").textContent,
    [...d.querySelectorAll(":scope > .roomitem .rname")].map(r => r.textContent),
  ]));
}

test("an owner makes a second owner from the floor window, and the second owner adds a person", async ({ browser, request }) => {
  const one = await smasterSession(request, `fo-one-${T}`);
  const two = await smasterSession(request, `fo-two-${T}`);
  const as = { "x-session-token": one.session_token };
  await request.post("/members", { headers: MASTER, data: { name: `fo-person-${T}`, kind: "user" } });
  const floor = await (await request.post("/groups", { headers: as, data: { name: `fo-harbour-${T}` } })).json();
  const twoId = await principalOf(request, as, `fo-two-${T}`);
  expect((await request.put(`/groups/${floor.id}/members/${twoId}`, { headers: as })).ok()).toBeTruthy();
  expect((await request.post("/rooms", { headers: as, data: { name: `fo-quay-${T}`, group: floor.id } })).status()).toBe(201);

  // Home's board shows the floor with its owner, people and locas.
  const first = await openAs(browser, one, `fo-one-${T}`);
  await first.locator("#brandOverview").click();
  const card = first.locator("#homeFloors [data-floor-card]", { hasText: `fo-harbour-${T}` });
  await expect(card).toBeVisible();
  await expect(card).toContainText(`Owner fo-one-${T}`);
  await expect(card).toContainText("2 people · 1 loca");
  await expect(first.locator("#homeFloors [data-floor-card]").first()).toContainText("Ground floor");

  // Its window: fo-two is a Smaster on the floor, so it can be made an owner.
  await card.click();
  const dialog = first.getByRole("dialog", { name: new RegExp(`fo-harbour-${T}`) });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("tab", { name: "People" })).toHaveAttribute("aria-selected", "true");
  const row = dialog.locator(".fwperson", { hasText: `fo-two-${T}` });
  await row.getByRole("button", { name: "Make owner" }).click();
  await expect(first.locator("#floorWindowNotice")).toHaveText(`fo-two-${T} is an owner now.`);
  await expect(row.locator(".fwowner")).toHaveText("owner");
  await expect(first.locator("#floorWindowSub")).toContainText(`owners fo-one-${T}, fo-two-${T}`);
  // The section names are not cut off, however long the list below them is.
  await first.locator("#floorWindowBody").evaluate(el => { el.style.height = "2000px"; el.style.flexShrink = "1"; });
  expect(await first.locator("#floorWindowTabs").evaluate(el => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(1);
  // Escape closes it, back on the card.
  await first.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(card).toBeFocused();

  // The second owner manages the floor from its card in Building › Floors.
  const second = await openAs(browser, two, `fo-two-${T}`);
  await second.evaluate(() => switchTab("people"));
  await second.locator("#btabGroups").click();
  await second.locator("#groupsPane [data-floor-card]", { hasText: `fo-harbour-${T}` }).click();
  const window2 = second.getByRole("dialog", { name: new RegExp(`fo-harbour-${T}`) });
  await expect(window2).toBeVisible();
  const search = window2.locator("[data-group-add-search]");
  await search.fill(`fo-person-${T}`);
  await window2.getByRole("option", { name: new RegExp(`fo-person-${T}`) }).click();
  await expect(second.locator("#floorWindowNotice")).toHaveText(`fo-person-${T} added.`);
  await expect(window2.locator(".fwperson", { hasText: `fo-person-${T}` })).toBeVisible();
  // Its Log tab names both owner changes and the add.
  await window2.getByRole("tab", { name: "Log" }).click();
  await expect(window2.locator(".fwlog")).toContainText(`made fo-two-${T} an owner`);
  await expect(window2.locator(".fwlog")).toContainText(`added fo-person-${T}`);

  const view = await (await request.get(`/groups/${floor.id}`, { headers: as })).json();
  expect(view.owners.map(o => o.name)).toEqual([`fo-one-${T}`, `fo-two-${T}`]);
  expect(view.members.map(m => m.name)).toContain(`fo-person-${T}`);
  await first.context().close();
  await second.context().close();
});

test("the sidebar's floor picker shows one floor's locas and keeps the choice", async ({ browser, request }) => {
  const m = await masterSession(request);
  const as = { "x-session-token": m.session_token };
  const floor = async (name) => (await (await request.post("/groups", { headers: as, data: { name } })).json()).id;
  const alpha = await floor(`fp-alpha-${T}`);
  const beta = await floor(`fp-beta-${T}`);
  for (const [name, group] of [[`fp-a1-${T}`, alpha], [`fp-b1-${T}`, beta], [`fp-g1-${T}`, null]]) {
    const r = await request.post("/rooms", { headers: as, data: group ? { name, group } : { name } });
    expect(r.status(), await r.text()).toBe(201);
  }
  const page = await openAs(browser, m, "Master");
  const pick = page.locator("#floorPickSelect");
  await expect(pick).toBeVisible();
  await expect(pick).toHaveValue("all");
  await expect.poll(async () => (await floors(page)).map(([name]) => name)).toEqual(expect.arrayContaining([`fp-alpha-${T}`, `fp-beta-${T}`, "Ground floor"]));

  await pick.selectOption({ label: `fp-alpha-${T}` });
  await expect.poll(() => floors(page)).toEqual([[`fp-alpha-${T}`, [`fp-a1-${T}`]]]);
  // Kept for this person in this browser.
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
  await expect(page.locator("#floorPickSelect")).toHaveValue(alpha);
  await expect.poll(() => floors(page)).toEqual([[`fp-alpha-${T}`, [`fp-a1-${T}`]]]);

  await page.locator("#floorPickSelect").selectOption("ground");
  await expect.poll(async () => (await floors(page)).map(([name]) => name)).toEqual(["Ground floor"]);
  await expect.poll(async () => (await floors(page))[0][1]).toContain(`fp-g1-${T}`);
  await page.locator("#floorPickSelect").selectOption("all");
  await expect.poll(async () => (await floors(page)).map(([name]) => name)).toEqual(expect.arrayContaining([`fp-alpha-${T}`, `fp-beta-${T}`]));
  expect(beta).toBeTruthy();
  await page.context().close();
});
