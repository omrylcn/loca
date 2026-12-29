// A person whose key the Master renewed, with "End their other keys" on. The
// page they had open with the old key is signed out and says why; they sign
// in there with the new key and every seat is theirs again, with its history
// and their conversations, without anyone calling them back in.
const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");

const MASTER = { "x-admin-token": "MASTER" };
const unique = prefix => `${prefix}-${Date.now().toString(36)}${Math.floor(Math.random() * 1e4).toString(36)}`;
const KEY_ENDED = "your key no longer opens this Building.if the Master gave you a new key, sign in with it.";

async function admit(request, name, rooms) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(r.status(), await r.text()).toBe(201);
  for (const room of rooms) {
    expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  }
  return (await r.json()).token;
}

async function sessionOf(request, name, key) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind: "user" } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return { "x-session-token": (await r.json()).session_token };
}

async function say(request, headers, room, sender, text) {
  const r = await request.post(`/rooms/${room}/messages`, { headers, data: { sender, sender_type: "user", text } });
  expect(r.ok(), await r.text()).toBeTruthy();
}

// The person's address is the one their first key typed: a new key is the
// same person, who signs in with the same e-mail.
async function signIn(page, name, key, firstKey = key) {
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(firstKey));
  await page.locator("#connectBtn").click();
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await expect.poll(() => page.evaluate(() => state.principalId)).toBeTruthy();
}

// The Master gives the new key from Building › the row's ⋯ › New key, leaving
// "End their other keys" on, and reads it off the screen.
async function giveNewKey(browser, request, name) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "sb-master", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "sb-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  const row = page.locator("#peopleList .prow", { hasText: name });
  const item = page.locator("#peopleRowMenu [data-row-newkey]");
  await expect(async () => {
    if (!(await item.isVisible())) await row.locator("[data-row-menu]").click();
    await expect(item).toBeVisible({ timeout: 2_000 });
  }).toPass();
  await item.click();
  await expect(page.locator("#peopleList .newkey [data-newkey-end]")).toBeChecked();
  await page.locator("#peopleList .newkey [data-newkey-give]").click();
  const shown = page.locator("#peopleKeyIssued");
  await expect(shown).toContainText("2 seat invitations replaced");
  const secret = (await shown.locator(".keysecret code").textContent()).trim();
  await page.close();
  return secret;
}

test("a person given a new key signs in with it and has every seat, its history and their conversation back", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const [first, second] = [unique("sb-first"), unique("sb-second")];
  await provisionRooms(request, [first, second]);
  const name = unique("sb-ayse");
  const peer = unique("sb-peer");
  const oldKey = await admit(request, name, [first, second]);
  const peerKey = await admit(request, peer, [first]);
  const mine = await sessionOf(request, name, oldKey);
  await say(request, mine, first, name, `said in ${first}`);
  await say(request, mine, second, name, `said in ${second}`);
  const theirs = await sessionOf(request, peer, peerKey);
  const opened = await (await request.post("/birebirs", { headers: theirs, data: { name } })).json();
  await say(request, theirs, opened.birebir.room, peer, "between the two of us");

  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  const errors = [];
  page.on("pageerror", error => errors.push(String(error)));
  await page.goto("/");
  await signIn(page, name, oldKey);
  const principal = await page.evaluate(() => state.principalId);
  await page.locator("#roomList .room", { hasText: first }).click();
  await expect(page.locator("#feed")).toContainText(`said in ${first}`);

  const newKey = await giveNewKey(browser, request, name);

  // The old page is signed out, and says why and what to do.
  await expect(page.locator("body")).toHaveClass(/locked/, { timeout: 30_000 });
  await expect(page.locator("#doorline")).toHaveText(KEY_ENDED);
  // The dead key is not left in the field for the new one to be pasted after.
  await expect(page.locator("#roomToken")).toBeVisible();
  await expect(page.locator("#roomToken")).toHaveValue("");
  // A reload says the same, not a wait.
  await page.reload();
  await expect(page.locator("body")).toHaveClass(/locked/);
  await expect(page.locator("#doorline")).toHaveText(KEY_ENDED);
  await expect(page.locator("main.main")).not.toContainText("could not read your locas");

  // The new key, typed where the old one was: the same person, every seat.
  await signIn(page, name, newKey, oldKey);
  expect(await page.evaluate(() => state.principalId)).toBe(principal);
  for (const room of [first, second]) {
    await page.locator("#roomList .room", { hasText: room }).click();
    await expect(page.locator("#feed")).toContainText(`said in ${room}`);
    await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  }
  await page.locator("#dmList button.dm", { hasText: peer }).click();
  await expect(page.locator("#feed")).toContainText("between the two of us");
  expect(errors).toEqual([]);
  await context.close();
});

test("a key typed at the door that the server refuses is said at the door, not waited on", async ({ browser }) => {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  await page.locator("#name").fill(unique("sb-typo"));
  await page.locator("#roomToken").fill(`mb_${unique("nokey")}`);
  await page.locator("#doorEmail").fill(doorEmail(`mb_${unique("nokey")}`));
  await page.locator("#connectBtn").click();
  await expect(page.locator("body")).toHaveClass(/locked/);
  await expect(page.locator("#doorline")).toHaveText("that key does not open this table.");
  await expect(page.locator("main.main")).not.toContainText("could not read your locas");
  await context.close();
});
