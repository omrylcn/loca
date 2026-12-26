const { test, expect } = require("@playwright/test");
const { refreshed } = require("./support/rooms");
const { finished } = require("./support/finished");

const MASTER = { "x-admin-token": "MASTER" };

// Every Smaster a test makes is its run's own: the spec runs again on the
// same server (--repeat-each) without meeting the last run's.
let run = "";
test.beforeEach(() => { run = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`; });
const n = name => name.replace(/^([a-z]+)-/, `$1-${run}-`);

async function rankSession(request, name) {
  if (name === "MASTER") {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  }
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function openAs(browser, info, name) {
  const page = await browser.newPage();
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  return page;
}

test("a direct message is seen by its two only; the Master sees that it exists and reads only when called in", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("bb-sa")), n("bb-sa"));
  const sb = await openAs(browser, await rankSession(request, n("bb-sb")), n("bb-sb"));
  const other = await openAs(browser, await rankSession(request, n("bb-other")), n("bb-other"));
  const master = await openAs(browser, await rankSession(request, "MASTER"), "Master");

  // sa opens a direct message with sb: it lands under Messages, named by the peer.
  await finished(sa, name => openDm(name), n("bb-sb"));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(true);
  const room = await sa.evaluate(() => state.room);
  await expect(sa.locator("#curRoom")).toHaveText(n("bb-sb"));
  // Who reads it is under the name; the bar says it is not encrypted, and
  // what that means opens on a press and stays open when the bar redraws.
  await expect(sa.locator("#roomNote")).toHaveText(`Private · only you and ${n("bb-sb")} read this`);
  await expect(sa.locator("#dmBar")).toContainText("Private · not encrypted");
  await expect(sa.locator("#dmBar")).toContainText("The Master sees only that it exists.");
  await expect(sa.locator("#dmBar")).not.toContainText("Only you and");
  const meaning = sa.locator("#dmBar .bbprivate");
  await expect(meaning).toHaveJSProperty("open", false);
  await meaning.locator("summary").press("Enter");
  await expect(meaning).toHaveJSProperty("open", true);
  await sa.evaluate(() => renderDmBar());
  await expect(meaning).toHaveJSProperty("open", true);
  // Every word is said to the other side: no "who it reaches" line.
  await expect(sa.locator("#addressLine")).toBeHidden();
  // Its tabs are Chat, Files and Notes, its one extension.
  await expect.poll(() => sa.locator(".tabs [role=tab]:visible").allTextContents()).toEqual(["Chat", "Files", "Notes"]);
  await expect(sa.locator("#seatToggle")).toBeHidden();
  await expect(sa.locator("#roomList")).not.toContainText(room);
  await expect(sa.locator("#msg")).toHaveAttribute("placeholder", new RegExp(`say it to ${n("bb-sb")}`));
  await expect.poll(() => sa.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await sa.fill("#msg", "before the call");
  await sa.keyboard.press("Enter");
  await expect(sa.locator("#feed")).toContainText("before the call");
  // Every word is to the other side, so no "@peer" prefix clutters the line.
  await expect(sa.locator("#feed .row", { hasText: "before the call" })).not.toContainText(`@${n("bb-sb")}`);

  // sb finds it under Messages and reads it.
  await sb.evaluate(() => refreshRooms());
  await expect(sb.locator("#dmList")).toContainText(n("bb-sa"));
  await sb.locator("#dmList .room.dm", { hasText: n("bb-sa") }).click();
  await expect(sb.locator("#feed")).toContainText("before the call");

  // Another rank sees nothing — no Messages entry, no loca, no door.
  await other.evaluate(() => refreshRooms());
  await expect(other.locator("#dmList")).not.toContainText(n("bb-s"));
  expect(await other.evaluate(() => state.rooms.map(r => r.room))).not.toContain(room);
  const peek = await other.evaluate(async (room) => (await fetch(`/rooms/${room}/messages`, { headers: adminHeaders({}) })).status, room);
  expect(peek).toBe(404);

  // The Master's Building view: existence only, no Read.
  await master.evaluate(() => switchTab("people"));
  await master.locator("#btabPrivate").click();
  const overview = master.locator("#dmOverview");
  await expect(overview).toContainText(n("bb-sa"));
  await expect(overview).toContainText(n("bb-sb"));
  await expect(overview).not.toContainText("before the call");
  await expect(overview.locator("[data-bbread]")).toHaveCount(0);

  // sb calls the Master in; both sides see it.
  await sb.locator("#dmBar [data-bb=call]").click();
  await expect(sb.locator("#dmBar")).toContainText("The Master is reading");
  await expect(sa.locator("#dmBar")).toContainText("The Master is reading");
  // The line that says who reads it says the Master too.
  await expect(sa.locator("#roomNote")).toHaveText(`Private · you, ${n("bb-sb")} and the Master read this`);
  await expect(sa.locator("#dmBar [data-bb=dismiss]")).toHaveCount(0);
  await sa.fill("#msg", "after the call");
  await sa.keyboard.press("Enter");
  await expect(sb.locator("#feed")).toContainText("after the call");

  // The Master reads from the call on; earlier history stays closed.
  await master.evaluate(() => fetchDmOverview());
  await overview.locator("[data-bbread]").click();
  await expect(master.locator("#bbWitness")).toContainText("after the call");
  await expect(master.locator("#bbWitness")).not.toContainText("before the call");
  // A redraw of the list (people come and go) keeps it open.
  const witness = master.locator("#bbWitness");
  const redraw = () => finished(master, () => fetchDmOverview());
  await redraw();
  await expect(witness).toContainText("after the call");
  // Another Read takes the old text away before its own answer: one that never
  // comes leaves nothing that could be taken for it.
  const answer = /\/building\/birebirs\/[^/]+\/messages/;
  await master.route(answer, route => route.abort());
  await overview.locator("[data-bbread]").click();
  await expect(witness).toBeEmpty();
  await master.unroute(answer);
  // Close, the tab opened anew, another tab and leaving the view each end it.
  for (const end of [
    () => witness.locator("[data-bbwclose]").click(),
    () => master.locator("#btabPrivate").click(),
    () => master.locator("#btabKeys").click(),
    () => master.evaluate(() => { switchTab("home"); switchTab("people"); }),
  ]) {
    await master.locator("#btabPrivate").click();
    await overview.locator("[data-bbread]").click();
    await expect(witness).toContainText("after the call");
    await end();
    await expect(witness).toBeEmpty();
    await redraw();
    await expect(witness).toBeEmpty();
  }

  // Both allow history; then it opens.
  await sa.locator("#dmBar [data-bb=history]").click();
  await sb.locator("#dmBar [data-bb=history]").click();
  await expect(sb.locator("#dmBar")).toContainText("everything, from the start");
  await overview.locator("[data-bbread]").click();
  await expect(master.locator("#bbWitness")).toContainText("before the call");

  // The caller sends the Master out.
  await sb.locator("#dmBar [data-bb=dismiss]").click();
  await expect(sb.locator("#dmBar")).toContainText("Private · not encrypted");
  await expect(sb.locator("#dmBar [data-bb=call]")).toBeVisible();
  // Sent out: what was read leaves the Master's screen with the next redraw.
  await redraw();
  await expect(witness).toBeEmpty();

  // The Master's own birebir: the Master is a side, so nobody can be called
  // in; neither side is offered the call.
  await finished(master, name => openDm(name), n("bb-other"));
  await expect.poll(() => master.evaluate(() => isDm(state.room))).toBe(true);
  await expect(master.locator("#dmBar")).toContainText("Private · not encrypted");
  await expect(master.locator("#dmBar")).not.toContainText("The Master sees only");
  await expect(master.locator("#dmBar [data-bb=call]")).toHaveCount(0);
  const own = await master.evaluate(() => state.room);
  await other.evaluate(async (r) => { await fetchDms(); joinRoom(r); }, own);
  await expect(other.locator("#dmBar")).toContainText("Private · not encrypted");
  await expect(other.locator("#dmBar [data-bb=call]")).toHaveCount(0);
  // Left open in one conversation, it is closed in the next.
  await meaning.locator("summary").click();
  await expect(meaning).toHaveJSProperty("open", true);
  await finished(sa, name => openDm(name), n("bb-other"));
  await expect(sa.locator("#curRoom")).toHaveText(n("bb-other"));
  await expect(meaning).toHaveJSProperty("open", false);
  for (const p of [sa, sb, other, master]) await p.close();
});

test("New message: a Smaster writes to another Smaster without sharing a loca", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("nm-sa")), n("nm-sa"));
  await rankSession(request, n("nm-sb"));
  await sa.locator("#dmNew").click();
  await expect(sa.locator("#dmPicker")).toBeVisible();
  await sa.locator("#dmSearch").fill(n("nm-s"));
  await expect(sa.locator("#dmCandidates")).toContainText(n("nm-sb"));
  await expect(sa.locator("#dmCandidates")).not.toContainText(n("nm-sa"));
  await sa.screenshot({ path: test.info().outputPath("dm-picker-1280.png") });
  await sa.locator(`#dmCandidates [data-dm-pick='${n("nm-sb")}']`).click();
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(true);
  await expect(sa.locator("#curRoom")).toHaveText(n("nm-sb"));
  await expect(sa.locator("#dmPicker")).toBeHidden();
  await sa.close();
});

test("a Messages row menu is visible and Close asks yes/no, then removes it from my list", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("cl-sa")), n("cl-sa"));
  await rankSession(request, n("cl-sb"));
  await finished(sa, name => openDm(name), n("cl-sb"));
  await expect(sa.locator("#dmList")).toContainText(n("cl-sb"));
  const openMenu = async () => {
    const trigger = sa.locator("#dmList .roompreftrigger").first();
    await expect(trigger).toBeVisible();
    await trigger.click();
    await expect(sa.locator("#dmList [data-dm-delete]")).toBeVisible();
  };
  await openMenu();
  const close = sa.locator("#dmList [data-dm-delete]");
  await expect(close).toHaveText("Close");
  // The menu is really on screen: the point under its center is the menu.
  const visible = await sa.evaluate(() => {
    const m = document.querySelector("#dmList .roomprefs[open] .roomprefmenu");
    const r = m.getBoundingClientRect();
    return m.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
  });
  expect(visible).toBe(true);
  // "No" keeps it.
  sa.once("dialog", d => d.dismiss());
  await close.click();
  await expect(sa.locator("#dmList")).toContainText(n("cl-sb"));
  // "Yes" closes it from my Messages and leaves the conversation.
  await openMenu();
  sa.once("dialog", d => d.accept());
  await sa.locator("#dmList [data-dm-delete]").click();
  await expect(sa.locator("#dmList")).not.toContainText(n("cl-sb"));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(false);
  await sa.close();
});

test("a word that arrives while a Messages row's menu is open leaves the menu and its focus alone", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("om-sa")), n("om-sa"));
  const sb = await openAs(browser, await rankSession(request, n("om-sb")), n("om-sb"));
  await finished(sa, name => openDm(name), n("om-sb"));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(true);
  const room = await sa.evaluate(() => state.room);
  await finished(sb, name => openDm(name), n("om-sa"));
  await expect.poll(() => sb.evaluate(() => state.room)).toBe(room);
  await expect.poll(() => sb.evaluate(() => state.ws && state.ws.readyState)).toBe(1);

  // Read elsewhere, so that the word raises the row's unread count.
  await sa.evaluate(() => joinRoom(state.homeRoom));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(false);
  await sa.locator("#dmList .roompreftrigger").click();
  const close = sa.locator("#dmList [data-dm-delete]");
  await close.focus();
  await sb.fill("#msg", "a word meanwhile");
  await sb.keyboard.press("Enter");
  await expect(sb.locator("#feed")).toContainText("a word meanwhile");
  await sa.evaluate(() => refreshRooms());
  await expect(sa.locator("#dmList .unreadbadge")).toHaveText("1");
  await expect(close).toBeVisible();
  await expect(close).toBeFocused();

  // Escape closes it and gives the focus back to the row; a press elsewhere
  // closes it too. Closed, it stays so when the list is drawn again.
  await sa.keyboard.press("Escape");
  await expect(close).toBeHidden();
  await expect(sa.locator("#dmList .roompreftrigger")).toBeFocused();
  await sa.locator("#dmList .roompreftrigger").click();
  await expect(close).toBeVisible();
  await sa.locator("#curRoom").click();
  await expect(close).toBeHidden();
  await sa.evaluate(() => renderDmList());
  await expect(close).toBeHidden();
  await sa.close();
  await sb.close();
});

test("a closed conversation returns with a new word and stays after it is read", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("rt-sa")), n("rt-sa"));
  const sb = await openAs(browser, await rankSession(request, n("rt-sb")), n("rt-sb"));
  const say = async (page, text) => {
    await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
    await page.fill("#msg", text);
    await page.keyboard.press("Enter");
    await expect(page.locator("#feed")).toContainText(text);
  };
  const closeFromList = async () => {
    await sa.locator("#dmList .roompreftrigger").first().click();
    sa.once("dialog", d => d.accept());
    await sa.locator("#dmList [data-dm-delete]").click();
    await expect(sa.locator("#dmList")).not.toContainText(n("rt-sb"));
  };
  await finished(sa, name => openDm(name), n("rt-sb"));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(true);
  const room = await sa.evaluate(() => state.room);
  await say(sa, "first word");
  await finished(sb, name => openDm(name), n("rt-sa"));
  await expect.poll(() => sb.evaluate(() => state.room)).toBe(room);

  // Close it: gone from my Messages, and I am back in a loca.
  await closeFromList();
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(false);
  expect(await sa.evaluate(room => loadRoomPreferences().hidden.includes(room), room)).toBe(true);

  // The other side writes: the conversation comes back, unread.
  await say(sb, "are you there");
  await sa.evaluate(() => refreshRooms());
  await expect(sa.locator("#dmList .unreadbadge")).toHaveText("1");
  await expect(sa.locator("#dmList")).toContainText(n("rt-sb"));

  // Reading it does not take it away again; it was un-hidden for good.
  await sa.locator("#dmList button.dm").first().click();
  await expect.poll(() => sa.evaluate(() => state.room)).toBe(room);
  await expect(sa.locator("#feed")).toContainText("are you there");
  await expect(sa.locator("#dmList .unreadbadge")).toHaveCount(0);
  await expect(sa.locator("#dmList")).toContainText(n("rt-sb"));
  expect(await sa.evaluate(room => loadRoomPreferences().hidden.includes(room), room)).toBe(false);
  await sa.evaluate(() => refreshRooms());
  await expect(sa.locator("#dmList")).toContainText(n("rt-sb"));
  await sa.reload();
  await expect.poll(() => sa.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect(sa.locator("#dmList")).toContainText(n("rt-sb"));

  // Closing answers for what was already waiting: a word that arrived before
  // the close does not bring it back, only one that comes after.
  await sa.evaluate(() => joinRoom(state.homeRoom));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(false);
  await say(sb, "one more thing");
  await sa.evaluate(() => refreshRooms());
  await expect(sa.locator("#dmList .unreadbadge")).toHaveText("1");
  await closeFromList();
  await sa.evaluate(() => refreshRooms());
  await expect(sa.locator("#dmList")).not.toContainText(n("rt-sb"));
  await say(sb, "and another");
  await sa.evaluate(() => refreshRooms());
  await expect(sa.locator("#dmList")).toContainText(n("rt-sb"));
  await sa.close();
  await sb.close();
});

test("an unread count read before the close does not bring a closed conversation back", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("hr-sa")), n("hr-sa"));
  const sb = await openAs(browser, await rankSession(request, n("hr-sb")), n("hr-sb"));
  const say = async (page, text) => {
    await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
    await page.fill("#msg", text);
    await page.keyboard.press("Enter");
    await expect(page.locator("#feed")).toContainText(text);
  };
  const hidden = () => sa.evaluate(room => loadRoomPreferences().hidden.includes(room), room);
  await finished(sa, name => openDm(name), n("hr-sb"));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(true);
  const room = await sa.evaluate(() => state.room);
  await say(sa, "first word");
  await finished(sb, name => openDm(name), n("hr-sa"));
  await expect.poll(() => sb.evaluate(() => state.room)).toBe(room);

  // sa is in a loca, with everything in the conversation counted: no unread
  // count for it is asked again until something new is said there.
  await sa.evaluate(() => joinRoom(state.homeRoom));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(false);
  await refreshed(sa);
  expect(await sa.evaluate(room => Number(state.unread[room] || 0), room)).toBe(0);

  // Barrier: the first unread count for the conversation is held, with its
  // answer already taken from the server, until the test lets it go. It is
  // set before sb writes, so whichever refresh asks first is the one held.
  const tailRead = url => decodeURIComponent(url.pathname) === `/rooms/${room}/messages` && url.searchParams.has("since");
  let arrived, release, held = false;
  const atBarrier = new Promise(r => { arrived = r; });
  const released = new Promise(r => { release = r; });
  await sa.route(tailRead, async route => {
    if (held) return route.fallback();
    held = true;
    const answer = await route.fetch();
    arrived(await answer.json());
    await released;
    await route.fulfill({ response: answer });
  });
  await say(sb, "are you there");
  await sa.evaluate(() => { refreshRooms(); });
  const counted = await atBarrier;
  expect(counted.map(m => m.text)).toContain("are you there");

  // sa closes the conversation while that count is on its way.
  await sa.locator("#dmList .roompreftrigger").first().click();
  sa.once("dialog", d => d.accept());
  await sa.locator("#dmList [data-dm-delete]").click();
  await expect(sa.locator("#dmList")).not.toContainText(n("hr-sb"));
  expect(await hidden()).toBe(true);

  // The old count lands; the refresh that asked for it finishes.
  release();
  await expect.poll(() => sa.evaluate(() => roomsRefreshing)).toBe(false);
  await sa.unroute(tailRead);
  await expect(sa.locator("#dmList")).not.toContainText(n("hr-sb"));
  expect(await hidden()).toBe(true);
  await refreshed(sa);
  await expect(sa.locator("#dmList")).not.toContainText(n("hr-sb"));
  expect(await hidden()).toBe(true);
  // Across a reload: the stored preference still hides it...
  const principal = await sa.evaluate(() => state.principalId);
  await sa.reload();
  await expect.poll(() => sa.evaluate(() => state.authStatus)).toBe("authenticated");
  const stored = await sa.evaluate(principal => Object.keys(localStorage)
    .filter(key => key.startsWith("loca-room-preferences:") && key.endsWith(`:${principal}`))
    .map(key => JSON.parse(localStorage.getItem(key)).hidden), principal);
  expect(stored).toEqual([[room]]);
  // ...and the list does, once the page knows whose preferences to read. (A
  // page restored without a remembered seat learns that when a loca is
  // entered; until then it shows every conversation. Not this change's.)
  await sa.evaluate(() => joinRoom(state.homeRoom));
  await expect.poll(() => sa.evaluate(() => state.principalId)).toBe(principal);
  await refreshed(sa);
  expect(await sa.evaluate(room => state.dms.some(b => b.room === room), room)).toBe(true);
  await expect(sa.locator("#dmList")).not.toContainText(n("hr-sb"));
  expect(await hidden()).toBe(true);

  // A word said after the close brings it back, and it stays once read.
  await say(sb, "a new word");
  await refreshed(sa);
  await expect(sa.locator("#dmList .unreadbadge")).toHaveText("1");
  await expect(sa.locator("#dmList")).toContainText(n("hr-sb"));
  await sa.locator("#dmList button.dm").first().click();
  await expect.poll(() => sa.evaluate(() => state.room)).toBe(room);
  await expect(sa.locator("#feed")).toContainText("a new word");
  await expect(sa.locator("#dmList .unreadbadge")).toHaveCount(0);
  await expect(sa.locator("#dmList")).toContainText(n("hr-sb"));
  expect(await hidden()).toBe(false);
  await refreshed(sa);
  await expect(sa.locator("#dmList")).toContainText(n("hr-sb"));
  await sa.close();
  await sb.close();
});

// From a Birebir to People, the header kept the Birebir's name over
// the People view. The header follows the view, also after the page
// refreshes its locas and Birebirs behind it.
test("People opened from a Birebir names the Building in the header, not the Birebir", async ({ browser, request }) => {
  const sa = await openAs(browser, await rankSession(request, n("hv-sa")), n("hv-sa"));
  await rankSession(request, n("hv-sb"));
  await finished(sa, name => openDm(name), n("hv-sb"));
  await expect.poll(() => sa.evaluate(() => isDm(state.room))).toBe(true);
  await expect(sa.locator("#curRoom")).toHaveText(n("hv-sb"));
  await sa.locator("#tabPeople").click();
  await expect(sa.locator("#peoplePanel")).toBeVisible();
  await expect(sa.locator("#curRoom")).toHaveText("Building");
  await sa.evaluate(() => fetchDms());
  expect(await sa.locator("#curRoom").textContent()).toBe("Building");
  // Its avatar and the line saying who reads it go with its name.
  await expect(sa.locator("#roomAvatar")).toBeHidden();
  await expect(sa.locator("#roomNote")).toBeHidden();
  await sa.screenshot({ path: test.info().outputPath("w028-people-header.png") });
  await sa.close();
});
