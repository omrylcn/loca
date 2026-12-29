// A name in the sidebar's list of who is here (Here now in the Lobby, At the
// table in a loca: roster.js) opens that person's card, the same card a
// chat line's writer opens (personref.js), by mouse on the name or its
// line and by keyboard; the line's own buttons keep their own acts.
const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");

const MASTER = { "x-admin-token": "MASTER" };
const tag = () => Math.random().toString(36).slice(2, 7);

async function lobbyPage(browser, request, name, kind = "user") {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  // Wide, as in the owner's view: the list stands beside the chat.
  const page = await browser.newPage({ viewport: { width: 1600, height: 900 } });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.room)).toBe("lobby");
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return page;
}

test("a name in the Lobby's Here now list opens that person's card", async ({ browser, request }, testInfo) => {
  const t = tag();
  const ana = await lobbyPage(browser, request, `hn-ana-${t}`);
  const bo = await lobbyPage(browser, request, `hn-bo-${t}`);
  try {
    await expect(ana.locator("#onlineLabel")).toHaveText("HERE NOW");
    await expect(ana.locator("#onlineList")).toBeVisible();
    const row = ana.locator("#onlineList .omem", { hasText: `hn-bo-${t}` });
    const name = row.locator(".oname");
    await expect(name).toHaveAttribute("role", "button");
    await expect(name).toHaveCSS("cursor", "pointer");
    const card = ana.locator("#personCard");
    const hero = card.locator("#personCardHero");

    // The name, by mouse.
    await name.click();
    await expect(card).toBeVisible();
    await expect(hero).toContainText(`@hn-bo-${t}`);
    // The Lobby has no table: the card and the header say "here".
    await expect(hero.locator(".personcardpresence")).toHaveText("Here now in the Lobby");
    await expect(ana.locator("#subStatus")).toContainText("2 here");
    await expect(ana.locator("#subStatus")).not.toContainText("at the table");
    await ana.screenshot({ path: testInfo.outputPath("lobby-here-now-card.png") });
    await ana.locator("#personCardClose").click();
    await expect(card).toBeHidden();

    // The line beside the name, by mouse.
    await row.locator(".glyph").click();
    await expect(hero).toContainText(`@hn-bo-${t}`);
    await ana.locator("#personCardClose").click();

    // By keyboard: Enter and Space.
    await name.focus();
    await ana.keyboard.press("Enter");
    await expect(card).toBeVisible();
    await ana.locator("#personCardClose").click();
    await name.focus();
    await ana.keyboard.press(" ");
    await expect(card).toBeVisible();
    await ana.locator("#personCardClose").click();

    // The line's own buttons do what they did, and open no card.
    await row.locator("[data-seat-menu]").click();
    await expect(ana.locator("#seatMenu")).toBeVisible();
    await expect(card).toBeHidden();
    // A task badge on the line opens its task, never the card too.
    await ana.keyboard.press("Escape");
    await row.evaluate(line => {
      const badge = document.createElement("span");
      badge.setAttribute("data-task-ref", "12");
      badge.textContent = "#12";
      line.appendChild(badge);
      badge.click();
    });
    await expect(card).toBeHidden();
  } finally {
    await ana.close();
    await bo.close();
  }
});
