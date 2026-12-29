const { test, expect } = require("./support/suite")(__filename);

// Building › Settings › Data: the Master's backups. The server takes them
// (crates/server/src/hub/backups.rs, tests/ws/backups.rs); here is what the
// Master sees and does, on the real server, then with answers made up for
// what a small Building never shows: a backup that takes a while, and one
// that failed. The time is kept in UTC and shown in the viewer's own.

const MASTER = { "x-admin-token": "MASTER" };
const shot = name => require("node:path").join(process.env.SHOTS_DIR || test.info().outputPath(), name);

async function masterInfo(request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const r = await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } });
  expect(r.ok()).toBe(true);
  return r.json();
}

async function openData(browser, info, { width = 1280, timezoneId } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, timezoneId });
  const page = await context.newPage();
  await page.addInitScript(({ t, e }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: t, expiresAt: e, name: "Master" }));
  }, { t: info.session_token, e: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBeTruthy();
  await page.evaluate(() => switchTab("people"));
  await page.locator("#btabSettings").click();
  await page.locator('[data-st="data"]').click();
  return page;
}

const backups = async request => (await request.get("/building/backups", { headers: MASTER })).json();
const fits = page => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);

test("Backups: off until turned on, the viewer's own time, each change saved once and said, one taken now and deleted", async ({ browser, request }) => {
  const page = await openData(browser, await masterInfo(request), { timezoneId: "Asia/Kolkata" });
  const card = page.locator("#bkCard");
  await expect(card.locator("#bkH")).toHaveText("Back up every night");
  await expect(card.locator("#bkOn")).not.toBeChecked();
  await expect(card.locator("#bkSet")).toBeHidden();
  await expect(card.locator("#bkNow")).toBeEnabled();
  await expect(card.locator("#bkSaid")).toHaveText("No backup has been taken yet.");

  // Turned on: 04:00 here is 22:30 UTC the day before.
  await card.locator("#bkOn").click();
  await expect(card.locator("#bkNote")).toHaveText("Nightly backups are on.");
  await expect(card.locator("#bkOn")).toBeChecked();
  await expect(card.locator("#bkTime")).toHaveValue("04:00");
  await expect(card.locator("#bkKeep")).toHaveValue("14");
  await expect(card.locator("#bkSaid")).toContainText(/Next: (today|tomorrow), 04:00/);
  expect(await backups(request)).toMatchObject({ on: true, minute: 22 * 60 + 30, keep: 14 });

  // A time and a number, each saved by itself.
  await card.locator("#bkTime").fill("05:15");
  await expect(card.locator("#bkNote")).toHaveText("Saved: every night at 05:15.");
  expect((await backups(request)).minute).toBe(23 * 60 + 45);
  await card.locator("#bkKeep").fill("3");
  await card.locator("#bkKeep").blur();
  await expect(card.locator("#bkNote")).toHaveText("Saved: the last 3 nights are kept.");
  await card.locator("#bkKeep").fill("91");
  await card.locator("#bkKeep").blur();
  await expect(card.locator("#bkNote")).toContainText("Keep from 1 to 90 nights.");
  expect((await backups(request)).keep).toBe(3);

  // Back to what is saved: there is nothing to save, and nothing to say.
  await card.locator("#bkKeep").fill("3");
  await card.locator("#bkKeep").blur();
  await expect(card.locator("#bkNote")).toHaveText("");

  // A time, and a number within the half second after it: both are saved.
  await card.locator("#bkTime").fill("06:30");
  await card.locator("#bkKeep").fill("5");
  await card.locator("#bkKeep").blur();
  await expect.poll(async () => { const { minute, keep } = await backups(request); return { minute, keep }; })
    .toEqual({ minute: 60, keep: 5 });
  await expect(card.locator("#bkNote")).toHaveText("Saved: every night at 06:30, and the last 5 nights are kept.");
  await expect(card.locator("#bkTime")).toHaveValue("06:30");
  await expect(card.locator("#bkKeep")).toHaveValue("5");

  // Now: it answers at once and the page says when it is done. By keyboard,
  // the focus stays on the button while it runs and after.
  await card.locator("#bkNow").focus();
  await page.keyboard.press("Enter");
  await expect(card.locator("#bkSaid")).toContainText("Complete and checked.");
  await expect(card.locator("#bkSaid b")).toContainText(/Last backup: today, /);
  await expect(card.locator("#bkNow")).toBeEnabled();
  await expect.poll(() => page.evaluate(() => document.activeElement?.id)).toBe("bkNow");
  const row = card.locator(".marow");
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("by you");
  await expect(row.locator("code")).toContainText(/-backups\/loca-by-hand-\d{8}-\d{6}-[0-9a-f]{16}\.zip$/);
  // Its place is said; no way to its content is offered.
  await expect(row.getByRole("button")).toHaveText(["Delete"]);
  await expect(row.locator("a")).toHaveCount(0);
  await expect(card).toContainText("copy one to another place now and then");
  await page.screenshot({ path: shot("backups-1280.png") });

  // Space counts it from the moment it is there.
  const space = page.locator("#spCard");
  await expect(space.locator(".splegend")).toContainText(/Messages and settings [\d.]+ (KB|MB)/);
  await expect(space.locator(".splegend")).toContainText(/ (GB|TB|MB) free on the server/);
  await expect(space.locator(".splegend")).toContainText(/Backups [\d.]+ (KB|MB)/);
  await expect(space.locator(".spbar .sp-backups")).toHaveCount(1);

  // Delete, asked once, by keyboard; No keeps it.
  const focused = () => page.evaluate(() => document.activeElement?.textContent);
  await row.getByRole("button", { name: "Delete" }).focus();
  await page.keyboard.press("Enter");
  await expect(card.getByRole("alert")).toContainText("This is final");
  await expect.poll(focused).toBe("No");
  await page.keyboard.press("Enter");
  await expect.poll(focused).toBe("Delete");
  await page.keyboard.press("Enter");
  await expect.poll(focused).toBe("No");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(card.locator("#bkListNote")).toHaveText("The backup was deleted from the server.");
  await expect(row).toHaveCount(0);
  expect((await backups(request)).backups).toEqual([]);
  await expect(space.locator(".spbar .sp-backups")).toHaveCount(0);

  await card.locator("#bkOn").click();
  await expect(card.locator("#bkNote")).toContainText("Nightly backups are off.");
  await expect(card.locator("#bkSet")).toBeHidden();
  await page.context().close();
});

test("Backups: a Smaster is shown none of it and is refused every route", async ({ browser, request }) => {
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: "backup-deputy" } })).json();
  const deputy = await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name: "backup-deputy", kind: "user" } })).json();
  const page = await openData(browser, deputy);
  await expect(page.locator("#stBackup")).toContainText("The Master turns nightly backups on");
  await expect(page.locator("#bkCard")).toHaveCount(0);
  const session = { "x-session-token": deputy.session_token };
  for (const [method, url] of [["get", ""], ["post", ""], ["put", ""], ["delete", "/0123456789abcdef"]]) {
    const r = await request[method](`/building/backups${url}`, { headers: session, ...(method === "put" ? { data: { on: true } } : {}) });
    expect(r.status(), method).toBe(401);
  }
  await expect(page.locator("#spCard")).toHaveCount(0);
  expect((await request.get("/building/space", { headers: session })).status()).toBe(401);
  await page.context().close();
});

// Answers as a large Building gives them: one that runs for a while, one
// that failed, one whose file is gone.
test("Backups: one that runs goes on when the page is left; a failed one says why and when it is tried again", async ({ browser, request }) => {
  const info = await masterInfo(request);
  const now = Date.now();
  const view = {
    kept_on_disk: true, on: true, minute: 240, keep: 14, keep_max: 90, next_at: now + 7200000, running_since: null, last: null,
    backups: [
      { id: "00aa00aa00aa00aa", kind: "nightly", asked_by: null, at: now - 86400000, bytes: 50331648, path: "/data/loca.db-backups/loca-nightly-a.zip", missing: false },
      { id: "00bb00bb00bb00bb", kind: "nightly", asked_by: null, at: now - 172800000, bytes: 50331648, path: "/data/loca.db-backups/loca-nightly-b.zip", missing: true },
    ],
  };
  for (const width of [1280, 390]) {
    let answer = { ...view, last: { kind: "nightly", at: now - 86400000, state: "done", reason: null, again_at: null } };
    const page = await openData(browser, info, { width });
    let asked = 0;
    await page.route("**/building/backups", async route => {
      asked += 1;
      if (route.request().method() === "POST") answer = { ...answer, running_since: Date.now() };
      await route.fulfill({ status: route.request().method() === "POST" ? 202 : 200, json: answer });
    });
    await page.evaluate(() => fetchBackups());
    const card = page.locator("#bkCard");
    await expect(card.locator(".marow").first()).toContainText("48 MB");
    await expect(card.locator(".marow").nth(1)).toContainText("file missing on the server");

    await card.locator("#bkNow").click();
    await expect(card.locator("#bkSaid")).toContainText("Backing up now");
    await expect(card.locator("#bkNow")).toBeDisabled();
    // A number being typed is left alone by the page asking again.
    await card.locator("#bkKeep").focus();
    await page.evaluate(() => { $("bkKeep").value = "2"; });
    const before = asked;
    await expect.poll(() => asked).toBeGreaterThan(before);
    await expect(card.locator("#bkKeep")).toHaveValue("2");
    await expect(card.locator("#bkKeep")).toBeFocused();
    await page.screenshot({ path: shot(`backups-running-${width}.png`) });

    // Left and come back to: still going; then it fails.
    await page.locator("#btabPeople").click();
    await page.locator("#btabSettings").click();
    await expect(card.locator("#bkSaid")).toContainText("Backing up now");
    const reason = "The server's disk is too full: a backup needs 620 MB free and there is 210 MB. Make room on the server, or keep fewer nights.";
    answer = { ...answer, running_since: null, next_at: now + 3600000, last: { kind: "nightly", at: now, state: "failed", reason, again_at: now + 3600000 } };
    await expect(card.locator("#bkSaid")).toContainText(reason);
    await expect(card.locator("#bkSaid")).toContainText("The last backup failed: today");
    await expect(card.locator("#bkSaid")).toContainText("It is tried again: ");
    await expect(card.locator(".marow")).toHaveCount(2);
    expect(await fits(page)).toBe(true);
    await page.screenshot({ path: shot(`backups-failed-${width}.png`), fullPage: true });

    // A refusal is the server's own sentence.
    await page.unroute("**/building/backups");
    await page.route("**/building/backups", route => route.request().method() === "POST"
      ? route.fulfill({ status: 409, body: "a backup is being taken now; wait until it ends" })
      : route.fulfill({ json: answer }));
    await card.locator("#bkNow").click();
    await expect(card.locator("#bkNote")).toHaveText("a backup is being taken now; wait until it ends");
    await expect(card.locator("#bkNow")).toBeEnabled();
    await page.context().close();
  }
});

test("Backups: what will go at the next night is said, and a zip found in the folder says that nobody here checked it", async ({ browser, request }) => {
  const now = Date.now();
  const zip = (id, found, more) => ({ id, kind: "nightly", asked_by: null, at: now - 86400000 * 3, bytes: 1048576,
    path: `/data/loca.db-backups/loca-nightly-${id}.zip`, missing: false, found, ...more });
  const page = await openData(browser, await masterInfo(request));
  let answer = {
    kept_on_disk: true, on: true, minute: 240, keep: 1, keep_max: 90, next_at: now + 7200000, running_since: null, beyond: 2,
    last: { kind: "nightly", at: now, state: "failed", again_at: null,
      reason: "The server's disk is too full: a backup needs 620 MB free and there is 210 MB. Delete a backup in the list, or make room on the server." },
    backups: [zip("00aa", false), zip("00bb", true)],
  };
  await page.route("**/building/backups", route => route.fulfill({ json: answer }));
  await page.evaluate(() => fetchBackups());
  const card = page.locator("#bkCard");
  await expect(card.locator("#bkSaid")).toContainText("2 older nights beyond that number go just before the next nightly backup is taken.");
  const rows = card.locator(".marow");
  await expect(rows.nth(0)).not.toContainText("found in the folder");
  await expect(rows.nth(1)).toContainText("found in the folder, not checked by this server");
  await expect(rows.nth(1).getByRole("button")).toHaveText(["Delete"]);
  // Only found ones: none of them is the last backup.
  answer = { ...answer, last: null, beyond: 0 };
  await page.evaluate(() => fetchBackups());
  await expect(card.locator("#bkSaid")).toContainText("No backup has been taken since these were found in the folder.");
  await page.context().close();
});

test("Backups: a server that keeps nothing on disk says there is nothing to back up", async ({ browser, request }) => {
  const page = await openData(browser, await masterInfo(request));
  await page.route("**/building/backups", route => route.fulfill({ json: {
    kept_on_disk: false, on: false, minute: null, keep: 14, keep_max: 90, next_at: null, running_since: null, last: null, backups: [],
  } }));
  await page.evaluate(() => fetchBackups());
  await expect(page.locator("#bkCard")).toContainText("there is nothing to back up");
  await expect(page.locator("#bkNow")).toHaveCount(0);
  await page.context().close();
});
