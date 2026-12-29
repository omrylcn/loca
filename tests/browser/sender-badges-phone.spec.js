const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { agentInvite } = require("./support/lobby");

// On a phone a sender's name and the badges after it (Master, caretaker,
// lead, operator) share one narrow row. The name must never be drawn under
// the badges, and nothing may run past the message's right edge.

const MASTER = { "x-admin-token": "MASTER" };

test("on a phone a long sender name and its badges do not overlap or overflow", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const room = `bp-room-${tag}`, keeper = `bp-caretaker-with-a-long-name-${tag}`;
  await provisionRooms(request, [room]);
  const admitted = await request.post("/members", { headers: MASTER, data: { name: keeper, kind: "agent" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: keeper } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const invite = await agentInvite(test.info().project.use.baseURL, (await admitted.json()).token, room);
  const keeperSession = await (await request.post("/sessions", {
    headers: { "x-room-token": invite }, data: { name: keeper, kind: "agent" },
  })).json();

  // The Master, who signs in below, has a long full name.
  expect((await request.put("/profile/card", { headers: MASTER, data: { full_name: "Bartholomew Alexandria Montgomery-Fairweather" } })).ok()).toBeTruthy();
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const page = await context.newPage();
  await page.route("**/health", async route => {
    const response = await route.fetch();
    const body = await response.json();
    await route.fulfill({ response, json: { ...body, loca_agents: [keeper] } });
  });
  await page.addInitScript(room => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-seated-rooms", JSON.stringify([room]));
  }, room);
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  await page.locator("#pairingCode").fill(pairing_code);
  await page.locator("#connectBtn").click();
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.locaAgents)).toEqual([keeper]);

  const said = await request.post(`/rooms/${room}/messages`, {
    headers: { "x-session-token": keeperSession.session_token },
    data: { sender: keeper, sender_type: "agent", text: "bp a line from the caretaker" },
  });
  expect(said.ok(), await said.text()).toBeTruthy();
  const line = page.locator("#feed .row", { hasText: "bp a line from the caretaker" }).locator(".line");
  await expect(line.locator(".roletags .caretakertag")).toBeVisible();

  const boxes = await line.evaluate(el => {
    const box = node => { const r = node.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
    const name = el.querySelector(".senderidentity");
    // The text as drawn: a name that does not fit spills past its box,
    // unless the box clips it (it then ends in an ellipsis).
    const range = document.createRange(); range.selectNodeContents(name);
    const drawn = box(range), own = box(name);
    if (getComputedStyle(name).overflowX !== "visible") { drawn.left = Math.max(drawn.left, own.left); drawn.right = Math.min(drawn.right, own.right); }
    return { line: box(el), name: drawn, tags: box(el.querySelector(".roletags")), time: box(el.querySelector(".time")) };
  });
  const overlap = (a, b) => a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5;
  expect(overlap(boxes.name, boxes.tags), JSON.stringify(boxes)).toBe(false);
  expect(overlap(boxes.name, boxes.time), JSON.stringify(boxes)).toBe(false);
  for (const part of ["name", "tags", "time"]) expect(boxes[part].right, part).toBeLessThanOrEqual(boxes.line.right + 0.5);

  // The Master's own line: the long full name gives way, the @handle (who
  // wrote it) stays whole, and still nothing overlaps its Master badge.
  await page.fill("#msg", "bp a line from a person");
  await page.keyboard.press("Enter");
  const personLine = page.locator("#feed .row", { hasText: "bp a line from a person" }).locator(".line");
  await expect(personLine.locator(".sendercard bdi.fullname")).toBeAttached();
  await expect(personLine.locator(".roletags")).not.toBeEmpty();
  const person = await personLine.evaluate(el => {
    const box = node => { const r = node.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
    const handle = el.querySelector(".senderidentity > .sender");
    return { handleWhole: handle.scrollWidth <= handle.clientWidth + 1, line: box(el),
      name: box(el.querySelector(".senderidentity")), tags: box(el.querySelector(".roletags")), time: box(el.querySelector(".time")) };
  });
  expect(person.handleWhole, JSON.stringify(person)).toBe(true);
  expect(overlap(person.name, person.tags), JSON.stringify(person)).toBe(false);
  expect(overlap(person.name, person.time), JSON.stringify(person)).toBe(false);
  for (const part of ["name", "tags", "time"]) expect(person[part].right, part).toBeLessThanOrEqual(person.line.right + 0.5);
  await context.close();
});
