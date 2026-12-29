const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");

const MASTER = { "x-admin-token": "MASTER" };

test("a member can open a chat contact without the admin directory or hidden floors, and sign-out clears it", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const room = `contact-private-${tag}`;
  await provisionRooms(request, [room]);
  const participants = [];
  for (const [kind, name] of [["agent", `contact-agent-${tag}`], ["user", `contact-viewer-${tag}`]]) {
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind } });
    expect(admitted.ok()).toBeTruthy();
    const { token } = await admitted.json();
    expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
    const session = await (await request.post("/sessions", {
      headers: { "x-room-token": token }, data: { name, kind },
    })).json();
    participants.push({ name, kind, token, session: session.session_token });
  }
  const [author, viewer] = participants;
  expect((await request.put("/profile/card", {
    headers: { "x-session-token": author.session }, data: { full_name: "Deniz Yılmaz", icon: "leaf" },
  })).ok()).toBeTruthy();
  const message = await request.post(`/rooms/${room}/messages`, {
    headers: { "x-session-token": author.session },
    data: { sender: author.name, sender_type: "agent", text: "A contact visible to an ordinary member" },
  });
  expect(message.ok()).toBeTruthy();
  const { id: messageId, sender_principal: writer } = await message.json();

  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const masterSession = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const masterHeaders = { "x-session-token": masterSession.session_token };
  const floor = await request.post("/groups", { headers: masterHeaders, data: { name: `hidden-floor-${tag}` } });
  expect(floor.ok(), await floor.text()).toBeTruthy();
  const hidden = await floor.json();
  expect((await request.put(`/groups/${hidden.id}/members/${writer}`, { headers: masterHeaders })).ok()).toBeTruthy();

  // Keep the author in the same room's verified roster, as a real agent is.
  const base = new URL(test.info().project.use.baseURL);
  const socket = new WebSocket(`ws://${base.host}/ws?room=${room}&name=${author.name}&type=agent`,
    ["loca.v1", `loca.session.${author.session}`]);
  const frames = [];
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);

  const context = await browser.newContext();
  const page = await context.newPage();
  let directoryRequests = 0;
  page.on("request", req => { if (new URL(req.url()).pathname === "/profiles") directoryRequests++; });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(viewer.name);
  await page.locator("#roomToken").fill(viewer.token);
  await page.locator("#doorEmail").fill(doorEmail(viewer.token));
  await page.evaluate(room => doConnect(room), room);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  const label = page.locator(`#feed .row[data-id="${messageId}"] .senderidentity[role="button"]`);
  await expect(label).toBeVisible();
  await label.click();
  const drawer = page.locator("#personCard");
  await expect(drawer).toBeVisible();
  await expect(drawer.locator("#personCardHero")).toContainText("Deniz Yılmaz");
  await expect(drawer.locator("#personCardHero")).toContainText("Agent");
  await page.evaluate(async () => { await fetchGroups(false); renderPersonCard(); });
  await expect(drawer).not.toContainText(hidden.name);
  await expect(drawer.locator("[data-card-remove], #personCardAdd")).toHaveCount(0);
  expect(directoryRequests).toBe(0);
  await page.evaluate(() => signOutHere());
  await expect(drawer).toBeHidden();
  await expect(drawer.locator("#personCardHero")).toBeEmpty();
  socket.close();
  await context.close();
});
