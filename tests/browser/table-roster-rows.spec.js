const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { agentInvite } = require("./support/lobby");

// "At the table" in the 320px sidebar: one line per person. The row used to
// fold in two, with the lead diamond, release and three emoji buttons
// (mute, kick, ban) on a second line; on a machine without an emoji font
// those were empty boxes. Now the row keeps release, one mute toggle and
// the DM icon, and kick, ban and the lead title sit behind "⋯"; kick and ban
// ask in words first.

const MASTER = { "x-admin-token": "MASTER" };
const ROOM = "roster-rows";
const LONG = "rr-agent-with-a-rather-long-synthetic-name";
const PEOPLE = [LONG, "rr-helper", "rr-quiet"];
// Pictographic emoji, and the variation selector that turns a symbol into one.
const EMOJI = /[\p{Extended_Pictographic}\u{FE0F}]/u;

async function seatPeople(request) {
  await provisionRooms(request, [ROOM]);
  for (const name of PEOPLE) {
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
    expect([200, 201]).toContain(admitted.status());
    // Each test seats them again; one already seated keeps that seat.
    const invited = await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name } });
    const text = await invited.text();
    expect(invited.ok() || text.includes("already holds"), text).toBeTruthy();
  }
  // A muted seat and a lead: the row carries both states.
  const muted = await request.post(`/rooms/${ROOM}/moderate`, { headers: MASTER, data: { action: "mute", name: "rr-quiet" } });
  expect(muted.ok(), await muted.text()).toBeTruthy();
  const lead = await request.post(`/rooms/${ROOM}/lead`, { headers: MASTER, data: { lead: "rr-helper" } });
  expect(lead.ok(), await lead.text()).toBeTruthy();
}

async function masterPage(browser, request, viewport) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt, room }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "" }));
    localStorage.setItem("loca-seated-rooms", JSON.stringify([room]));
  }, { token: info.session_token, expiresAt: info.expires_at, room: ROOM });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await enter(page);
  return page;
}

// A member signed in at the door; `operator`: appointed the loca's Operator.
async function memberPage(browser, request, name, viewport, { operator = false, room = ROOM } = {}) {
  const { token } = await (await request.post("/members", { headers: MASTER, data: { name, kind: "user" } })).json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  if (operator) {
    const { principal } = await (await request.get("/profile", { headers: { "x-admin-token": token } })).json();
    const appointed = await request.post(`/rooms/${room}/operators`, { headers: MASTER, data: { principal_id: principal.id } });
    expect(appointed.ok(), await appointed.text()).toBeTruthy();
  }
  const page = await browser.newPage({ viewport });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await enter(page, room);
  return page;
}

async function enter(page, room = ROOM) {
  await page.evaluate(room => joinRoom(room), room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  await page.evaluate(() => {
    if (window.innerWidth <= 760) setMobileSidebar(true);
    setSidebarView("loca");
  });
}

const seat = (page, name) => page.locator("#onlineList .omem").filter({ hasText: name });

// Every roster row that is taller than one line, or reaches past the sidebar.
function brokenRows(page) {
  return page.evaluate(() => {
    return [...document.querySelectorAll("#onlineList .omem")].map(row => {
      // The sidebar, or This Loca beside the chat on a wide screen.
      const side = (row.closest("#locaInfo") || document.querySelector(".side")).getBoundingClientRect();
      const r = row.getBoundingClientRect();
      const parts = [...row.children].filter(c => c.getBoundingClientRect().width > 0);
      const mids = parts.map(c => { const b = c.getBoundingClientRect(); return (b.top + b.bottom) / 2; });
      // One line: the parts share a middle, and the row is no taller than its
      // tallest part plus its own padding (7px a side beside the chat).
      const cs = getComputedStyle(row);
      const tallest = Math.max(...parts.map(c => c.getBoundingClientRect().height));
      const oneLine = mids.every(m => Math.abs(m - mids[0]) < 6)
        && r.height <= tallest + parseFloat(cs.paddingTop) + parseFloat(cs.paddingBottom) + 2;
      const inside = r.right <= side.right + 0.5 && row.scrollWidth <= row.clientWidth + 1
        && parts.every(c => c.getBoundingClientRect().right <= r.right + 0.5);
      return oneLine && inside ? null : `${row.textContent.trim().slice(0, 40)} (${Math.round(r.height)}px)`;
    }).filter(Boolean);
  });
}

for (const viewport of [{ width: 1280, height: 900 }, { width: 390, height: 844 }]) {
  test(`At the table at ${viewport.width}: every seat is one line inside the sidebar`, async ({ browser, request }) => {
    await seatPeople(request);
    const page = await masterPage(browser, request, viewport);
    for (const name of PEOPLE) await expect(seat(page, name)).toHaveCount(1);
    await expect(seat(page, "rr-quiet").locator("[data-mod='unmute']")).toHaveCount(1);
    await expect(seat(page, LONG).locator("button.release")).toBeVisible();
    await expect(page.locator("#onlineList .omem.self")).toHaveCount(1);
    // In each of the three themes: their faces and weights differ in width.
    for (const theme of ["loca", "calm", "console"]) {
      await page.evaluate(t => applyAppearance({ theme: t }), theme);
      expect({ theme, broken: await brokenRows(page) }).toEqual({ theme, broken: [] });
    }
    // The lead and the muted state stay visible on the line.
    await expect(seat(page, "rr-helper").locator(".leadtag")).toBeVisible();
    await expect(seat(page, "rr-quiet").locator("[data-mod='unmute']")).toHaveAttribute("aria-pressed", "true");
    await expect(seat(page, LONG)).toHaveClass(/away/);
    await page.close();
  });
}

// From 1400px This Loca stands beside the chat (#locaInfo, locainfo.js). There
// a seat's release, mute, message and ⋯ and an agent's kit version waited for
// the pointer: a seat looked the same whatever state it was in until hovered.
test("beside the chat, every seat shows its actions and state without hover, on one line", async ({ browser, request }) => {
  await seatPeople(request);
  // A connected agent that sent its kit version: what the roster showed the
  // Master beside its name.
  const agent = "rr-kit-agent";
  const admitted = await request.post("/members", { headers: MASTER, data: { name: agent, kind: "agent" } });
  expect([200, 201]).toContain(admitted.status());
  const invited = await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name: agent } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const invite = await agentInvite(test.info().project.use.baseURL, (await admitted.json()).token, ROOM);
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": invite }, data: { name: agent, kind: "agent", loca: ROOM },
  })).json();
  const host = new URL(test.info().project.use.baseURL).host;
  const socket = new WebSocket(`ws://${host}/ws?room=${ROOM}&name=${agent}&type=agent&kit_version=0.1.0`,
    ["loca.v1", `loca.session.${session.session_token}`]);
  await new Promise(resolve => socket.addEventListener("open", resolve));

  const page = await masterPage(browser, request, { width: 1440, height: 900 });
  await expect(page.locator("#locaInfo #onlineList")).toHaveCount(1);
  await expect(seat(page, agent)).toHaveCount(1);
  await page.mouse.move(2, 2);
  for (const theme of ["loca", "calm", "console"]) {
    await page.evaluate(t => applyAppearance({ theme: t }), theme);
    const hidden = await page.evaluate(() => [...document.querySelectorAll("#onlineList .omem:not(.self) .seatacts")]
      .map(acts => getComputedStyle(acts))
      .filter(cs => cs.opacity !== "1" || cs.pointerEvents === "none" || cs.position === "absolute").length);
    expect({ theme, hidden }).toEqual({ theme, hidden: 0 });
    expect({ theme, broken: await brokenRows(page) }).toEqual({ theme, broken: [] });
  }
  await expect(seat(page, LONG).locator("button.release")).toBeVisible();
  await expect(seat(page, "rr-quiet").locator("[data-mod='unmute']")).toBeVisible();
  await expect(seat(page, LONG).locator(".seatstate")).toHaveText("away");
  await expect(seat(page, agent).locator(".kitver")).toBeVisible();
  socket.close();
  await page.close();
});

test("no emoji in the roster's buttons: mute is one SVG toggle, the rest sit behind ⋯", async ({ browser, request }) => {
  await seatPeople(request);
  const page = await masterPage(browser, request, { width: 1280, height: 900 });
  await expect(seat(page, LONG)).toHaveCount(1);
  const mute = seat(page, LONG).locator("[data-mod='mute']");
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await expect(mute.locator("svg")).toHaveCount(1);
  // Kick and ban are no longer on the row.
  await expect(seat(page, LONG).locator("[data-seat-ask]:visible")).toHaveCount(0);
  await seat(page, LONG).locator("[data-seat-menu]").click();
  await expect(page.locator("#seatMenu")).toBeVisible();
  const glyphs = await page.evaluate(re => [...document.querySelectorAll("#onlineList button, #onlineList .mflag, #seatMenu button")]
    .map(b => b.textContent.trim()).filter(t => new RegExp(re, "u").test(t)), EMOJI.source);
  expect(glyphs).toEqual([]);
  await expect(page.locator("#seatMenu [role='menuitem'] svg")).toHaveCount(3);
  await page.close();
});

test("the ⋯ menu holds what this viewer may do: Message (and Call for a person) for anyone, kick and ban below for the Master", async ({ browser, request }) => {
  await seatPeople(request);
  const master = await masterPage(browser, request, { width: 1280, height: 900 });
  await expect(seat(master, LONG)).toHaveCount(1);
  await seat(master, LONG).locator("[data-seat-menu]").click();
  // An agent: Message, no Call; kick and ban as before, below a line.
  await expect(master.locator("#seatMenu [role='menuitem']")).toHaveText(["Message", "Kick…", "Ban…"]);
  await expect(master.locator("#seatMenu [role='separator']")).toHaveCount(1);
  await master.keyboard.press("Escape");
  await expect(master.locator("#seatMenu")).toBeHidden();
  // The lead title is not given or ended here: the header's @lead select
  // does that, and it names the current lead.
  await seat(master, "rr-helper").locator("[data-seat-menu]").click();
  await expect(master.locator("#seatMenu [role='menuitem']")).toHaveText(["Message", "Kick…", "Ban…"]);
  await master.keyboard.press("Escape");
  await expect(master.locator("#leadSelect")).toBeVisible();
  await expect(master.locator("#leadSelect")).toHaveValue("rr-helper");
  // One's own seat has nothing behind a menu, so it has no menu.
  await expect(master.locator("#onlineList .omem.self [data-seat-menu]")).toHaveCount(0);

  const member = await memberPage(browser, request, "rr-plain", { width: 1280, height: 900 });
  await expect(seat(member, LONG)).toHaveCount(0); // a member sees who is connected
  await expect(seat(member, "rr-plain")).toHaveCount(1);
  // A member may not kick or ban, and still has the menu for Message and
  // Call; never on their own seat.
  await expect(member.locator("#onlineList .omem.self [data-seat-menu]")).toHaveCount(0);
  await member.locator("#onlineList .omem:not(.self) [data-seat-menu]").first().click();
  await expect(member.locator("#seatMenu [role='menuitem']").first()).toHaveText("Message");
  await expect(member.locator("#seatMenu [data-seat-ask]")).toHaveCount(0);
  await expect(member.locator("#seatMenu [role='separator']")).toHaveCount(0);
  await member.keyboard.press("Escape");
  await expect(member.locator("#onlineList button.release, #onlineList [data-mod]")).toHaveCount(0);
  // The Master, seated and connected, is someone the member may write to.
  await expect(member.locator("#onlineList .omem:not(.self) .dmbtn").first()).toBeVisible();
  for (const page of [master, member]) await page.close();
});

// A member's own session, kept in the slot where this browser keeps the
// Master's: the page took it for the Master's and offered a participant
// release, mute, Kick… and Ban… on every seat, all of which the server
// refuses them (tests/ws/authority_matrix.rs, POST /rooms/:id/moderate).
// The authority is what the server answers for the session. The loca's
// Operator mutes; kick, ban and release end an invite, which the server lets
// only a rank at least as high as its issuer do, so the Operator is not
// offered them.
test("a participant is offered Message and Call only; the loca's Operator also mute", async ({ browser, request }) => {
  // A loca of its own: the shared one has no seat left for three more.
  const room = "roster-moderation";
  await provisionRooms(request, [room]);
  const seated = "rr-seated-person";
  const admitted = await request.post("/members", { headers: MASTER, data: { name: seated, kind: "user" } });
  expect(admitted.status(), await admitted.text()).toBe(201);
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: seated } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const seatedSession = await (await request.post("/sessions", {
    headers: { "x-room-token": (await admitted.json()).token }, data: { name: seated, kind: "user" },
  })).json();
  const host = new URL(test.info().project.use.baseURL).host;
  const socket = new WebSocket(`ws://${host}/ws?room=${room}&name=${seated}&type=user`,
    ["loca.v1", `loca.session.${seatedSession.session_token}`]);
  await new Promise(resolve => socket.addEventListener("open", resolve));

  const participant = "rr-participant";
  const joined = await request.post("/members", { headers: MASTER, data: { name: participant, kind: "user" } });
  expect(joined.status(), await joined.text()).toBe(201);
  expect((await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: participant } })).ok()).toBeTruthy();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": (await joined.json()).token }, data: { name: participant, kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt, name, room }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
    localStorage.setItem("loca-seated-rooms", JSON.stringify([room]));
  }, { token: session.session_token, expiresAt: session.expires_at, name: participant, room });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await enter(page, room);
  await expect(seat(page, seated)).toHaveCount(1);
  await expect.poll(() => page.evaluate(() => state.profile?.loca?.room)).toBe(room);
  await expect(page.locator("#onlineList button.release, #onlineList [data-mod]")).toHaveCount(0);
  await seat(page, seated).locator("[data-seat-menu]").click();
  await expect(page.locator("#seatMenu")).toBeVisible();
  await expect(page.locator("#seatMenu [role='menuitem']").first()).toHaveText("Message");
  for (const item of await page.locator("#seatMenu [role='menuitem']").allTextContents()) {
    expect(["Message", "Call", "Talk"]).toContain(item.trim());
  }
  await expect(page.locator("#seatMenu [data-seat-ask], #seatMenu [role='separator']")).toHaveCount(0);

  const operator = await memberPage(browser, request, "rr-operator", { width: 1280, height: 900 }, { operator: true, room });
  await expect(seat(operator, seated)).toHaveCount(1);
  await expect(seat(operator, seated).locator("[data-mod='mute']")).toBeVisible();
  await expect(seat(operator, seated).locator("button.release")).toHaveCount(0);
  await seat(operator, seated).locator("[data-seat-menu]").click();
  await expect(operator.locator("#seatMenu")).toBeVisible();
  await expect(operator.locator("#seatMenu [data-seat-ask], #seatMenu [role='separator']")).toHaveCount(0);
  await operator.keyboard.press("Escape");
  await seat(operator, seated).locator("[data-mod='mute']").click();
  await expect(seat(operator, seated).locator("[data-mod='unmute']")).toHaveAttribute("aria-pressed", "true");
  await expect(operator.locator("#feed .sysline", { hasText: "could not" })).toHaveCount(0);
  socket.close();
  for (const p of [page, operator]) await p.close();
});

// A refused act used to change nothing on the page and say nothing: a
// Smaster's kick of a seat the Master invited (the server answers 403) left
// the seat where it was, without a word.
test("a moderation the server refuses says why in the feed", async ({ browser, request }) => {
  const room = "roster-refusal";
  await provisionRooms(request, [room]);
  const target = "rr-master-invited";
  const admitted = await request.post("/members", { headers: MASTER, data: { name: target, kind: "user" } });
  expect(admitted.status(), await admitted.text()).toBe(201);
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name: target } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const targetSession = await (await request.post("/sessions", {
    headers: { "x-room-token": (await admitted.json()).token }, data: { name: target, kind: "user" },
  })).json();
  const host = new URL(test.info().project.use.baseURL).host;
  const socket = new WebSocket(`ws://${host}/ws?room=${room}&name=${target}&type=user`,
    ["loca.v1", `loca.session.${targetSession.session_token}`]);
  await new Promise(resolve => socket.addEventListener("open", resolve));

  const smaster = "rr-refused-smaster";
  const code = await request.post("/smasters", { headers: MASTER, data: { name: smaster } });
  expect(code.ok(), await code.text()).toBeTruthy();
  const session = await (await request.post("/sessions", {
    headers: { "x-admin-token": (await code.json()).token }, data: { name: smaster, kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.addInitScript(({ token, expiresAt, name, room }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
    localStorage.setItem("loca-seated-rooms", JSON.stringify([room]));
  }, { token: session.session_token, expiresAt: session.expires_at, name: smaster, room });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await enter(page, room);
  await seat(page, target).locator("[data-seat-menu]").click();
  await page.locator("#seatMenu [data-seat-ask='kick']").click();
  await page.locator("#onlineList [role='alertdialog'] button", { hasText: "Yes, kick" }).click();
  await expect(page.locator("#feed .sysline", { hasText: `could not kick ${target}: ` }))
    .toContainText("cannot override a higher authority");
  await expect(seat(page, target)).toHaveCount(1);
  socket.close();
  await page.close();
});

test("kick asks a yes/no question in words; No changes nothing, Yes kicks", async ({ browser, request }) => {
  await seatPeople(request);
  const page = await masterPage(browser, request, { width: 390, height: 844 });
  page.on("dialog", dialog => { throw new Error(`a native dialog opened: ${dialog.message()}`); });
  const posts = [];
  page.on("request", r => { if (r.method() === "POST" && r.url().includes("/moderate")) posts.push(r.postData()); });

  await seat(page, LONG).locator("[data-seat-menu]").click();
  await page.locator("#seatMenu [role='menuitem']", { hasText: "Kick" }).click();
  const ask = page.locator("#onlineList [role='alertdialog']");
  await expect(ask).toContainText(`Kick ${LONG} from this loca?`);
  await expect(ask.locator("button")).toHaveText(["No", "Yes, kick"]);
  await ask.locator("button", { hasText: "No" }).click();
  await expect(ask).toHaveCount(0);
  await expect(seat(page, LONG)).toHaveCount(1);
  expect(posts).toEqual([]);
  const invites = await (await request.get(`/rooms/${ROOM}/invites`, { headers: MASTER })).json();
  expect(invites.map(i => i.name)).toContain(LONG);

  await seat(page, LONG).locator("[data-seat-menu]").click();
  await page.locator("#seatMenu [role='menuitem']", { hasText: "Kick" }).click();
  await page.locator("#onlineList [role='alertdialog'] button", { hasText: "Yes, kick" }).click();
  await expect(seat(page, LONG)).toHaveCount(0);
  expect(posts.map(p => JSON.parse(p))).toEqual([{ action: "kick", name: LONG }]);
  await page.close();
});
