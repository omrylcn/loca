// The loca's pin for everyone: the Operator pins from a message's menu, a member sees it live and after a reload, a new pin replaces it, the Operator unpins it; a plain member is offered no Pin for everyone, a personal pin stays personal, a closed loca only shows it; a late answer, a refusal, a file without words and another loca leave the bar right.
const { test, expect } = require("./support/suite")(__filename);
const { MASTER, stage, openAs } = require("./support/meeting");

// A loca opened by a Smaster with two members; `oya` is made its appointed
// Operator in place of the founder. Two messages to pin, posted by the Smaster.
async function stageLoca(request) {
  const s = await stage(request, { members: ["oya", "bo"] });
  const cleared = await request.delete(`/rooms/${s.room}/operators`, { headers: MASTER });
  expect(cleared.status(), await cleared.text()).toBeLessThan(300);
  const appointed = await request.post(`/rooms/${s.room}/operators`, { headers: MASTER, data: { principal_id: s.people.oya.id } });
  expect(appointed.status(), await appointed.text()).toBeLessThan(300);
  const ids = [];
  for (const text of ["Release plan:\nfirst the tag, then the notes", "Freeze starts Friday"]) {
    const posted = await request.post(`/rooms/${s.room}/messages`, {
      headers: { "x-session-token": s.people.smaster.session.session_token },
      data: { sender: s.people.smaster.name, sender_type: "user", text },
    });
    expect(posted.ok(), await posted.text()).toBeTruthy();
    ids.push((await posted.json()).id);
  }
  return { ...s, ids };
}
async function open(browser, s, who) {
  const page = await browser.newPage();
  await openAs(page, s.people[who], s.room, { extension: false });
  await expect(page.locator(`#feed .row[data-id="${s.ids[1]}"]`)).toBeVisible();
  return page;
}
async function menu(page, id) {
  await page.locator(`#feed .row[data-id="${id}"]`).hover();
  await page.locator(`[data-msg-more="${id}"]`).click();
  await expect(page.locator("#msgMenu")).toBeVisible();
}
const bar = page => page.locator("#locaPinBar");

test("the Operator pins for everyone: a member sees it live and after a reload, a new pin replaces it, unpin takes it down", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const [oya, bo] = [await open(browser, s, "oya"), await open(browser, s, "bo")];
  await expect(bar(bo)).toBeHidden();

  // A plain member is offered only their own pin.
  await menu(bo, s.ids[0]);
  await expect(bo.locator(`#msgMenu [data-pin="${s.ids[0]}"]`)).toHaveCount(1);
  await expect(bo.locator("#msgMenu [data-loca-pin]")).toHaveCount(0);
  await bo.keyboard.press("Escape");

  // The Operator pins the first message for everyone.
  await menu(oya, s.ids[0]);
  await expect(oya.locator(`#msgMenu [data-loca-pin="${s.ids[0]}"]`)).toHaveText(/Pin for everyone/);
  await oya.locator(`#msgMenu [data-loca-pin="${s.ids[0]}"]`).click();
  for (const page of [oya, bo]) {
    await expect(bar(page)).toBeVisible();
    await expect(bar(page).locator(".locapinwho")).toHaveText(s.people.smaster.name);
    await expect(bar(page).locator(".pintext")).toHaveText("Release plan:");
  }
  await expect(bar(oya).locator("[data-loca-unpin]")).toHaveText("unpin ×");
  await expect(bar(bo).locator("[data-loca-unpin]")).toHaveCount(0);
  // Nobody's own pin was set by it.
  await expect(bo.locator("#pinnedBar")).toBeHidden();

  // After a reload the member still sees it, read from the server.
  await bo.close();
  const again = await open(browser, s, "bo");
  await expect(bar(again).locator(".pintext")).toHaveText("Release plan:");

  // A new pin replaces it, everywhere; its menu item now says Unpin.
  await menu(oya, s.ids[1]);
  await oya.locator(`#msgMenu [data-loca-pin="${s.ids[1]}"]`).click();
  await expect(bar(again).locator(".pintext")).toHaveText("Freeze starts Friday");
  await expect(bar(again)).toHaveCount(1);
  await menu(oya, s.ids[1]);
  await expect(oya.locator(`#msgMenu [data-loca-pin="${s.ids[1]}"]`)).toHaveText(/Unpin for everyone/);
  await oya.keyboard.press("Escape");

  // The bar goes to its message.
  await again.locator("#feed").evaluate(feed => { feed.scrollTop = 0; });
  await bar(again).locator("[data-loca-pin-go]").click();
  await expect(again.locator(`#feed .row[data-id="${s.ids[1]}"] .bubble`)).toBeInViewport();

  // The Operator takes it down: gone on every page.
  await bar(oya).locator("[data-loca-unpin]").click();
  for (const page of [oya, again]) await expect(bar(page)).toBeHidden();
  await oya.close();
  await again.close();
});

test("a personal pin stays personal beside the pin for everyone", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const [oya, bo] = [await open(browser, s, "oya"), await open(browser, s, "bo")];
  const pinned = await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: s.ids[1] } });
  expect(pinned.ok(), await pinned.text()).toBeTruthy();
  await expect(bar(bo).locator(".pintext")).toHaveText("Freeze starts Friday");

  // bo pins the first message for themself: both bars, the loca's on top.
  await menu(bo, s.ids[0]);
  await bo.locator(`#msgMenu [data-pin="${s.ids[0]}"]`).click();
  await expect(bo.locator("#pinnedBar")).toBeVisible();
  await expect(bo.locator("#pinnedContent .pinmeta")).toContainText("pinned for you");
  expect(await bo.evaluate(() => {
    const [loca, own] = [document.getElementById("locaPinBar"), document.getElementById("pinnedBar")];
    return Boolean(loca.compareDocumentPosition(own) & Node.DOCUMENT_POSITION_FOLLOWING);
  })).toBe(true);
  // Nobody else sees bo's own pin.
  await expect(oya.locator("#pinnedBar")).toBeHidden();
  await expect(bar(oya).locator(".pintext")).toHaveText("Freeze starts Friday");

  // Taking the loca's pin down leaves bo's own.
  const unpinned = await request.delete(`/rooms/${s.room}/pin`, { headers: MASTER });
  expect(unpinned.status()).toBe(204);
  await expect(bar(bo)).toBeHidden();
  await expect(bo.locator("#pinnedBar")).toBeVisible();

  // A closed loca keeps showing its pin; nobody is offered to change it.
  expect((await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: s.ids[0] } })).ok()).toBeTruthy();
  await expect(bar(oya).locator("[data-loca-unpin]")).toHaveCount(1);
  expect((await request.put(`/rooms/${s.room}/settings`, { headers: MASTER, data: { archived: true } })).ok()).toBeTruthy();
  await expect(bar(oya).locator("[data-loca-unpin]")).toHaveCount(0);
  await expect(bar(oya).locator(".pintext")).toHaveText("Release plan:");
  await menu(oya, s.ids[1]);
  await expect(oya.locator("#msgMenu [data-loca-pin]")).toHaveCount(0);
  await oya.close();
  await bo.close();
});

test("an answer older than a pin just heard does not put the old pin back", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const pin = async id => expect((await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: id } })).ok()).toBeTruthy();
  await pin(s.ids[0]);
  // The page asks which pin there is; the server's answer is held on its way.
  const page = await browser.newPage();
  let asked, release;
  const answered = new Promise(resolve => { asked = resolve; }), held = new Promise(resolve => { release = resolve; });
  await page.route(`**/rooms/${s.room}/pin`, async route => {
    const answer = await route.fetch();
    asked();
    await held;
    await route.fulfill({ response: answer });
  });
  await openAs(page, s.people.oya, s.room, { extension: false });
  await answered;
  await expect(bar(page)).toBeHidden();
  // Meanwhile another message is pinned: the page hears it at once.
  await pin(s.ids[1]);
  await expect(bar(page).locator(".pintext")).toHaveText("Freeze starts Friday");
  // The held answer names the first message; it only says who may unpin.
  release();
  await expect(bar(page).locator("[data-loca-unpin]")).toHaveCount(1);
  await expect(bar(page).locator(".pintext")).toHaveText("Freeze starts Friday");
  await page.close();
});

test("a refused or unanswered change is sent once, says so and leaves the bar as it was", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const page = await open(browser, s, "oya");
  expect((await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: s.ids[0] } })).ok()).toBeTruthy();
  const unpin = bar(page).locator("[data-loca-unpin]");
  await expect(unpin).toHaveCount(1);
  let sent = 0, answer = route => route.fulfill({ status: 409, body: "this loca is closed — read-only" });
  await page.route(`**/rooms/${s.room}/pin`, route => {
    if (route.request().method() !== "DELETE") return route.fallback();
    sent += 1;
    return answer(route);
  });
  await unpin.click();
  await expect(page.locator("#feed")).toContainText("The pin for everyone did not change: this loca is closed — read-only.");
  answer = route => route.abort();
  await unpin.click();
  await expect(page.locator("#feed")).toContainText("The pin for everyone may not have changed.");
  // Pressed twice while the answer is on its way: one request.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  answer = async route => { await held; await route.fallback(); };
  await unpin.click();
  await unpin.click();
  release();
  await expect(bar(page)).toBeHidden();
  expect(sent).toBe(3);
  await page.close();
});

test("a pinned file without words is named by its file, and its name is only text", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const as = { "x-session-token": s.people.smaster.session.session_token };
  const kept = await request.post(`/rooms/${s.room}/attachments`, {
    headers: { ...as, "content-type": "text/plain", "x-filename": encodeURIComponent("<b>plan<b>.txt") }, data: Buffer.from("first the tag"),
  });
  expect(kept.ok(), await kept.text()).toBeTruthy();
  const file = await kept.json();
  const posted = await request.post(`/rooms/${s.room}/messages`, {
    headers: as, data: { sender: s.people.smaster.name, sender_type: "user", text: "", attachments: [file.id] },
  });
  expect(posted.ok(), await posted.text()).toBeTruthy();
  const page = await open(browser, s, "bo");
  expect((await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: (await posted.json()).id } })).ok()).toBeTruthy();
  await expect(bar(page).locator(".pintext")).toHaveText(file.name);
  await expect(bar(page).locator("[data-loca-pin-go]")).toHaveAccessibleName(new RegExp(`${s.people.smaster.name}: .*plan.*Show the message`));
  await expect(bar(page).locator("b")).toHaveCount(0);
  await page.close();
});

test("another loca on screen shows its own pin, never the last one's", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const as = { "x-session-token": s.people.smaster.session.session_token };
  const other = `annex-${s.tag}`;
  expect((await request.post("/rooms", { headers: as, data: { name: other } })).status()).toBe(201);
  expect((await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: s.ids[0] } })).ok()).toBeTruthy();
  const page = await open(browser, s, "smaster");
  await expect(bar(page).locator(".pintext")).toHaveText("Release plan:");
  // Only over the chat.
  await page.evaluate(() => switchTab("files"));
  await expect(bar(page)).toBeHidden();
  await page.evaluate(() => switchTab("chat"));
  await expect(bar(page)).toBeVisible();
  // A pin asked for here is answered when the other loca is on screen.
  let asked, release;
  const arrived = new Promise(resolve => { asked = resolve; }), held = new Promise(resolve => { release = resolve; });
  await page.route(`**/rooms/${s.room}/pin`, async route => {
    if (route.request().method() !== "PUT") return route.fallback();
    const answer = await route.fetch();
    asked();
    await held;
    await route.fulfill({ response: answer });
  });
  await menu(page, s.ids[1]);
  await page.locator(`#msgMenu [data-loca-pin="${s.ids[1]}"]`).click();
  await arrived;
  await page.evaluate(room => joinRoom(room), other);
  await expect.poll(() => page.evaluate(() => [state.room, state.ws?.readyState])).toEqual([other, 1]);
  await expect(bar(page)).toBeHidden();
  const answered = page.waitForResponse(answer => answer.request().method() === "PUT");
  release();
  await (await answered).finished();
  await expect(bar(page)).toBeHidden();
  // Back in the first loca: the pin made there.
  await page.evaluate(room => joinRoom(room), s.room);
  await expect(bar(page).locator(".pintext")).toHaveText("Freeze starts Friday");
  await page.close();
});

test("the pin stays on show when a reconnect cannot read it", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  expect((await request.put(`/rooms/${s.room}/pin`, { headers: MASTER, data: { message_id: s.ids[0] } })).ok()).toBeTruthy();
  const page = await open(browser, s, "oya");
  await expect(bar(page).locator("[data-loca-unpin]")).toHaveCount(1);
  await page.route(`**/rooms/${s.room}/pin`, route => route.abort());
  const failed = page.waitForEvent("requestfailed", asked => asked.url().endsWith(`/rooms/${s.room}/pin`));
  await page.evaluate(() => state.ws.close());
  await failed;
  await page.evaluate(() => new Promise(resolve => setTimeout(resolve)));
  await expect(bar(page).locator(".pintext")).toHaveText("Release plan:");
  await expect(bar(page).locator("[data-loca-unpin]")).toHaveCount(1);
  await page.close();
});
