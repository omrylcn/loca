const { test, expect } = require("@playwright/test");

// An unsent message belongs to the loca it was written in and to the person
// who wrote it (drafts.js): never in another loca, never another person's,
// back on return and after a reload.
const MASTER = { "x-admin-token": "MASTER" };
let made = 0;
const fresh = word => `dr-${word}-${Date.now().toString(36)}${(made++).toString(36)}`;

async function person(request, rooms) {
  const name = fresh("sm");
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  const info = await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
  // A seat in each loca, so the composer is open there.
  const seated = await request.put("/profile/seats", {
    headers: { "x-session-token": info.session_token },
    data: { seats: rooms.map(room => ({ room, seated: true })) },
  });
  expect(seated.ok(), await seated.text()).toBeTruthy();
  return { name, token, info };
}

async function locas(request, n) {
  const rooms = Array.from({ length: n }, () => fresh("loca"));
  await require("./support/building").provisionRooms(request, rooms);
  return rooms;
}

async function pageOf(context, who) {
  const page = await context.newPage();
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    if (sessionStorage.getItem("drafts-spec-started")) return;
    sessionStorage.setItem("drafts-spec-started", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: who.info.session_token, expiresAt: who.info.expires_at, name: who.name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  return page;
}

// Not waiting for /profile: a draft must survive a loca opened before it.
async function open(page, room) {
  await page.evaluate(name => { joinRoom(name); }, room);
  await expect(page.locator("#curRoom")).toHaveText(room);
}
const connected = page => expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
const known = page => expect.poll(() => page.evaluate(() => !!state.principalId && !!state.profile)).toBe(true);
const stored = page => page.evaluate(() => Object.keys(localStorage).filter(k => k.startsWith("loca-draft:")));

test("an unsent message stays in its own loca", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const page = await pageOf(await browser.newContext(), await person(request, [a, b]));
  const msg = page.locator("#msg");
  await open(page, a);
  await msg.fill("half a thought for A");
  await open(page, b);
  await expect(msg).toHaveValue("");
  await msg.fill("for B");
  await open(page, a);
  await expect(msg).toHaveValue("half a thought for A");
  await open(page, b);
  await expect(msg).toHaveValue("for B");

  await known(page);
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await open(page, a);
  await expect(msg).toHaveValue("half a thought for A");

  // A sent message leaves no draft behind.
  await connected(page);
  await msg.press("Enter");
  await expect(msg).toHaveValue("");
  await open(page, b);
  await open(page, a);
  await expect(msg).toHaveValue("");

  // Signing out leaves no words in this browser, nor in the box.
  await msg.fill("last words");
  await page.evaluate(() => signOutHere());
  await expect(msg).toHaveValue("");
  expect(await stored(page)).toEqual([]);
  await page.context().close();
});

test("a draft is there after a reload whose profile is slow, with what was typed meanwhile", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const page = await pageOf(await browser.newContext(), await person(request, [a, b]));
  const msg = page.locator("#msg");
  await open(page, a);
  await known(page);
  await msg.fill("before the reload");
  await open(page, b);
  await known(page);
  await msg.fill("kept for B");
  await open(page, a);

  // The page learns who the person is late: until then nothing may be
  // looked up, or saved, under another name.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(/\/profile(\?|$)/, async route => { await held; await route.continue(); });
  await page.reload();
  await page.waitForFunction(() => typeof joinRoom === "function" && document.readyState === "complete");
  await page.evaluate(name => { state.principalId = null; joinRoom(name); }, a);
  await msg.fill("and after it");
  await page.evaluate(name => { joinRoom(name); }, b);
  await expect(msg).toHaveValue("");
  await page.evaluate(name => { joinRoom(name); }, a);
  await expect(msg).toHaveValue("and after it");
  release();
  await expect(msg).toHaveValue("before the reload\nand after it");
  await open(page, b);
  await expect(msg).toHaveValue("kept for B");
  await open(page, a);
  await expect(msg).toHaveValue("before the reload\nand after it");
  await page.context().close();
});

test("a session the server ended leaves the box empty for the next person, and the words to their writer", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const first = await person(request, [a, b]);
  const next = await person(request, [a, b]);
  const page = await pageOf(await browser.newContext(), first);
  const msg = page.locator("#msg");
  await open(page, a);
  await known(page);
  await msg.fill("only the first person's");
  // By the door, as a person does: a name and a key, into the loca the page
  // still has on screen.
  const sit = async who => {
    await page.locator("#name").fill(who.name);
    await page.locator("#roomToken").fill(who.token);
    await page.evaluate(room => { doConnect(room); }, a);
    await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
    await expect.poll(() => page.evaluate(() => state.room)).toBe(a);
    await known(page);
    expect(await page.evaluate(() => state.name)).toBe(who.name);
  };

  await page.evaluate(() => lockRefusedSession());
  await expect(msg).toHaveValue("");
  await sit(next);   // the same loca, still the one on screen
  await expect(msg).toHaveValue("");
  await open(page, b);
  await known(page);
  await expect(msg).toHaveValue("");

  await page.evaluate(() => lockRefusedSession());
  await sit(first);
  await expect(msg).toHaveValue("only the first person's");
  await page.context().close();
});

test("a send that fails and a command that answers after the writer left touch only their own loca", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const page = await pageOf(await browser.newContext(), await person(request, [a, b]));
  const msg = page.locator("#msg");
  const said = [];
  page.on("dialog", dialog => { said.push(dialog.message()); dialog.accept(); });
  await open(page, b);
  await known(page);
  await msg.fill("B's own");
  await open(page, a);
  await known(page);
  await connected(page);

  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(url => url.pathname === `/rooms/${a}/messages`, async route => {
    if (route.request().method() !== "POST") return route.continue();
    await held;
    await route.fulfill({ status: 422, body: "not taken" });
  });
  await msg.fill("a message that fails");
  await msg.press("Enter");
  await expect(msg).toHaveValue("");
  await open(page, b);
  release();
  await expect.poll(() => said.length).toBe(1);
  await expect(msg).toHaveValue("B's own");
  await open(page, a);
  await expect(msg).toHaveValue("a message that fails");

  // `@goal` answered late: A's words go, B's stay.
  await page.evaluate(() => {
    window.goalAnswer = null;
    applyGoalCommand = () => new Promise(resolve => { window.goalAnswer = resolve; });
    isLocaOperator = () => true;
  });
  await known(page);
  await msg.fill('@goal "ship it"');
  await msg.press("Enter");
  await expect.poll(() => page.evaluate(() => typeof window.goalAnswer)).toBe("function");
  await open(page, b);
  await page.evaluate(() => window.goalAnswer(true));
  await expect.poll(() => page.evaluate(() => sendInFlight)).toBe(false);
  await expect(msg).toHaveValue("B's own");
  await open(page, a);
  await expect(msg).toHaveValue("");
  await page.context().close();
});

test("two tabs, files and a reply: each stays where it was made", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const who = await person(request, [a, b]);
  const context = await browser.newContext();
  const page = await pageOf(context, who);
  const other = await pageOf(context, who);
  for (const tab of [page, other]) { await open(tab, a); await known(tab); }

  // The second tab, its box empty, leaves the loca: the first one's words stay.
  await page.locator("#msg").fill("typed in the first tab");
  await open(other, b);
  expect(await stored(page)).toHaveLength(1);
  // It shows them on return; sent from the first tab, they do not come back.
  await open(other, a);
  await expect(other.locator("#msg")).toHaveValue("typed in the first tab");
  await connected(page);
  await page.locator("#msg").press("Enter");
  await expect(page.locator("#msg")).toHaveValue("");
  await open(other, b);
  expect(await stored(page)).toEqual([]);

  // A file chosen in A waits in A, and a reply begun there is not B's.
  await page.locator("#attachInput").setInputFiles({ name: "plan.txt", mimeType: "text/plain", buffer: Buffer.from("plan") });
  await expect(page.locator("#attachStrip")).toContainText("plan.txt");
  await page.evaluate(() => startReply([...msgById.keys()].pop()));
  await expect(page.locator("#replybar")).toBeVisible();
  await open(page, b);
  await expect(page.locator("#attachStrip")).toBeHidden();
  await expect(page.locator("#replybar")).toBeHidden();
  await open(page, a);
  await expect(page.locator("#attachStrip")).toContainText("plan.txt");
  await context.close();
});

test("a send that may have gone out is the same operation after a visit elsewhere, its reply with it", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const page = await pageOf(await browser.newContext(), await person(request, [a, b]));
  const msg = page.locator("#msg");
  page.on("dialog", dialog => dialog.accept());
  const send = async text => {
    await connected(page);
    await expect.poll(() => page.evaluate(() => sendInFlight)).toBe(false);
    if (text) await msg.fill(text);
    await msg.press("Enter");
  };
  await open(page, a);
  await known(page);
  await send("what it answers");
  await expect(page.locator("#feed")).toContainText("what it answers");

  // The answer is lost on the way: nobody knows whether the server has it.
  const asked = [];
  let lose = true, release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(url => url.pathname === `/rooms/${a}/messages`, async route => {
    if (route.request().method() !== "POST") return route.continue();
    asked.push(route.request().postDataJSON());
    if (!lose) return route.continue();
    await held;
    await route.abort();
  });
  await page.evaluate(() => startReply([...msgById.values()].find(m => m.text === "what it answers").id));
  await send("sent once");
  await expect.poll(() => asked.length).toBe(1);
  await open(page, b);
  release();
  await expect.poll(() => page.evaluate(() => sendInFlight)).toBe(false);
  await send("something else, in B");
  await expect(page.locator("#feed")).toContainText("something else, in B");

  lose = false;
  await open(page, a);
  await expect(msg).toHaveValue("sent once");
  await expect(page.locator("#replybar")).toContainText("what it answers");
  await send("");
  await expect(msg).toHaveValue("");
  await expect.poll(() => page.evaluate(() => sendInFlight)).toBe(false);
  expect(new Set(asked.map(p => p.op_id)).size).toBe(1);
  expect(new Set(asked.map(p => p.reply_to)).size).toBe(1);
  expect(asked[0].reply_to).toBeTruthy();
  await page.context().close();
});

test("where the browser stores nothing, drafts still wait in the open tab", async ({ browser, request }) => {
  const [a, b] = await locas(request, 2);
  const page = await pageOf(await browser.newContext(), await person(request, [a, b]));
  const msg = page.locator("#msg");
  await open(page, a);
  await known(page);
  await page.evaluate(() => {
    const set = Storage.prototype.setItem;
    Storage.prototype.setItem = function (key, value) {
      if (String(key).startsWith("loca-draft:")) throw new DOMException("full", "QuotaExceededError");
      return set.call(this, key, value);
    };
  });
  await msg.fill("nowhere to rest");
  await open(page, b);
  await expect(msg).toHaveValue("");
  await open(page, a);
  await expect(msg).toHaveValue("nowhere to rest");
  await page.context().close();
});

test("a draft is there after a reload of a page signed in at the door", async ({ browser, request }) => {
  const [a] = await locas(request, 1);
  const who = await person(request, [a]);
  const page = await (await browser.newContext()).newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  await page.locator("#name").fill(who.name);
  await page.locator("#roomToken").fill(who.token);
  await page.evaluate(room => { doConnect(room); }, a);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(a);
  await known(page);
  await connected(page);
  await page.locator("#msg").fill("typed after the door");
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(a);
  await expect(page.locator("#msg")).toHaveValue("typed after the door");
  await page.context().close();
});

test("the same words, or another file, sent on purpose after a lost answer are a new message", async ({ browser, request }) => {
  const [a] = await locas(request, 1);
  const page = await pageOf(await browser.newContext(), await person(request, [a]));
  const msg = page.locator("#msg");
  await open(page, a);
  await known(page);
  await connected(page);
  // Each message is stored, and the answer to a `lost` one never arrives.
  const asked = [];
  let lost = 0;
  await page.route(url => url.pathname === `/rooms/${a}/messages`, async route => {
    if (route.request().method() !== "POST") return route.continue();
    asked.push(route.request().postDataJSON());
    if (lost <= 0) return route.continue();
    lost -= 1;
    await route.fetch();
    await route.abort();
  });
  const idle = () => expect.poll(() => page.evaluate(() => sendInFlight)).toBe(false);
  const ids = () => new Set(asked.map(p => p.op_id)).size;
  const lose = async box => {   // until the page gives the words back
    lost = 99;
    await box.press("Enter");
    await expect.poll(() => page.evaluate(() => failedSends.size)).toBe(1);
    await idle();
    lost = 0;
  };

  await msg.fill("ok");
  await lose(msg);
  await expect(msg).toHaveValue("ok");
  expect(ids()).toBe(1);
  await msg.fill("");
  await msg.fill("ok");
  await msg.press("Enter");
  await expect(msg).toHaveValue("");
  await idle();
  expect(ids()).toBe(2);
  await expect(page.locator("#feed .row").filter({ hasText: "ok" })).toHaveCount(2);

  // A file alone: another one chosen in its place is another message.
  const choose = name => page.locator("#attachInput").setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from(name) });
  await choose("one.txt");
  await expect(page.locator("#attachStrip")).toContainText("one.txt");
  await msg.focus();
  await lose(msg);
  await page.locator("#attachStrip .premove").click();
  await choose("two.txt");
  await expect(page.locator("#attachStrip")).toContainText("two.txt");
  await msg.press("Enter");
  await expect(page.locator("#attachStrip")).toBeHidden();
  await idle();
  expect(ids()).toBe(4);
  await expect(page.locator("#feed")).toContainText("two.txt");

  // A thread's own box.
  await page.evaluate(() => openThread([...msgById.values()].find(m => m.text === "ok").id));
  const reply = page.locator("#threadMsg");
  await reply.fill("ok");
  await lose(reply);
  await reply.fill("");
  await reply.fill("ok");
  await reply.press("Enter");
  await expect(reply).toHaveValue("");
  await idle();
  expect(ids()).toBe(6);
  await page.context().close();
});
