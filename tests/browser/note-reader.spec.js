const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { personKnown } = require("./support/ready");

// A note reads at Chat's size, on its card and in the reader (Read more): its
// body is the size of a message in Chat, at every text size of Appearance, and
// the reader's Markdown (headings, lists, code) scales with it.

const MASTER = { "x-admin-token": "MASTER" };
const shot = name => test.info().outputPath(name);

const README = [
  "# Atlas",
  "",
  "A small service that keeps the **release plan** in one place. Start with `make quick`, then read the notes below.",
  "",
  "## Getting started",
  "",
  "1. Clone the repository.",
  "2. Copy `.env.example` to `.env`.",
  "3. Run the server:",
  "",
  "```",
  "cargo run -p server",
  "```",
  "",
  "## What is where",
  "",
  "- `crates/` holds the server.",
  "- `web/` holds the page.",
  "- `docs/` holds the guides.",
  "",
  "### Contributing",
  "",
  "Open a pull request against master; one change per pull request.",
  "",
  ...Array.from({ length: 12 }, (_, i) => `Line ${i + 1} of the plan keeps the card longer than its ten lines.\n`),
].join("\n");

async function masterIn(browser, request, room, viewport) {
  await provisionRooms(request, [room]);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await personKnown(page);
  const headers = { "x-session-token": info.session_token };
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "README", body: README, by: "ignored" } })).ok()).toBeTruthy();
  expect((await request.post(`/rooms/${room}/messages`, { headers, data: { sender: "Master", sender_type: "user", text: "the plan is in Notes" } })).ok()).toBeTruthy();
  await page.evaluate((room) => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  return page;
}

const px = locator => locator.evaluate(el => parseFloat(getComputedStyle(el).fontSize));

for (const [width, height] of [[1280, 860], [390, 844]]) {
  test(`the note reader reads at Chat's size at ${width} px, its Markdown with it`, async ({ browser, request }) => {
    const page = await masterIn(browser, request, `reader-${width}`, { width, height });
    const message = page.locator("#feed .row .body", { hasText: "the plan is in Notes" });
    await expect(message).toBeVisible();
    const chatSize = await px(message);

    if (width < 760) await page.evaluate(() => document.body.classList.remove("sidebar-open"));
    await page.locator("#tabNotes").click();
    const card = page.locator("#noteList .note .nbody").first();
    expect(await px(card)).toBe(chatSize);
    await page.screenshot({ path: shot(`note-cards-${width}.png`) });
    await page.locator('[data-read="README"]').click();
    const reader = page.locator("#noteReader");
    await expect(reader.locator(".nbody h1")).toHaveText("Atlas");
    // The note holds the focus, so the page keys scroll it.
    await expect(reader.locator(".readerbody")).toBeFocused();
    await page.screenshot({ path: shot(`note-reader-${width}.png`) });

    const body = reader.locator(".nbody");
    expect(await px(body)).toBe(chatSize);
    // Headings stand above the body and stay near it; code is a step smaller.
    const h1 = await px(body.locator("h1")), h2 = await px(body.locator("h2").first()), h3 = await px(body.locator("h3"));
    expect(h1).toBeGreaterThan(h2);
    expect(h2).toBeGreaterThanOrEqual(chatSize);
    expect(h1).toBeLessThanOrEqual(Math.round(chatSize * 1.35));
    expect(h3).toBeGreaterThanOrEqual(chatSize - 1);
    expect(await px(body.locator("li").first())).toBe(chatSize);
    expect(await px(body.locator("pre code"))).toBeLessThan(chatSize);
    // The key in the head is no larger than the body.
    expect(await px(reader.locator(".nkey"))).toBeLessThanOrEqual(chatSize);
    const box = await reader.boundingBox();
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    if (width >= 760) expect(box.width).toBeLessThanOrEqual(960);

    // Appearance's text size moves them together.
    for (const size of ["small", "large", "larger"]) {
      await page.evaluate((size) => applyAppearance({ ...cachedAppearance(), font_size: size }), size);
      await expect.poll(() => px(body)).toBe(await px(message));
      expect(await px(card)).toBe(await px(message));
    }
    await page.close();
  });
}

test("an open note keeps its place and the keyboard while notes change, and closes when its reader leaves the loca", async ({ browser, request }) => {
  const room = "reader-stays";
  const page = await masterIn(browser, request, room, { width: 1280, height: 600 });
  const session = await page.evaluate(() => JSON.parse(localStorage.getItem("loca-admin-session")).token);
  const headers = { "x-session-token": session };
  const said = async answer => expect(answer.ok(), await answer.text()).toBeTruthy();
  await page.locator("#tabNotes").click();
  const reader = page.locator("#noteReader"), text = reader.locator(".readerbody");
  const open = () => page.locator('[data-read="README"]').click();
  await open();
  await expect(text).toBeFocused();
  await page.keyboard.press("PageDown");
  const place = () => text.evaluate(el => el.scrollTop);
  await expect.poll(place).toBeGreaterThan(100);
  // The scroll has come to rest: two frames give the same place.
  await expect.poll(() => text.evaluate(el => new Promise(done => {
    const at = el.scrollTop;
    requestAnimationFrame(() => requestAnimationFrame(() => done(el.scrollTop === at)));
  }))).toBe(true);
  const at = await place();

  await said(await request.post(`/rooms/${room}/notes`, { headers, data: { key: "Other", body: "another note", by: "ignored" } }));
  await expect(page.locator('#noteList .note .nkey', { hasText: "Other" })).toHaveCount(1);
  expect(await place()).toBe(at);
  await expect(text).toBeFocused();
  // The note itself changes: its new words stand in the same place.
  await said(await request.put(`/rooms/${room}/notes/README`, { headers, data: { body: `${README}\nA line somebody added.`, by: "ignored" } }));
  await expect(reader.locator(".nbody")).toContainText("A line somebody added.");
  expect(await place()).toBe(at);
  await expect(text).toBeFocused();
  // Opened again it starts at its top.
  await page.keyboard.press("Escape");
  await expect(reader).toBeHidden();
  await open();
  expect(await place()).toBe(0);

  await page.evaluate(() => showLobbyWait());
  await expect(reader).toBeHidden();
  await page.close();
});
