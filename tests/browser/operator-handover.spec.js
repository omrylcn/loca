const { test, expect } = require("@playwright/test");

// This Loca's Operator row says who holds the seat and how they came to it:
// "opened this loca" for the person who opened it, otherwise "appointed by"
// someone, with the opener on a line of its own. Whoever the server lets
// hand the seat over sees "Hand over…": they choose a person seated at the
// table (never an agent), confirm, and the seat moves in one request.

const MASTER = { "x-admin-token": "MASTER" };
// Letters only, and apart for each test on the one server the suite shares.
const tagOf = () => (Date.now().toString(36) + Math.random().toString(36).slice(2, 7))
  .replace(/\d/g, d => "abcdefghij"[d]);

async function seated(request, room, name, kind) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": token }, data: { name, kind },
  })).json();
  const host = new URL(test.info().project.use.baseURL).host;
  const socket = new WebSocket(`ws://${host}/ws?room=${room}&name=${name}&type=${kind}`,
    ["loca.v1", `loca.session.${session.session_token}`]);
  const frames = [];
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  return { name, socket, session: session.session_token };
}

async function deputyWithLoca(request, tag) {
  const deputy = `${tag}-deputy`;
  const room = `${tag}-loca`;
  const minted = await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json();
  const signedIn = await (await request.post("/sessions", {
    headers: { "x-admin-token": minted.token }, data: { name: deputy, kind: "user" },
  })).json();
  const opened = await request.post("/rooms", {
    headers: { "x-session-token": signedIn.session_token }, data: { name: room },
  });
  expect(opened.status(), await opened.text()).toBe(201);
  return { deputy, room, signedIn };
}

async function openLocaPanel(page, { deputy, room, signedIn }) {
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: signedIn.session_token, expiresAt: signedIn.expires_at, name: deputy });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await page.evaluate(() => setSidebarView("loca"));
}

test("a Smaster who opened a loca hands its Operator seat to a person at the table", async ({ page, request }) => {
  const tag = tagOf();
  const loca = await deputyWithLoca(request, tag);
  const { deputy, room } = loca;
  const person = await seated(request, room, `${tag}-person`, "user");
  const agent = await seated(request, room, `${tag}-agent`, "agent");
  await openLocaPanel(page, loca);

  const operatorRow = page.locator("#locaSummary .locaoperator");
  await expect(operatorRow).toContainText(deputy);
  await expect(operatorRow).toContainText("opened this loca");
  await expect(page.locator("#locaSummary .locaopened")).toHaveCount(0);

  await operatorRow.getByRole("button", { name: "Hand over…" }).click();
  const panel = page.getByRole("group", { name: "Hand the Operator seat over" });
  const choice = panel.locator("select");
  await expect(choice).toBeFocused();
  await expect(choice.locator("option", { hasText: person.name })).toHaveCount(1);
  await expect(choice.locator("option", { hasText: agent.name })).toHaveCount(0);
  await expect(choice.locator("option", { hasText: deputy })).toHaveCount(0);
  const confirm = panel.getByRole("button", { name: "Hand over" });
  await expect(confirm).toBeDisabled();
  await choice.selectOption({ label: person.name });
  await expect(panel).toContainText(`${person.name} becomes this loca's Operator; ${deputy} no longer is.`);
  await confirm.click();

  await expect(panel).toHaveCount(0);
  await expect(operatorRow).toContainText(person.name);
  await expect(operatorRow).toContainText(`appointed by ${deputy}`);
  await expect(page.locator("#locaSummary .locaopened")).toContainText(`${deputy}, Today`);
  // One run of text, as it reads: the name and its day are not laid apart ("Master , Today").
  expect(await page.locator("#locaSummary .locaopened dd").evaluate(dd => {
    const ref = dd.querySelector(".personref");
    const text = [dd, ...dd.querySelectorAll("*")].flatMap(el => [...el.childNodes]).find(n => n.nodeType === 3 && n.textContent.includes("Today"));
    const range = document.createRange();
    range.selectNodeContents(text);
    return Math.round(range.getBoundingClientRect().left - ref.getBoundingClientRect().right);
  })).toBeLessThan(6);
  // The Smaster appointed it, so it is still theirs to hand over.
  await expect(operatorRow.getByRole("button", { name: "Hand over…" })).toBeVisible();

  const seat = await (await request.get(`/rooms/${room}/operators`, { headers: MASTER })).json();
  expect(seat.appointed.display_name).toBe(person.name);
  expect(seat.history.filter(row => row.revoked_at === null)).toHaveLength(1);
  // The person it went to holds no rank: the server offers them no hand-over.
  const theirs = await (await request.get(`/rooms/${room}/operators`, {
    headers: { "x-session-token": person.session },
  })).json();
  expect(theirs.can_hand_over).toBe(false);
  person.socket.close();
  agent.socket.close();
});

test("a refused hand-over says why and leaves the seat where it was", async ({ page, request }) => {
  const tag = tagOf();
  const loca = await deputyWithLoca(request, tag);
  const { room } = loca;
  const first = await seated(request, room, `${tag}-first`, "user");
  const second = await seated(request, room, `${tag}-second`, "user");
  await openLocaPanel(page, loca);
  const operatorRow = page.locator("#locaSummary .locaoperator");
  await expect(operatorRow).toContainText("opened this loca");

  await operatorRow.getByRole("button", { name: "Hand over…" }).click();
  const panel = page.getByRole("group", { name: "Hand the Operator seat over" });
  await panel.locator("select").selectOption({ label: first.name });
  // Meanwhile the Master moves the seat: the Smaster's request names a
  // holder who no longer holds it, and the server refuses it.
  const holder = (await (await request.get(`/rooms/${room}/operators`, { headers: MASTER })).json()).appointed;
  const members = await (await request.get(`/rooms/${room}/members`, { headers: MASTER })).json();
  const secondId = members.find(member => member.name === second.name).principal_id;
  const moved = await request.post(`/rooms/${room}/operators`, {
    headers: MASTER, data: { principal_id: secondId, replaces: holder.principal_id },
  });
  expect(moved.status(), await moved.text()).toBe(201);
  await panel.getByRole("button", { name: "Hand over" }).click();
  await expect(panel).toContainText("the Operator seat changed hands; look again");
  const seat = await (await request.get(`/rooms/${room}/operators`, { headers: MASTER })).json();
  expect(seat.appointed.display_name).toBe(second.name);
  first.socket.close();
  second.socket.close();
});
