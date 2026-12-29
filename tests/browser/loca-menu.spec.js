const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { doorEmail } = require("./support/door");
const { personKnown } = require("./support/ready");

// A loca's ⋯ menu in the list offers, under the personal Pin, Move and Hide,
// what its viewer may do to the loca itself: Rename to the Master, a Smaster
// and the loca's Operator, Close and Reopen to the ranks, Delete to the
// Master alone. Rename changes the name people see, never the address.

const MASTER = { "x-admin-token": "MASTER" };
const tagOf = () => (Date.now().toString(36) + Math.random().toString(36).slice(2, 6)).replace(/\d/g, d => "abcdefghij"[d]);

async function signedIn(browser, info, name, options = {}) {
  const page = await browser.newPage(options);
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await personKnown(page);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toMatch(/master/);
  await page.evaluate(() => setSidebarView("building"));
  return page;
}

async function master(browser, request, options) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  return signedIn(browser, info, "Master", options);
}

async function smaster(browser, request, name) {
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-admin-token": token }, data: { name, kind: "user" },
  })).json();
  return signedIn(browser, info, name);
}

/// A person with an invite to `room`, signed in by hand and seated there.
async function person(browser, request, room, name) {
  expect((await request.post("/members", { headers: MASTER, data: { name, kind: "user" } })).ok()).toBeTruthy();
  const invite = await (await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } })).json();
  const page = await browser.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(invite.token);
  await page.locator("#doorEmail").fill(doorEmail(invite.token));
  await page.evaluate(room => window.doConnect(room), room);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  await expect.poll(() => page.evaluate(() => !!state.locaExtensions && !!state.profile)).toBe(true);
  await page.evaluate(() => setSidebarView("building"));
  return page;
}

const row = (page, room) => page.locator("#roomList .roomitem").filter({ has: page.locator(`.roomprefmenu[data-room="${room}"]`) });
async function openMenu(page, room) {
  await row(page, room).hover();
  await row(page, room).locator(".roompreftrigger").click();
  return row(page, room).locator(".roomprefmenu");
}
const PERSONAL = ["Pin", "Move up", "Move down", "Hide"];
const settingsOf = async (request, room) => (await request.get(`/rooms/${room}/settings`, { headers: MASTER })).json();

test("the Master renames a loca that is not open; its address stays, and a taken name is refused in place", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-a`, other = `${tag}-b`;
  await provisionRooms(request, [room, other]);
  expect((await request.put(`/rooms/${other}/settings`, { headers: MASTER, data: { title: `Taken ${tag}` } })).ok()).toBeTruthy();
  const page = await master(browser, request);
  const menu = await openMenu(page, room);
  await expect(menu.locator("button")).toHaveText([...PERSONAL, "Rename…", "Close", "Delete…"]);
  await menu.getByRole("button", { name: `Rename ${room}` }).click();
  const dialog = page.getByRole("dialog", { name: /Rename loca/ });
  const field = dialog.getByLabel("Name");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
  await expect(dialog).toContainText(`# ${room}`);

  await field.fill(`Taken ${tag}`);
  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("alert")).toContainText("Not saved:");
  await expect(field).toHaveValue(`Taken ${tag}`);

  await field.fill(`Ürün ekibi ${tag}`);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  await expect(row(page, room).locator(".rname")).toHaveText(`Ürün ekibi ${tag}`);
  expect((await settingsOf(request, room)).title).toBe(`Ürün ekibi ${tag}`);
  expect((await request.get(`/rooms/${room}/messages`, { headers: MASTER })).status()).toBe(200);

  // Emptied, the address shows again.
  await (await openMenu(page, room)).getByRole("button", { name: /^Rename/ }).click();
  await expect(field).toHaveValue(`Ürün ekibi ${tag}`);
  await field.fill("");
  await page.keyboard.press("Enter");
  await expect(row(page, room).locator(".rname")).toHaveText(room);
  await page.close();
});

test("who can talk: the chosen mode is what Save sends, and what the panel shows when it is opened again", async ({ browser, request }) => {
  const room = `${tagOf()}-talk`;
  await provisionRooms(request, [room]);
  const page = await master(browser, request);
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(room => state.room === room && !!state.settings && !!state.profile, room)).toBe(true);
  await page.locator("#adminToggle").click();
  const choice = value => page.locator(`#modeRadios input[value="${value}"]`);
  await expect(choice("free")).toBeChecked();
  for (const mode of ["roundrobin", "paused", "free"]) {
    await choice(mode).check();
    await page.evaluate(() => applyMode());
    await expect.poll(() => page.evaluate(() => state.mode?.mode)).toBe(mode);
    await page.evaluate(() => resetModeDraft());
    await expect(choice(mode)).toBeChecked();
  }
  await page.close();
});

test("a Smaster renames, closes and reopens, and is never shown Delete or Seal", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-s`;
  await provisionRooms(request, [room]);
  const page = await smaster(browser, request, `${tag}-deputy`);
  await expect(row(page, room)).toBeVisible();
  const menu = await openMenu(page, room);
  await expect(menu.locator("button")).toHaveText([...PERSONAL, "Rename…", "Close"]);
  page.once("dialog", dialog => dialog.accept());
  await menu.getByRole("button", { name: `Close ${room}` }).click();
  await expect.poll(async () => (await settingsOf(request, room)).archived).toBe(true);
  await expect(row(page, room).locator(".room")).toHaveClass(/archived/);

  // In the loca's own Properties as well.
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(room => state.room === room && !!state.settings?.archived && !!state.profile, room)).toBe(true);
  await page.locator("#adminToggle").click();
  await expect(page.locator("#reopenLocaBtn")).toBeVisible();
  await expect(page.locator("#sealLocaBtn")).toBeHidden();
  await expect(page.locator("#deleteLocaBtn")).toBeHidden();
  await page.evaluate(() => { closeProperties(); setSidebarView("building"); });

  const closed = await openMenu(page, room);
  await expect(closed.locator("button")).toHaveText([...PERSONAL, "Reopen"]);
  await closed.getByRole("button", { name: `Reopen ${room}` }).click();
  await expect.poll(async () => !!(await settingsOf(request, room)).archived).toBe(false);
  await page.close();
});

test("the loca's Operator is offered Rename; a participant only the personal choices", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-o`, operator = `${tag}-op`, reader = `${tag}-reader`;
  await provisionRooms(request, [room]);
  const participant = await person(browser, request, room, reader);
  await expect((await openMenu(participant, room)).locator("button")).toHaveText(PERSONAL);
  await participant.close();

  const page = await person(browser, request, room, operator);
  const set = await request.post(`/rooms/${room}/operators`, {
    headers: MASTER, data: { principal_id: await page.evaluate(() => state.principalId) },
  });
  expect(set.ok(), await set.text()).toBeTruthy();
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.locaExtensions?.can_manage)).toBe(true);
  await page.evaluate(() => setSidebarView("building"));
  const menu = await openMenu(page, room);
  await expect(menu.locator("button")).toHaveText([...PERSONAL, "Rename…"]);
  await menu.getByRole("button", { name: /^Rename/ }).click();
  await page.locator("#locaRenameTitle").fill(`Op ${tag}`);
  await page.keyboard.press("Enter");
  await expect(row(page, room).locator(".rname")).toHaveText(`Op ${tag}`);
  await page.close();
});

test("the Master deletes an open loca from the menu: nothing happens before its name is typed, then it is closed and deleted", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-d`;
  await provisionRooms(request, [room]);
  const page = await master(browser, request);
  await (await openMenu(page, room)).getByRole("button", { name: `Delete ${room}` }).click();
  await expect(page.locator("#locaDeleteStatus")).toHaveText("This loca is open: it is closed first, for everyone in it.");
  await expect(page.locator("#locaDeleteOnly")).toBeDisabled();
  await page.locator("#locaDeleteCancel").click();
  expect(!!(await settingsOf(request, room)).archived).toBe(false);

  await (await openMenu(page, room)).getByRole("button", { name: `Delete ${room}` }).click();
  await page.locator("#locaDeleteName").fill(room);
  await page.locator("#locaDeleteOnly").click();
  await expect(page.locator("#locaDelete")).toBeHidden();
  await expect(row(page, room)).toHaveCount(0);
  expect((await request.get(`/rooms/${room}/messages`, { headers: MASTER })).status()).not.toBe(200);
  await page.close();
});

test("the menu and the Rename window fit a wide screen and a phone", async ({ browser, request }) => {
  const room = `product-team-${tagOf().slice(-3)}`;
  await provisionRooms(request, [room]);
  for (const [name, width, colorScheme] of [["wide", 1280, "light"], ["phone", 390, "dark"]]) {
    const page = await master(browser, request, { viewport: { width, height: 800 }, colorScheme });
    await page.evaluate(() => setMobileSidebar(true));
    const menu = await openMenu(page, room);
    await expect(menu.getByRole("button", { name: /^Delete/ })).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: test.info().outputPath(`menu-${name}.png`) });
    await menu.getByRole("button", { name: /^Rename/ }).click();
    await expect(page.locator("#locaRenameSave")).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: test.info().outputPath(`rename-${name}.png`) });
    await page.close();
  }
});

test("the menu of a loca at the foot of the sidebar opens upward, whole", async ({ browser, request }) => {
  const tag = tagOf(), rooms = Array.from({ length: 24 }, (_, i) => `${tag}-${String(i).padStart(2, "0")}`);
  await provisionRooms(request, rooms);
  const page = await master(browser, request, { viewport: { width: 1280, height: 700 } });
  const last = page.locator("#roomList .roomitem").last();
  await expect(page.locator(`#roomList .roomprefmenu[data-room="${rooms.at(-1)}"]`)).toHaveCount(1);
  // A list drawn again under the press makes Playwright scroll the row to the
  // middle and press there, where the menu fits below: back to the foot then.
  await expect(async () => {
    await last.evaluate(row => {
      row.querySelector(".roomprefs").open = false;
      row.scrollIntoView({ block: "end" });
    });
    await last.hover({ timeout: 2_000 });
    await last.locator(".roompreftrigger").click({ timeout: 2_000 });
    await expect(last.locator(".roomprefmenu")).toHaveClass(/up/, { timeout: 1_000 });
  }).toPass();
  await expect(last.getByRole("button", { name: /^Delete/ })).toBeInViewport({ ratio: 1 });
  await expect(last.getByRole("button", { name: /^Pin/ })).toBeInViewport({ ratio: 1 });
  await page.close();
});

test("a delete that fails after closing the loca says it is closed now, and nothing stays armed after sign-out", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-f`;
  await provisionRooms(request, [room]);
  const page = await master(browser, request);
  await page.route(`**/rooms/${room}/archive`, route => route.fulfill({ status: 500, body: "boom" }));
  await (await openMenu(page, room)).getByRole("button", { name: `Delete ${room}` }).click();
  await page.locator("#locaDeleteName").fill(room);
  await page.locator("#locaDeleteArchive").click();
  await expect(page.locator("#locaDeleteError")).toContainText("nothing was deleted");
  await expect(page.locator("#locaDeleteError")).toContainText("The loca is closed now");
  await expect(page.locator("#locaDeleteStatus")).toHaveText("");
  expect((await settingsOf(request, room)).archived).toBe(true);
  await expect(page.locator("#locaDeleteOnly")).toBeEnabled();
  await page.evaluate(() => signOutHere());
  await expect(page.locator("#locaDelete")).toBeHidden();
  expect(await page.evaluate(() => locaDeleteTarget)).toBe(null);
  await page.close();
});

test("the Rename window keeps what is typed under a click on its own edge, and gives the focus back to the row", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-k`;
  await provisionRooms(request, [room]);
  const page = await master(browser, request);
  const trigger = row(page, room).locator(".roompreftrigger");
  const rename = async () => {
    await trigger.focus();
    await page.keyboard.press("Enter");
    await row(page, room).getByRole("button", { name: /^Rename/ }).press("Enter");
    await expect(page.locator("#locaRenameTitle")).toBeFocused();
  };
  await rename();
  await page.locator("#locaRenameTitle").fill("Half a name");
  const box = await page.locator("#locaRename").boundingBox();
  await page.mouse.click(box.x + 8, box.y + box.height / 2);
  await expect(page.locator("#locaRename")).toBeVisible();
  await expect(page.locator("#locaRenameTitle")).toHaveValue("Half a name");
  await page.keyboard.press("Escape");
  await expect(page.locator("#locaRename")).toBeHidden();
  await expect(trigger).toBeFocused();

  await rename();
  await page.locator("#locaRenameTitle").fill(`Saved ${tag}`);
  await page.keyboard.press("Enter");
  await expect(page.locator("#locaRename")).toBeHidden();
  await expect(trigger).toBeFocused();

  await page.keyboard.press("Enter");
  await row(page, room).getByRole("button", { name: /^Delete/ }).press("Enter");
  await expect(page.locator("#locaDeleteName")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
  await page.close();
});

test("a message elsewhere redraws the list and leaves the open menu and its focus alone", async ({ browser, request }) => {
  const tag = tagOf(), room = `${tag}-r`;
  await provisionRooms(request, [room]);
  const page = await master(browser, request);
  const menu = await openMenu(page, room);
  const rename = menu.getByRole("button", { name: /^Rename/ });
  await rename.focus();
  await page.evaluate(() => renderRooms());
  await expect(rename).toBeFocused();
  await expect(menu.locator("button")).toHaveText([...PERSONAL, "Rename…", "Close", "Delete…"]);
  // Left open, it closes at a press elsewhere, not at the next redraw.
  await page.locator("#curRoom").click();
  await expect(rename).toBeHidden();
  await page.close();
});
