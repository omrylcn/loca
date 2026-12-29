const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

// A member of `room` with an invite, seated on this page without loading it
// again (a second person on the same tab comes in this way).
async function seat(page, request, room, name) {
  const admin = { "x-admin-token": "MASTER" };
  expect((await request.post("/members", { headers: admin, data: { name, kind: "user" } })).ok()).toBeTruthy();
  const invite = await (await request.post(`/rooms/${room}/invites`, { headers: admin, data: { name } })).json();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": invite.token }, data: { name, kind: "user", loca: room },
  })).json();
  await page.evaluate(({ room, name, token }) => {
    state.name = name; state.session = token; state.authStatus = "authenticated";
    state.adminSession = false; state.roomToken = "";
    document.body.classList.remove("locked");
    joinRoom(room);
  }, { room, name, token: session.session_token });
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  // The seated socket's first frame is `memory` (this loca has none archived).
  await expect.poll(() => page.evaluate(() => state.memoryStatus)).toBe("absent");
  return { "x-session-token": session.session_token };
}

async function ownerRoom(page, request, suffix) {
  const room = `review-${suffix}`;
  await provisionRooms(request, [room]);
  const admin = { "x-admin-token": "MASTER" };
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  const headers = await seat(page, request, room, `owner-${suffix}`);
  return { room, headers, admin };
}

// The Master by a pairing session, in the first of `rooms`; it may enter each.
async function masterIn(page, request, rooms) {
  await provisionRooms(request, rooms);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: { "x-admin-token": "MASTER" } })).json();
  const session = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.evaluate(({ room, token, name }) => {
    state.name = name; state.session = token; state.authStatus = "authenticated";
    state.adminSession = true; state.roomToken = "";
    document.body.classList.remove("locked");
    joinRoom(room);
  }, { room: rooms[0], token: session.session_token, name: session.name });
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  return { "x-session-token": session.session_token };
}

async function enter(page, room) {
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(room);
  await expect.poll(() => page.evaluate(() => notesLoad.room === state.room && notesLoad.status)).toBe("ready");
}

test("switching note editors does not transfer the previous note draft", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "edit-switch");
  for (const key of ["first", "second"]) {
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key, body: `${key} original`, by: "ignored" } })).ok()).toBeTruthy();
  }
  await page.locator("#tabNotes").click();
  await expect(page.locator('[data-edit="first"]')).toBeVisible();
  await page.locator('[data-edit="first"]').click();
  await page.locator("#ed-body").fill("first unsaved");
  await page.locator('[data-edit="second"]').click();
  await expect(page.locator("#ed-body")).toHaveValue("second original");
  await page.locator('[data-edit="first"]').click();
  await expect(page.locator("#ed-body")).toHaveValue("first unsaved");
});

// The number stands left of the words; the card cuts what leaves its edge.
test("a list number of three digits or more is drawn whole, in a message and on a Note card", async ({ page, request }) => {
  const t = `wide-${Date.now().toString(36)}`;
  const { room, headers } = await ownerRoom(page, request, t);
  const body = "2026. the year of the north field\n\n99. plums\n100. pears\n\n2. Tuesday\n\nthen\n\n88. figs";
  expect((await request.post(`/rooms/${room}/messages`, { headers, data: { sender: `owner-${t}`, sender_type: "user", text: body } })).ok()).toBeTruthy();
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "years", body, by: "ignored" } })).ok()).toBeTruthy();
  // The space between the edge of the box and the words, less the number's width.
  const spare = (box) => box.locator("ol").evaluateAll(lists => lists.map(list => {
    const words = document.createRange();
    words.selectNodeContents(list.lastElementChild);
    const typed = document.createElement("span");
    typed.textContent = `${list.start + list.children.length - 1}.`;
    typed.style.cssText = "position:absolute;visibility:hidden";
    list.parentElement.append(typed);
    const room = words.getClientRects()[0].left - list.parentElement.getBoundingClientRect().left;
    const wide = typed.getBoundingClientRect().width;
    typed.remove();
    return Math.round(room - wide);
  }));
  for (const size of [{ width: 1280, height: 800 }, { width: 320, height: 700 }]) {
    await page.setViewportSize(size);
    await page.evaluate(() => switchTab("chat"));
    const message = page.locator("#feed .row[data-id] .chatmarkdown", { hasText: "north field" });
    await expect(message.locator("ol")).toHaveCount(4);
    await expect(message).toBeVisible();
    for (const left of await spare(message)) expect(left).toBeGreaterThanOrEqual(0);
    await page.evaluate(() => switchTab("notes"));
    const card = page.locator("#noteList .nbody", { hasText: "north field" });
    await expect(card).toBeVisible();
    await expect(card.locator("ol")).toHaveCount(4);
    // The mark's own gap to the words; a card cuts what is short of it.
    for (const left of await spare(card)) expect(left).toBeGreaterThanOrEqual(4);
  }
});

test("a pinned message keeps the whole of a long list number in view", async ({ page, request }) => {
  const t = `pin-${Date.now().toString(36)}`;
  const { room, headers } = await ownerRoom(page, request, t);
  expect((await request.post(`/rooms/${room}/messages`, { headers, data: { sender: `owner-${t}`, sender_type: "user", text: "20261225. the day of the north field" } })).ok()).toBeTruthy();
  const row = page.locator("#feed .row[data-id]", { hasText: "north field" });
  await expect(row).toBeVisible();
  await row.hover();
  await row.locator("[data-msg-more]").click();
  await page.getByRole("menuitem", { name: /^Pin / }).click();
  const list = page.locator("#pinnedBar .pintext ol");
  await expect(list).toBeVisible();
  // Inside its box the number belongs to the line, and nothing cuts it.
  const inside = await list.evaluate(ol => [getComputedStyle(ol).listStylePosition, ol.getBoundingClientRect().left >= ol.closest(".pintext").getBoundingClientRect().left]);
  expect(inside).toEqual(["inside", true]);
});

test("archived room rejects note save without destroying the typed draft", async ({ page, request }) => {
  const { room, headers, admin } = await ownerRoom(page, request, "note");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "Plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("UNSAVED NOTE DRAFT");
  expect((await request.put(`/rooms/${room}/settings`, { headers: admin, data: { archived: true } })).ok()).toBeTruthy();
  await page.locator('[data-save="plan"]').click();
  await expect(page.locator("#notesError")).toContainText("read-only");
  await expect(page.locator("#ed-body")).toHaveValue("UNSAVED NOTE DRAFT");
});

test("a refused note delete keeps the note on screen and says why", async ({ page, request }) => {
  const { room, headers, admin } = await ownerRoom(page, request, "note-delete");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "runbook", title: "Runbook", body: "still here", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await expect(page.locator('[data-del="runbook"]')).toBeVisible();
  page.on("dialog", dialog => dialog.accept());
  expect((await request.put(`/rooms/${room}/settings`, { headers: admin, data: { archived: true } })).ok()).toBeTruthy();
  await page.locator('[data-del="runbook"]').click();
  await expect(page.locator("#notesError")).toContainText("read-only");
  await expect(page.locator('[data-del="runbook"]')).toBeVisible();
  expect((await request.get(`/rooms/${room}/notes/runbook`, { headers })).ok()).toBeTruthy();
  // Open again, the same Delete removes the note and clears the refusal.
  expect((await request.put(`/rooms/${room}/settings`, { headers: admin, data: { archived: false } })).ok()).toBeTruthy();
  await page.locator('[data-del="runbook"]').click();
  await expect(page.locator('[data-del="runbook"]')).toHaveCount(0);
  await expect(page.locator("#notesError")).toBeHidden();
  expect((await request.get(`/rooms/${room}/notes/runbook`, { headers })).status()).toBe(404);
});

test("a note someone else deleted reads as deleted and keeps what was typed", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "note-gone");
  for (const key of ["plan", "runbook"]) {
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key, title: key, body: `${key} original`, by: "ignored" } })).ok()).toBeTruthy();
  }
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("MY UNSAVED WORDS");
  // This page misses the deletes (a socket that was away), as after a sleep.
  await page.evaluate(() => { window.onFrame = () => {}; });
  for (const key of ["plan", "runbook"]) {
    expect((await request.delete(`/rooms/${room}/notes/${key}`, { headers })).status()).toBe(204);
  }
  await page.locator('[data-save="plan"]').click();
  await expect(page.locator("#notesError")).toContainText('Note "plan" was deleted by someone else.');
  await expect(page.locator('[data-edit="plan"]')).toHaveCount(0);
  await expect(page.locator("#ed-body")).toHaveCount(0);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("#nnKey")).toHaveValue("");
  await expect(page.locator("#nnBody")).toHaveValue("");
  page.on("dialog", dialog => dialog.accept());
  await page.locator('[data-del="runbook"]').click();
  await expect(page.locator('[data-del="runbook"]')).toHaveCount(0);
  await expect(page.locator("#notesError")).toBeHidden();
});

async function editingPlan(page, request, suffix) {
  const owner = await ownerRoom(page, request, suffix);
  expect((await request.post(`/rooms/${owner.room}/notes`, { headers: owner.headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("MY UNSAVED WORDS");
  return owner;
}

// Words typed for a note deleted elsewhere are never lost, never land in a
// note made later under its key, and stay on a card where the person sees
// them until the person moves them: both ways the page learns of the delete,
// with the New note form empty or in use, and a reload of the list in between.
for (const way of ["live", "save"]) {
  for (const busy of [false, true]) {
    test(`words for a note deleted elsewhere (${way === "live" ? "heard live" : "learnt by Save"}, New note form ${busy ? "in use" : "empty"}) are kept apart`, async ({ page, request }) => {
      const { room, headers } = await editingPlan(page, request, `gone-${way}-${busy ? "busy" : "empty"}`);
      if (busy) await page.locator("#nnBody").fill("ANOTHER NOTE BEING WRITTEN");
      // Learnt by Save: this page hears nothing (a socket that was away).
      if (way === "save") await page.evaluate(() => { window.onFrame = () => {}; });
      expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
      if (way === "save") await page.locator('[data-save="plan"]').click();
      await expect(page.locator("#notesError")).toContainText('Note "plan" was deleted by someone else.');
      await expect(page.locator("#ed-body")).toHaveCount(0);
      const kept = page.locator(".gonedraft textarea");
      await expect(kept).toHaveValue("MY UNSAVED WORDS");
      await page.evaluate(() => fetchNotes());
      await expect(kept).toHaveValue("MY UNSAVED WORDS");
      // Someone makes the note again: it is theirs, drawn closed.
      expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "SOMEONE ELSES NEW NOTE", by: "ignored" } })).ok()).toBeTruthy();
      if (way === "save") await page.evaluate(() => fetchNotes());
      await expect(page.locator(".notecard:not(.gonedraft)").filter({ hasText: "SOMEONE ELSES NEW NOTE" })).toHaveCount(1);
      await expect(page.locator("#ed-body")).toHaveCount(0);
      await expect(page.locator('[data-save="plan"]')).toHaveCount(0);
      await expect(kept).toHaveValue("MY UNSAVED WORDS");
      await expect(page.locator("#nnBody")).toHaveValue(busy ? "ANOTHER NOTE BEING WRITTEN" : "");
      expect((await (await request.get(`/rooms/${room}/notes/plan`, { headers })).json()).body).toBe("SOMEONE ELSES NEW NOTE");
      if (busy) {
        // Moved only into an empty form, never over what is there.
        await page.locator('.gonedraft [data-gone-move]').click();
        await expect(page.locator("#nnBody")).toHaveValue("ANOTHER NOTE BEING WRITTEN");
        await expect(page.locator("#notesError")).toContainText("Empty the New note form");
        await page.locator("#nnBody").fill("");
      }
      await page.locator('.gonedraft [data-gone-move]').click();
      await expect(page.locator("#nnBody")).toHaveValue("MY UNSAVED WORDS");
      await expect(page.locator(".gonedraft")).toHaveCount(0);
    });
  }
}

test("a reload of the list that finds the edited note gone keeps what was typed", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "gone-reload");
  await page.evaluate(() => { window.onFrame = () => {}; });
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  await page.evaluate(() => fetchNotes());
  await expect(page.locator("#notesError")).toContainText('Note "plan" was deleted by someone else.');
  await expect(page.locator("#ed-body")).toHaveCount(0);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
});

const remake = (request, room, headers) => request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "SOMEONE ELSES NEW NOTE", by: "ignored" } });
const stored = async (request, room, headers) => (await (await request.get(`/rooms/${room}/notes/plan`, { headers })).json()).body;

// The reviewer's probe: words kept for a deleted note, then the key made
// again, then Edit on the new card. The editor holds the new note, and its
// Save stores the new note's own words.
for (const way of ["live", "save"]) {
  test(`after a delete ${way === "live" ? "heard live" : "learnt by Save"}, Edit on a note made again opens that note, not the kept words`, async ({ page, request }) => {
    const { room, headers } = await editingPlan(page, request, `remake-after-${way}`);
    await page.locator("#nnBody").fill("ANOTHER NOTE BEING WRITTEN");
    if (way === "save") await page.evaluate(() => { window.onFrame = () => {}; });
    expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
    if (way === "save") await page.locator('[data-save="plan"]').click();
    await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
    expect((await remake(request, room, headers)).ok()).toBeTruthy();
    if (way === "save") await page.evaluate(() => fetchNotes());
    await page.locator('[data-edit="plan"]').click();
    await expect(page.locator("#ed-body")).toHaveValue("SOMEONE ELSES NEW NOTE");
    await page.locator('[data-save="plan"]').click();
    await expect(page.locator("#ed-body")).toHaveCount(0);
    expect(await stored(request, room, headers)).toBe("SOMEONE ELSES NEW NOTE");
    await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  });
}

// The key made again before the page heard of the delete: the list read
// again, or Save, finds a note with another id than the one the words were
// started from. They are kept apart and nothing is stored into it.
for (const learn of ["list", "save"]) {
  test(`a note deleted and made again unheard is told apart (${learn === "list" ? "the list read again" : "Save"})`, async ({ page, request }) => {
    const { room, headers } = await editingPlan(page, request, `remake-before-${learn}`);
    await page.evaluate(() => { window.onFrame = () => {}; });
    expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
    expect((await remake(request, room, headers)).ok()).toBeTruthy();
    if (learn === "list") await page.evaluate(() => fetchNotes());
    else await page.locator('[data-save="plan"]').click();
    await expect(page.locator("#notesError")).toContainText('Note "plan" was deleted by someone else.');
    await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
    await expect(page.locator("#ed-body")).toHaveCount(0);
    expect(await stored(request, room, headers)).toBe("SOMEONE ELSES NEW NOTE");
    await page.locator('[data-edit="plan"]').click();
    await expect(page.locator("#ed-body")).toHaveValue("SOMEONE ELSES NEW NOTE");
  });
}

test("an edit by someone else to the note being edited keeps the words typed, as before", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "concurrent");
  expect((await request.put(`/rooms/${room}/notes/plan`, { headers, data: { body: "THEIR EDIT", by: "ignored" } })).ok()).toBeTruthy();
  await expect.poll(() => page.evaluate(() => state.notes.plan?.body)).toBe("THEIR EDIT");
  await expect(page.locator("#ed-body")).toHaveValue("MY UNSAVED WORDS");
  // Also when the editor was left for another note while they edited again.
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "runbook", title: "runbook", body: "runbook original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator('[data-edit="runbook"]').click();
  expect((await request.put(`/rooms/${room}/notes/plan`, { headers, data: { body: "THEIR SECOND EDIT", by: "ignored" } })).ok()).toBeTruthy();
  await expect.poll(() => page.evaluate(() => state.notes.plan?.body)).toBe("THEIR SECOND EDIT");
  await page.locator('[data-edit="plan"]').click();
  await expect(page.locator("#ed-body")).toHaveValue("MY UNSAVED WORDS");
  await page.locator('[data-save="plan"]').click();
  await expect(page.locator("#ed-body")).toHaveCount(0);
  expect(await stored(request, room, headers)).toBe("MY UNSAVED WORDS");
});

test("two notes deleted while both hold typed words keep both, each on its own card", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "gone-two");
  for (const key of ["plan", "runbook"]) {
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key, title: key, body: `${key} original`, by: "ignored" } })).ok()).toBeTruthy();
  }
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("WORDS FOR PLAN");
  await page.locator('[data-edit="runbook"]').click();
  await page.locator("#ed-body").fill("WORDS FOR RUNBOOK");
  await page.locator("#nnBody").fill("ANOTHER NOTE BEING WRITTEN");
  for (const key of ["plan", "runbook"]) {
    expect((await request.delete(`/rooms/${room}/notes/${key}`, { headers })).status()).toBe(204);
  }
  await expect(page.locator(".gonedraft textarea")).toHaveCount(2);
  await expect(page.locator(".gonedraft", { hasText: "plan" }).locator("textarea")).toHaveValue("WORDS FOR PLAN");
  await expect(page.locator(".gonedraft", { hasText: "runbook" }).locator("textarea")).toHaveValue("WORDS FOR RUNBOOK");
  page.on("dialog", dialog => dialog.accept());
  await page.locator(".gonedraft", { hasText: "runbook" }).locator("[data-gone-drop]").click();
  await expect(page.locator(".gonedraft")).toHaveCount(1);
  await expect(page.locator(".gonedraft [data-gone-move]")).toBeFocused();
  await page.locator("#nnBody").fill("");
  await page.locator(".gonedraft [data-gone-move]").click();
  await expect(page.locator("#nnBody")).toHaveValue("WORDS FOR PLAN");
  await expect(page.locator("#nnBody")).toBeFocused();
  await expect(page.locator(".gonedraft")).toHaveCount(0);
});

test("kept words and the New note form belong to their loca and come back with it", async ({ page, request }) => {
  const [first, second] = ["review-keep-a", "review-keep-b"];
  const headers = await masterIn(page, request, [first, second]);
  await enter(page, first);
  expect((await request.post(`/rooms/${first}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("MY UNSAVED WORDS");
  await page.locator("#nnBody").fill("A NOTE BEING WRITTEN HERE");
  expect((await request.delete(`/rooms/${first}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await enter(page, second);
  await expect(page.locator(".gonedraft")).toHaveCount(0);
  await expect(page.locator("#nnBody")).toHaveValue("");
  await enter(page, first);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("#nnBody")).toHaveValue("A NOTE BEING WRITTEN HERE");
});

for (const end of ["signOutHere", "lockRefusedSession"]) test(`a second person on the same tab after ${end} sees none of the first one's words in Notes`, async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, `next-person-${end.toLowerCase()}`);
  for (const key of ["plan", "runbook"]) {
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key, title: key, body: `${key} original`, by: "ignored" } })).ok()).toBeTruthy();
  }
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="runbook"]').click();
  await page.locator("#ed-body").fill("FIRST PERSONS DRAFT");
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("FIRST PERSONS KEPT WORDS");
  await page.locator("#nnBody").fill("FIRST PERSONS NEW NOTE");
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator(".gonedraft")).toHaveCount(1);
  await page.evaluate(end => window[end](), end);
  await expect(page.locator("body")).toHaveClass(/locked/);
  await seat(page, request, room, `second-person-${end.toLowerCase()}`);
  await page.locator("#tabNotes").click();
  await expect(page.locator('[data-edit="runbook"]')).toBeVisible();
  await expect(page.locator(".gonedraft")).toHaveCount(0);
  await expect(page.locator("#nnBody")).toHaveValue("");
  await page.locator('[data-edit="runbook"]').click();
  await expect(page.locator("#ed-body")).toHaveValue("runbook original");
});

// Answers the test holds back until `release`, so it can act in between.
function gate() {
  let release;
  const open = new Promise(resolve => { release = resolve; });
  return { open, release };
}
// The note goes and another is made under its key after Save was pressed, on
// the way to the server: the server tells the two apart, not the page.
test("typed words: a Save overtaken by a delete and a note made again leaves that note alone", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "overtaken-save");
  await page.evaluate(() => { window.onFrame = () => {}; });
  const held = gate(), asked = gate();
  await page.route(`**/rooms/${room}/notes/plan`, async route => {
    if (route.request().method() !== "PUT") return route.continue();
    asked.release(); await held.open; await route.continue();
  });
  await page.locator('[data-save="plan"]').click();
  await asked.open;
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  expect((await remake(request, room, headers)).ok()).toBeTruthy();
  held.release();
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("#notesError")).toContainText('Note "plan" was deleted by someone else.');
  expect(await stored(request, room, headers)).toBe("SOMEONE ELSES NEW NOTE");
  await expect(page.locator(".notecard").filter({ hasText: "SOMEONE ELSES NEW NOTE" })).toHaveCount(1);
});

test("Delete never takes a note this page has not shown", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "unseen-delete");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await expect(page.locator('[data-del="plan"]')).toBeVisible();
  await page.evaluate(() => { window.onFrame = () => {}; });
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  expect((await remake(request, room, headers)).ok()).toBeTruthy();
  page.on("dialog", dialog => dialog.accept());
  await page.locator('[data-del="plan"]').click();
  await expect(page.locator("#notesError")).toContainText("another");
  await expect(page.locator(".notecard").filter({ hasText: "SOMEONE ELSES NEW NOTE" })).toHaveCount(1);
  expect(await stored(request, room, headers)).toBe("SOMEONE ELSES NEW NOTE");
});

test("typed words: a Save whose own change is heard before its answer closes the editor", async ({ page, request }) => {
  const { room } = await editingPlan(page, request, "heard-first");
  const held = gate();
  await page.route(`**/rooms/${room}/notes/plan`, async route => {
    if (route.request().method() !== "PUT") return route.continue();
    const response = await route.fetch();
    await held.open;
    await route.fulfill({ response });
  });
  await page.locator('[data-save="plan"]').click();
  await expect.poll(() => page.evaluate(() => state.notes.plan.body)).toBe("MY UNSAVED WORDS");
  held.release();
  await expect(page.locator("#ed-body")).toHaveCount(0);
});

test("typed words: those of a note deleted while one was in another loca come back in their own", async ({ page, request }) => {
  const [first, second] = ["review-away-a", "review-away-b"];
  const headers = await masterIn(page, request, [first, second]);
  await enter(page, first);
  expect((await request.post(`/rooms/${first}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("MY UNSAVED WORDS");
  await enter(page, second);
  await page.evaluate(() => { switchTab("notes"); switchTab("chat"); });
  expect((await request.delete(`/rooms/${first}/notes/plan`, { headers })).status()).toBe(204);
  await enter(page, first);
  await page.locator("#tabNotes").click();
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await enter(page, second);
  await page.locator("#tabNotes").click();
  await expect(page.locator(".gonedraft")).toHaveCount(0);
});

test("typed words: a note created while one switches loca leaves no copy of itself in the form", async ({ page, request }) => {
  const [first, second] = ["review-made-a", "review-made-b"];
  await masterIn(page, request, [first, second]);
  await enter(page, first);
  await page.locator("#tabNotes").click();
  await page.locator("#nnKey").fill("made");
  await page.locator("#nnBody").fill("MADE WORDS");
  const held = gate(), asked = gate();
  await page.route(`**/rooms/${first}/notes`, async route => {
    if (route.request().method() !== "POST") return route.continue();
    asked.release(); await held.open; await route.continue();
  });
  await page.locator("#nnCreate").click();
  await asked.open;
  await enter(page, second);
  const answered = page.waitForResponse(r => r.request().method() === "POST" && r.url().endsWith(`/rooms/${first}/notes`));
  held.release();
  expect((await answered).status()).toBe(201);
  await enter(page, first);
  await expect(page.locator('[data-edit="made"]')).toBeVisible();
  await expect(page.locator("#nnBody")).toHaveValue("");
});

// An answer speaks for the one note it was asked about: whatever happened
// under its key meanwhile keeps its words. `holdAnswer` lets the request reach
// the server when told and gives the page the answer when told.
async function holdAnswer(page, url, method) {
  const asked = gate(), go = gate(), answered = gate(), give = gate();
  await page.route(url, async route => {
    if (route.request().method() !== method) return route.continue();
    asked.release();
    await go.open;
    const response = await route.fetch();
    answered.release();
    const instead = await give.open;
    await route.fulfill(instead || { response });
  }, { times: 1 });
  return { asked, go, answered, give };
}
const savesDone = page => expect.poll(() => page.evaluate(() => noteSaves.size)).toBe(0);
const notesUrl = room => `**/rooms/${room}/notes`;

test("late answer: a Save that reached a note deleted since leaves the kept words", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "late-200");
  await page.locator("#nnBody").fill("ANOTHER NOTE BEING WRITTEN");
  const save = await holdAnswer(page, `${notesUrl(room)}/plan`, "PUT");
  save.go.release();
  await page.locator('[data-save="plan"]').click();
  await save.answered.open;
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  save.give.release();
  await savesDone(page);
  await page.evaluate(() => renderNotes());
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("#notesError")).toContainText("kept above the notes");
});

test("late answer: one's own Delete leaves a note made again since, and the words typed into it", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "late-delete");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  page.on("dialog", dialog => dialog.accept());
  const drop = await holdAnswer(page, `${notesUrl(room)}/plan`, "DELETE");
  drop.go.release();
  await page.locator('[data-del="plan"]').click();
  await drop.answered.open;
  expect((await remake(request, room, headers)).ok()).toBeTruthy();
  await expect(page.locator(".notecard").filter({ hasText: "SOMEONE ELSES NEW NOTE" })).toHaveCount(1);
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("WORDS FOR THE NEW NOTE");
  drop.give.release();
  await expect.poll(() => page.evaluate(() => ownNoteDeletes.size)).toBe(0);
  await expect(page.locator("#ed-body")).toHaveValue("WORDS FOR THE NEW NOTE");
});

test("late answer: a 404 to Save leaves a note made again since, and the words typed into it", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "late-404");
  const save = await holdAnswer(page, `${notesUrl(room)}/plan`, "PUT");
  await page.locator('[data-save="plan"]').click();
  await save.asked.open;
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  save.go.release();
  await save.answered.open;
  expect((await remake(request, room, headers)).ok()).toBeTruthy();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("WORDS FOR THE NEW NOTE");
  save.give.release();
  await savesDone(page);
  await expect(page.locator("#ed-body")).toHaveValue("WORDS FOR THE NEW NOTE");
});

test("late answer: a list read before a note was made again leaves that note and the words typed into it", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "late-list");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await expect(page.locator('[data-edit="plan"]')).toBeVisible();
  const list = await holdAnswer(page, notesUrl(room), "GET");
  list.go.release();
  const read = page.evaluate(() => fetchNotes());
  await list.answered.open;
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  expect((await remake(request, room, headers)).ok()).toBeTruthy();
  await expect(page.locator(".notecard").filter({ hasText: "SOMEONE ELSES NEW NOTE" })).toHaveCount(1);
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("WORDS FOR THE NEW NOTE");
  list.give.release();
  await read;
  await expect(page.locator("#ed-body")).toHaveValue("WORDS FOR THE NEW NOTE");
  await expect(page.locator("#nnBody")).toHaveValue("");
});

test("a list is read once however much the notes change meanwhile, and is right about every note", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "late-list-busy");
  const make = key => request.post(`/rooms/${room}/notes`, { headers, data: { key, title: key, body: `${key} first`, by: "ignored" } });
  for (const key of ["plan", "gone", "quiet"]) expect((await make(key)).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await expect(page.locator('[data-edit="gone"]')).toBeVisible();
  let reads = 0;
  page.on("request", r => { if (r.method() === "GET" && r.url().endsWith(`/rooms/${room}/notes`)) reads += 1; });
  // Unheard by the page: only the list can tell it.
  await page.evaluate(() => { delete state.notes.quiet; renderNotes(); });
  const list = await holdAnswer(page, notesUrl(room), "GET");
  list.go.release();
  const read = page.evaluate(() => fetchNotes());
  await list.answered.open;
  expect((await request.put(`/rooms/${room}/notes/plan`, { headers, data: { body: "plan changed", by: "ignored" } })).ok()).toBeTruthy();
  expect((await request.delete(`/rooms/${room}/notes/gone`, { headers })).status()).toBe(204);
  await expect(page.locator(".notecard").filter({ hasText: "plan changed" })).toHaveCount(1);
  await expect(page.locator('[data-edit="gone"]')).toHaveCount(0);
  list.give.release();
  await read;
  expect(reads).toBe(1);
  await expect(page.locator(".notecard").filter({ hasText: "plan changed" })).toHaveCount(1);
  await expect(page.locator(".notecard").filter({ hasText: "quiet first" })).toHaveCount(1);
  await expect(page.locator('[data-edit="gone"]')).toHaveCount(0);
});

test("typed words: a note deleted while the list could not be read leaves them in sight, not in a hidden form", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "unread-list");
  await page.evaluate(room => { notesLoad = { room, status: "error" }; renderNotes(); }, room);
  await expect(page.locator("#notesCreate")).toBeHidden();
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("[data-gone-move]")).toHaveCount(0);
  await expect(page.locator("#notesError")).toContainText("What you wrote is kept above the notes.");
  // The list is read: the form is offered again, and so is the move.
  await page.evaluate(() => fetchNotes());
  await page.locator("[data-gone-move]").click();
  await expect(page.locator("#nnBody")).toHaveValue("MY UNSAVED WORDS");
});

// The form is hidden while a list cannot be read; the card never is.
test("typed words: kept for a deleted note, they stay in sight when the list cannot be read after a visit elsewhere", async ({ page, request }) => {
  const [first, second] = ["review-sight-a", "review-sight-b"];
  const headers = await masterIn(page, request, [first, second]);
  await enter(page, first);
  expect((await request.post(`/rooms/${first}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("MY UNSAVED WORDS");
  expect((await request.delete(`/rooms/${first}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator("#notesError")).toContainText("What you wrote is kept above the notes.");
  await enter(page, second);
  await page.route(notesUrl(first), route => route.request().method() === "GET" ? route.fulfill({ status: 503, body: "down" }) : route.continue());
  await page.evaluate(room => joinRoom(room), first);
  await expect.poll(() => page.evaluate(() => notesLoad.room === state.room && notesLoad.status)).toBe("error");
  await page.evaluate(() => switchTab("notes"));
  await expect(page.locator(".gonedraft textarea")).toBeVisible();
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
});

// Two reads of the list crossing: the one asked for first lands last, as an
// older list or as a failure. Neither undoes the newer list on screen.
for (const late of ["an older list", "an error"]) {
  test(`late answer: ${late} from a read asked for before the list shown is not used`, async ({ page, request }) => {
    const { room, headers } = await ownerRoom(page, request, `cross-${late.split(" ").at(-1)}`);
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "OLDER WORDS", by: "ignored" } })).ok()).toBeTruthy();
    await page.locator("#tabNotes").click();
    await expect(page.locator(".notecard")).toHaveCount(1);
    await page.evaluate(() => { window.onFrame = () => {}; });
    const first = await holdAnswer(page, notesUrl(room), "GET");
    first.go.release();
    const read = page.evaluate(() => fetchNotes());
    await first.answered.open;
    expect((await request.put(`/rooms/${room}/notes/plan`, { headers, data: { body: "NEWER WORDS", by: "ignored" } })).ok()).toBeTruthy();
    await page.evaluate(() => fetchNotes());
    await expect(page.locator(".notecard")).toContainText("NEWER WORDS");
    first.give.release(late === "an error" ? { status: 503, body: "down" } : undefined);
    await read;
    await expect(page.locator(".notecard")).toContainText("NEWER WORDS");
    await expect(page.locator("#notesError")).toBeHidden();
  });
}

test("late answer: words saved while one was in another loca do not come back as unsaved", async ({ page, request }) => {
  const [first, second] = ["review-late-a", "review-late-b"];
  const headers = await masterIn(page, request, [first, second]);
  await enter(page, first);
  expect((await request.post(`/rooms/${first}/notes`, { headers, data: { key: "plan", title: "plan", body: "original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("MY SAVED WORDS");
  const save = await holdAnswer(page, `${notesUrl(first)}/plan`, "PUT");
  save.go.release();
  await page.locator('[data-save="plan"]').click();
  await save.answered.open;
  await enter(page, second);
  save.give.release();
  await savesDone(page);
  expect((await request.put(`/rooms/${first}/notes/plan`, { headers, data: { body: "THEIR EDIT", by: "ignored" } })).ok()).toBeTruthy();
  await enter(page, first);
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  await expect(page.locator("#ed-body")).toHaveValue("THEIR EDIT");
});

test("late answer: a Delete refused for another note ends on where one's words are", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "refused-delete-words");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "runbook", title: "runbook", body: "runbook original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator('[data-edit="runbook"]').click();
  await page.evaluate(() => { window.onFrame = () => {}; });
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  expect((await remake(request, room, headers)).ok()).toBeTruthy();
  page.on("dialog", dialog => dialog.accept());
  await page.locator('[data-del="plan"]').click();
  await expect.poll(() => page.evaluate(() => ownNoteDeletes.size)).toBe(0);
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("#notesError")).toContainText("What you wrote is kept above the notes.");
  expect(await stored(request, room, headers)).toBe("SOMEONE ELSES NEW NOTE");
});

test("an editor opened and left as it was holds no words to keep, whatever line ends the note has", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "line-ends");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", title: "plan", body: "one\r\ntwo", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator("#tabNotes").click();
  await page.locator('[data-edit="plan"]').click();
  expect((await request.delete(`/rooms/${room}/notes/plan`, { headers })).status()).toBe(204);
  await expect(page.locator("#notesError")).toHaveText('Note "plan" was deleted by someone else.');
  await expect(page.locator("#nnBody")).toHaveValue("");
  await expect(page.locator(".gonedraft")).toHaveCount(0);
});

test("typed words: deleting a note oneself keeps its unsaved words and blames nobody", async ({ page, request }) => {
  const { room, headers } = await editingPlan(page, request, "own-delete");
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "runbook", title: "runbook", body: "runbook original", by: "ignored" } })).ok()).toBeTruthy();
  await page.locator('[data-edit="runbook"]').click();
  page.on("dialog", dialog => dialog.accept());
  await page.locator('[data-del="plan"]').click();
  await expect(page.locator(".gonedraft textarea")).toHaveValue("MY UNSAVED WORDS");
  await expect(page.locator("#notesError")).toHaveText('Note "plan" was deleted. What you wrote is kept above the notes.');
  await expect(page.locator("#notesError")).not.toContainText("someone else");
});

test("a delete by someone who gave no name is said as such", async ({ page, request }) => {
  await ownerRoom(page, request, "note-warn-nameless");
  await page.evaluate(() => onFrame({ t: "notewarn", key: "plan", by: "", can_write: ["ada"], deleted: true }));
  await expect(page.locator("#feed .sysline").last()).toHaveText('⚠ Someone who gave no name deleted note "plan" but can_write = [ada]');
});

// Two people at one loca: what one deletes goes from the other's page, at
// once when the other hears it, else at the other's next Save, Delete or
// History, each asked once (a 404 is no reason to ask again).
test("a note another person deleted goes from the page, live or at the next Save, Delete or History", async ({ page, browser, request }) => {
  const run = Date.now().toString(36);
  const room = `notes-gone-${run}`;
  await provisionRooms(request, [room]);
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  const headers = await seat(page, request, room, `ada-${run}`);
  const other = await (await browser.newContext()).newPage();
  await other.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await other.goto("/");
  await seat(other, request, room, `kerem-${run}`);
  for (const key of ["plan", "runbook", "ledger", "memo"]) {
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key, title: key, body: `${key} original`, by: "ignored" } })).ok()).toBeTruthy();
  }
  const asked = [];
  page.on("request", r => { if (r.url().includes(`/rooms/${room}/notes/`)) asked.push(`${r.method()} ${new URL(r.url()).pathname}`); });
  for (const p of [page, other]) p.on("dialog", dialog => dialog.accept());
  for (const p of [page, other]) {
    await p.locator("#tabNotes").click();
    await expect(p.locator('[data-del="ledger"]')).toBeVisible();
  }
  const deletes = async key => {
    await other.locator(`[data-del="${key}"]`).click();
    await expect(other.locator(`[data-del="${key}"]`)).toHaveCount(0);
  };

  // Live: the editor open on the note closes, and the typed words are kept.
  await page.locator('[data-edit="plan"]').click();
  await page.locator("#ed-body").fill("ADA WAS WRITING");
  await deletes("plan");
  await expect(page.locator("#ed-body")).toHaveCount(0);
  await expect(page.locator('[data-edit="plan"]')).toHaveCount(0);
  await expect(page.locator("#notesError")).toContainText('Note "plan" was deleted by someone else.');
  await expect(page.locator(".gonedraft textarea")).toHaveValue("ADA WAS WRITING");

  // Missed (a socket that was away): the next Save, Delete or History finds out.
  await page.evaluate(() => { window.onFrame = () => {}; });
  await page.locator('[data-edit="runbook"]').click();
  await page.locator("#ed-body").fill("runbook original");
  await deletes("runbook");
  await deletes("ledger");
  await deletes("memo");
  await page.locator('[data-save="runbook"]').click();
  await expect(page.locator('[data-edit="runbook"]')).toHaveCount(0);
  await expect(page.locator("#ed-body")).toHaveCount(0);
  await expect(page.locator("#notesError")).toContainText('Note "runbook" was deleted by someone else.');
  await page.locator('[data-del="ledger"]').click();
  await expect(page.locator('[data-del="ledger"]')).toHaveCount(0);
  await page.locator('[data-hist="memo"]').click();
  await expect(page.locator('[data-hist="memo"]')).toHaveCount(0);
  await expect(page.locator("#notesError")).toContainText('Note "memo" was deleted by someone else.');
  await expect(page.locator(".notecard:not(.gonedraft)")).toHaveCount(0);
  await expect(page.locator(".notesempty")).toContainText("No notes yet");
  // One request each, no second try; the page goes on working.
  expect(asked).toEqual([`PUT /rooms/${room}/notes/runbook`, `DELETE /rooms/${room}/notes/ledger`,
    `GET /rooms/${room}/notes/memo/history`]);
  await page.locator("#nnKey").fill("fresh");
  await page.locator("#nnBody").fill("after the deletes");
  await page.locator("#nnCreate").click();
  await expect.poll(async () => (await request.get(`/rooms/${room}/notes/fresh`, { headers })).status()).toBe(200);
  await expect(page.locator("#nnKey")).toHaveValue("");
  await other.context().close();
});

// A refused History, or none, says the history failed, keeps the note, and
// asks once.
for (const refusal of [401, 409, 503, "offline"]) {
  test(`History refused (${refusal}) asks once, keeps the note and says so`, async ({ page, request }) => {
    const { room, headers } = await ownerRoom(page, request, `hist-${refusal}-${Date.now().toString(36)}`);
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "plan", body: "plan original", by: "ignored" } })).ok()).toBeTruthy();
    await page.locator("#tabNotes").click();
    let asked = 0;
    await page.route(`**/rooms/${room}/notes/plan/history`, route => {
      asked++;
      return refusal === "offline" ? route.abort("internetdisconnected") : route.fulfill({ status: refusal, body: "refused" });
    });
    await page.locator('[data-hist="plan"]').click();
    await expect(page.locator("#nhist-plan")).toHaveText("history failed");
    await expect(page.locator('[data-edit="plan"]')).toBeVisible();
    await expect(page.locator("#notesError")).toBeHidden();
    expect(asked).toBe(1);
    await page.unroute(`**/rooms/${room}/notes/plan/history`);
    await page.locator('[data-hist="plan"]').click();
    await page.locator('[data-hist="plan"]').click();
    await expect(page.locator("#nhist-plan")).toHaveText("no earlier versions");
    expect(asked).toBe(1);
  });
}

for (const status of [401, 413, 503]) {
  test(`note create keeps its draft on HTTP ${status}`, async ({ page, request }) => {
    const { room } = await ownerRoom(page, request, `create-${status}`);
    await page.locator("#tabNotes").click();
    await page.locator("#nnKey").fill("new-note");
    await page.locator("#nnBody").fill("KEEP THIS DRAFT");
    await page.route(`**/rooms/${room}/notes`, route => route.request().method() === "POST"
      ? route.fulfill({ status, body: "injected write rejection" }) : route.continue());
    await page.locator("#nnCreate").click();
    await expect(page.locator("#notesError")).toContainText("injected write rejection");
    await expect(page.locator("#nnBody")).toHaveValue("KEEP THIS DRAFT");
  });
}

test("a long note shows its start on the card; Read more opens all of it, closed by a click outside or Esc", async ({ page, request }) => {
  const { room, headers } = await ownerRoom(page, request, "read-more");
  const long = Array.from({ length: 40 }, (_, i) => `Line ${i + 1} of the release plan.`).join("\n\n");
  for (const [key, body] of [["long", long], ["short", "Two lines only."]]) {
    expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key, body, by: "ignored" } })).ok()).toBeTruthy();
  }
  await page.locator("#tabNotes").click();
  const longCard = page.locator("#noteList .note", { has: page.locator('[data-edit="long"]') });
  await expect(longCard).toBeVisible();
  // The card stops at about ten lines; the short note needs no Read more.
  expect((await longCard.boundingBox()).height).toBeLessThan(500);
  await expect(longCard.locator("text=Line 40 of the release plan.")).not.toBeInViewport();
  await expect(page.locator('[data-read="short"]')).toBeHidden();
  await page.locator('[data-read="long"]').click();
  const reader = page.locator("#noteReader");
  await expect(reader).toBeVisible();
  await expect(reader.locator(".nbody")).toContainText("Line 40 of the release plan.");
  // A click outside the note closes it.
  await page.mouse.click(5, 5);
  await expect(reader).toBeHidden();
  await page.locator('[data-read="long"]').click();
  await expect(reader).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(reader).toBeHidden();
  // Open while the note changes: it shows the new words; deleted, it closes.
  await page.locator('[data-read="long"]').click();
  expect((await request.put(`/rooms/${room}/notes/long`, { headers, data: { body: long + "\n\nA line added later.", by: "ignored" } })).ok()).toBeTruthy();
  await expect(reader.locator(".nbody")).toContainText("A line added later.");
  expect((await request.delete(`/rooms/${room}/notes/long`, { headers })).ok()).toBeTruthy();
  await expect(reader).toBeHidden();
});
