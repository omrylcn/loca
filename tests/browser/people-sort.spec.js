const { test, expect } = require("./support/suite")(__filename);

// People: when each one joined the Building is a column, and a press on a
// column's heading orders the table by it; a second press turns it round,
// and the choice is kept in this browser.

const MASTER = { "x-admin-token": "MASTER" };

async function masterPage(browser, request, viewport) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  return page;
}

// This case's members, top to bottom as drawn.
const order = (page, tag) => page.locator("#peopleList .prow:not(.rankrow) .pnametext")
  .evaluateAll((names, tag) => names.map(n => n.textContent).filter(n => n.includes(tag)), tag);

test("Joined is a column; a heading orders the table, again turns it round, and the choice is kept", async ({ browser, request }) => {
  // Many steps on one page: 26 to 30 s on the two cores the gate uses. Each
  // step keeps its own limit; only their sum has more than the default 30 s.
  test.setTimeout(60_000);
  const tag = Date.now().toString(36);
  // Admitted one after the other: the names' order is the reverse of their arrival.
  const names = [`zed-${tag}`, `amy-${tag}`, `max-${tag}`];
  for (const name of names) {
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
    expect(admitted.ok(), await admitted.text()).toBeTruthy();
    await new Promise(resolve => setTimeout(resolve, 20));
  }
  const page = await masterPage(browser, request, { width: 1440, height: 900 });
  await expect(page.locator("#peopleList .prow", { hasText: names[0] })).toBeVisible();

  // By name first, as before; every member has a date under Joined.
  expect(await order(page, tag)).toEqual([`amy-${tag}`, `max-${tag}`, `zed-${tag}`]);
  const joined = page.locator("#peopleList .prow", { hasText: names[0] }).locator(".pjoined");
  await expect(joined).toHaveText(new Date().toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" }));
  await expect(joined).toHaveAttribute("title", /\d/);
  // The Master's row has its date too, and stays first.
  await expect(page.locator("#peopleList .prow.rankrow").first()).toContainText("Master");
  await expect(page.locator("#peopleList .prow.rankrow").first().locator(".pjoined")).toHaveCount(1);

  // Joined: the newest arrival first; again, the oldest first.
  await page.getByRole("button", { name: "Sort by Joined" }).click();
  expect(await order(page, tag)).toEqual([`max-${tag}`, `amy-${tag}`, `zed-${tag}`]);
  await expect(page.getByRole("button", { name: "Sort by Joined, newest first" })).toBeVisible();
  await page.getByRole("button", { name: "Sort by Joined, newest first" }).click();
  expect(await order(page, tag)).toEqual([`zed-${tag}`, `amy-${tag}`, `max-${tag}`]);
  await expect(page.locator("#peopleList .prow.rankrow").first()).toContainText("Master");

  // Kept across a reload.
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#peopleList .prow", { hasText: names[0] })).toBeVisible();
  expect(await order(page, tag)).toEqual([`zed-${tag}`, `amy-${tag}`, `max-${tag}`]);
  await expect(page.getByRole("button", { name: "Sort by Joined, oldest first" })).toBeVisible();
  await page.close();
});

test("on a phone the headings that sort stay, and the date says Joined", async ({ browser, request }) => {
  const name = `phone-${Date.now().toString(36)}`;
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } })).ok()).toBeTruthy();
  const page = await masterPage(browser, request, { width: 390, height: 844 });
  await expect(page.locator("#peopleList .prow", { hasText: name })).toBeVisible();
  for (const label of ["Name", "Where", "Kit", "Joined"]) {
    await expect(page.getByRole("button", { name: new RegExp(`^Sort by ${label}`) })).toBeVisible();
  }
  const date = page.locator("#peopleList .prow", { hasText: name }).locator(".pjoined");
  // The list is drawn again as the tab polls: a row just replaced has no style.
  await expect.poll(() => date.evaluate(el => getComputedStyle(el, "::before").content)).toBe('"Joined "');
  await page.close();
});
