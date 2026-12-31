const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { finished } = require("./support/finished");
const { inLoca } = require("./support/ready");
const MASTER = { "x-admin-token": "MASTER" };

// A message's bar keeps react and reply; pin (and, for the Master signed in
// here, pin for everyone), Listen, Save to Notes and Copy
// text live in its ⋯ menu (msgactions.js). A message named elsewhere (the quote
// above a reply, the reply bar, a thread's quote, a note's title) is one line of
// its words, by one helper there. Each case owns its loca: the suite-wide e2e
// loca can already have every seat taken.
let room;
test.beforeEach(async ({ page, request }, info) => {
  room = `acts-${Date.now().toString(36)}-${info.testId.slice(-5).replace(/[^a-z0-9]/gi, "a")}`;
  await provisionRooms(request, [room]);
  await page.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
  });
});

async function signIn(page, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  await page.goto("/");
  await page.locator("#name").fill("operator");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairing_code);
  // The menu is built when it opens: it offers Pin for everyone once the page has read who may.
  const pinRead = page.waitForResponse(answer => answer.url().endsWith(`/rooms/${room}/pin`));
  await page.evaluate(room => window.doConnect(room), room);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await inLoca(page, room);
  await (await pinRead).finished();
  await expect.poll(() => page.evaluate(() => extensionOn("notes"))).toBe(true);
}
// A message through the real dispatcher, once the loca's socket is open: opening clears the feed.
async function say(page, message) {
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  await page.evaluate(m => window.onFrame({ t: "msg", message: { ts: Date.now(), ...m } }), message);
  await expect(page.locator(`#feed .row[data-id="${message.id}"]`)).toBeVisible();
}
const row = (page, id) => page.locator(`#feed .row[data-id="${id}"]`);
const more = (page, id) => row(page, id).locator("[data-msg-more]");
const menu = page => page.locator("#msgMenu");
const items = page => menu(page).getByRole("menuitem");
async function openMenu(page, id) {
  await row(page, id).hover();
  await more(page, id).click();
  await expect(menu(page)).toBeVisible();
}
const notes = async request => (await (await request.get(`/rooms/${room}/notes`, { headers: MASTER })).json());
async function theme(page, name) {
  await page.evaluate(name => applyAppearance({ ...cachedAppearance(), theme: name }), name);
}
// A screenshot for review in the light and the dark theme; `ready` puts the
// page back in the state to show (a hover) before each.
async function shots(page, name, ready = async () => {}) {
  for (const [look, file] of [["loca", "light"], ["dark", "dark"]]) {
    await theme(page, look);
    await ready();
    await page.screenshot({ path: test.info().outputPath(`${name}-${file}.png`) });
  }
  await theme(page, "loca");
}

test("the bar shows react, reply and ⋯; the menu holds what applies to the message", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 7401, sender: "alice", sender_type: "agent", text: "Agent words worth keeping." });
  await say(page, { id: 7402, sender: "bob", sender_type: "user", text: "A person's words." });
  const me = await page.evaluate(() => state.name);
  await say(page, { id: 7403, sender: me, sender_type: "user", text: "My own words." });

  const bar = row(page, 7401).locator(".lineacts");
  await row(page, 7401).hover();
  await expect(bar.getByRole("button")).toHaveText(["♡ react", "↩ reply", "⋯"]);
  await expect(more(page, 7401)).toHaveAttribute("aria-haspopup", "menu");
  await expect(more(page, 7401)).toHaveAttribute("aria-expanded", "false");
  await expect(more(page, 7401)).toHaveAccessibleName("More actions for alice's message");
  await expect(bar.locator("[data-pin], [data-mktask]")).toHaveCount(0);
  await shots(page, "bar-agent-closed", () => row(page, 7401).hover());

  // An agent's message: pin (for oneself, and for everyone: the Master may),
  // Listen, Save to Notes.
  await openMenu(page, 7401);
  await expect(more(page, 7401)).toHaveAttribute("aria-expanded", "true");
  await expect(menu(page)).toHaveAttribute("role", "menu");
  await expect(items(page)).toHaveText(["⌖ Pin", "Pin for everyone", "▶ Listen", "✎ Save to Notes", "Copy text"]);
  await shots(page, "menu-agent-open");

  // A person's message: no Listen. One's own: no react on the bar.
  await page.keyboard.press("Escape");
  await openMenu(page, 7402);
  await expect(items(page)).toHaveText(["⌖ Pin", "Pin for everyone", "✎ Save to Notes", "Copy text"]);
  await shots(page, "menu-person-open");
  await page.keyboard.press("Escape");
  await row(page, 7403).hover();
  await expect(row(page, 7403).locator(".lineacts").getByRole("button")).toHaveText(["↩ reply", "⋯"]);

  // No affordance turns a message into a task, and rendering made none.
  await expect(page.locator("#feed [data-mktask]")).toHaveCount(0);
  expect(await page.evaluate(() => Object.keys(state.tasks || {}).length)).toBe(0);
});

test("the menu opens by pointer, Enter and Space, moves by arrows, and gives focus back", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 7411, sender: "alice", sender_type: "agent", text: "first" });
  await say(page, { id: 7412, sender: "bob", sender_type: "user", text: "second" });

  // Enter opens on the first item; arrows wrap; Home and End.
  await more(page, 7411).focus();
  await page.keyboard.press("Enter");
  await expect(items(page).nth(0)).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(items(page).nth(1)).toBeFocused();
  await page.keyboard.press("End");
  await expect(items(page).nth(4)).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(items(page).nth(0)).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(items(page).nth(4)).toBeFocused();
  await page.keyboard.press("Home");
  await expect(items(page).nth(0)).toBeFocused();
  // Escape closes and gives focus back to ⋯.
  await page.keyboard.press("Escape");
  await expect(menu(page)).toHaveCount(0);
  await expect(more(page, 7411)).toBeFocused();
  await expect(more(page, 7411)).toHaveAttribute("aria-expanded", "false");
  // Space opens too; Tab leaves the menu from ⋯.
  await page.keyboard.press(" ");
  await expect(items(page).nth(0)).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(menu(page)).toHaveCount(0);
  await expect(more(page, 7411)).not.toBeFocused();
  // ArrowUp on ⋯ opens on the last item.
  await more(page, 7411).focus();
  await page.keyboard.press("ArrowUp");
  await expect(items(page).nth(4)).toBeFocused();
  await page.keyboard.press("Escape");

  // One menu at a time: another message's ⋯ moves it (the open menu lies
  // over the messages below its own, so the other is the one above).
  await openMenu(page, 7412);
  await openMenu(page, 7411);
  await expect(menu(page)).toHaveCount(1);
  await expect(row(page, 7411).locator("#msgMenu")).toHaveCount(1);
  await expect(more(page, 7412)).toHaveAttribute("aria-expanded", "false");
  // ⋯ again closes it; a click outside closes it.
  await more(page, 7411).click();
  await expect(menu(page)).toHaveCount(0);
  await openMenu(page, 7412);
  await page.locator("#curRoom").click();
  await expect(menu(page)).toHaveCount(0);
  await expect(more(page, 7412)).toHaveAttribute("aria-expanded", "false");
});

test("the menu stays on screen at the right edge and the feed's bottom, opens upward there, and moves nothing", async ({ page, request }) => {
  await signIn(page, request);
  for (let i = 0; i < 30; i++) {
    await page.evaluate(i => addMsg({ id: 7500 + i, sender: "alice", sender_type: "agent", text: `line ${i}`, ts: Date.now() }), i);
  }
  await page.evaluate(() => scrollFeed(true));
  const last = 7529;
  await row(page, last).hover();
  const before = { row: await row(page, last).boundingBox(), scroll: await page.evaluate(() => $("feed").scrollTop) };
  await openMenu(page, last);
  const box = await menu(page).boundingBox();
  const feed = await page.locator("#feed").boundingBox();
  const view = page.viewportSize();
  const button = await more(page, last).boundingBox();
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(view.width);
  expect(box.y + box.height).toBeLessThanOrEqual(feed.y + feed.height);
  expect(box.y + box.height).toBeLessThanOrEqual(button.y);
  await expect(menu(page)).toHaveClass(/\bup\b/);
  expect(await row(page, last).boundingBox()).toEqual(before.row);
  expect(await page.evaluate(() => $("feed").scrollTop)).toBe(before.scroll);
  await page.keyboard.press("Escape");

  // A message near the top opens downward.
  await page.evaluate(() => { $("feed").scrollTop = 0; });
  await openMenu(page, 7500);
  await expect(menu(page)).not.toHaveClass(/\bup\b/);
  expect((await menu(page).boundingBox()).y).toBeGreaterThan((await more(page, 7500).boundingBox()).y);
  await page.keyboard.press("Escape");

  // A phone: the bar is shown without hover, the menu fits the screen.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.evaluate(() => scrollFeed(true));
  await page.mouse.move(1, 1);
  await expect(row(page, last).locator(".lineacts")).toHaveCSS("opacity", "1");
  await more(page, last).click();
  const narrow = await menu(page).boundingBox();
  expect(narrow.x).toBeGreaterThanOrEqual(8);
  expect(narrow.x + narrow.width).toBeLessThanOrEqual(390 - 8 + 1);
  await shots(page, "menu-phone");
});

test("pin and unpin from the menu work as on the bar before", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 7601, sender: "bob", sender_type: "user", text: "pin this from the menu" });
  await openMenu(page, 7601);
  await menu(page).getByRole("menuitem", { name: "Pin bob's message for yourself" }).click();
  await expect(menu(page)).toHaveCount(0);
  await expect(more(page, 7601)).toBeFocused();
  await expect(page.locator("#pinnedBar")).toBeVisible();
  await expect(page.locator("#pinnedContent")).toContainText("pin this from the menu");
  await openMenu(page, 7601);
  await expect(items(page).nth(0)).toHaveText("⌖ Unpin");
  await items(page).nth(0).click();
  await expect(page.locator("#pinnedBar")).toBeHidden();
});

test("Save to Notes makes one note from the message, says so, and opens it", async ({ page, request }) => {
  await signIn(page, request);
  const text = "**Deploy plan**: ship the new menu on Friday after the review, then watch the error rate for an hour.\n\n- keep the old bar for a day";
  await say(page, { id: 7701, sender: "alice", sender_type: "agent", text, ts: Date.UTC(2026, 11, 2, 11, 3) });
  await openMenu(page, 7701);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  const line = row(page, 7701).locator(".notesaved");
  const title = "Deploy plan: ship the new menu on Friday after the review…";
  await expect(line).toContainText(`Saved to Notes as “${title}”.`);
  await expect(line.getByRole("button", { name: "Open note" })).toBeVisible();
  const list = await notes(request);
  expect(list).toHaveLength(1);
  expect(list[0].key).toBe("message-7701");
  expect(list[0].title).toBe(title);
  // The time in one fixed form, in UTC, whoever saves it.
  expect(list[0].body).toBe(`From @alice · 2 Dec 2026, 11:03 UTC\n\n${text}`);
  await shots(page, "saved-to-notes", () => row(page, 7701).hover());

  // Open note: the Notes tab, with that note in view and focused.
  await line.getByRole("button", { name: "Open note" }).click();
  await expect.poll(() => page.evaluate(() => state.tab)).toBe("notes");
  const card = page.locator("#noteList .notecard", { has: page.locator(".nkey", { hasText: "message-7701" }) });
  await expect(card).toBeFocused();
  await expect(card).toContainText("Deploy plan");

  // Saving it again finds it; a copy only when asked for.
  await page.locator("#tabChat").click();
  await openMenu(page, 7701);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line).toContainText(`Already in Notes as “${title}”.`);
  expect(await notes(request)).toHaveLength(1);
  await line.getByRole("button", { name: "Save another copy" }).click();
  await expect(line).toContainText("Saved to Notes as");
  expect((await notes(request)).map(n => n.key).sort()).toEqual(["message-7701", "message-7701-2"]);
});

// The guard is saveMessageNote's own: each press below reaches it while
// the first request is held, so without the guard each would post again.
test("a second press while saving makes no second note, for Save and for Save another copy", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 7801, sender: "bob", sender_type: "user", text: "only once please" });
  let release;
  let held = new Promise(resolve => { release = resolve; });
  let posts = 0;
  await page.route(`**/rooms/${room}/notes`, async route => {
    if (route.request().method() !== "POST") return route.continue();
    posts++;
    await held;
    await route.continue();
  });
  const line = row(page, 7801).locator(".notesaved");
  await openMenu(page, 7801);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line).toHaveText("Saving to Notes…");
  await expect.poll(() => posts).toBe(1);
  // The same item again, while the first is on its way: the menu says so,
  // and a press on it posts nothing.
  await openMenu(page, 7801);
  const saving = menu(page).getByRole("menuitem", { name: "✎ Saving to Notes…" });
  await expect(saving).toHaveAttribute("aria-disabled", "true");
  await saving.dispatchEvent("click");
  await page.evaluate(() => { saveMessageNote(7801); saveMessageNote(7801); });
  release();
  await expect(line).toContainText("Saved to Notes");
  expect(posts).toBe(1);
  expect(await notes(request)).toHaveLength(1);

  // Save another copy, pressed twice before the first copy is saved.
  await openMenu(page, 7801);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line.getByRole("button", { name: "Save another copy" })).toBeVisible();
  held = new Promise(resolve => { release = resolve; });
  await line.getByRole("button", { name: "Save another copy" }).click();
  await expect.poll(() => posts).toBe(2);
  await page.evaluate(() => { saveMessageNote(7801, { copy: true }); });
  await openMenu(page, 7801);
  await menu(page).getByRole("menuitem", { name: "✎ Saving to Notes…" }).dispatchEvent("click");
  release();
  await expect(line).toContainText("Saved to Notes");
  expect(posts).toBe(2);
  expect((await notes(request)).map(n => n.key).sort()).toEqual(["message-7801", "message-7801-2"]);
});

test("a save that fails says why and saves nothing", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 7901, sender: "bob", sender_type: "user", text: "will this be saved" });
  const line = row(page, 7901).locator(".notesaved");
  const answer = async (status, body) => {
    await page.unroute(`**/rooms/${room}/notes`);
    await page.route(`**/rooms/${room}/notes`, route => route.request().method() === "POST"
      ? (status ? route.fulfill({ status, body }) : route.abort("failed")) : route.continue());
    await openMenu(page, 7901);
    await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  };
  await answer(0);
  await expect(line).toHaveText("Could not reach the server, so nothing was saved. Try again.");
  await expect(line).toHaveClass(/failed/);
  await answer(403, "this extension is off in this loca: notes (Notes). Its records are kept.");
  await expect(line).toHaveText("Notes are off in this loca, so the message was not saved.");
  await answer(401, "unauthorized");
  await expect(line).toHaveText("You may not write notes in this loca, so the message was not saved.");
  await answer(409, "this loca is closed — read-only");
  await expect(line).toHaveText("This loca is closed and its notes are read-only, so the message was not saved.");
  await answer(413, "length limit exceeded");
  await expect(line).toHaveText("This message is too long for a note, so it was not saved.");
  await answer(503, "could not save note — try again");
  await expect(line).toHaveText("The server could not save the note. Nothing was saved; try again.");
  // An answer meant for programs is never shown as it is.
  await answer(400, "Failed to parse the request body as JSON: title: unexpected end of hex escape");
  await expect(line).toHaveText("The server did not accept this note, so nothing was saved.");
  expect(await notes(request)).toHaveLength(0);
});

test("Save to Notes is not offered with Notes off or in a closed loca; a direct message offers it", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 8101, sender: "bob", sender_type: "user", text: "where can this go" });
  const offered = async () => {
    await openMenu(page, 8101);
    const names = await items(page).allTextContents();
    await page.keyboard.press("Escape");
    return names;
  };
  expect(await offered()).toEqual(["⌖ Pin", "Pin for everyone", "✎ Save to Notes", "Copy text"]);
  // Notes off.
  expect((await request.delete(`/rooms/${room}/extensions/notes`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => page.evaluate(() => extensionOn("notes"))).toBe(false);
  expect(await offered()).toEqual(["⌖ Pin", "Pin for everyone", "Copy text"]);
  expect((await request.put(`/rooms/${room}/extensions/notes`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => page.evaluate(() => extensionOn("notes"))).toBe(true);
  expect(await offered()).toEqual(["⌖ Pin", "Pin for everyone", "✎ Save to Notes", "Copy text"]);
  // A closed loca: nobody can write its notes, nor change its pin for everyone.
  expect((await request.put(`/rooms/${room}/settings`, { headers: MASTER, data: { archived: true } })).ok()).toBeTruthy();
  await page.evaluate(() => fetchSettings());
  await expect.poll(() => page.evaluate(() => !!state.settings?.archived)).toBe(true);
  expect(await offered()).toEqual(["⌖ Pin", "Copy text"]);

  // A direct message has Notes, its one extension.
  const peer = `peer-${Date.now().toString(36)}`;
  expect((await request.post("/members", { headers: MASTER, data: { name: peer, kind: "agent" } })).ok()).toBeTruthy();
  await finished(page, name => openDm(name), peer);
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
  const dm = await page.evaluate(() => state.room);
  await say(page, { id: 8102, room: dm, sender: peer, sender_type: "agent", text: "said in private" });
  await openMenu(page, 8102);
  await expect(items(page)).toHaveText(["⌖ Pin", "▶ Listen", "✎ Save to Notes", "Copy text"]);
});

test("a title is cut between whole characters, so a message of emoji saves", async ({ page, request }) => {
  await signIn(page, request);
  const family = "👨‍👩‍👧";
  await say(page, { id: 9001, sender: "bob", sender_type: "user", text: "a" + "😀".repeat(40) });
  await say(page, { id: 9002, sender: "bob", sender_type: "user", text: family.repeat(70) });
  for (const id of [9001, 9002]) {
    await openMenu(page, id);
    await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
    await expect(row(page, id).locator(".notesaved")).toContainText("Saved to Notes as");
  }
  const titles = Object.fromEntries((await notes(request)).map(n => [n.key, n.title]));
  expect(titles["message-9001"]).toBe("a" + "😀".repeat(40));
  expect(titles["message-9002"]).toBe(family.repeat(60) + "…");
});

test("Save to Notes says why when Notes went off or the loca closed after the menu opened", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 9101, sender: "bob", sender_type: "user", text: "keep me" });
  const line = row(page, 9101).locator(".notesaved");
  let posts = 0;
  page.on("request", req => { if (req.method() === "POST" && req.url().endsWith(`/rooms/${room}/notes`)) posts++; });
  await openMenu(page, 9101);
  expect((await request.delete(`/rooms/${room}/extensions/notes`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => page.evaluate(() => extensionOn("notes"))).toBe(false);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line).toHaveText("Notes are off in this loca, so the message was not saved.");
  await expect(line).toHaveClass(/failed/);

  // Save another copy, pressed after the loca was closed.
  expect((await request.put(`/rooms/${room}/extensions/notes`, { headers: MASTER })).ok()).toBeTruthy();
  await expect.poll(() => page.evaluate(() => extensionOn("notes"))).toBe(true);
  await openMenu(page, 9101);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line).toContainText("Saved to Notes");
  await openMenu(page, 9101);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line.getByRole("button", { name: "Save another copy" })).toBeVisible();
  expect((await request.put(`/rooms/${room}/settings`, { headers: MASTER, data: { archived: true } })).ok()).toBeTruthy();
  await page.evaluate(() => fetchSettings());
  await expect.poll(() => page.evaluate(() => !!state.settings?.archived)).toBe(true);
  await line.getByRole("button", { name: "Save another copy" }).click();
  await expect(line).toHaveText("This loca is closed and its notes are read-only, so the message was not saved.");
  expect(posts).toBe(1);
});

test("the note keeps the address, the message answered and the attachments; its title is plain text", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 9201, sender: "bob", sender_type: "user", text: "Which build is it?" });
  await say(page, {
    id: 9202, sender: "alice", sender_type: "agent", target: "carol", reply_to: 9201, ts: Date.UTC(2026, 0, 5, 9, 7),
    text: "## The **fix** is <b>in</b> build 42",
    attachments: [{ id: "att-1", name: "build-42.log", mime: "text/plain", size: 120 }],
  });
  await openMenu(page, 9202);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(row(page, 9202).locator(".notesaved")).toContainText("Saved to Notes");
  const [note] = await notes(request);
  expect(note.title).toBe("The fix is in build 42");
  expect(note.body).toBe([
    "From @alice · 5 Jan 2026, 09:07 UTC\nIn reply to @bob",
    "@carol ## The **fix** is <b>in</b> build 42",
    "Attachments:\n- `build-42.log` (attachment)",
  ].join("\n\n"));
});

test("a message with markup and script saves as text and runs nothing, in the chat or the note", async ({ page, request }) => {
  await signIn(page, request);
  const text = `<script>window.pwned = 1</script><img src="x" onerror="window.pwned = 2"> look`;
  await say(page, { id: 9301, sender: "bob", sender_type: "user", text });
  await openMenu(page, 9301);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  const line = row(page, 9301).locator(".notesaved");
  // Tags leave the title; what was between them stays, as text.
  await expect(line).toContainText("Saved to Notes as “window.pwned = 1 look”.");
  await expect(line.locator("img, script")).toHaveCount(0);
  const [note] = await notes(request);
  expect(note.title).toBe("window.pwned = 1 look");
  expect(note.body.endsWith(`\n\n${text}`)).toBe(true);
  await line.getByRole("button", { name: "Open note" }).click();
  await expect.poll(() => page.evaluate(() => state.tab)).toBe("notes");
  await expect(page.locator("#noteList .notecard img, #noteList .notecard script")).toHaveCount(0);
  expect(await page.evaluate(() => window.pwned)).toBeUndefined();
});

test("a note someone keyed like a message's is left alone; the save goes beside it", async ({ page, request }) => {
  await signIn(page, request);
  // A person's own note, under a key that looks like a message's.
  expect(await page.evaluate(room => postNote(room, {
    key: "message-9401", title: "Unrelated plan", body: "our own plan", by: state.name, by_type: "user", can_write: [],
  }).then(r => r.ok), room)).toBe(true);
  await say(page, { id: 9401, sender: "bob", sender_type: "user", text: "the actual message" });
  const line = row(page, 9401).locator(".notesaved");
  await openMenu(page, 9401);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line).toContainText("Saved to Notes as “the actual message”.");
  const byKey = Object.fromEntries((await notes(request)).map(n => [n.key, n]));
  expect(byKey["message-9401"].body).toBe("our own plan");
  expect(byKey["message-9401-2"].title).toBe("the actual message");
  // Again: the note this action made is found, and opens.
  await openMenu(page, 9401);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(line).toContainText("Already in Notes as “the actual message”.");
  await line.getByRole("button", { name: "Open note" }).click();
  await expect(page.locator("#noteList .notecard", { has: page.locator(".nkey", { hasText: "message-9401-2" }) })).toBeFocused();
  expect(await notes(request)).toHaveLength(2);
});

test("an open menu closes when the feed is drawn again, and focus is not lost", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 9501, sender: "bob", sender_type: "user", text: "rename me" });
  // A rename redraws the feed (socket.js onRelabelled): focus returns to
  // the message's ⋯, drawn again.
  await more(page, 9501).focus();
  await page.keyboard.press("Enter");
  await expect(items(page).nth(0)).toBeFocused();
  await page.evaluate(() => onFrame({ t: "relabelled", to: "robert", ids: [9501], reply_ids: [] }));
  await expect(menu(page)).toHaveCount(0);
  await expect(more(page, 9501)).toBeFocused();
  await expect(more(page, 9501)).toHaveAttribute("aria-expanded", "false");
  await expect(row(page, 9501)).toContainText("robert");
  // The keyboard works on: the menu opens again from there.
  await page.keyboard.press("Enter");
  await expect(items(page).nth(0)).toBeFocused();
  // The feed cleared, nothing drawn again: at the door, where nothing can
  // be written, the feed itself.
  await expect(page.locator("#msg")).toBeDisabled();
  await page.evaluate(() => { $("feed").innerHTML = ""; });
  await expect(menu(page)).toHaveCount(0);
  await expect(page.locator("#feed")).toBeFocused();
  // Seated, the message box.
  await page.locator("#doorTakeSeat").click();
  await expect(page.locator("#msg")).toBeEnabled();
  await say(page, { id: 9502, sender: "bob", sender_type: "user", text: "and again" });
  await more(page, 9502).focus();
  await page.keyboard.press("Enter");
  await expect(items(page).nth(0)).toBeFocused();
  await page.evaluate(() => { $("feed").innerHTML = ""; });
  await expect(menu(page)).toHaveCount(0);
  await expect(page.locator("#msg")).toBeFocused();
});

test("a saved note that changed since is not called the same, and nothing is saved until one chooses", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 9601, sender: "bob", sender_type: "user", text: "edit me later" });
  await say(page, { id: 9602, sender: "bob", sender_type: "user", text: "rename my writer" });
  const save = async id => {
    await openMenu(page, id);
    await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  };
  for (const id of [9601, 9602]) {
    await save(id);
    await expect(row(page, id).locator(".notesaved")).toContainText("Saved to Notes");
  }
  // Someone edits the first note.
  const note = (await notes(request)).find(n => n.key === "message-9601");
  expect(await page.evaluate(({ room, note }) => fetch(`${serverBase()}/rooms/${room}/notes/${note.key}`, {
    method: "PUT", headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ by: state.name, by_type: "user", body: note.body + "\n\nand a comment" }),
  }).then(r => r.ok), { room, note })).toBe(true);
  // The second message's writer is renamed.
  await page.evaluate(() => onFrame({ t: "relabelled", to: "robert", ids: [9602], reply_ids: [] }));
  await expect(row(page, 9602)).toContainText("robert");
  for (const id of [9601, 9602]) {
    await save(id);
    const line = row(page, id).locator(".notesaved");
    await expect(line).toContainText("A note from this message exists (changed since).");
    await expect(line.getByRole("button", { name: "Open note" })).toBeVisible();
    await expect(line.getByRole("button", { name: "Save another copy" })).toBeVisible();
  }
  expect((await notes(request)).map(n => n.key).sort()).toEqual(["message-9601", "message-9602"]);
  // The person chooses a copy: then one is saved.
  await row(page, 9601).locator(".notesaved").getByRole("button", { name: "Save another copy" }).click();
  await expect(row(page, 9601).locator(".notesaved")).toContainText("Saved to Notes");
  expect((await notes(request)).map(n => n.key).sort()).toEqual(["message-9601", "message-9601-2", "message-9602"]);
});

test("an attachment's name is one line of plain text in the note", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, {
    id: 9701, sender: "bob", sender_type: "user", text: "see the file",
    attachments: [{ id: "att-2", name: "report\n# Heading\n- [x](javascript:alert(1)) `tick`.txt", mime: "text/plain", size: 9 }],
  });
  await openMenu(page, 9701);
  await menu(page).getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(row(page, 9701).locator(".notesaved")).toContainText("Saved to Notes");
  const [note] = await notes(request);
  expect(note.body.endsWith("Attachments:\n- `report # Heading - [x](javascript:alert(1)) 'tick'.txt` (attachment)")).toBe(true);
  await row(page, 9701).locator(".notesaved").getByRole("button", { name: "Open note" }).click();
  const card = page.locator("#noteList .notecard", { has: page.locator(".nkey", { hasText: "message-9701" }) });
  await expect(card).toBeFocused();
  await expect(card.locator(".nbody h1, .nbody h2, .nbody a")).toHaveCount(0);
  await expect(card.locator(".nbody code")).toContainText("report # Heading");
});

test("new messages and a reaction arriving leave an open menu open, with focus on its item", async ({ page, request }) => {
  await signIn(page, request);
  await say(page, { id: 9801, sender: "bob", sender_type: "user", text: "keep the menu open" });
  await more(page, 9801).focus();
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowDown");
  const focused = items(page).nth(1);
  await expect(focused).toBeFocused();
  await page.evaluate(() => {
    onFrame({ t: "msg", message: { id: 9802, sender: "alice", sender_type: "agent", text: "a new word", ts: Date.now() } });
    onFrame({ t: "reaction", reaction: { message_id: 9801, emoji: locaReactionSet[0], actors: ["alice"], owner: "bob", reactor: "alice" } });
  });
  await expect(row(page, 9802)).toBeVisible();
  await expect(row(page, 9801).locator(".reactionchip")).toHaveCount(1);
  await expect(menu(page)).toHaveCount(1);
  await expect(focused).toBeFocused();
  await expect(more(page, 9801)).toHaveAttribute("aria-expanded", "true");
});

test("a message quoted elsewhere is one line of its words: no Markdown marks, cut at the end of a word", async ({ page, request }) => {
  await signIn(page, request);
  const poll = "Poll: Which morning suits the harvest in the `north` field?\n1. Monday\n2. Tuesday\nOne choice · names shown";
  await say(page, { id: 9501, sender: "ada", sender_type: "user", text: poll });
  await say(page, { id: 9502, sender: "kerem", sender_type: "user", text: "Tuesday", reply_to: 9501 });
  await say(page, { id: 9503, sender: "lale", sender_type: "user", text: "## See **the plan**\n- `docs/*.md` and [the map](https://example.test/a)", reply_to: 9502 });
  await say(page, { id: 9504, sender: "ada", sender_type: "user", text: "agreed", reply_to: 9503 });

  const quote = id => row(page, id).locator(".quote");
  await expect(quote(9502)).toHaveText("↩ ada: Poll: Which morning suits the harvest in the north field? 1. Monday…");
  await expect(quote(9504)).toHaveText("↩ lale: See the plan docs/*.md and the map");
  await row(page, 9501).hover();
  await row(page, 9501).locator("[data-reply]").click();
  await expect(page.locator("#replyText")).toHaveText("↩ replying to ada: Poll: Which morning suits the harvest in the north field…");
  // In the thread: the answer to an answer quotes it, the same words.
  await page.evaluate(() => openThread(9501));
  await expect(page.locator('#threadPanel [data-thread-msg="9504"] .threadquote')).toHaveText("↩ lale: See the plan docs/*.md and the map");

  // What is typed that is no mark stays; a mark never eats the words.
  const lines = await page.evaluate(() => [
    "2 * 3 and snake_case_name", "```js\nlet a = 1;\n```", "***", "", null, "#### Deep ~~old~~ new ![sketch](https://example.test/s.png)",
    "x".repeat(90), "a" + "😀".repeat(80), "<img src=x onerror=alert(1)> hello", "[no](javascript:alert(1)) link", "1. one\n2. two",
    "> the north field\n> is dry", "2. Tuesday", "4) north field\n5) south", "1. one\n\n2. two\n\n3. three", "2026. year", "05550001122. a number",
  ].map(text => messageExcerpt(text, 40)));
  expect(lines).toEqual([
    "2 * 3 and snake_case_name", "let a = 1;", "***", "", "", "Deep old new sketch",
    "x".repeat(40) + "…", "a" + "😀".repeat(39) + "…", "<img src=x onerror=alert(1)> hello", "[no](javascript:alert(1)) link", "1. one 2. two",
    "the north field is dry", "2. Tuesday", "4. north field 5. south", "1. one 2. two 3. three", "2026. year", "05550001122. a number",
  ]);
  // The title of a note saved from a message is made of the same words.
  expect(await page.evaluate(() => ["> the north field\n> is dry", "2. Tuesday"].map(text => messageNoteTitle({ text, sender: "ada" }))))
    .toEqual(["the north field is dry", "2. Tuesday"]);
  // Words that came cut lose the piece of a word and the mark left open.
  expect(await page.evaluate(() => ["Read `docs/start.md` before the **harvest beg", "Read `docs/sta", "See [the plan](https://exam", "Look again at the long list of names, [the pl"]
    .map(text => messageExcerpt(text, 48, true)))).toEqual(["Read docs/start.md before the harvest…", "Read docs/sta…", "See the plan…", "Look again at the long list of names, the…"]);
  // A long message costs a quote no more than a short one's.
  expect(await page.evaluate(() => { const at = performance.now(); messageExcerpt("[(*`_".repeat(13000), 70); return performance.now() - at; })).toBeLessThan(200);
});
