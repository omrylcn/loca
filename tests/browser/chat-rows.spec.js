const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { personKnown } = require("./support/ready");

// Every theme draws each message with its writer's face on the left
// (an agent's * on a square, a person's initials on a circle) and its address
// as "→ @name" in front of the words.

const MASTER = { "x-admin-token": "MASTER" };
const ROOM = "chat-rows";

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.addInitScript(({ token, expiresAt, room }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "" }));
    localStorage.setItem("loca-seated-rooms", JSON.stringify([room]));
  }, { token: info.session_token, expiresAt: info.expires_at, room: ROOM });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate(room => joinRoom(room), ROOM);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return page;
}

test("each message wears its writer's face and its address, in every theme", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const page = await masterPage(browser, request);
  await page.evaluate(() => applyAppearance({ theme: "loca" }));
  await page.evaluate(room => {
    addMsg({ id: 91001, room, sender: "rows-agent", sender_type: "agent", text: "the agent speaks", ts: Date.now() });
    addMsg({ id: 91002, room, sender: "deniz", sender_type: "user", target: "rows-agent", text: "please check", ts: Date.now() });
  }, ROOM);
  const agentRow = page.locator("#feed .row", { hasText: "the agent speaks" });
  const personRow = page.locator("#feed .row", { hasText: "please check" });

  await expect(agentRow.locator(".face .face-agent")).toHaveText("*");
  await expect(agentRow.locator(".face")).toBeVisible();
  await expect(personRow.locator(".face .face-person .avinitials")).toHaveText("DE");

  // The address is "→ @rows-agent", in front of the words.
  const addr = personRow.locator(".body .mention.addr");
  await expect(addr).toHaveText("@rows-agent");
  expect(await addr.evaluate(el => getComputedStyle(el, "::before").content)).toBe('"→ "');

  // Faces sit in one column at the left edge of the feed.
  const [a, p] = [await agentRow.locator(".face").boundingBox(), await personRow.locator(".face").boundingBox()];
  expect(Math.abs(a.x - p.x)).toBeLessThan(1);
  expect(a.width).toBeCloseTo(36, 0);

  // Every theme reads this way: the older Dark too, which many saved
  // looks still name.
  await page.evaluate(() => applyAppearance({ theme: "dark" }));
  await expect(agentRow.locator(".face")).toBeVisible();
  expect(await addr.evaluate(el => getComputedStyle(el, "::before").content)).toBe('"→ "');
  await page.close();
});

// On a wide screen in the redesign themes, This Loca stands on the right of
// the chat and the sidebar keeps Your Locas; narrower, or in another theme,
// it goes back to the sidebar, where the header's Info opens it.
test("This Loca stands beside the chat on a wide screen, in every theme", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const page = await masterPage(browser, request);
  await page.evaluate(() => applyAppearance({ theme: "loca" }));
  await page.setViewportSize({ width: 1500, height: 900 });

  const panel = page.locator("#locaInfo");
  await expect(panel).toBeVisible();
  await expect(panel.locator("#sideLocaView #onlineList")).toHaveCount(1);
  await expect(page.locator("#sideBuildingView")).toBeVisible();
  await expect(page.locator("#locaInfoBtn")).toBeHidden();
  const [main, right] = [await page.locator("main.main").boundingBox(), await panel.boundingBox()];
  expect(right.x).toBeGreaterThanOrEqual(main.x + main.width - 1);
  expect(right.x + right.width).toBeLessThanOrEqual(1501);

  // Narrower: back in the sidebar, where the header's Info opens it.
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(panel).toBeHidden();
  await expect(page.locator("#sidebar #sideLocaView")).toHaveCount(1);
  await page.locator("#locaInfoBtn").click();
  await expect(page.locator("#sideLocaView")).toBeVisible();

  // Wide again, in the older Dark theme: beside the chat as well.
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.evaluate(() => applyAppearance({ theme: "dark" }));
  await expect(panel).toBeVisible();
  await expect(panel.locator("#sideLocaView")).toHaveCount(1);
  await page.close();
});

// Where one message ends and the next begins: an edge in the writer's
// colour (agent blue, person green), a hairline between messages.
test("each message has an edge in its writer's colour and a line between messages", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const page = await masterPage(browser, request);
  await page.evaluate(() => applyAppearance({ theme: "loca" }));
  await page.evaluate(room => {
    addMsg({ id: 92001, room, sender: "edge-agent", sender_type: "agent", text: "from an agent", ts: Date.now() });
    addMsg({ id: 92002, room, sender: "edge-person", sender_type: "user", text: "from a person", ts: Date.now() });
  }, ROOM);
  const edge = text => page.locator("#feed .row", { hasText: text }).evaluate(el => getComputedStyle(el).boxShadow);
  const tokens = await page.evaluate(() => {
    const css = getComputedStyle(document.documentElement);
    return { agent: css.getPropertyValue("--agent").trim(), human: css.getPropertyValue("--human").trim() };
  });
  expect(await edge("from an agent")).toContain("inset");
  expect(await edge("from a person")).toContain("inset");
  expect(await edge("from an agent")).not.toBe(await edge("from a person"));
  const line = await page.locator("#feed .row", { hasText: "from a person" })
    .evaluate(el => getComputedStyle(el, "::before").height);
  expect(line).toBe("1px");
  expect(tokens.agent).not.toBe(tokens.human);
  await page.close();
});

// On a phone a file card broke its name letter by letter
// ("releas / e-checkli / st.md"). The name breaks between words, as the
// desktop card shows it, and the card says the whole name to a reader.
test("a file card on a phone breaks its name between words, never inside one", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const page = await masterPage(browser, request);
  await page.evaluate(() => applyAppearance({ theme: "loca" }));
  await page.setViewportSize({ width: 390, height: 844 });
  await page.evaluate(room => addMsg({
    id: 93001, room, sender: "deniz", sender_type: "user", text: "the list for Friday", ts: Date.now(),
    attachments: [{ id: "f".repeat(64), name: "release-checklist.md", mime: "text/plain", size: 2048 }],
  }), ROOM);
  const card = page.locator("#feed .attachchip");
  await expect(card).toBeVisible();
  await expect(card.getByRole("button", { name: "Download release-checklist.md", exact: true })).toBeVisible();
  // The name as it is drawn, line by line.
  const lines = await card.locator(".aname").evaluate(el => {
    const text = el.firstChild, range = document.createRange(), out = [];
    let top = null;
    for (let i = 0; i < text.length; i++) {
      range.setStart(text, i);
      range.setEnd(text, i + 1);
      const y = Math.round(range.getBoundingClientRect().top);
      if (top === null || y > top + 2) { out.push(""); top = y; }
      out[out.length - 1] += text.data[i];
    }
    return out;
  });
  expect(lines.join("")).toBe("release-checklist.md");
  for (const line of lines.slice(0, -1)) expect(line).toMatch(/[-_. ]$/);
  // On a phone the name has the card's width: Open and Download sit under
  // it, not beside it in a column a few letters wide.
  const name = await card.locator(".aname").boundingBox();
  const download = await card.getByRole("button", { name: "Download release-checklist.md", exact: true }).boundingBox();
  expect(download.y).toBeGreaterThanOrEqual(name.y + name.height - 1);
  expect(name.width).toBeGreaterThan(download.width);
  // The card goes by the room the conversation has: at every width its name
  // has a column to read in and both buttons stay inside it. The last ones
  // are a tablet and a small window, whose sidebar takes a third of them.
  for (const width of [390, 360, 320, 768, 820, 1100]) {
    await page.setViewportSize({ width, height: 844 });
    const edge = await card.boundingBox();
    const named = await card.locator(".aname").boundingBox();
    expect(named.width, `the name at ${width} px`).toBeGreaterThan(50);
    for (const word of ["Open", "Download"]) {
      const button = await card.getByRole("button", { name: `${word} release-checklist.md`, exact: true }).boundingBox();
      expect(button.x, `${word} at ${width} px`).toBeGreaterThanOrEqual(edge.x);
      expect(button.x + button.width, `${word} at ${width} px`).toBeLessThanOrEqual(edge.x + edge.width);
    }
    await page.screenshot({ path: test.info().outputPath(`w027-file-card-${width}.png`) });
  }
  await page.close();
});
