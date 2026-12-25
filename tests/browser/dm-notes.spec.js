const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");
const { finished } = require("./support/finished");

// A direct message's Notes: its one extension, always on. Its two people
// see the Notes tab beside Chat and Files, write notes alike and see each
// other's change live; the tab says when the notes are loading, could not be
// read, or are read-only (the Master closed the conversation, or the other
// side left the Building).

const MASTER = { "x-admin-token": "MASTER" };
// Screenshots go to this test's own output directory (test-results/).
const shot = name => test.info().outputPath(name);
const HOSTILE = `<img src=x onerror="window.__pwned=1">`;

// A name no earlier run on the same server has used.
const tagOf = () => `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

async function rankSession(request, name) {
  if (name === "MASTER") {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  }
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function openAs(browser, info, name, viewport = { width: 1280, height: 860 }, options = {}) {
  const page = await browser.newPage({ viewport, ...options });
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  return page;
}

async function openLoca(page, room) {
  await page.evaluate((room) => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
}

async function openConversation(page, peer) {
  await finished(page, (peer) => openDm(peer), peer);
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return page.evaluate(() => state.room);
}

const visibleTabs = page => page.locator(".tabs [role=tab]:visible").allTextContents();
const cardOf = (page, key) => page.locator("#noteList .notecard", { has: page.locator(".nkey", { hasText: key }) });

async function writeNote(request, session, room, note) {
  const r = await request.post(`/rooms/${encodeURIComponent(room)}/notes`, {
    headers: { "x-session-token": session }, data: { by: "x", ...note },
  });
  expect(r.status(), await r.text()).toBe(201);
}

test("a direct message keeps Notes for its two people: shown beside Chat and Files, written alike, seen live", async ({ browser, request }) => {
  // Three pages, a reload and some 150 steps, each awaited by its own
  // expectation: about 10 s in a passing gate, 30 s in a loaded one. This is
  // the budget of the whole walk, not a wait of any one step.
  test.setTimeout(60_000);
  const tag = tagOf();
  const a = `notes-dm-a-${tag}`, b = `notes-dm-b-${tag}`, loca = `notes-dm-loca-${tag}`;
  await provisionRooms(request, [loca]);
  const aInfo = await rankSession(request, a);
  const bInfo = await rankSession(request, b);
  const master = await rankSession(request, "MASTER");
  await writeNote(request, master.session_token, loca, { key: "loca-only", body: "the loca's" });

  const page = await openAs(browser, aInfo, a);
  await openLoca(page, loca);
  // The order a loca shows its tabs in: the conversation keeps it.
  await expect.poll(() => visibleTabs(page)).toContain("Notes");
  const locaOrder = await visibleTabs(page);
  await page.locator("#tabNotes").click();
  await expect(cardOf(page, "loca-only")).toBeVisible();

  // From a loca's open Notes into the conversation: Notes stays open and
  // shows the conversation's (none yet), nothing of the loca's. What was
  // typed into the loca's New note form does not come along, and the loca's
  // words go before the conversation's settings arrive.
  await page.fill("#nnKey", "typed-in-the-loca");
  const opened = await request.post("/birebirs", {
    headers: { "x-session-token": aInfo.session_token }, data: { name: b },
  });
  expect(opened.ok()).toBeTruthy();
  const dmRoom = (await opened.json()).birebir.room;
  await page.evaluate(() => fetchDms());
  // What the tab shows the moment the conversation opens, before any of its
  // settings or notes are read.
  const atOnce = await page.evaluate((room) => {
    joinRoom(room);
    return {
      intro: $("notesIntro").textContent,
      formHidden: $("notesCreate").classList.contains("hidden"),
      list: $("noteList").textContent,
      key: $("nnKey").value,
    };
  }, dmRoom);
  expect(atOnce.intro).toContain("Only the two of you");
  expect(atOnce.formHidden).toBe(true);
  expect(atOnce.list).toBe("Loading notes…");
  expect(atOnce.key).toBe("");
  const room = await openConversation(page, b);
  expect(room).toBe(dmRoom);
  const order = locaOrder.filter(name => ["Chat", "Files", "Notes"].includes(name));
  expect(order).toEqual(["Chat", "Files", "Notes"]);
  await expect.poll(() => visibleTabs(page)).toEqual(order);
  await expect(page.locator("#tabNotes")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#notesPanel")).toBeVisible();
  await expect(page.locator("#noteList")).toHaveText("No notes yet. Create one below.");
  expect(await page.locator("#notesPanel").textContent()).not.toContain("loca-only");
  await expect(page.locator("#notesIntro")).toContainText("Only the two of you read and edit them");
  // A note there names no writers: no field for them.
  await expect(page.locator("#nnWrite")).toBeHidden();
  await expect(page.locator("#nnWriteHint")).toBeHidden();
  await expect(page.locator("#dmBar")).toBeHidden();

  const other = await openAs(browser, bInfo, b);
  expect(await openConversation(other, a)).toBe(room);
  await other.locator("#tabNotes").click();
  await expect(other.locator("#noteList")).toHaveText("No notes yet. Create one below.");

  // a writes one; b sees it arrive.
  await page.fill("#nnKey", "plan");
  await page.fill("#nnTitle", "The plan");
  await page.fill("#nnBody", "first draft");
  await page.locator("#nnCreate").click();
  await expect(cardOf(other, "plan")).toContainText("first draft");
  await expect(cardOf(other, "plan").locator(".nmeta")).toContainText(a);
  await expect(cardOf(other, "plan").locator(".nwrite")).toHaveCount(0);

  // b edits a's note; a sees the change.
  await cardOf(other, "plan").locator("[data-edit]").click();
  await other.fill("#ed-body", "second draft");
  await expect(other.locator("#ed-write")).toHaveCount(0);
  await other.locator("[data-save=plan]").click();
  await expect(cardOf(page, "plan")).toContainText("second draft");
  await expect(cardOf(page, "plan").locator(".nmeta")).toContainText(b);

  // A name written by the other side stays text.
  await writeNote(request, bInfo.session_token, room, { key: "hostile", title: HOSTILE, body: "x" });
  await expect(cardOf(page, "hostile").locator(".ntitle")).toHaveText(HOSTILE);
  expect(await page.evaluate(() => window.__pwned)).toBeUndefined();
  await expect(cardOf(other, "hostile")).toBeVisible();

  // a deletes b's; it leaves b's list as it happens.
  page.once("dialog", dialog => dialog.accept());
  await cardOf(page, "hostile").locator("[data-del]").click();
  await expect(cardOf(page, "hostile")).toHaveCount(0);
  await expect(cardOf(other, "hostile")).toHaveCount(0);
  await page.screenshot({ path: shot("dm-notes-desktop.png") });

  // Save to Notes on a message of the conversation writes one of its notes.
  const said = await request.post(`/rooms/${room}/messages`, {
    headers: { "x-session-token": bInfo.session_token },
    data: { sender: "x", sender_type: "user", text: "meet at noon by the kiln" },
  });
  expect(said.status(), await said.text()).toBe(201);
  const messageId = (await said.json()).id;
  await page.locator("#tabChat").click();
  const message = page.locator(`#feed .row[data-id="${messageId}"]`);
  await message.hover();
  await message.locator("[data-msg-more]").click();
  await page.locator("#msgMenu").getByRole("menuitem", { name: "✎ Save to Notes" }).click();
  await expect(message.locator(".notesaved")).toContainText("Saved to Notes");
  await expect(cardOf(other, `message-${messageId}`)).toContainText("meet at noon by the kiln");
  await page.locator("#tabNotes").click();
  await expect(cardOf(page, `message-${messageId}`)).toBeVisible();

  // Loading is said while the list is read, and a failed read says so.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  const listUrl = new RegExp(`/rooms/${room}/notes$`);
  await page.route(listUrl, async route => { await held; await route.continue(); });
  await openLoca(page, loca);
  await expect(cardOf(page, "loca-only")).toBeVisible();
  await finished(page, (peer) => openDm(peer), b);
  await expect(page.locator("#noteList")).toHaveText("Loading notes…");
  release();
  await expect(cardOf(page, "plan")).toContainText("second draft");
  await page.unroute(listUrl);
  await page.route(listUrl, route => route.fulfill({ status: 503, body: "busy" }));
  await openLoca(page, loca);
  await expect(cardOf(page, "loca-only")).toBeVisible();
  await finished(page, (peer) => openDm(peer), b);
  await expect(page.locator("#noteList")).toHaveText("The notes of this conversation could not be read. Refresh to try again.");
  await page.unroute(listUrl);
  await page.evaluate(() => fetchNotes());
  await expect(cardOf(page, "plan")).toBeVisible();
  await expect(page.locator("#notesError")).toBeHidden();

  // The Master closes it: read-only for both, said in the tab; reopened,
  // writable again.
  const close = archived => request.post(`/building/birebirs/${room}/close`, {
    headers: { "x-session-token": master.session_token }, data: { archived },
  });
  // b is editing when it closes: the editor and its draft stay, Save waits.
  await cardOf(other, "plan").locator("[data-edit]").click();
  await other.fill("#ed-body", "b's unsaved words");
  expect((await close(true)).ok()).toBeTruthy();
  for (const p of [page, other]) {
    await expect(p.locator("#notesReadOnly")).toHaveText("This conversation is closed: its notes are read-only.");
    await expect(p.locator("#notesCreate")).toBeHidden();
    await expect(p.locator("#notesNewJump")).toBeHidden();
  }
  await expect(cardOf(page, "plan").locator("[data-edit]")).toHaveCount(0);
  await expect(cardOf(page, "plan").locator("[data-del]")).toHaveCount(0);
  await expect(cardOf(page, "plan").locator("[data-hist]")).toBeVisible();
  await expect(other.locator("#ed-body")).toHaveValue("b's unsaved words");
  await expect(other.locator("[data-save=plan]")).toBeDisabled();
  await page.screenshot({ path: shot("dm-notes-closed-desktop.png") });
  expect((await close(false)).ok()).toBeTruthy();
  await expect(page.locator("#notesReadOnly")).toBeHidden();
  await expect(page.locator("#notesCreate")).toBeVisible();
  await expect(cardOf(page, "plan").locator("[data-edit]")).toBeVisible();
  await expect(other.locator("#ed-body")).toHaveValue("b's unsaved words");
  await expect(other.locator("[data-save=plan]")).toBeEnabled();
  await other.locator("[data-cancel]").click();

  // After a reload the New note form names the person who writes, not a role.
  await page.reload();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await openConversation(page, b);
  await page.locator("#tabNotes").click();
  await expect(cardOf(page, "plan")).toBeVisible();
  await expect(page.locator("#nnYou")).toHaveText(a);

  // On a phone (390 px): the strip fits, the notes fit without sideways
  // scroll.
  const phone = await openAs(browser, aInfo, a, { width: 390, height: 844 }, { hasTouch: true });
  await openConversation(phone, b);
  await phone.locator("#tabNotes").tap();
  await expect.poll(() => visibleTabs(phone)).toEqual(order);
  await expect(phone.locator("#tabNotes")).toBeInViewport();
  await expect(cardOf(phone, "plan")).toContainText("second draft");
  expect(await phone.evaluate(() => {
    const panel = document.querySelector("#notesPanel");
    return panel.scrollWidth <= panel.clientWidth;
  })).toBe(true);
  await phone.screenshot({ path: shot("dm-notes-phone.png"), animations: "disabled" });
  await phone.close();
  await other.close();
  await page.close();
});

// A closed conversation offers no New note form: words whose note is gone
// stay on a card there, to read and copy, and move only once it is open again.
test("words for a note deleted in a conversation that was closed stay in sight", async ({ browser, request }) => {
  const tag = tagOf();
  const a = `notes-dm-c-${tag}`, b = `notes-dm-d-${tag}`;
  const aInfo = await rankSession(request, a);
  const bInfo = await rankSession(request, b);
  const master = await rankSession(request, "MASTER");
  const opened = await request.post("/birebirs", { headers: { "x-session-token": aInfo.session_token }, data: { name: b } });
  expect(opened.ok()).toBeTruthy();
  const page = await openAs(browser, aInfo, a);
  const room = await openConversation(page, b);
  await writeNote(request, bInfo.session_token, room, { key: "plan", body: "original" });
  await page.locator("#tabNotes").click();
  await cardOf(page, "plan").locator("[data-edit]").click();
  await page.fill("#ed-body", "a's unsaved words");
  // The page does not hear of the delete, only that the conversation closes.
  await page.evaluate(() => {
    const heard = window.onFrame;
    window.onFrame = frame => { if (!String(frame.cmd).startsWith("note-deleted:")) heard(frame); };
  });
  expect((await request.delete(`/rooms/${encodeURIComponent(room)}/notes/plan`, { headers: { "x-session-token": bInfo.session_token } })).status()).toBe(204);
  const close = archived => request.post(`/building/birebirs/${room}/close`, {
    headers: { "x-session-token": master.session_token }, data: { archived },
  });
  expect((await close(true)).ok()).toBeTruthy();
  await expect(page.locator("#notesReadOnly")).toBeVisible();
  await page.evaluate(() => fetchNotes());
  const kept = page.locator(".gonedraft textarea");
  await expect(kept).toBeVisible();
  await expect(kept).toHaveValue("a's unsaved words");
  await kept.focus();
  await page.keyboard.press("Control+A");
  expect(await kept.evaluate(box => box.value.slice(box.selectionStart, box.selectionEnd))).toBe("a's unsaved words");
  await expect(page.locator("#nnBody")).toHaveValue("");
  await expect(page.locator("[data-gone-move]")).toHaveCount(0);
  await expect(page.locator("[data-gone-drop]")).toBeVisible();
  // Open again: the card offers the form, which is there now.
  expect((await close(false)).ok()).toBeTruthy();
  await expect(page.locator("#notesCreate")).toBeVisible();
  await page.locator("[data-gone-move]").click();
  await expect(page.locator("#nnBody")).toHaveValue("a's unsaved words");
  await page.close();
});

test("a direct message whose other side left the Building keeps its notes read-only", async ({ browser, request }) => {
  const tag = tagOf();
  const a = `notes-gone-a-${tag}`, peer = `notes-gone-b-${tag}`;
  const aInfo = await rankSession(request, a);
  const admitted = await request.post("/members", { headers: MASTER, data: { name: peer, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  const page = await openAs(browser, aInfo, a);
  const room = await openConversation(page, peer);
  await writeNote(request, aInfo.session_token, room, { key: "kept", body: "still here" });
  await page.locator("#tabNotes").click();
  await expect(cardOf(page, "kept")).toBeVisible();
  await expect(page.locator("#notesReadOnly")).toBeHidden();

  const members = await (await request.get("/members", { headers: MASTER })).json();
  const id = members.find(m => m.name === peer).id;
  expect((await request.delete(`/members/${id}`, { headers: MASTER })).ok()).toBeTruthy();
  await page.evaluate(() => fetchDms());
  await expect(page.locator("#notesReadOnly")).toHaveText("The other person is no longer a member here: these notes are read-only.");
  await expect(page.locator("#notesCreate")).toBeHidden();
  await expect(cardOf(page, "kept")).toContainText("still here");
  await expect(cardOf(page, "kept").locator("[data-edit]")).toHaveCount(0);
  await page.close();
});
