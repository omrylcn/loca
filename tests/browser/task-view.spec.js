const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { personKnown } = require("./support/ready");

// Each task is an object: a view of its own, opened from its card, from
// "task #N" in chat, from a roster badge or from its address
// `#board/<loca>/<n>`, showing only the actions this viewer may take.

const MASTER = { "x-admin-token": "MASTER" };

async function session(request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
}

async function memberPage(browser, request, name, room) {
  const { token } = await (await request.post("/members", { headers: MASTER, data: { name, kind: "user" } })).json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const context = await browser.newContext();
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await personKnown(page);
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return page;
}

// A board whose Lead tv-ada declared one task for tv-bob: [ada, bob, carol, id].
async function boardWithTask(browser, request, room) {
  await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes", "focus"] } });
  const ada = await memberPage(browser, request, `${room}-ada`, room);
  const bob = await memberPage(browser, request, `${room}-bob`, room);
  const carol = await memberPage(browser, request, `${room}-carol`, room);
  expect((await request.post(`/rooms/${room}/lead`, { headers: MASTER, data: { lead: `${room}-ada` } })).ok()).toBeTruthy();
  expect((await request.put(`/rooms/${room}/extensions/board`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => ada.evaluate(() => mayDeclareTasks() && extensionOn("board"))).toBe(true);
  const id = await ada.evaluate(async ([room, bob]) => {
    const r = await fetch(`${serverBase()}/rooms/${room}/tasks`, {
      method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ title: "write the upgrade note", by: state.name, assigned_to: bob }),
    });
    return (await r.json()).id;
  }, [room, `${room}-bob`]);
  return [ada, bob, carol, id];
}

const view = page => page.locator("#taskView");

test("a card opens the task's view, with its facts, its address and a copyable link", async ({ browser, request }) => {
  const room = "tv-card";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  await bob.locator("#tabBoard").click();
  await bob.locator(`#taskList .task[data-tid="${id}"] .ttitle`).click();
  await expect(view(bob)).toBeVisible();
  await expect(bob.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  const facts = bob.locator("#taskViewBody .taskfacts");
  await expect(facts).toContainText("To do");
  await expect(facts).toContainText(`Holder${room}-bob`);
  await expect(facts).toContainText(`Declared byLead ${room}-ada`);
  await expect(facts).toContainText(`Assigned byLead ${room}-ada`);
  await expect(facts).toContainText("Declared");
  // The holder may start it; nobody offers it a review yet.
  await expect(bob.locator("#taskViewBody .taskviewacts button")).toHaveText(["Start"]);
  expect(await bob.evaluate(() => location.hash)).toBe(`#board/${room}/${id}`);
  await bob.locator("#taskViewCopy").click();
  await expect(bob.locator("#taskViewCopied")).toHaveText("Link copied.");
  expect(await bob.evaluate(() => navigator.clipboard.readText())).toMatch(new RegExp(`#board/${room}/${id}$`));
  // An action in the view moves the task, and the view follows.
  await bob.locator("#taskViewBody .taskviewacts").getByRole("button", { name: "Start" }).click();
  await expect(facts).toContainText("Doing");
  await bob.locator("#taskViewClose").click();
  await expect(view(bob)).toBeHidden();
  expect(await bob.evaluate(() => location.hash)).toBe("");
  for (const page of [ada, bob, carol]) await page.context().close();
});

test("task #N in chat and a roster badge open the task; a bystander is offered no action", async ({ browser, request }) => {
  const room = "tv-links";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  // The server's assignment line, and a person's own words.
  await carol.fill("#msg", `I can help with task #${id} later`);
  await carol.keyboard.press("Enter");
  const line = carol.locator("#feed .row", { hasText: `Lead ${room}-ada assigned task #${id}` });
  await expect(line.locator(`a[data-task-ref="${id}"]`)).toHaveCount(1);
  const own = carol.locator("#feed .row", { hasText: "I can help with task" });
  const entries = await carol.evaluate(() => history.length);
  await own.locator(`a[data-task-ref="${id}"]`).click();
  await expect(view(carol)).toBeVisible();
  // The address is replaced, never pushed: Back does not walk through tasks.
  expect(await carol.evaluate(() => history.length)).toBe(entries);
  // carol is neither holder, Lead nor operator: no action, no reassigning.
  await expect(carol.locator("#taskViewBody .taskviewacts button")).toHaveCount(0);
  await expect(carol.locator("#taskReassign")).toHaveCount(0);
  await carol.locator("#taskViewClose").click();
  // The badge bob wears in the roster, under This Loca.
  await carol.evaluate(() => setSidebarView("loca"));
  const badge = carol.locator("#onlineList .omem", { hasText: `${room}-bob` }).locator(".tasktag");
  await expect(badge).toHaveText(`#${id}`);
  await badge.click();
  await expect(carol.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  // The Lead may give it to someone else.
  await ada.evaluate(id => openTaskView(id), id);
  await expect(ada.locator("#taskReassign")).toHaveCount(1);
  for (const page of [ada, bob, carol]) await page.context().close();
});

test("the address #board/<loca>/<n> opens the loca's board and the task", async ({ browser, request }) => {
  const room = "tv-address";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  for (const page of [ada, bob, carol]) await page.context().close();
  const info = await session(request);
  const page = await browser.newPage();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto(`/#board/${room}/${id}`);
  await expect(view(page)).toBeVisible({ timeout: 15000 });
  await expect(page.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  expect(await page.evaluate(() => [state.room, state.tab])).toEqual([room, "board"]);
  // A number the loca does not have says so.
  await page.locator("#taskViewClose").click();
  await page.evaluate(room => { location.hash = `#board/${room}/999`; }, room);
  await expect(page.locator("#feed")).toContainText("There is no task #999 in this loca.");
  await page.close();
});

test("a task's address opens the task when the page's last scripts come late", async ({ browser, request }) => {
  const room = "tv-late";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  for (const page of [ada, bob, carol]) await page.context().close();
  const info = await session(request);
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", error => errors.push(String(error)));
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route("**/assets/overview.js", async route => { await held; await route.continue(); });
  const signedIn = page.waitForResponse(r => new URL(r.url()).pathname === "/whoami");
  const opened = page.goto(`/#board/${room}/${id}`);
  await signedIn;
  // Time for a page that does not wait to enter the loca and fail.
  await page.evaluate(() => new Promise(resolve => setTimeout(resolve, 500)));
  release();
  await opened;
  await expect(view(page)).toBeVisible({ timeout: 15000 });
  await expect(page.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  expect(errors).toEqual([]);
  await page.close();
});

test("a task's address wins over the remembered loca when the last scripts come late", async ({ browser, request }) => {
  const room = "tv-remembered";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  for (const page of [ada, bob]) await page.context().close();
  // Carol was last in another loca, and this browser remembers her seat there.
  const last = "tv-remembered-last";
  await request.post("/rooms", { headers: MASTER, data: { name: last } });
  expect((await request.post(`/rooms/${last}/invites`, { headers: MASTER, data: { name: `${room}-carol` } })).ok()).toBeTruthy();
  await carol.evaluate(last => {
    const seat = JSON.parse(localStorage.getItem("loca-seat"));
    localStorage.setItem("loca-seat", JSON.stringify({ ...seat, room: last }));
  }, last);
  const page = await carol.context().newPage();
  await carol.close();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route("**/assets/overview.js", async route => { await held; await route.continue(); });
  const opened = page.goto(`/#board/${room}/${id}`);
  await page.waitForFunction(() => typeof state !== "undefined" && state.authStatus === "authenticated");
  release();
  await opened;
  await expect(view(page)).toBeVisible({ timeout: 15000 });
  await expect(page.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  await page.waitForLoadState("networkidle");
  expect(await page.evaluate(() => state.room)).toBe(room);
  await expect(view(page)).toBeVisible();
  await page.context().close();
});

test("the address changed while the page loads opens the latest task only", async ({ browser, request }) => {
  const room = "tv-changed";
  const [ada, bob, carol, first] = await boardWithTask(browser, request, room);
  const second = await ada.evaluate(async (room) => {
    const r = await fetch(`${serverBase()}/rooms/${room}/tasks`, {
      method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ title: "the second task", by: state.name }),
    });
    return (await r.json()).id;
  }, room);
  for (const page of [ada, bob, carol]) await page.context().close();
  const info = await session(request);
  const page = await browser.newPage();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
    // Every task a view was drawn for, in order.
    window.drawn = [];
    new MutationObserver(() => {
      const title = document.getElementById("taskViewTitle")?.textContent;
      if (title && drawn.at(-1) !== title) drawn.push(title);
    }).observe(document, { childList: true, subtree: true, characterData: true });
  }, { token: info.session_token, expiresAt: info.expires_at });
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route("**/assets/overview.js", async route => { await held; await route.continue(); });
  const signedIn = page.waitForResponse(r => new URL(r.url()).pathname === "/whoami");
  const opened = page.goto(`/#board/${room}/${first}`);
  await signedIn;
  // Signed in, the last scripts still on their way, when the address changes.
  await page.waitForFunction(() => state.authStatus === "authenticated");
  await page.evaluate(address => { location.hash = address; }, `#board/${room}/${second}`);
  release();
  await opened;
  await expect(view(page)).toBeVisible({ timeout: 15000 });
  await expect(page.locator("#taskViewTitle")).toHaveText(`#${second} the second task`);
  expect((await page.evaluate(() => drawn)).filter(title => title.startsWith("#"))).toEqual([`#${second} the second task`]);
  expect(await page.evaluate(() => location.hash)).toBe(`#board/${room}/${second}`);
  await page.close();
});

test("a task's address waits for someone who takes minutes to sign in", async ({ browser, request }) => {
  const room = "tv-door";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  for (const page of [ada, bob, carol]) await page.context().close();
  const info = await session(request);
  const page = await browser.newPage();
  await page.clock.install();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto(`/#board/${room}/${id}`);
  await expect(page.locator("#entryKind")).toBeVisible();
  await page.clock.runFor(35_000);
  await page.clock.resume();
  await signInAtDoor(page, info);
  await expect(view(page)).toBeVisible({ timeout: 15000 });
  await expect(page.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  await page.close();
});

// Signs a page that stands at the door in as the Master.
const signInAtDoor = (page, info) => page.evaluate(({ token, expiresAt }) => {
  localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  state.session = token;
  state.sessionExpires = expiresAt;
  return doConnect("");
}, { token: info.session_token, expiresAt: info.expires_at });

test("a task's address given at the door opens the task after signing in", async ({ browser, request }) => {
  const room = "tv-pasted";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  for (const page of [ada, bob, carol]) await page.context().close();
  const info = await session(request);
  const page = await browser.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await expect(page.locator("#entryKind")).toBeVisible();
  await page.evaluate(address => { location.hash = address; }, `#board/${room}/${id}`);
  await signInAtDoor(page, info);
  await expect(view(page)).toBeVisible({ timeout: 15000 });
  await expect(page.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  await page.close();
});

test("a task's address left at the door opens nothing after signing in", async ({ browser, request }) => {
  const room = "tv-left";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  for (const page of [ada, bob, carol]) await page.context().close();
  const info = await session(request);
  const page = await browser.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto(`/#board/${room}/${id}`);
  await expect(page.locator("#entryKind")).toBeVisible();
  await page.evaluate(() => {
    window.entered = [];
    const join = joinRoom;
    joinRoom = (room) => { entered.push(room); return join(room); };
    location.hash = "";
  });
  await signInAtDoor(page, info);
  await page.waitForFunction(() => state.room && isLocaContextReady("settings"));
  expect(await page.evaluate(() => entered)).not.toContain(room);
  await expect(view(page)).toBeHidden();
  await page.close();
});

test("a task whose answer comes late does not replace the one opened after it", async ({ browser, request }) => {
  const room = "tv-late-answer";
  const [ada, bob, carol, first] = await boardWithTask(browser, request, room);
  const second = await ada.evaluate(async (room) => {
    const r = await fetch(`${serverBase()}/rooms/${room}/tasks`, {
      method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ title: "the second task", by: state.name }),
    });
    return (await r.json()).id;
  }, room);
  // Neither task is in the list the page holds, so each is asked for.
  await ada.evaluate(() => { state.tasks = {}; });
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await ada.route(`**/rooms/${room}/tasks/${first}`, async route => { await held; await route.continue(); });
  const asked = ada.waitForRequest(`**/rooms/${room}/tasks/${first}`);
  await ada.evaluate(address => { location.hash = address; }, `#board/${room}/${first}`);
  await asked;
  await ada.evaluate(address => { location.hash = address; }, `#board/${room}/${second}`);
  await expect(ada.locator("#taskViewTitle")).toHaveText(`#${second} the second task`);
  const answered = ada.waitForResponse(`**/rooms/${room}/tasks/${first}`);
  release();
  await (await answered).finished();
  await ada.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await expect(ada.locator("#taskViewTitle")).toHaveText(`#${second} the second task`);
  expect(await ada.evaluate(() => location.hash)).toBe(`#board/${room}/${second}`);
  for (const page of [ada, bob, carol]) await page.context().close();
});

test("the last loca's task of the same number is never shown for this one", async ({ browser, request }) => {
  const room = "tv-same-number";
  const [ada, bob, carol, id] = await boardWithTask(browser, request, room);
  await ada.evaluate(id => { state.tasks = { [id]: { ...state.tasks[id], room: "tv-elsewhere", title: "another loca's task" } }; }, id);
  await ada.evaluate(id => openTaskView(id), id);
  await expect(ada.locator("#taskViewTitle")).toHaveText(`#${id} write the upgrade note`);
  for (const page of [ada, bob, carol]) await page.context().close();
});

// A review or delivery note may be long; finding its links must take linear
// time on the worst runs (a trailing-punctuation regex backtracked).
test("a note's links are found in linear time and keep their punctuation outside", async ({ page }) => {
  await page.goto("/");
  const result = await page.evaluate(() => {
    const n = 64 * 1024;
    const took = {};
    for (const mark of [".", "!", "?", ")", "]", ","]) {
      const text = "see https://example.com/" + mark.repeat(n) + "x";
      const start = performance.now();
      noteWithLinks(text);
      took[mark] = Math.round(performance.now() - start);
    }
    return { took, html: noteWithLinks("done: https://example.com/pr/1). Thanks") };
  });
  for (const [mark, ms] of Object.entries(result.took)) expect(ms, `a run of ${mark}`).toBeLessThan(100);
  expect(result.html).toBe('done: <a href="https://example.com/pr/1" target="_blank" rel="noopener noreferrer">https://example.com/pr/1</a>). Thanks');
});
