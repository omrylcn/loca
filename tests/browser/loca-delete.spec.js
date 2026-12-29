const { test, expect } = require("./support/suite")(__filename);
const fs = require("node:fs");
const { provisionRooms } = require("./support/building");
const { closePagesAfterEach } = require("./support/pages");
const { personKnown } = require("./support/ready");
closePagesAfterEach(test);

// The Master deletes a closed loca from its properties, by the real buttons:
// Delete…, the loca's name typed, then one of two choices. "Download zip,
// then delete" saves the zip first and deletes only once it arrived;
// "Delete" deletes with no zip. Seal (beside it) keeps every record. Unless
// "Delete without keeping a copy" is ticked, the server keeps a zip for 30
// days, listed for the Master alone in Building → Settings → Data → Deleted locas.

const MASTER = { "x-admin-token": "MASTER" };

async function masterSession(request, name) {
  const paired = await request.post("/pairings?ttl_hours=1", { headers: MASTER });
  const { pairing_code } = await paired.json();
  const signedIn = await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name, kind: "user" },
  });
  expect(signedIn.ok()).toBe(true);
  return signedIn.json();
}

async function openClosedLoca(page, request, room) {
  await provisionRooms(request, [room]);
  const info = await masterSession(request, `boss-${room}`);
  const said = await request.post(`/rooms/${room}/messages`, {
    headers: { "x-session-token": info.session_token },
    data: { sender: `boss-${room}`, sender_type: "user", text: `words of ${room}` },
  });
  expect(said.ok(), await said.text()).toBeTruthy();
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name: `boss-${room}` });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate((room) => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);

  await page.locator("#adminToggle").click();
  // An open loca offers no delete: it is closed first.
  await expect(page.locator("#closeLocaBtn")).toBeVisible();
  await expect(page.locator("#deleteLocaBtn")).toBeHidden();
  page.once("dialog", dialog => dialog.accept());
  await page.locator("#closeLocaBtn").click();
  await expect(page.locator("#deleteLocaBtn")).toBeVisible();
  await expect(page.locator("#deleteLocaBtn")).toBeEnabled();
  await expect(page.locator("#sealLocaBtn")).toBeVisible();
}

async function gone(request, room) {
  const listed = await (await request.get("/rooms", { headers: MASTER })).json();
  const names = listed.map(r => r.room ?? r.name ?? r);
  const history = await request.get(`/rooms/${room}/messages`, { headers: MASTER });
  return !names.includes(room) && history.status() !== 200;
}

test("the Master downloads a closed loca's zip, then it is deleted", async ({ page, request }) => {
  const room = `del-zip-${Date.now().toString(36)}`;
  await openClosedLoca(page, request, room);

  await page.locator("#deleteLocaBtn").click();
  await expect(page.locator("#locaDelete")).toBeVisible();
  await expect(page.locator("#locaDeleteRoom")).toHaveText(room);
  await expect(page.locator("#locaDeleteArchive")).toBeDisabled();
  await expect(page.locator("#locaDeleteOnly")).toBeDisabled();
  await page.locator("#locaDeleteName").fill(`${room}-x`);
  await expect(page.locator("#locaDeleteArchive")).toBeDisabled();
  await page.locator("#locaDeleteName").fill(room);
  await expect(page.locator("#locaDeleteArchive")).toBeEnabled();

  const saved = page.waitForEvent("download");
  await page.locator("#locaDeleteArchive").click();
  const download = await saved;
  expect(download.suggestedFilename()).toBe(`loca-${room}-archive.zip`);
  const zip = fs.readFileSync(await download.path());
  expect(zip.subarray(0, 2).toString()).toBe("PK");
  // Entry names sit uncompressed in a zip's directory.
  for (const entry of ["transcript.txt", "manifest.json", "data/messages.json"]) {
    expect(zip.includes(Buffer.from(entry)), entry).toBe(true);
  }

  await expect(page.locator("#locaDelete")).toBeHidden();
  await expect.poll(() => gone(request, room)).toBe(true);
  // The server kept its own copy too; this test leaves none behind.
  const copy = (await copies(request)).find(c => c.loca === room);
  expect(copy, "the server's copy").toBeTruthy();
  expect((await request.delete(`/building/deleted-locas/${copy.id}`, { headers: MASTER })).status()).toBe(204);
});

async function copies(request) {
  const list = await request.get("/building/deleted-locas", { headers: MASTER });
  expect(list.ok()).toBe(true);
  return (await list.json()).copies;
}

test("Delete without a zip and without a copy deletes the closed loca and keeps nothing", async ({ page, request }) => {
  const room = `del-only-${Date.now().toString(36)}`;
  await openClosedLoca(page, request, room);
  let downloads = 0;
  page.on("download", () => { downloads += 1; });

  await page.locator("#deleteLocaBtn").click();
  await expect(page.locator("#locaDeleteKeep")).toContainText("stays on this server for 30 days");
  await expect(page.locator("#locaDeleteNoCopy")).not.toBeChecked();
  await page.locator("#locaDeleteNoCopy").check();
  await page.locator("#locaDeleteName").fill(room);
  await page.locator("#locaDeleteOnly").click();

  await expect(page.locator("#locaDelete")).toBeHidden();
  await expect.poll(() => gone(request, room)).toBe(true);
  expect(downloads).toBe(0);
  expect((await copies(request)).some(c => c.loca === room)).toBe(false);
});

test("Cancel deletes nothing", async ({ page, request }) => {
  const room = `del-cancel-${Date.now().toString(36)}`;
  await openClosedLoca(page, request, room);
  await page.locator("#deleteLocaBtn").click();
  await page.locator("#locaDeleteName").fill(room);
  await page.locator("#locaDeleteCancel").click();
  await expect(page.locator("#locaDelete")).toBeHidden();
  const history = await request.get(`/rooms/${room}/messages`, { headers: MASTER });
  expect(history.status()).toBe(200);
  expect(JSON.stringify(await history.json())).toContain(`words of ${room}`);
});

// Two locas the Master deletes, with the names people saw; the server keeps
// a copy of each and tells the Master alone where it is; the Master's list
// downloads one, keeps it longer and deletes the other now, asked once. At
// a wide screen and a phone. Screenshots: SHOTS_DIR, else the test's output.
test("the Master's Deleted locas: a copy of each, told to the Master alone, downloaded, kept longer, deleted now", async ({ browser, request }) => {
  const shot = name => require("node:path").join(process.env.SHOTS_DIR || test.info().outputPath(), name);
  const locas = [["product-team", "Product team"], ["design-review", "Design review"]];
  await provisionRooms(request, locas.map(([room]) => room));
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name: "copy-deputy" } })).json();
  const deputy = await (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name: "copy-deputy", kind: "user" } })).json();
  const info = await masterSession(request, "Master");
  const me = (await (await request.get("/profile", { headers: { "x-session-token": info.session_token } })).json()).principal.display_name;
  for (const [room, title] of locas) {
    expect((await request.put(`/rooms/${room}/settings`, { headers: MASTER, data: { title } })).ok()).toBe(true);
    const said = await request.post(`/rooms/${room}/messages`, {
      headers: { "x-session-token": info.session_token },
      data: { sender: "Master", sender_type: "user", text: `the plan of ${title}` },
    });
    expect(said.ok(), await said.text()).toBeTruthy();
  }

  const signIn = async width => {
    const page = await browser.newPage({ viewport: { width, height: 900 } });
    await page.addInitScript(({ token, expiresAt }) => {
      localStorage.setItem("loca-gs-seen", "1");
      localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
    }, { token: info.session_token, expiresAt: info.expires_at });
    await page.goto("/");
    await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
    return page;
  };

  // The window says what is kept before the name is typed; each width
  // deletes one of the two (the loca is open: the window closes it first).
  for (const [[room, title], width] of [[locas[0], 1280], [locas[1], 390]]) {
    const page = await signIn(width);
    await page.evaluate(() => joinRoom(state.homeRoom));
    await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
    await page.evaluate(() => { setSidebarView("building"); setMobileSidebar(true); });
    const item = page.locator("#roomList .roomitem").filter({ has: page.locator(`.roomprefmenu[data-room="${room}"]`) });
    await item.hover();
    await item.locator(".roompreftrigger").click();
    await item.getByRole("button", { name: `Delete ${title}` }).click();
    await expect(page.locator("#locaDelete")).toBeVisible();
    await expect(page.locator("#locaDeleteKeep")).toHaveText(
      "A zip copy stays on this server for 30 days (Building → Settings → Data → Deleted locas); nothing is restored from it.");
    await expect(page.locator("#locaDeleteNoCopy")).toBeVisible();
    await expect(page.locator("#locaDeleteNoCopy")).not.toBeChecked();
    await expect(page.locator("#locaDeleteOnly")).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: shot(`delete-window-${width}.png`) });
    await page.locator("#locaDeleteName").fill(room);
    await page.locator("#locaDeleteOnly").click();
    await expect(page.locator("#locaDelete")).toBeHidden();
    await expect.poll(() => gone(request, room)).toBe(true);
    const copy = (await copies(request)).find(c => c.loca === room);
    expect(copy.title).toBe(title);
    expect(copy.deleted_by).toBe(me);
    await page.close();
  }

  // Told to the Master, with the file's place; a Smaster is told nothing.
  const notices = async session => (await (await request.get("/notifications", {
    headers: { "x-session-token": session },
  })).json()).notifications || [];
  await expect.poll(async () => (await notices(info.session_token))
    .filter(n => /^Loca "(Product team|Design review)" deleted/.test(n.title)).length).toBe(2);
  const told = (await notices(info.session_token)).find(n => n.title.startsWith("Loca \"Product team\" deleted"));
  expect(told.body).toContain((await copies(request)).find(c => c.loca === "product-team").path);
  expect(told.body).toContain("Building → Settings → Data → Deleted locas");
  expect((await notices(deputy.session_token)).some(n => /deleted/.test(n.title))).toBe(false);

  for (const width of [390, 1280]) {
    const page = await signIn(width);
    await page.evaluate(() => switchTab("people"));
    await page.locator("#btabSettings").click();
    await page.locator('[data-st="data"]').click();
    const card = page.locator("#dlCard");
    await expect(card.locator("#dlH")).toHaveText("Deleted locas");
    await expect(card).toContainText("It is for reading; it cannot be restored.");
    for (const [room, title] of locas) {
      const entry = card.locator(".marow", { hasText: title });
      await expect(entry).toContainText(`#${room}`);
      await expect(entry).toContainText("deleted by you");
      await expect(entry).toContainText("30 days left");
      await expect(entry.locator("code")).toContainText(`-deleted-locas/${room}-`);
    }
    await card.scrollIntoViewIfNeeded();
    // Every action stays inside the card, on a phone too.
    expect(await card.evaluate(box => {
      const edge = box.getBoundingClientRect().right;
      return [...box.querySelectorAll("button")].every(b => b.getBoundingClientRect().right <= edge);
    })).toBe(true);
    await card.screenshot({ path: shot(`deleted-locas-${width}.png`) });
    expect(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth)).toBe(false);
    if (width === 390) { await page.close(); continue; }

    // Download: the file the server keeps.
    const product = card.locator(".marow", { hasText: "Product team" });
    const saved = page.waitForEvent("download");
    await product.getByRole("button", { name: "Download" }).click();
    const download = await saved;
    expect(download.suggestedFilename()).toMatch(/^product-team-\d{8}-\d{6}-[0-9a-f]{16}\.zip$/);
    const zip = fs.readFileSync(await download.path());
    expect(zip.subarray(0, 2).toString()).toBe("PK");
    expect(zip.includes(Buffer.from("transcript.txt"))).toBe(true);

    // Kept 30 days longer.
    await product.getByRole("button", { name: "Keep longer" }).click();
    await expect(card.locator("#dlNote")).toHaveText("Kept longer: 60 days left.");
    await expect(card.locator(".marow", { hasText: "Product team" })).toContainText("60 days left");

    // Delete now, asked once, by keyboard; No keeps it. The focus stays
    // where the person is, and the question is announced.
    const design = () => card.locator(".marow", { hasText: "Design review" });
    const focused = () => page.evaluate(() => document.activeElement?.textContent || document.activeElement?.tagName);
    await design().getByRole("button", { name: "Delete now" }).focus();
    await page.keyboard.press("Enter");
    await expect(card.getByRole("alert")).toContainText("This is final");
    await expect.poll(focused).toBe("No");
    await page.keyboard.press("Enter");
    await expect.poll(focused).toBe("Delete now");
    await page.keyboard.press("Enter");
    await expect.poll(focused).toBe("No");
    await page.keyboard.press("Tab");
    await expect.poll(focused).toBe("Yes, delete it now");
    await page.keyboard.press("Enter");
    await expect(design()).toHaveCount(0);
    await expect(card.locator("#dlNote")).toHaveText("The copy was deleted from the server.");
    await expect.poll(focused).toBe("Deleted locas");
    expect((await copies(request)).some(c => c.loca === "design-review")).toBe(false);
    await page.close();
  }

  // A Smaster sees no card and is refused the list.
  expect((await request.get("/building/deleted-locas", { headers: { "x-session-token": deputy.session_token } })).status()).toBe(401);
});
