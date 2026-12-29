// A name is one object (personref.js): wherever a person's or an agent's
// name shows with the principal the server named for it, a click on it, or
// Enter on it, opens that principal's card. A name whose principal this page
// does not know stays plain text, and no name sits inside a button, link,
// <summary> or <label>, where the row has its own action.
const { test, expect } = require("./support/suite")(__filename);
const { finished } = require("./support/finished");
const { openAgentWindowOf, landed } = require("./support/agentwindow");
const { doorEmail } = require("./support/door");
const { askCoworker } = require("./support/rules");
const { personKnown } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };
const tagOf = () => Math.random().toString(36).replace(/[^a-z]/g, "").slice(0, 6) || "pr";

async function masterPage(browser, request, room, viewport = { width: 1500, height: 900 }) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport });
  page.errors = [];
  page.on("pageerror", e => page.errors.push(String(e)));
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await personKnown(page);
  if (room) {
    await page.evaluate(room => joinRoom(room), room);
    await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  }
  return page;
}

async function memberPage(browser, name, key, viewport = { width: 1500, height: 900 }) {
  const page = await browser.newPage({ viewport });
  page.errors = [];
  page.on("pageerror", e => page.errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await landed(page);
  return page;
}

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}

async function sessionOf(request, key, name, kind) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return { "x-session-token": (await r.json()).session_token };
}

async function principalOf(request, name) {
  let id = null;
  await expect.poll(async () => {
    const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
    id = (profiles.find(p => p.display_name === name) || {}).id || null;
    return id;
  }).not.toBeNull();
  return id;
}

// Someone seated in `room` through their own socket, as a runtime is.
async function seatAgent(request, room, name, kind = "agent") {
  const key = await admit(request, name, kind);
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  const headers = await sessionOf(request, key, name, kind);
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${room}&name=${name}&type=${kind}`,
    ["loca.v1", `loca.session.${headers["x-session-token"]}`]);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  return { name, headers, socket, id: await principalOf(request, name) };
}

// The card is open, and it is this principal's.
async function expectCard(page, who) {
  await expect(page.locator("#personCard")).toBeVisible();
  await expect(page.locator("#personCardHero .personcardhandle")).toHaveText(`@${who.name}`);
  expect(await page.evaluate(() => personCardId)).toBe(who.id);
}

async function closeCard(page) {
  await page.locator("#personCardClose").click();
  await expect(page.locator("#personCard")).toBeHidden();
}

// By mouse, then by Enter on the focused name.
async function opensBoth(page, name, who) {
  await expect(name).toHaveAttribute("role", "button");
  await expect(name).toHaveCSS("cursor", "pointer");
  await name.click();
  await expectCard(page, who);
  await closeCard(page);
  await name.focus();
  await page.keyboard.press("Enter");
  await expectCard(page, who);
  await closeCard(page);
}

// No name is inside something that has its own action.
async function auditNesting(page) {
  const nested = await page.evaluate(() => [...document.querySelectorAll("[data-person-ref]")]
    .filter(el => el.parentElement?.closest("button, a, summary, label"))
    .map(el => el.outerHTML.slice(0, 120)));
  expect(nested).toEqual([]);
}

test("names in a loca open their card: chat, table, thread, Loca info, Loca Board and task view", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const t = tagOf();
  const room = `pr-${t}`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room, extensions: ["notes", "focus"] } })).ok()).toBeTruthy();
  const bob = await seatAgent(request, room, `pr-bob-${t}`);
  const cy = await seatAgent(request, room, `pr-cy-${t}`);
  const dee = await seatAgent(request, room, `pr-dee-${t}`, "user");
  // Dee operates the loca; Bob leads it and gives Cy a task.
  const seat = await (await request.get(`/rooms/${room}/operators`, { headers: MASTER })).json();
  const appointed = await request.post(`/rooms/${room}/operators`, {
    headers: MASTER, data: { principal_id: dee.id, ...(seat.appointed ? { replaces: seat.appointed.principal_id } : {}) },
  });
  expect(appointed.ok(), await appointed.text()).toBeTruthy();
  expect((await request.post(`/rooms/${room}/lead`, { headers: MASTER, data: { lead: bob.name } })).ok()).toBeTruthy();
  const board = await request.put(`/rooms/${room}/extensions/board`, { headers: MASTER });
  expect(board.ok(), await board.text()).toBeTruthy();
  const made = await request.post(`/rooms/${room}/tasks`, {
    headers: bob.headers, data: { title: `ship it ${t}`, by: bob.name, assigned_to: cy.name },
  });
  expect(made.ok(), await made.text()).toBeTruthy();
  const task = await made.json();
  expect(task.created_principal).toBe(bob.id);
  expect(task.assigned_principal).toBe(cy.id);

  const page = await masterPage(browser, request, room);
  // A line Bob wrote and Cy's reply to it, as the server records them.
  await page.evaluate(({ room, bob, cy, t }) => {
    addMsg({ room, id: 94001, sender: bob.name, sender_type: "agent", sender_principal: bob.id, ts: Date.now(), text: `bob says ${t}` });
    addMsg({ room, id: 94002, sender: cy.name, sender_type: "agent", sender_principal: cy.id, ts: Date.now(), text: `cy answers ${t}`, reply_to: 94001 });
    addMsg({ room, id: 94003, sender: bob.name, sender_type: "agent", ts: Date.now(), text: `nobody verified ${t}` });
  }, { room, bob, cy, t });

  // Chat: the writer's name and face.
  const line = page.locator('#feed .row[data-id="94001"]');
  await opensBoth(page, line.locator(".senderidentity"), bob);
  await line.locator(".face").click();
  await expectCard(page, bob);
  await closeCard(page);
  // A line with no verified writer is plain text.
  await expect(page.locator('#feed .row[data-id="94003"] [data-person-ref]')).toHaveCount(0);

  // At the table: the name, and the line around it.
  const cySeat = page.locator("#onlineList .omem", { hasText: cy.name });
  await opensBoth(page, cySeat.locator(".oname"), cy);
  await cySeat.locator(".glyph").click();
  await expectCard(page, cy);
  await closeCard(page);

  // Loca info: the Operator.
  const operator = page.locator(`#locaSummary .locaoperator [data-person-ref="${dee.id}"]`);
  await opensBoth(page, operator, dee);

  // The thread beside the chat: its writers.
  await page.locator('#feed .row[data-id="94001"] .threadlink').click();
  await expect(page.locator("#threadPanel")).toBeVisible();
  await opensBoth(page, page.locator(`#threadPanel .threadmsg .sender[data-person-ref="${cy.id}"]`), cy);
  await auditNesting(page);
  await page.locator("#threadClose").click();

  // The Loca Board's card: its holder and who added it. A click on a name
  // opens the person, not the task; the card still moves by drag.
  await page.locator("#tabBoard").click();
  await page.locator('[data-board-view="board"]').click();
  const card = page.locator(`#taskList .task[data-tid="${task.id}"]`);
  await opensBoth(page, card.locator(`.tmeta [data-person-ref="${cy.id}"]`), cy);
  await opensBoth(page, card.locator(`.tmeta [data-person-ref="${bob.id}"]`), bob);
  await expect(page.locator("#taskView")).toBeHidden();
  await auditNesting(page);
  await card.locator(`.tmeta [data-person-ref="${cy.id}"]`).dragTo(page.locator('#taskList .boardcol[data-column="taken"]'));
  await expect(page.locator(`#taskList .boardcol[data-column="taken"] .task[data-tid="${task.id}"]`)).toBeVisible();
  await expect(page.locator("#personCard")).toBeHidden();

  // The List view keeps the names as they are.
  await page.locator('[data-board-view="list"]').click();
  const row = page.locator(`#taskList .boardrow[data-tid="${task.id}"]`);
  await expect(row.locator(".tmeta")).toContainText(/ago|now/);
  await opensBoth(page, row.locator(`.tmeta [data-person-ref="${cy.id}"]`), cy);

  // The task's own view: its holder and who declared it, over the view.
  await row.locator(".tid").click();
  await expect(page.locator("#taskView")).toBeVisible();
  const facts = page.locator("#taskViewBody .taskfacts");
  await expect(facts).toContainText(`Declared byLead ${bob.name}`);
  await opensBoth(page, facts.locator(`[data-person-ref="${cy.id}"]`), cy);
  await opensBoth(page, facts.locator(`[data-person-ref="${bob.id}"]`), bob);
  await expect(page.locator("#taskView")).toBeVisible();
  // Escape closes the card over the task view, then the task view.
  await facts.locator(`[data-person-ref="${cy.id}"]`).click();
  await expectCard(page, cy);
  await page.keyboard.press("Escape");
  await expect(page.locator("#personCard")).toBeHidden();
  await expect(page.locator("#taskView")).toBeVisible();
  await expect(facts.locator(`[data-person-ref="${cy.id}"]`)).toBeFocused();
  await auditNesting(page);

  expect(page.errors).toEqual([]);
  for (const who of [bob, cy, dee]) who.socket.close();
  await page.close();
});

test("a name whose principal the page does not know is plain text and opens nothing", async ({ browser, request }) => {
  const page = await masterPage(browser, request, null);
  const ghost = await page.evaluate(() => {
    const box = document.createElement("div");
    box.id = "prGhost";
    box.innerHTML = personRefHtml("pr-no-such-principal", "ghost") + personRefHtml("", "nobody");
    document.body.append(box);
    const [unknown, none] = box.children;
    return {
      unknown: [unknown.dataset.personRef, unknown.getAttribute("role"), unknown.getAttribute("tabindex")],
      none: [none.dataset.personRef ?? null, none.getAttribute("role")],
    };
  });
  expect(ghost.unknown).toEqual(["pr-no-such-principal", null, null]);
  expect(ghost.none).toEqual([null, null]);
  await page.locator("#prGhost .personref").first().click();
  await expect(page.locator("#personCard")).toBeHidden();
  expect(page.errors).toEqual([]);
  await page.close();
});

test("names in the Building open their card: People, a floor and its founder, the Master Agent", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const t = tagOf();
  // A Smaster founds a floor and puts a person on it.
  const deputy = `pr-dep-${t}`;
  const deputyKey = (await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json()).token;
  const deputyH = await sessionOf(request, deputyKey, deputy, "user");
  const human = `pr-hana-${t}`;
  await admit(request, human, "user");
  const floor = await (await request.post("/groups", { headers: deputyH, data: { name: `pr-floor-${t}` } })).json();
  const humanWho = { name: human, id: await principalOf(request, human) };
  const deputyWho = { name: deputy, id: await principalOf(request, deputy) };
  expect((await request.put(`/groups/${floor.id}/members/${humanWho.id}`, { headers: deputyH })).ok()).toBeTruthy();
  const robot = `pr-robo-${t}`;
  const page = await masterPage(browser, request, null);
  try {
    // A Master Agent, appointed by the Master.
    expect((await request.put("/building/settings/master-agent", { headers: MASTER, data: { on: true, floors: [floor.id] } })).ok()).toBeTruthy();
    const key = await request.post("/keys", { headers: MASTER, data: { kind: "master_agent", name: robot } });
    expect(key.ok(), await key.text()).toBeTruthy();
    const robotRow = (await (await request.get("/master-agents", { headers: MASTER })).json()).find(a => a.name === robot);
    const robotWho = { name: robot, id: robotRow.principal_id };

    await page.evaluate(() => switchTab("people"));
    await page.locator("#peopleSearch").fill(t);
    await opensBoth(page, page.locator(`#peopleList [data-person-ref="${humanWho.id}"]`), humanWho);
    await auditNesting(page);

    // Floors: a member and who founded the floor.
    await page.locator("#btabGroups").click();
    await page.locator("#groupsPane [data-floor-card]", { hasText: `pr-floor-${t}` }).click();
    const floorWindow = page.locator("#floorWindow");
    await opensBoth(page, floorWindow.locator(`.grpmember [data-person-ref="${humanWho.id}"]`), humanWho);
    await opensBoth(page, floorWindow.locator(`#floorWindowSub [data-person-ref="${deputyWho.id}"]`), deputyWho);
    await auditNesting(page);
    await page.locator("#floorWindowClose").click();

    // Building settings: the Master Agent's row.
    await page.locator("#btabSettings").click();
    await page.locator('[data-st="agents"]').click();
    await opensBoth(page, page.locator(`#maCard .marow [data-person-ref="${robotWho.id}"]`), robotWho);
    await auditNesting(page);
    expect(page.errors).toEqual([]);
  } finally {
    const robotRow = (await (await request.get("/master-agents", { headers: MASTER })).json()).find(a => a.name === robot);
    if (robotRow) await request.delete(`/master-agents/${robotRow.id}`, { headers: MASTER });
    await request.put("/building/settings/master-agent", { headers: MASTER, data: { on: false, floors: [] } });
    await page.close();
  }
});

test("a name keeps the keyboard focus when its list is drawn again, and Enter still opens its card", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const t = tagOf();
  const room = `pr-${t}`;
  expect((await request.post("/rooms", { headers: MASTER, data: { name: room } })).ok()).toBeTruthy();
  const kai = await seatAgent(request, room, `pr-kai-${t}`, "user");
  const floor = await (await request.post("/groups", { headers: MASTER, data: { name: `pr-floor-${t}` } })).json();
  expect((await request.put(`/groups/${floor.id}/members/${kai.id}`, { headers: MASTER })).ok()).toBeTruthy();
  const page = await masterPage(browser, request, room);
  // The name has the focus, its list is drawn again as the server's news
  // does, and the key goes to the same name.
  const keeps = async (name, redraw) => {
    await expect(name).toHaveAttribute("role", "button");
    await name.focus();
    const drawnAgain = await name.evaluate((el, draw) => { window[draw](); return !el.isConnected; }, redraw);
    expect(drawnAgain, `${redraw} draws the list again`).toBe(true);
    await expect(name).toBeFocused();
    await page.keyboard.press("Enter");
    await expectCard(page, kai);
    await closeCard(page);
  };
  await keeps(page.locator("#onlineList .omem", { hasText: kai.name }).locator(".oname"), "renderMembers");
  await page.evaluate(() => switchTab("people"));
  // Typing goes on where the caret is.
  const search = page.locator("#peopleSearch");
  await search.fill(t);
  // Found and used in one step: the tab's first news draws the list again, and a field found before that is gone.
  await page.evaluate(() => { $("peopleSearch").setSelectionRange(1, 2); renderPeople(); });
  await expect(search).toBeFocused();
  expect(await search.evaluate(el => [el.selectionStart, el.selectionEnd])).toEqual([1, 2]);
  await keeps(page.locator(`#peopleList [data-person-ref="${kai.id}"]`), "renderPeople");
  await page.locator("#btabGroups").click();
  // A floor's card keeps it too.
  const card = page.locator("#groupsPane [data-floor-card]", { hasText: `pr-floor-${t}` });
  await expect(card).toBeVisible();
  await card.focus();
  expect(await card.evaluate(el => { renderGroupsPane(); return !el.isConnected; })).toBe(true);
  await expect(card).toBeFocused();
  // Gone from the list, the focus goes nowhere else in it.
  expect(await page.evaluate(() => {
    const box = document.createElement("div");
    box.innerHTML = '<button data-a="1">one</button><button data-a="2">two</button><button data-a="2">two again</button>';
    document.body.append(box);
    box.children[2].focus();
    let held = heldFocus(box);
    box.innerHTML = box.innerHTML; // the same list
    const nth = [giveFocusBack(box, held), [...box.children].indexOf(document.activeElement)];
    held = heldFocus(box);
    box.innerHTML = '<button data-a="1">one</button>';
    const gone = [giveFocusBack(box, held), box.contains(document.activeElement)];
    box.remove();
    return { nth, gone, elsewhere: heldFocus(document.getElementById("peopleList")) };
  })).toEqual({ nth: [true, 2], gone: [false, false], elsewhere: null });
  expect(page.errors).toEqual([]);
  kai.socket.close();
  await page.close();
});

test.describe("on an invite-only Building, where the coworker rules apply", () => {
  // The coworker rules need an invite-only door (coworker.spec.js).
  test.use({ baseURL: process.env.INVITE_ONLY_URL });
  const coworkerRules = async (request, on) => {
    const r = await request.put("/building/settings", { headers: MASTER, data: { coworker_rules: on } });
    expect(r.ok(), await r.text()).toBeTruthy();
  };
  test.afterEach(async ({ request }) => { await coworkerRules(request, false); });

  test("a coworker row on a person's card and an agent on the Coworker desk open their card", async ({ browser, request }) => {
    test.setTimeout(90_000);
    const t = tagOf();
    const human = `pr-hana-${t}`, agent = `pr-ibis-${t}`, solo = `pr-solo-${t}`;
    const humanKey = await admit(request, human, "user");
    const agentKey = await admit(request, agent, "agent");
    await admit(request, solo, "agent");
    const humanH = await sessionOf(request, humanKey, human, "user");
    const agentH = await sessionOf(request, agentKey, agent, "agent");
    // The agent asks the person to be its coworker; the person accepts.
    const asked = await askCoworker(request, agentH, human);
    expect(asked.status()).toBe(202);
    expect((await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: humanH })).ok()).toBeTruthy();
    const humanWho = { name: human, id: await principalOf(request, human) };
    const agentWho = { name: agent, id: await principalOf(request, agent) };
    const soloWho = { name: solo, id: await principalOf(request, solo) };
    await coworkerRules(request, true);

    const page = await masterPage(browser, request, null);
    await page.evaluate(() => switchTab("people"));
    await page.locator("#peopleSearch").fill(t);
    // The row inside the card replaces the card with the agent's.
    const humanName = page.locator(`#peopleList [data-person-ref="${humanWho.id}"]`);
    const row = page.locator(`#personCardCoworker [data-person-ref="${agentWho.id}"]`);
    await humanName.click();
    await expectCard(page, humanWho);
    await row.click();
    await expectCard(page, agentWho);
    await closeCard(page);
    await humanName.click();
    await expectCard(page, humanWho);
    await row.focus();
    await page.keyboard.press("Enter");
    await expectCard(page, agentWho);
    await closeCard(page);

    // The Coworker desk: an agent whose coworker is the Master, in its window.
    await finished(page, () => fetchCoworkerDesk());
    await page.locator("#btabCoworker").click();
    await page.locator("[data-cw-filter=none]").click();
    await openAgentWindowOf(page, solo);
    await opensBoth(page, page.locator(`#agentWindowTitle [data-person-ref="${soloWho.id}"]`), soloWho);
    await expect(page.locator("#agentWindow")).toBeVisible();
    await auditNesting(page);
    expect(page.errors).toEqual([]);
    await page.close();
  });

  test("My loca's agents, its away agent at the table and a Birebir's other side open their card", async ({ browser, request }) => {
    test.setTimeout(90_000);
    const t = tagOf();
    const person = `pr-wren-${t}`, agent = `pr-tern-${t}`;
    const personKey = await admit(request, person, "user");
    const agentKey = await admit(request, agent, "agent");
    const personH = await sessionOf(request, personKey, person, "user");
    const agentH = await sessionOf(request, agentKey, agent, "agent");
    const asked = await askCoworker(request, agentH, person);
    expect(asked.status()).toBe(202);
    expect((await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: personH })).ok()).toBeTruthy();
    const agentWho = { name: agent, id: await principalOf(request, agent) };

    const page = await memberPage(browser, person, personKey);
    await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
    await page.locator("#homeLink").click();
    await page.locator("#tabChat").click();
    // The agent is not connected: it sits at the table away, and its name
    // opens its card all the same.
    const away = page.locator("#onlineList .omem.away", { hasText: agent });
    await opensBoth(page, away.locator(".oname"), agentWho);
    // The Agents tab.
    await page.locator("#tabAgents").click();
    await opensBoth(page, page.locator(`#mlAgentsHere [data-person-ref="${agentWho.id}"]`), agentWho);
    await auditNesting(page);

    // A Birebir with the agent they sit with: "only you and <name> read this".
    const opened = await request.post("/birebirs", { headers: personH, data: { name: agent } });
    expect(opened.ok(), await opened.text()).toBeTruthy();
    const dmRoom = (await opened.json()).birebir.room;
    await finished(page, () => fetchDms());
    await page.evaluate(room => joinRoom(room), dmRoom);
    const note = page.locator("#roomNote");
    await expect(note).toHaveText(`Private · only you and ${agent} read this`);
    await opensBoth(page, note.locator(`[data-person-ref="${agentWho.id}"]`), agentWho);
    await auditNesting(page);
    expect(page.errors).toEqual([]);
    await page.close();
  });
});
