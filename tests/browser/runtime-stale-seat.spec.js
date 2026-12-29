const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { agentInvite } = require("./support/lobby");
const { askCoworker } = require("./support/rules");
const { personKnown } = require("./support/ready");

// An agent whose socket is still open but whose runtime stopped reporting
// (`runtime_stale` on its `Member`, docs/protocol.md "Runtime stale") sits
// with the away seats: dimmed, the same "away" word, a title that says why;
// the header's count and the person card agree, and it comes back to the
// table when the mark goes, all without a reload.
//
// The server sets the mark after a minute without a report, on its 15 s
// sweep (crates/server/src/hub/tests/roster_runtime.rs proves that on a test
// clock). The browser suite's server has no test clock, so the page's own
// socket is routed: every real `members` frame passes through, and the test
// stands in for the server's sweep by re-sending the last roster with the
// mark set or cleared, the frame the server sends on each change.

const MASTER = { "x-admin-token": "MASTER" };
const tag = Math.random().toString(36).slice(2, 7);
const ROOM = `stale-seat-${tag}`;
const AGENT = `ss-agent-${tag}`;
const PERSON = `ss-person-${tag}`;

// The agent's runtime the way the kit connects: its own session, a loca socket.
async function seatAgent(request, base) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name: AGENT, kind: "agent" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  expect((await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name: AGENT } })).ok()).toBeTruthy();
  const invite = await agentInvite(base.href, (await admitted.json()).token, ROOM);
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": invite }, data: { name: AGENT, kind: "agent", loca: ROOM },
  })).json();
  const socket = new WebSocket(`ws://${base.host}/ws?room=${ROOM}&name=${AGENT}&type=agent`,
    ["loca.v1", `loca.session.${session.session_token}`]);
  const frames = [];
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  return socket;
}

// A person at the door, whose loca socket passes through `roster`.
async function personPage(browser, request, roster) {
  const { token } = await (await request.post("/members", { headers: MASTER, data: { name: PERSON, kind: "user" } })).json();
  const invited = await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name: PERSON } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const { context, page } = await routedPage(browser, roster);
  await signIn(page, PERSON, token);
  await page.evaluate(room => joinRoom(room), ROOM);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return { context, page };
}

// A page whose loca sockets pass through `roster` (the last roster of
// `roster.room`, by default this spec's loca).
async function routedPage(browser, roster) {
  const context = await browser.newContext({ viewport: { width: 1600, height: 900 } });
  await context.routeWebSocket(/\/ws\?/, page => {
    const server = page.connectToServer();
    server.onMessage(data => {
      const frame = JSON.parse(data);
      if (frame.t === "members" && new URL(page.url()).searchParams.get("room") === (roster.room || ROOM)) {
        roster.last = frame;
        roster.page = page;
      }
      page.send(data);
    });
    page.onMessage(data => server.send(data));
  });
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  return { context, page };
}

async function signIn(page, name, key) {
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await personKnown(page);
}

// What the server's sweep sends when the agent's runtime goes quiet or
// reports again: the same roster, the agent's seat marked or not.
function resend(roster, stale, agent = AGENT) {
  const members = roster.last.members.map(m => {
    if (m.name !== agent) return m;
    const { runtime_stale: _, ...rest } = m;
    return stale ? { ...rest, runtime_stale: true } : rest;
  });
  roster.page.send(JSON.stringify({ t: "members", members }));
}

test("an agent connected with nothing running to answer is drawn away, and back at the table when it reports", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const base = new URL(test.info().project.use.baseURL);
  const agent = await seatAgent(request, base);
  const roster = {};
  const { context, page } = await personPage(browser, request, roster);
  try {
    const seat = page.locator("#onlineList .omem", { hasText: AGENT });
    const status = page.locator("#subStatus");
    await expect(seat).toHaveCount(1);
    await expect(seat).not.toHaveClass(/away/);
    await expect(status).toContainText("2 at the table");
    await expect.poll(() => roster.last?.members?.some(m => m.name === AGENT)).toBe(true);

    // The runtime went quiet: the seat is away, the count leaves it out.
    resend(roster, true);
    await expect(seat).toHaveClass(/away/);
    await expect(seat.locator(".seatstate")).toHaveText("away");
    await expect(seat.locator(".seatstate")).toHaveAttribute("title", "connected, but nothing is running to answer");
    await expect(status).toContainText("1 at the table");
    await expect(status).not.toContainText("agent");
    // Still seated: one row, after the person at the table.
    await expect(page.locator("#onlineList .omem").last()).toContainText(AGENT);
    await expect(page.locator("#onlineCount")).toHaveText("2");
    // The person card says the same as the table.
    await seat.locator(".oname").click();
    const hero = page.locator("#personCardHero");
    await expect(hero).toContainText(`@${AGENT}`);
    await expect(hero.locator(".personcardpresence")).toHaveText("Away from this loca");

    // It reported again: back at the table, card and count too.
    resend(roster, false);
    await expect(seat).not.toHaveClass(/away/);
    await expect(seat.locator(".seatstate")).toHaveCount(0);
    await expect(status).toContainText("2 at the table");
    await expect(hero.locator(".personcardpresence")).toHaveText("At the table in this loca");
  } finally {
    agent.close();
    await context.close();
  }
});

test.describe("on an invite-only Building", () => {
  // An agent asks a person only where the coworker rules can be on.
  test.use({ baseURL: process.env.INVITE_ONLY_URL });

  test("My loca's Agents tab says away for its agent when the table beside it does", async ({ browser, request }) => {
    const person = `ss-wren-${tag}`, coworker = `ss-tern-${tag}`;
    const admit = async (name, kind) => {
      const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
      expect(r.ok(), await r.text()).toBeTruthy();
      return (await r.json()).token;
    };
    const personKey = await admit(person, "user");
    const coworkerKey = await admit(coworker, "agent");
    const session = async (key, name, kind) => {
      const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind } });
      expect(r.ok(), await r.text()).toBeTruthy();
      return (await r.json()).session_token;
    };
    const personSession = await session(personKey, person, "user");
    const coworkerSession = await session(coworkerKey, coworker, "agent");
    const asked = await askCoworker(request, { "x-session-token": coworkerSession }, person);
    expect(asked.status()).toBe(202);
    const accepted = await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: { "x-session-token": personSession } });
    expect(accepted.ok(), await accepted.text()).toBeTruthy();

    const roster = { room: "-" };
    const { context, page } = await routedPage(browser, roster);
    let socket = null;
    try {
      await signIn(page, person, personKey);
      await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
      roster.room = await page.evaluate(() => myLocaRoom());
      // The coworker's runtime sits at the table of the person's own loca.
      const base = new URL(process.env.INVITE_ONLY_URL);
      socket = new WebSocket(`ws://${base.host}/ws?room=${encodeURIComponent(roster.room)}&name=${coworker}&type=agent`,
        ["loca.v1", `loca.session.${coworkerSession}`]);
      await page.locator("#homeLink").click();
      await expect.poll(() => page.evaluate(name => state.members.some(m => m.name === name), coworker)).toBe(true);
      await page.locator("#tabAgents").click();
      const row = page.locator(`#mlAgentsHere [data-ml-row="${coworker}"]`);
      await expect(row).toContainText("works with you · online");
      await expect.poll(() => roster.last?.members?.some(m => m.name === coworker)).toBe(true);

      resend(roster, true, coworker);
      await expect(row).toContainText("works with you · away");
      resend(roster, false, coworker);
      await expect(row).toContainText("works with you · online");
    } finally {
      socket?.close();
      await context.close();
    }
  });
});

// People's row and its header say what the table says: the server marks the
// agent's `/residents` row (`runtime_stale`, crates/server/src/hub/tests/
// agent_presence.rs proves it on a test clock); here the row is routed so.
test("People says away in a loca for an agent its table draws away, and its socket still connected", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const quiet = `ss-quiet-${tag}`, live = `ss-live-${tag}`, waiting = `ss-waiting-${tag}`;
  for (const name of [quiet, live, waiting]) {
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
    expect(admitted.ok(), await admitted.text()).toBeTruthy();
  }
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.route(/\/residents(\?|$)/, async route => {
    const rows = await (await route.fetch()).json();
    const seated = { online: true, locas: [ROOM], runtime: { ready: false } };
    route.fulfill({
      json: rows.map(row => row.name === quiet ? { ...row, ...seated, runtime_stale: true }
        : row.name === live ? { ...row, ...seated }
        // Quiet with its socket open in the Lobby: neither online nor in the Lobby.
        : row.name === waiting ? { ...row, online: true, locas: [], runtime: { ready: false }, runtime_stale: true } : row),
    });
  });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  const row = name => page.locator("#peopleList .prow", { hasText: name });
  await expect(row(live).locator(".pwhereword")).toHaveText("Online in");
  await expect(row(quiet).locator(".pwhereword")).toHaveText("Away in");
  await expect(row(quiet).locator(".pstatus.connection")).toHaveText("connected");
  // The header counts as online only those the table would draw there.
  await expect.poll(() => page.evaluate(() => $("subStatus").textContent))
    .toContain(`${await page.evaluate(() => state.people.filter(p => p.online && !p.runtime_stale).length)} online`);
  const inLobby = await page.evaluate(() => state.people.filter(p => p.online && !p.runtime_stale && !(p.locas || []).length).length);
  expect(await page.evaluate(() => $("subStatus").textContent)).toContain(`· ${inLobby} in lobby`);
  await page.close();
});
