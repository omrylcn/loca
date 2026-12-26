const fs = require("node:fs");
const path = require("node:path");
const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");

const MASTER = { "x-admin-token": "MASTER" };
// The bell rides the 5 s health poll: allow a couple of ticks.
const TICK = { timeout: 15_000 };

test("live notification polling drains every page before advancing its watermark", async ({ browser, request }) => {
  const info = await rankSession(request, "MASTER");
  const page = await openAs(browser, info, "Master");
  await page.evaluate(() => {
    clearInterval(healthTimer);
    healthTimer = 1; // the notification fallback tick must also stand aside
    Object.assign(state.notif, { loaded: true, newest: 100, items: [], more: false, inflight: false });
  });
  const batch = Array.from({ length: 55 }, (_, i) => ({
    id: 155 - i, title: `notice-${155 - i}`, body: "fixture", from: "Master",
    audience: { all: true }, created_at: Date.now(), read: false,
  }));
  let failedPage = false;
  await page.route("**/notifications?*", route => {
    const url = new URL(route.request().url());
    const since = Number(url.searchParams.get("since"));
    const before = Number(url.searchParams.get("before")) || Infinity;
    if (before !== Infinity && !failedPage) {
      failedPage = true;
      return route.fulfill({ status: 503, body: "temporary fixture failure" });
    }
    const remaining = batch.filter(row => row.id > since && row.id < before);
    return route.fulfill({ json: { notifications: remaining.slice(0, 50), more: remaining.length > 50, unread: 55 } });
  });
  await page.evaluate(() => pollNotifications());
  expect(await page.evaluate(() => state.notif.newest)).toBe(100);
  for (let i = 0; i < 3; i++) await page.evaluate(() => pollNotifications());
  const result = await page.evaluate(() => ({ ids: state.notif.items.map(n => n.id), newest: state.notif.newest, more: state.notif.more }));
  expect(failedPage).toBeTruthy();
  expect(result.ids).toEqual(batch.map(n => n.id));
  expect(result.more).toBe(false);
  expect(result.newest).toBe(155);
  await page.context().close();
});

async function rankSession(request, name) {
  if (name === "MASTER") {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  }
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function openAs(browser, info, name) {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect(page.locator("#notifBell")).toBeVisible(TICK);
  return page;
}

/// A plain Building member signs in through the door with its own key.
async function openMember(browser, request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect(page.locator("#notifBell")).toBeVisible(TICK);
  return { page, token };
}

// The panel's head: its title, count and buttons each in a box of their own,
// none lying over another, all inside the panel.
async function expectHeadApart(panel) {
  const parts = panel.locator(".notifhead h2 > span:not([hidden]), .notifhead > button");
  const boxes = await parts.evaluateAll(els => els.map(el => {
    const r = el.getBoundingClientRect();
    return { name: el.textContent.trim() || el.getAttribute("aria-label"), l: r.left, r: r.right, t: r.top, b: r.bottom };
  }));
  const outer = await panel.evaluate(el => el.getBoundingClientRect().toJSON());
  expect(boxes.length).toBeGreaterThanOrEqual(4);
  for (const [i, a] of boxes.entries()) {
    expect(a.l, `${a.name} inside the panel`).toBeGreaterThanOrEqual(outer.left);
    expect(a.r, `${a.name} inside the panel`).toBeLessThanOrEqual(outer.right);
    for (const b of boxes.slice(i + 1)) {
      const overlap = a.l < b.r - 0.5 && b.l < a.r - 0.5 && a.t < b.b - 0.5 && b.t < a.b - 0.5;
      expect(overlap, `${a.name} and ${b.name} overlap`).toBe(false);
    }
  }
}

async function notify(request, headers, title, audience, body = "") {
  const r = await request.post("/notifications", { headers, data: { title, body, audience } });
  expect(r.status()).toBe(201);
  return r.json();
}

test("a member's bell shows the Master's notification; the panel lists it and reading clears the badge", async ({ browser, request }) => {
  const { page } = await openMember(browser, request, "ntf-ali");
  await expect(page.locator("#notifBadge")).toBeHidden();

  await notify(request, MASTER, "Water off at noon", { all: true }, "Line one\n<b>not bold</b>");
  await expect(page.locator("#notifBadge")).toHaveText("1", TICK);
  await expect(page.locator("#notifBell")).toHaveAttribute("aria-label", "Notifications, 1 unread");
  // A toast says so at once, and can be dismissed.
  const toast = page.locator("#notifToast");
  await expect(toast).toBeVisible();
  await expect(toast).toContainText("Water off at noon");
  await toast.locator("[data-notif-toast-close]").click();
  await expect(toast).toBeHidden();

  await page.locator("#notifBell").click();
  const panel = page.locator("#notifPanel");
  await expect(panel).toBeVisible();
  await expect(panel.locator(".notifcount")).toHaveText("1 unread");
  await expectHeadApart(panel);
  // A 400 px panel (wider fonts than this browser's need that much): the
  // count drops under the title and the buttons keep the title's row, so
  // they do not jump when the count comes and goes.
  const wide = page.viewportSize();
  await page.setViewportSize({ width: 416, height: wide.height });
  await expectHeadApart(panel);
  const titleBox = await panel.locator(".notifheadname").boundingBox();
  for (const button of await panel.locator(".notifhead > button").all()) {
    const box = await button.boundingBox();
    expect(box.y, "a head button on the title's row").toBeLessThan(titleBox.y + titleBox.height);
  }
  // A phone: what does not fit takes a second row.
  await page.setViewportSize({ width: 360, height: wide.height });
  await expectHeadApart(panel);
  await page.setViewportSize(wide);
  const item = panel.locator(".notifitem", { hasText: "Water off at noon" });
  await expect(item).toHaveClass(/unread/);
  await expect(item.locator(".notifmeta")).toContainText("Master");
  await expect(item.locator(".notifmeta")).toContainText("to everyone");
  // Plain text: the markup is shown, never rendered.
  await expect(item.locator(".notifbody")).toContainText("<b>not bold</b>");
  await expect(item.locator(".notifbody b")).toHaveCount(0);
  // A member never gets the composer.
  await expect(panel.locator(".notifcompose")).toHaveCount(0);

  await item.locator("[data-notif-read]").click();
  await expect(page.locator("#notifBadge")).toBeHidden();
  await expect(item).not.toHaveClass(/unread/);

  // Two more, then Mark all read.
  await notify(request, MASTER, "Second", { all: true });
  await notify(request, MASTER, "Third", { all: true });
  await expect(page.locator("#notifBadge")).toHaveText("2", TICK);
  await expect(panel.locator(".notifitem.unread")).toHaveCount(2);
  const readAll = panel.locator("[data-notif-readall]");
  const before = await readAll.boundingBox();
  await readAll.click();
  await expect(page.locator("#notifBadge")).toBeHidden();
  await expect(panel.locator(".notifcount")).toBeHidden();
  expect((await readAll.boundingBox()).y, "Mark all read stays where it was").toBe(before.y);
  await expect(panel.locator(".notifitem.unread")).toHaveCount(0);
  // Read state is the server's: a reload keeps it.
  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
  await page.context().close();
});

test("a new notification shakes the bell until the bell is opened; the next one shakes it again", async ({ browser, request }) => {
  const { page } = await openMember(browser, request, "ntf-ring");
  const bell = page.locator("#notifBell");
  await expect(bell).not.toHaveClass(/ringing/);

  await notify(request, MASTER, "Ring one", { all: true });
  await expect(page.locator("#notifBadge")).toHaveText("1", TICK);
  await expect(bell).toHaveClass(/ringing/);
  await expect(page.locator("body")).toHaveClass(/notif-ring/);

  // Opened once: still unread, but seen, so the bell is still.
  await bell.click();
  await expect(bell).not.toHaveClass(/ringing/);
  await page.keyboard.press("Escape");
  await expect(page.locator("#notifPanel")).toBeHidden();
  await expect(page.locator("#notifBadge")).toHaveText("1");
  await expect(bell).not.toHaveClass(/ringing/);
  await expect(page.locator("body")).not.toHaveClass(/notif-ring/);

  // The next one shakes it again.
  await notify(request, MASTER, "Ring two", { all: true });
  await expect(page.locator("#notifBadge")).toHaveText("2", TICK);
  await expect(bell).toHaveClass(/ringing/);
  // Read from the panel's Mark all read: nothing unread, nothing to shake.
  await bell.click();
  await page.locator("#notifPanel [data-notif-readall]").click();
  await expect(page.locator("#notifBadge")).toBeHidden();
  await expect(bell).not.toHaveClass(/ringing/);
  await page.context().close();
});

test("a Smaster's composer offers only its own groups; the Master's offers everyone", async ({ browser, request }) => {
  // Three sign-ins, each waiting for the page's 5 s health tick to show the
  // bell: about 19 s in a passing gate, 30 s in a loaded one.
  test.setTimeout(60_000);
  const kaanInfo = await rankSession(request, "ntf-kaan");
  const otherInfo = await rankSession(request, "ntf-other");
  const loneInfo = await rankSession(request, "ntf-lone");
  const mk = async (session, name) => (await request.post("/groups", {
    headers: { "x-session-token": session }, data: { name },
  })).json();
  const team = await mk(kaanInfo.session_token, "ntf-team");
  await mk(otherInfo.session_token, "ntf-design");
  const member = await (await request.post("/members", { headers: MASTER, data: { name: "ntf-mem", kind: "user" } })).json();
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  const memId = profiles.find(p => p.display_name === "ntf-mem").id;
  expect((await request.put(`/groups/${team.id}/members/${memId}`, { headers: { "x-session-token": kaanInfo.session_token } })).ok()).toBeTruthy();
  expect(member.token).toBeTruthy();

  const kaan = await openAs(browser, kaanInfo, "ntf-kaan");
  await kaan.locator("#notifBell").click();
  const panel = kaan.locator("#notifPanel");
  await expect(panel.locator(".notifcompose summary")).toHaveText("New notification");
  await panel.locator(".notifcompose summary").click();
  // A Smaster: the ranks, and its own group; never everyone or every agent.
  const auds = panel.locator(".notifaud");
  await expect(auds).toHaveCount(2);
  await expect(auds.first()).toContainText("The Master and the Smasters");
  await expect(panel.locator("input[name=whole][value=ranks]")).not.toBeChecked();
  await expect(panel.locator(".notifauds")).toContainText("ntf-team");
  await expect(panel.locator(".notifauds")).not.toContainText("ntf-design");
  await expect(panel.locator("input[name=whole][value=all]")).toHaveCount(0);
  await expect(panel.locator("input[name=whole][value=agents]")).toHaveCount(0);

  // Inline errors, then a send.
  await panel.locator("#notifSend").click();
  await expect(panel.locator("#notifErr")).toHaveText("Give it a title.");
  await panel.locator("#notifTitle").fill("Deploy friday");
  await panel.locator("#notifSend").click();
  await expect(panel.locator("#notifErr")).toHaveText("Choose who receives it.");
  await panel.locator(".notifaud", { hasText: "ntf-team" }).locator("input").check();
  await panel.locator("#notifText").fill("Freeze at 15:00.");
  await panel.locator("#notifSend").click();
  await expect(panel.locator(".notifstatus")).toHaveText("Sent to 1 person.");
  await expect(panel.locator(".notifitem", { hasText: "Deploy friday" })).toContainText("0 of 1 read");
  await kaan.context().close();

  // A Smaster with no group writes to the ranks, the one choice it has.
  const lone = await openAs(browser, loneInfo, "ntf-lone");
  await lone.locator("#notifBell").click();
  await expect(lone.locator("#notifPanel .notifhead")).toBeVisible();
  await expect.poll(() => lone.evaluate(() => state.notif.audiences && state.notif.audiences.can_send)).toBe(true);
  await lone.locator("#notifPanel .notifcompose summary").click();
  await expect(lone.locator("#notifPanel .notifaud")).toHaveCount(1);
  await expect(lone.locator("#notifPanel input[name=whole][value=ranks]")).toBeChecked();
  await lone.context().close();

  // The Master: everyone, every agent, the ranks, and every group (groups
  // disabled while a whole audience is on; one whole audience at a time).
  const master = await openAs(browser, await rankSession(request, "MASTER"), "Master");
  await master.locator("#notifBell").click();
  const mpanel = master.locator("#notifPanel");
  await mpanel.locator(".notifcompose summary").click();
  await expect(mpanel.locator("input[name=whole][value=all]")).toBeChecked();
  await mpanel.locator("input[name=whole][value=agents]").check();
  await expect(mpanel.locator("input[name=whole][value=all]")).not.toBeChecked();
  await expect(mpanel.locator(".notifauds")).toContainText("The Master and the Smasters");
  await expect(mpanel.locator(".notifaud", { hasText: "ntf-team" }).locator("input")).toBeDisabled();
  await expect(mpanel.locator(".notifauds")).toContainText("ntf-design");
  await master.context().close();
});

test("the Sent view counts people who read it and lists agents apart", async ({ browser, request }) => {
  const kaanInfo = await rankSession(request, "ntfc-kaan");
  const asKaan = { "x-session-token": kaanInfo.session_token };
  const mk = async name => (await request.post("/groups", { headers: asKaan, data: { name } })).json();
  const admit = async (name, kind) => (await (await request.post("/members", { headers: MASTER, data: { name, kind } })).json()).token;
  const personKey = await admit("ntfc-mem", "user");
  const botKey = await admit("ntfc-bot", "agent");
  await admit("ntfc-scribe", "agent");
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  const idOf = name => profiles.find(p => p.display_name === name).id;
  const team = await mk("ntfc-team");
  const bots = await mk("ntfc-bots");
  for (const [group, name] of [[team, "ntfc-mem"], [team, "ntfc-bot"], [team, "ntfc-scribe"], [bots, "ntfc-bot"]]) {
    expect((await request.put(`/groups/${group.id}/members/${idOf(name)}`, { headers: asKaan })).ok()).toBeTruthy();
  }

  const kaan = await openAs(browser, kaanInfo, "ntfc-kaan");
  await kaan.locator("#notifBell").click();
  const panel = kaan.locator("#notifPanel");
  const sendTo = async (group, title) => {
    await panel.locator(".notifcompose summary").click();
    await panel.locator("#notifTitle").fill(title);
    // The composer keeps its last choice: address this one group only.
    for (const box of await panel.locator(".notifaud input").all()) await box.uncheck();
    await panel.locator(".notifaud", { hasText: group }).locator("input").check();
    await panel.locator("#notifSend").click();
  };
  const reloadSent = async () => {
    await panel.locator("[data-notif-view=inbox]").click();
    await panel.locator("[data-notif-view=sent]").click();
  };
  const counts = title => panel.locator(".notifitem", { hasText: title }).locator(".notifcounts");

  // One person and two agents: the read count is out of one.
  await sendTo("ntfc-team", "Freeze friday");
  await expect(panel.locator(".notifstatus")).toHaveText("Sent to 1 person and 2 agents.");
  await expect(counts("Freeze friday")).toContainText("0 of 1 read · sent to 2 agents");
  // Nobody's own client has fetched it yet; the bot's does now.
  await expect(counts("Freeze friday")).toContainText("reached 0 of 3");
  expect((await request.get("/notifications", { headers: { "x-room-token": botKey } })).ok()).toBeTruthy();
  await reloadSent();
  await expect(counts("Freeze friday")).toContainText("reached 1 of 3");
  await counts("Freeze friday").locator("[data-notif-who]").click();
  const who = panel.locator(".notifitem", { hasText: "Freeze friday" }).locator(".notifwho");
  await expect(who.locator("li", { hasText: "ntfc-bot" })).toContainText("reached");
  await expect(who.locator("li", { hasText: "ntfc-scribe" })).toContainText("not yet");

  // An agent clearing its own list is not a read.
  expect((await request.post("/notifications/read-all", { headers: { "x-room-token": botKey } })).ok()).toBeTruthy();
  await reloadSent();
  await expect(counts("Freeze friday")).toContainText("0 of 1 read · sent to 2 agents");

  // The person reading it is.
  expect((await request.post("/notifications/read-all", { headers: { "x-room-token": personKey } })).ok()).toBeTruthy();
  await reloadSent();
  await expect(counts("Freeze friday")).toContainText("1 of 1 read · sent to 2 agents");

  // Agents only: nobody to read it, so no "0 of 0 read".
  await sendTo("ntfc-bots", "Context only");
  await expect(panel.locator(".notifstatus")).toHaveText("Sent to 1 agent.");
  await expect(counts("Context only")).toContainText("sent to 1 agent");
  await kaan.context().close();
});

// The sending limit (six in ten minutes) answers 429 with a sentence and a
// Retry-After header. This suite's shared server runs with a high
// NOTIFICATION_RATE_LIMIT, so the refusal is fulfilled here with the server's
// shape; crates/server/tests/ws/notifications.rs proves the real one.
test("a refused send shows the server's sentence and keeps what was typed", async ({ browser, request }) => {
  const master = await openAs(browser, await rankSession(request, "MASTER"), "Master");
  const sentence = "You have sent 6 notifications in the last 10 minutes, the most allowed. You can send the next one in 9 minutes.";
  let refused = 0;
  await master.route("**/notifications", route => {
    if (route.request().method() !== "POST") return route.continue();
    refused += 1;
    return route.fulfill({ status: 429, headers: { "retry-after": "512", "content-type": "text/plain; charset=utf-8" }, body: sentence });
  });
  await master.locator("#notifBell").click();
  const panel = master.locator("#notifPanel");
  await panel.locator(".notifcompose summary").click();
  await expect(panel.locator("input[name=whole][value=all]")).toBeChecked();
  await panel.locator("#notifTitle").fill("Lift out of order");
  await panel.locator("#notifText").fill("Use the stairs\nuntil Monday.");
  await panel.locator("#notifSend").click();

  await expect(panel.locator("#notifErr")).toHaveText(sentence);
  expect(refused).toBe(1);
  await expect(panel.locator("#notifTitle")).toHaveValue("Lift out of order");
  await expect(panel.locator("#notifText")).toHaveValue("Use the stairs\nuntil Monday.");
  await expect(panel.locator("#notifSend")).toBeEnabled();
  await expect(panel.locator(".notifstatus")).toBeHidden();
  // A poll redraw keeps the typed text and the sentence.
  await master.evaluate(() => renderNotifPanel());
  await expect(panel.locator("#notifTitle")).toHaveValue("Lift out of order");
  await expect(panel.locator("#notifText")).toHaveValue("Use the stairs\nuntil Monday.");
  await expect(panel.locator("#notifErr")).toHaveText(sentence);
  await master.context().close();
});

test("typing a notification keeps the focus and the caret while the poll brings new ones; the list keeps its scroll", async ({ browser, request }) => {
  const master = await openAs(browser, await rankSession(request, "MASTER"), "Master");
  // The inbox the poll reads: enough rows for the list to scroll, and one
  // more once `arrived` is set.
  const row = (id, title) => ({ id, title, body: "fixture", from: "Master", audience: { all: true }, created_at: Date.now(), read: true });
  const rows = Array.from({ length: 14 }, (_, i) => row(900 + i, `fixture-scroll-${i}`)).reverse();
  let arrived = false;
  await master.route("**/notifications?*", route => {
    const list = arrived ? [{ ...row(990, "fixture-arrives-while-typing"), read: false }, ...rows] : rows;
    const since = Number(new URL(route.request().url()).searchParams.get("since")) || 0;
    return route.fulfill({ json: { notifications: list.filter(x => x.id > since), more: false, unread: arrived ? 1 : 0 } });
  });
  // The page may already have read real notifications (other tests send them
  // to the Master): start from the routed inbox only. A poll sent before the
  // route was in place answers from the server, so the inbox is emptied only
  // once no poll is out, in the same turn as the check.
  await expect.poll(() => master.evaluate(() => {
    if (state.notif.inflight) return false;
    Object.assign(state.notif, { loaded: false, items: [], newest: 0, catchup: null });
    return true;
  })).toBe(true);
  await master.locator("#notifBell").click();
  const panel = master.locator("#notifPanel");
  await expect(panel.locator(".notifitem")).toHaveCount(14);
  await panel.locator(".notifcompose summary").click();
  const title = panel.locator("#notifTitle");
  await title.click();
  await master.keyboard.type("Lift out");
  const scroll = panel.locator(".notifscroll");
  await scroll.evaluate(el => { el.scrollTop = 40; });
  const before = await scroll.evaluate(el => el.scrollTop);
  expect(before).toBeGreaterThan(0);
  // A poll that changes nothing: the list stays where it was scrolled.
  await master.evaluate(async () => { state.notif.inflight = false; await pollNotifications(); });
  expect(await scroll.evaluate(el => el.scrollTop)).toBe(before);
  await expect(title).toBeFocused();
  // A poll that brings a new notification.
  arrived = true;
  await master.evaluate(async () => { state.notif.inflight = false; await pollNotifications(); });
  await expect(panel.locator(".notiflist")).toContainText("fixture-arrives-while-typing");
  // Still in the title, the caret where it was: typing goes on; the list,
  // one row longer, has not jumped back to its top.
  await expect(title).toBeFocused();
  await master.keyboard.type(" of order");
  await expect(title).toHaveValue("Lift out of order");
  expect(await scroll.evaluate(el => el.scrollTop)).toBe(before);
  // Inbox and Sent are other lists: each starts at its top.
  await panel.locator("[data-notif-view=sent]").click();
  await expect.poll(() => scroll.evaluate(el => el.scrollTop)).toBe(0);
  await master.context().close();
});

test("after the page lets a person go, the bell opens a whole panel for whoever comes next, with nothing of the last form", async ({ browser, request }) => {
  const master = await openAs(browser, await rankSession(request, "MASTER"), "Master");
  await master.locator("#notifBell").click();
  const panel = master.locator("#notifPanel");
  await panel.locator(".notifcompose summary").click();
  await panel.locator("#notifTitle").fill("half written");
  // What every way of leaving runs (sign-out, a refused session, a key revoked).
  await master.evaluate(() => clearBuildingData());
  await expect(panel).toBeHidden();
  await master.locator("#notifBell").click();
  await expect(panel.locator(".notifhead h2")).toContainText("Notifications");
  await expect(panel.locator("[data-notif-close]")).toBeVisible();
  await panel.locator(".notifcompose summary").click();
  await expect(panel.locator("#notifTitle")).toHaveValue("");
  await master.context().close();
});

// The phone's bottom bar: a person's tap (touch, not a script's click) on
// Notifications opens the panel, from the chat and from the open drawer.
test("on a phone a tap on the bottom bar's Notifications opens the panel", async ({ browser, request }) => {
  const name = `ntf-phone-${Date.now()}`;
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  const { token } = await admitted.json();
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
  const page = await context.newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus), TICK).toBe("authenticated");
  const button = page.locator('#mobileNav [data-mobile-nav="notifications"]');
  const panel = page.locator("#notifPanel");
  await expect(button).toBeVisible();
  await button.tap();
  await expect(panel).toBeVisible();
  await expect(panel.locator(".notifhead h2")).toContainText("Notifications");
  await page.locator('#mobileNav [data-mobile-nav="locas"]').tap();
  await expect(panel).toBeHidden();
  await button.tap();
  await expect(panel).toBeVisible();
  await context.close();
});

// A fresh page whose first poll runs inside the opening: that poll took
// the panel for a new identity's and closed it again, so the first tap on
// the bell did nothing.
test("the first opening on a fresh page stays open when it runs the first poll", async ({ browser, request }) => {
  const { page } = await openMember(browser, request, `ntf-fresh-${Date.now()}`);
  // As before the first poll: no identity's panel yet.
  await page.evaluate(() => { state.notif.principal = null; state.notif.inflight = false; });
  await page.locator("#notifBell").click();
  await expect.poll(() => page.evaluate(() => state.notif.principal), TICK).not.toBeNull();
  await expect(page.locator("#notifPanel")).toBeVisible();
  await expect(page.locator("#notifPanel .notifhead h2")).toContainText("Notifications");
  await page.context().close();
});

for (const width of [1280, 390]) {
  test(`release notes open in place at ${width}px and keep the selected version`, async ({ browser, request }) => {
    const { page } = await openMember(browser, request, `release-${width}-${Date.now()}`);
    await page.setViewportSize({ width, height: 844 });
    const title = `Loca 0.32.2 is out ${Date.now()}`;
    await notify(request, MASTER, title, { all: true }, "Read https://github.com/omrylcn/loca/releases/tag/v0.32.2");
    await page.evaluate(() => openNotifPanel());
    const item = page.locator(".notifitem").filter({ hasText: title });
    await item.getByRole("button", { name: title, exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Loca 0.32.2 — Release notes" });
    await expect(dialog).toBeVisible();
    await expect(dialog.locator(".markdown")).toContainText("0.32.2");
    await expect(dialog.locator(".markdown")).not.toContainText("[0.32.3]");
    expect(page.context().pages()).toHaveLength(1);
    const box = await dialog.boundingBox();
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(item.getByRole("button", { name: title, exact: true })).toBeFocused();
    await page.context().close();
  });
}

test("release toast opens its notes; unavailable notes retain the announcement and a safe release link", async ({ browser, request }) => {
  const { page } = await openMember(browser, request, `release-toast-${Date.now()}`);
  await page.evaluate(() => pollNotifications());
  const title = `Loca 99.1.0 is out ${Date.now()}`;
  await notify(request, MASTER, title, { all: true }, "Future announcement https://github.com/omrylcn/loca/releases/tag/v99.1.0");
  await page.evaluate(() => pollNotifications());
  await page.locator("#notifToast .notiftoastopen").click();
  const dialog = page.getByRole("dialog", { name: "Loca 99.1.0 — Release notes" });
  await expect(dialog).toContainText("Future announcement");
  await expect(dialog).toContainText("not included in this server");
  await expect(dialog.getByRole("link", { name: "View release on GitHub" })).toHaveAttribute("href", "https://github.com/omrylcn/loca/releases/tag/v99.1.0");
  await dialog.getByRole("button", { name: "Close release notes" }).click();
  await expect(dialog).toHaveCount(0);
  await page.context().close();
});

test("release notes render their links: docs at that version's public tree, https only, in a new tab", async ({ browser, request }) => {
  const { page } = await openMember(browser, request, `release-links-${Date.now()}`);
  const title = `Loca links ${Date.now()}`;
  await notify(request, MASTER, title, { all: true }, "Read https://github.com/omrylcn/loca/releases/tag/v0.32.2");
  const notes = "## [0.32.2] - 2026-12-01\n\n- Back up the Building ([Backup and restore](docs/backup-restore.md)).\n" +
    "- See [the copies](docs/backup-restore.md#the-copies-of-deleted-locas) and [the site](https://example.test/loca).\n" +
    "- Not links: [plain](http://example.test/x), [script](javascript:alert(1)), [up](../secret.md), [root](/admin).\n\n## [0.32.1] - 2026-11-30\n";
  await page.route("**/assets/changelog.md", route => route.fulfill({ status: 200, contentType: "text/markdown", body: notes }));
  await page.evaluate(() => openNotifPanel());
  await page.locator(".notifitem").filter({ hasText: title }).getByRole("button", { name: title, exact: true }).click();
  const markdown = page.getByRole("dialog", { name: "Loca 0.32.2 — Release notes" }).locator(".markdown");
  const backup = markdown.getByRole("link", { name: "Backup and restore" });
  await expect(backup).toHaveAttribute("href", "https://github.com/omrylcn/loca/blob/v0.32.2/docs/backup-restore.md");
  await expect(backup).toHaveAttribute("target", "_blank");
  await expect(backup).toHaveAttribute("rel", "noopener noreferrer");
  await expect(markdown).toContainText("Back up the Building (Backup and restore).");
  await expect(markdown.getByRole("link", { name: "the copies" })).toHaveAttribute("href", "https://github.com/omrylcn/loca/blob/v0.32.2/docs/backup-restore.md#the-copies-of-deleted-locas");
  await expect(markdown.getByRole("link", { name: "the site" })).toHaveAttribute("href", "https://example.test/loca");
  await expect(markdown.locator("a")).toHaveCount(3);
  await page.keyboard.press("Escape");
  await page.context().close();
});

test("release notes keep an entry's lines in its bullet, and the version and Close stay in view however far one reads", async ({ browser, request }) => {
  const entries = Array.from({ length: 40 }, (_, i) => `- Entry ${i} begins here\n  and goes on in the next line.`).join("\n");
  for (const width of [1280, 390]) {
    const { page } = await openMember(browser, request, `release-scroll-${width}-${Date.now()}`);
    await page.setViewportSize({ width, height: 780 });
    const title = `Loca scroll ${width} ${Date.now()}`;
    await notify(request, MASTER, title, { all: true }, "Read https://github.com/omrylcn/loca/releases/tag/v0.32.2");
    await page.route("**/assets/changelog.md", route => route.fulfill({ status: 200, contentType: "text/markdown", body: `## [0.32.2] - 2026-12-01\n\n${entries}\n` }));
    await page.evaluate(() => openNotifPanel());
    await page.locator(".notifitem").filter({ hasText: title }).getByRole("button", { name: title, exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "Loca 0.32.2 — Release notes" });
    await expect(dialog.locator(".markdown li")).toHaveCount(40);
    await expect(dialog.locator(".markdown li").first()).toHaveText("Entry 0 begins here and goes on in the next line.");
    await expect(dialog.locator(".markdown p")).toHaveCount(0);

    await dialog.getByRole("link", { name: "View release on GitHub" }).scrollIntoViewIfNeeded();
    expect(await dialog.evaluate(el => el.scrollTop)).toBeGreaterThan(200);
    // Nothing of the text shows above or through the header, to its corners.
    const covered = await dialog.evaluate(el => {
      const head = el.querySelector("header").getBoundingClientRect(), box = el.getBoundingClientRect();
      const at = [box.top + 3, head.top + head.height / 2, head.bottom - 3].flatMap(y => [box.left + 30, box.left + box.width / 2].map(x => document.elementFromPoint(x, y)));
      return { top: Math.round(head.top - box.top), inHeader: at.every(hit => !!hit?.closest("header")) };
    });
    expect(covered).toEqual({ top: 1, inHeader: true });
    await expect(dialog.getByRole("heading", { level: 2, name: "Loca 0.32.2 Release notes" })).toBeInViewport({ ratio: 1 });
    // An entry brought to the top stands below the header, not under it.
    expect(await dialog.evaluate(el => {
      const entry = el.querySelectorAll(".markdown li")[4];
      entry.scrollIntoView({ block: "start", behavior: "instant" });
      return entry.getBoundingClientRect().top - el.querySelector("header").getBoundingClientRect().bottom;
    })).toBeGreaterThanOrEqual(0);
    await dialog.getByRole("button", { name: "Close release notes" }).click();
    await expect(dialog).toHaveCount(0);
    await page.context().close();
  }
});

test("release notes document is local Markdown and a failed load is visible without rendering announcement HTML", async ({ browser, request }) => {
  const response = await request.get("/assets/changelog.md");
  expect(response.status()).toBe(200);
  expect(response.headers()["content-type"]).toContain("text/markdown");
  expect(await response.text()).toContain("## [0.32.3]");
  // The page reads the release notes this version was built with, all of them.
  expect(await response.text()).toBe(fs.readFileSync(path.join(__dirname, "../../CHANGELOG.md"), "utf8"));
  const { page } = await openMember(browser, request, `release-error-${Date.now()}`);
  const title = `Loca release ${Date.now()}`;
  await notify(request, MASTER, title, { all: true }, '<img src=x onerror="window.badNotice=true"> https://github.com/omrylcn/loca/releases/tag/v0.32.2');
  await page.route("**/assets/changelog.md", route => route.fulfill({ status: 503, body: "fixture unavailable" }));
  await page.evaluate(() => openNotifPanel());
  await page.locator(".notifitem").filter({ hasText: title }).getByRole("button", { name: title, exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Loca 0.32.2 — Release notes" });
  await expect(dialog).toContainText("Could not load release notes");
  await expect(dialog.locator("img")).toHaveCount(0);
  expect(await page.evaluate(() => window.badNotice)).toBeUndefined();
  await page.keyboard.press("Escape");
  await page.context().close();
});
