const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { finished } = require("./support/finished");
const { personKnown } = require("./support/ready");

// A loca's screen on a phone, 390 and 320 wide: the way back, the name, the
// connection dot and the info button stand on one line; the Lead's tools fit
// the screen under it; a private conversation's privacy line is above the
// bottom bar; and nothing lies over anything else or leaves the screen.

const MASTER = { "x-admin-token": "MASTER" };
const PHONES = [{ width: 390, height: 844 }, { width: 320, height: 700 }];
const tagOf = () => Date.now().toString(36);

async function sessionPage(browser, info, name) {
  const page = await browser.newPage({ viewport: PHONES[0] });
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await personKnown(page);
  return page;
}

async function masterSession(request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
}

// What of the header and of the bars under the chat is not where it can be
// read: off the screen, over another part, or cut by its own box.
const broken = (page, cutMatters) => page.evaluate((cutMatters) => {
  const shown = el => el.checkVisibility() && el.getBoundingClientRect().width > 0;
  const name = el => el.id || el.dataset.gact || el.dataset.bb || el.className;
  const parts = [...document.querySelectorAll("#sideToggle, #roomAvatar, .top .rname, .top .pill, #subStatus, #roomNote, .top .goallabel, .top .goaloutcome, .top .goalbar button, .top .roomactions > *, #connDot, #mobileInfoBtn, .top .tabs, #composer, #dmBar .bbprivate summary, #dmBar button, #mobileNav")].filter(shown);
  const box = el => { const r = el.getBoundingClientRect(); return { left: r.left, right: r.right, top: r.top, bottom: r.bottom }; };
  const said = [];
  parts.forEach((el, i) => {
    const a = box(el);
    if (a.left < -0.5 || a.right > innerWidth + 0.5 || a.top < -0.5 || a.bottom > innerHeight + 0.5) said.push(`${name(el)} leaves the screen`);
    for (const other of parts.slice(i + 1)) {
      const b = box(other);
      if (a.left < b.right - 0.5 && b.left < a.right - 0.5 && a.top < b.bottom - 0.5 && b.top < a.bottom - 0.5) said.push(`${name(el)} over ${name(other)}`);
    }
  });
  for (const el of document.querySelectorAll(cutMatters)) if (shown(el) && el.scrollWidth > el.clientWidth + 1) said.push(`${name(el)} is cut`);
  return said;
}, cutMatters);
// Two parts on one line: each one's middle is inside the other's height.
const oneLine = (page, parts) => page.evaluate(parts => {
  const boxes = parts.map(part => document.querySelector(part).getBoundingClientRect());
  return boxes.every((r, i) => r.width > 0 && (!i || r.left >= boxes[i - 1].right - 0.5)
    && boxes.every(other => (r.top + r.bottom) / 2 > other.top && (r.top + r.bottom) / 2 < other.bottom));
}, parts);

test("the header's first line holds the dot and the info button, and the Lead's tools fit under it", async ({ browser, request }) => {
  const room = `ph-${tagOf()}`, lead = `ph-lead-${tagOf()}`;
  await provisionRooms(request, [room]);
  expect((await request.post("/members", { headers: MASTER, data: { name: lead, kind: "agent" } })).ok()).toBeTruthy();
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: lead } })).ok()).toBeTruthy();
  expect((await request.post(`/rooms/${room}/lead`, { headers: MASTER, data: { lead } })).ok()).toBeTruthy();
  const info = await masterSession(request);
  const goal = await request.post(`/rooms/${room}/goals`, { headers: { "x-session-token": info.session_token },
    data: { outcome: "Bring the harvest in before the first frost of the year", checkpoint: "every crate is counted", by: "Master" } });
  expect(goal.ok(), await goal.text()).toBeTruthy();

  const page = await sessionPage(browser, info, "Master");
  await page.evaluate(r => joinRoom(r), room);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState)).toBe(1);
  await expect(page.locator("#leadSelect")).toHaveValue(lead);
  await expect(page.locator("#goalBar")).toContainText("Bring the harvest in");
  await page.locator("#doorTakeSeat").click();
  await expect(page.locator("#msg")).toBeEnabled();
  for (const viewport of PHONES) {
    await page.setViewportSize(viewport);
    for (const theme of ["loca", "calm", "console"]) {
      await page.evaluate(t => applyAppearance({ ...cachedAppearance(), theme: t }), theme);
      const at = `${viewport.width} ${theme}`;
      await expect.poll(async () => [at, await broken(page, "#subStatus, .top .goallabel, .top .goalbar button, .top .livebtn")]).toEqual([at, []]);
      expect(await oneLine(page, ["#sideToggle", ".tophead", "#connDot", "#mobileInfoBtn"]), at).toBe(true);
      // The goal is read in more than its first letters, its acts beside nothing.
      expect(await page.locator(".goaloutcome").evaluate(el => el.clientWidth), at).toBeGreaterThan(110);
    }
  }

  // A long name gives way to the mark beside it, and neither reaches the dot.
  const title = `Kitchen garden planning for the spring season ${tagOf()}`;
  const titled = await request.put(`/rooms/${room}/settings`, { headers: MASTER, data: { title } });
  expect(titled.ok(), await titled.text()).toBeTruthy();
  await expect(page.locator("#curRoom")).toHaveText(title);
  await page.evaluate(() => { state.mode = { mode: "restricted", allow: [] }; renderMode(); });
  await expect(page.locator("#modePill")).toBeVisible();
  for (const viewport of PHONES) {
    await page.setViewportSize(viewport);
    await expect.poll(async () => [viewport.width, await broken(page, "#modePill")]).toEqual([viewport.width, []]);
    expect(await oneLine(page, ["#sideToggle", ".tophead", "#connDot", "#mobileInfoBtn"]), String(viewport.width)).toBe(true);
    expect(await oneLine(page, ["#curRoom", "#modePill"]), String(viewport.width)).toBe(true);
    expect(await page.locator("#curRoom").evaluate(el => el.clientWidth)).toBeGreaterThan(50);
  }
  await page.close();
});

test("a private conversation on a phone: one header line, and the privacy line above the bottom bar", async ({ browser, request }) => {
  // A name of a length people have: a longer one ends in an ellipsis.
  const tag = tagOf().slice(-4), me = `ph-ada-${tag}`, other = `kerem-${tag}`;
  const smaster = async (name) => {
    const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
    return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
  };
  const info = await smaster(me);
  await smaster(other);
  const page = await sessionPage(browser, info, me);
  await finished(page, name => openDm(name), other);
  await expect(page.locator("#curRoom")).toHaveText(other);
  await expect(page.locator("#dmBar")).toContainText("Private · not encrypted");
  for (const viewport of PHONES) {
    await page.setViewportSize(viewport);
    await expect.poll(async () => [viewport.width, await broken(page, "#roomNote, #subStatus, #curRoom, #dmBar button, #dmBar summary")]).toEqual([viewport.width, []]);
    expect(await oneLine(page, ["#sideToggle", "#roomAvatar", ".tophead", "#connDot"]), String(viewport.width)).toBe(true);
    const [bar, nav, composer] = await Promise.all(["#dmBar", "#mobileNav", "#composer"].map(id => page.locator(id).boundingBox()));
    expect(bar.y, String(viewport.width)).toBeGreaterThanOrEqual(composer.y + composer.height - 2);
    expect(bar.y + bar.height, String(viewport.width)).toBeLessThanOrEqual(nav.y + 0.5);
    expect(Math.round(nav.y + nav.height), String(viewport.width)).toBe(viewport.height);
    await page.locator("#dmBar .bbprivate summary").click({ trial: true });
    await page.locator("#dmBar [data-bb=call]").click({ trial: true });
  }
  await page.close();
});
