const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { agentInvite } = require("./support/lobby");

// Home is the person's own loca (my loca): the sidebar's Home entry opens its
// chat, My loca, beside Files, Notes and Agents. The Loca Overview (the Home
// and HomeLoca boards) is the `loca` brand's: no socket, no composer, the
// loca that was open stays connected behind it and leaving it goes back
// there. Without a loca of its own (an agent) Home opens the Overview.
// "Show at start" is off in these specs (playwright.config.js), so a sign-in
// lands in a loca; loca-overview.spec.js covers the Overview at start.

const MASTER = { "x-admin-token": "MASTER" };

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
});

async function admit(request, name, kind = "user") {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  return (await admitted.json()).token;
}

async function invite(request, room, name) {
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
}

test("without a loca of its own, Home opens the Overview and leaves back to the loca that was open", async ({ page, request }) => {
  await page.route("**/profile?my_loca=true", route =>
    route.fulfill({ status: 200, json: { my_loca: null, principal: { kind: "agent" } } }));
  const tag = Date.now().toString(36);
  const rooms = [`home-a-${tag}`, `home-b-${tag}`];
  const member = `home-ana-${tag}`, agent = `home-bot-${tag}`;
  await provisionRooms(request, rooms);
  const key = await admit(request, member);
  for (const room of rooms) await invite(request, room, member);
  // An agent seated in the second loca, set up before the member looks, so
  // that only what it says afterwards is new.
  const agentKey = await admit(request, agent, "agent");
  await invite(request, rooms[1], agent);
  const botInvite = await agentInvite(test.info().project.use.baseURL, agentKey, rooms[1]);
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": botInvite }, data: { name: agent, kind: "agent" },
  })).json();

  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(member);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  // With Show at start off, sign-in lands in a loca.
  expect(rooms).toContain(await page.evaluate(() => state.room));
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#homeLink")).toBeVisible();
  // Sit in the first loca; the agent speaks in the other.
  const [landed, other] = rooms;
  await page.evaluate(room => joinRoom(room), landed);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(landed);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  // Both locas have been seen once, so what is said next is new.
  await expect.poll(() => page.evaluate(room => room in state.readCursors, other)).toBe(true);

  // The agent names the member in the other loca.
  const said = await request.post(`/rooms/${other}/messages`, {
    headers: { "x-session-token": session.session_token },
    data: { sender: agent, sender_type: "agent", text: `@${member} the plan is ready` },
  });
  expect(said.ok(), await said.text()).toBeTruthy();
  await expect.poll(() => page.evaluate(room => state.unread[room], other), { timeout: 20_000 }).toBe(1);

  // Home opens the Overview over the loca: no new socket, no composer, the
  // loca still open. The brand is the current entry; no sidebar row is.
  await page.evaluate(() => { window.__homeSocket = state.ws; });
  await page.locator("#homeLink").click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(page.locator("#homeLink")).not.toHaveClass(/active/);
  await expect(page.locator("#brandOverview")).toHaveAttribute("aria-current", "page");
  await expect(page.locator("#sidebar .room.active")).toHaveCount(0);
  await expect(page.locator("#curRoom")).toHaveText("Overview");
  await expect(page.locator("#composer")).toBeHidden();
  await expect(page.locator("#feed")).toBeHidden();
  await expect(page.locator(".main")).toHaveClass(/global/);
  expect(await page.evaluate(() => state.tab)).toBe("home");
  expect(await page.evaluate(() => state.ws === window.__homeSocket && state.ws.readyState)).toBe(1);
  expect(await page.evaluate(() => state.room)).toBe(landed);
  await expect(page.locator("#homeGreeting")).toContainText(member);

  // Continue: the loca that was open. The cards: the one with news first.
  await expect(page.locator("#overviewContinue .homecard.big")).toHaveAttribute("data-home-room", landed);
  await expect(page.locator("#homeLocas .homecard").first()).toHaveAttribute("data-home-room", other);
  const card = page.locator(`#homeLocas [data-home-room="${other}"]`);
  await expect(card.locator(".homenew")).toHaveText("1 new");
  await expect(card.locator(".homementioned")).toHaveText("@ you");
  await expect(card.locator(".homelast")).toContainText("the plan is ready");
  await expect(page.locator(`#homeUnreadList [data-home-room="${other}"]`)).toContainText("names you");
  await expect(page.locator("#homeSub")).toContainText("1 new message");

  // Home again goes back to the loca that was open, as it was.
  await page.locator("#homeLink").click();
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#composer")).toBeVisible();
  expect(await page.evaluate(() => [state.tab, state.room])).toEqual(["chat", landed]);
  expect(await page.evaluate(() => state.ws === window.__homeSocket)).toBe(true);

  // A card opens its loca, in its chat.
  await page.locator("#homeLink").click();
  await page.locator(`#homeLocas [data-home-room="${other}"]`).click();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(other);
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#feed")).toContainText("the plan is ready");
  expect(await page.evaluate(() => state.tab)).toBe("chat");
  await expect.poll(() => page.evaluate(room => state.unread[room], other)).toBe(0);

  // With Show at start off, a reload lands in the loca, not on the Overview.
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(other);
  await expect(page.locator("#homePanel")).toBeHidden();
  expect(await page.evaluate(() => state.tab)).toBe("chat");
});

test("a person's Home is their own loca's chat; the brand's Overview holds the tasks of the loca behind it", async ({ page, request }) => {
  const tag = Date.now().toString(36);
  const rooms = [`homeml-a-${tag}`, `homeml-b-${tag}`];
  const member = `homeml-ana-${tag}`, agent = `homeml-bot-${tag}`;
  await provisionRooms(request, rooms);
  const key = await admit(request, member);
  for (const room of rooms) await invite(request, room, member);
  // A task given to the member in the first loca, where the Loca Board is on
  // (it needs a Lead: the member).
  const led = await request.post(`/rooms/${rooms[0]}/lead`, { headers: MASTER, data: { lead: member } });
  expect(led.ok(), await led.text()).toBeTruthy();
  const board = await request.put(`/rooms/${rooms[0]}/extensions/board`, { headers: MASTER });
  expect(board.ok(), await board.text()).toBeTruthy();
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const master = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const given = await request.post(`/rooms/${rooms[0]}/tasks`, {
    headers: { "x-session-token": master.session_token },
    data: { title: `review the plan ${tag}`, by: "x", assigned_to: member },
  });
  expect(given.ok(), await given.text()).toBeTruthy();
  const agentKey = await admit(request, agent, "agent");
  await invite(request, rooms[1], agent);
  const botInvite = await agentInvite(test.info().project.use.baseURL, agentKey, rooms[1]);
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": botInvite }, data: { name: agent, kind: "agent" },
  })).json();

  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(member);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  const [landed, other] = rooms;
  await page.evaluate(room => joinRoom(room), landed);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(landed);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await expect.poll(() => page.evaluate(room => room in state.readCursors, other)).toBe(true);
  await expect.poll(() => page.evaluate(() => extensionOn("board") && isLocaContextReady("goals"))).toBe(true);
  // In an ordinary loca the tab bar is the loca's own.
  await expect(page.locator("#tabAgents")).toBeHidden();
  await expect(page.locator("#tabChat")).toHaveText("Chat");
  await expect(page.locator("#homeLink")).not.toHaveClass(/active/);

  const said = await request.post(`/rooms/${other}/messages`, {
    headers: { "x-session-token": session.session_token },
    data: { sender: agent, sender_type: "agent", text: `@${member} the plan is ready` },
  });
  expect(said.ok(), await said.text()).toBeTruthy();
  await expect.poll(() => page.evaluate(room => state.unread[room], other), { timeout: 20_000 }).toBe(1);

  // The Overview over the loca: Continue is that loca, and its tasks are listed.
  await page.locator("#brandOverview").click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(page.locator("#overviewContinue .homecard.big")).toHaveAttribute("data-home-room", landed);
  const card = page.locator(`#homeLocas [data-home-room="${other}"]`);
  await expect(card.locator(".homenew")).toHaveText("1 new");
  await expect(card.locator(".homementioned")).toHaveText("@ you");
  await expect(page.locator("#homeTasks")).toBeVisible();
  await expect(page.locator("#homeTasksTitle")).toHaveText(`Your tasks in ${landed}`);
  const taskRow = page.locator("#homeTaskList .homerow", { hasText: `review the plan ${tag}` });
  await expect(taskRow).toHaveAttribute("data-task-ref", /\d+/);

  // Home: my loca, straight into its chat, called My loca; no Overview tab.
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  await page.locator("#homeLink").click();
  await expect.poll(() => page.evaluate(() => isMyLoca(state.room))).toBe(true);
  await expect(page.locator("#homePanel")).toBeHidden();
  expect(await page.evaluate(() => state.tab)).toBe("chat");
  await expect(page.locator(".tabs [data-tab='home']")).toHaveCount(0);
  await expect(page.locator("#tabChat")).toHaveText("My loca");
  await expect(page.locator("#tabChat")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "page");
  await expect(page.locator("#curRoom")).toHaveText("Home");
  await expect(page.locator("#composer")).toBeVisible();
  await expect(page.locator("#roomNote")).toContainText("Only you read this");
  const note = `my own line ${tag}`;
  await page.locator("#msg").fill(note);
  await page.locator("#sendBtn").click();
  await expect(page.locator("#feed")).toContainText(note);
  // Home again, from another tab of it: the chat.
  await page.locator("#tabFiles").click();
  await page.locator("#homeLink").click();
  expect(await page.evaluate(() => state.tab)).toBe("chat");
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "page");

  // The Overview over my loca: Continue is My loca, the loca before it is Recent.
  await page.locator("#brandOverview").click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(page.locator(".main")).toHaveClass(/global/);
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "false");
  await expect(page.locator("#overviewContinue .homecard.big")).toContainText("My loca");
  await expect(page.locator(`#overviewContinue .overviewrecent [data-home-room="${landed}"]`)).toBeVisible();
  // A card opens its loca, in its chat; the tab bar is that loca's again.
  await card.click();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(other);
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#feed")).toContainText("the plan is ready");
  await expect(page.locator("#tabChat")).toHaveText("Chat");
  await expect(page.locator("#homeLink")).toHaveAttribute("aria-current", "false");
  expect(await page.evaluate(() => state.tab)).toBe("chat");
  await expect(page.locator("#myLocaLink")).toHaveCount(0);
});

test("the Building view opens beside the Overview, the brand comes back from it, and Continue goes back to Care", async ({ page, request }) => {
  // A Master session in the browser, through the real pairing door, in Care.
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairing_code);
  await page.evaluate(() => window.doConnect("iye"));
  await expect(page.locator("#whoami")).toContainText("MASTER");
  await expect.poll(() => page.evaluate(() => state.room)).toBe("iye");
  await expect(page.locator("#tabPeople")).toBeVisible();
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);

  await page.locator("#brandOverview").click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(page.locator("#overviewContinue .homecard.big")).toHaveAttribute("data-home-room", "iye");
  await expect(page.locator("#overviewContinue .homecard.big .homekicker")).toHaveText("Care");

  await page.locator("#tabPeople").click();
  await expect(page.locator("#peoplePanel")).toBeVisible();
  await expect(page.locator("#homePanel")).toBeHidden();
  await expect(page.locator("#curRoom")).toHaveText("Building");
  await expect(page.locator("#brandOverview")).toHaveAttribute("aria-current", "false");

  await page.locator("#brandOverview").click();
  await expect(page.locator("#homePanel")).toBeVisible();
  await expect(page.locator("#peoplePanel")).toBeHidden();
  await expect(page.locator("#curRoom")).toHaveText("Overview");
  await page.locator(`#overviewContinue [data-home-room="iye"]`).click();
  await expect.poll(() => page.evaluate(() => [state.tab, state.room])).toEqual(["chat", "iye"]);
});

test("a card's last words are words: a cut ends at one with an ellipsis, without Markdown marks", async ({ page, request }) => {
  const tag = Date.now().toString(36);
  const room = `home-w-${tag}`, member = `home-can-${tag}`, agent = `home-say-${tag}`;
  await provisionRooms(request, [room]);
  const key = await admit(request, member);
  await invite(request, room, member);
  const agentKey = await admit(request, agent, "agent");
  await invite(request, room, agent);
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": await agentInvite(test.info().project.use.baseURL, agentKey, room) }, data: { name: agent, kind: "agent" },
  })).json();
  const said = async (text) => {
    const r = await request.post(`/rooms/${room}/messages`, { headers: { "x-session-token": session.session_token }, data: { sender: agent, sender_type: "agent", text } });
    expect(r.ok(), await r.text()).toBeTruthy();
  };
  await said("Read `docs/start.md` before the **harvest begins** on Thursday, and tell [the north team](https://example.test/a/long/address/of/the/team) what you found there");

  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(member);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await page.locator("#brandOverview").click();
  const last = page.locator(`#homeLocas [data-home-room="${room}"] .homelast`);
  const cut = `${agent}: Read docs/start.md before the harvest begins on Thursday, and tell the…`;
  await expect(last).toHaveText(cut);
  // The big card of the loca that was open says the same.
  await expect(page.locator(`#overviewContinue [data-home-room="${room}"] .homelast`)).toHaveText(cut);
  // Short words are whole.
  await said("The *north* field is done");
  await expect(last).toHaveText(`${agent}: The north field is done`, { timeout: 20_000 });
});
