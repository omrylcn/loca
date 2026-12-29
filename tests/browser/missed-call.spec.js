// A call leaves one quiet line in the Birebir, written by the server
// (docs/protocol.md, kind `call`): that nobody answered, or how long the two
// talked. Two real pages and the real
// call service: the caller rings from a second call connection of its own
// (no microphone is needed to ring), the person called sees it on the page.
const { test, expect } = require("./support/suite")(__filename);
const { personKnown } = require("./support/ready");
const MASTER = { "x-admin-token": "MASTER" };

async function person(request, name, fullName) {
  const admitted = await request.post("/smasters", { headers: MASTER, data: { name } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  const response = await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } });
  expect(response.ok(), await response.text()).toBeTruthy();
  const session = await response.json();
  const headers = { "x-session-token": session.session_token };
  const card = await request.put("/profile/card", { headers, data: { full_name: fullName } });
  expect(card.ok(), await card.text()).toBeTruthy();
  const profile = await (await request.get("/profile", { headers })).json();
  return { name, session, headers, id: profile.principal.id };
}
async function pair(request) {
  const tag = `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`;
  const caller = await person(request, `mc-${tag}-a`, "Deniz Aksoy");
  const callee = await person(request, `mc-${tag}-b`, "Selin Kaya");
  const dm = await request.post("/birebirs", { headers: caller.headers, data: { name: callee.name } });
  expect(dm.ok(), await dm.text()).toBeTruthy();
  return { caller, callee, room: (await dm.json()).birebir.room };
}
// Every page a test opens is closed when the test ends, passed or not: a page
// left open keeps polling and holding its sockets through the rest of the
// shard (a later test's trace showed eight of them still running).
const opened = [];
test.afterEach(async () => {
  for (const context of opened.splice(0)) await context.close();
});
async function openAs(browser, who, room, { micRefused = false } = {}) {
  const context = await browser.newContext();
  opened.push(context);
  const page = await context.newPage();
  await page.addInitScript(({ session, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token: session.session_token, expiresAt: session.expires_at, name }));
  }, who);
  // The person said no to the browser's microphone prompt.
  if (micRefused) await page.addInitScript(() => {
    Object.defineProperty(navigator.mediaDevices, "getUserMedia", { configurable: true,
      value: () => Promise.reject(Object.assign(new Error("denied"), { name: "NotAllowedError" })) });
  });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate(async room => { await fetchDms(); joinRoom(room); }, room);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(room);
  return page;
}
// Ring `room` from a second call connection of the page's own person, and
// return the call id once the server says it rings.
async function ring(page, room) {
  return page.evaluate(room => new Promise((resolve, reject) => {
    const ws = new WebSocket(`${location.origin.replace(/^http/, "ws")}/audio/ws`, ["loca.v1", `loca.session.${state.session}`]);
    window.__ringer = ws;
    ws.onmessage = event => {
      const frame = JSON.parse(event.data);
      if (frame.t === "ready") ws.send(JSON.stringify({ t: "invite", room }));
      else if (frame.t === "ringing") resolve(frame.call_id);
      else if (frame.t === "error") reject(new Error(frame.code));
    };
    ws.onerror = () => reject(new Error("call connection failed"));
  }), room);
}
const hangUp = (page, id) => page.evaluate(id => window.__ringer.send(JSON.stringify({ t: "end", call_id: id })), id);
const clock = ts => new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

test("a call nobody answered is one quiet line for both people, unread for the one called", async ({ browser, request }) => {
  const p = await pair(request);
  await request.post(`/rooms/${p.room}/messages`, { headers: p.callee.headers, data: { sender: p.callee.name, sender_type: "user", text: "Talk later?" } });
  const callee = await openAs(browser, p.callee, "lobby");
  const caller = await openAs(browser, p.caller, p.room);
  const id = await ring(caller, p.room);
  await expect(callee.locator("#audioCallAccept")).toBeVisible();
  await hangUp(caller, id);

  const mine = caller.locator("#feed .callline");
  await expect(mine).toHaveCount(1);
  await expect(mine).toContainText("You called · not answered");
  // Unread for the one called, in the sidebar.
  await callee.evaluate(() => refreshRooms());
  await expect(callee.locator("#dmList .unreadbadge")).toHaveText("1");
  // Said in words beside the count, for the one called only.
  await expect(callee.locator("#dmList .dmmissed")).toHaveText("Missed call");
  await caller.evaluate(() => refreshRooms());
  await expect(caller.locator("#dmList .dmmissed")).toHaveCount(0);

  await callee.evaluate(room => joinRoom(room), p.room);
  const theirs = callee.locator("#feed .callline");
  await expect(theirs).toHaveCount(1);
  const ts = await callee.evaluate(() => state.msgs.find(m => m.kind === "call").ts);
  await expect(theirs).toContainText("Deniz Aksoy called · not answered");
  await expect(theirs.locator("time")).toHaveText(` · ${clock(ts)}`);
  await expect(theirs.locator(".visuallyhidden")).toHaveText(`Deniz Aksoy called, not answered, at ${clock(ts)}.`);
  await expect(callee.locator("#dmList .unreadbadge")).toHaveCount(0);
  await expect(callee.locator("#dmList .dmmissed")).toHaveCount(0);

  // A note, not a message: nothing to answer; its one control is Call back.
  await expect(theirs.locator("button:not(.callback), .lineacts, .reactions")).toHaveCount(0);
  await expect(callee.locator("#feed .row")).toHaveCount(1);
  const callId = await callee.evaluate(() => state.msgs.find(m => m.kind === "call").id);
  await callee.evaluate(id => { startReply(id); togglePin(id); }, callId);
  expect(await callee.evaluate(() => [state.replyTo, state.pinned])).toEqual([null, null]);

  // An ordinary message still has its bubble and its actions.
  await request.post(`/rooms/${p.room}/messages`, { headers: p.caller.headers, data: { sender: p.caller.name, sender_type: "user", text: "Call me back" } });
  const row = callee.locator("#feed .row", { hasText: "Call me back" });
  await expect(row).toHaveCount(1);
  await expect(row.locator("[data-reply]")).toHaveCount(1);
  await expect(row.locator("[data-reactpick]")).toHaveCount(1);
});

test("a declined call says so on both sides", async ({ browser, request }) => {
  const p = await pair(request);
  const callee = await openAs(browser, p.callee, p.room);
  const caller = await openAs(browser, p.caller, p.room);
  await ring(caller, p.room);
  await callee.locator("#audioCallReject").click();
  await expect(callee.locator("#feed .callline")).toContainText("Deniz Aksoy called · you declined");
  await expect(caller.locator("#feed .callline")).toContainText("You called · declined");
  await expect(callee.locator("#feed .callline")).toHaveCount(1);
  await expect(caller.locator("#feed .callline")).toHaveCount(1);
});

test("Accept with a refused microphone is not a decline", async ({ browser, request }) => {
  const p = await pair(request);
  const callee = await openAs(browser, p.callee, p.room, { micRefused: true });
  const caller = await openAs(browser, p.caller, p.room);
  await ring(caller, p.room);
  await callee.locator("#audioCallAccept").click();
  await expect(callee.locator("#feed .callline")).toContainText("Deniz Aksoy called · not answered");
  await expect(caller.locator("#feed .callline")).toContainText("You called · not answered");
  await expect(callee.locator("#feed .callline")).toHaveCount(1);
  await expect(callee.locator("#feed")).not.toContainText("declined");
});

test("leaving the page while it rings is not a decline", async ({ browser, request }) => {
  const p = await pair(request);
  const callee = await openAs(browser, p.callee, p.room);
  const caller = await openAs(browser, p.caller, p.room);
  await ring(caller, p.room);
  await expect(callee.locator("#audioCallAccept")).toBeVisible();
  await callee.reload();
  await expect(caller.locator("#feed .callline")).toContainText("You called · not answered");
  await expect(caller.locator("#feed .callline")).toHaveCount(1);
  await expect(caller.locator("#feed")).not.toContainText("declined");
});

const SDP = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
// The answering side of a call, from a second call connection of the page's
// own person: ready before the ring, so it rings too.
async function answerer(page) {
  await page.evaluate(() => new Promise((resolve, reject) => {
    const ws = new WebSocket(`${location.origin.replace(/^http/, "ws")}/audio/ws`, ["loca.v1", `loca.session.${state.session}`]);
    window.__answerer = ws;
    ws.onmessage = event => { if (JSON.parse(event.data).t === "ready") resolve(); };
    ws.onerror = () => reject(new Error("call connection failed"));
  }));
}
// Keep every frame `socket` (a window global) receives from now on, and
// wait until one of type `t` has come.
const record = (page, socket) => page.evaluate(socket => {
  (window.__frames ||= {})[socket] = [];
  window[socket].addEventListener("message", event => window.__frames[socket].push(JSON.parse(event.data)));
}, socket);
const frameOn = (page, socket, t) => expect.poll(() => page.evaluate(([socket, t]) =>
  (window.__frames?.[socket] || []).some(frame => frame.t === t), [socket, t])).toBe(true);
const sendOn = (page, socket, frame) => page.evaluate(([socket, frame]) => window[socket].send(JSON.stringify(frame)), [socket, frame]);

test("a call that was connected leaves one line with its length, unread for nobody, with Call back for the person who can call", async ({ browser, request }) => {
  const p = await pair(request);
  const callee = await openAs(browser, p.callee, "lobby");
  const caller = await openAs(browser, p.caller, p.room, { micRefused: true });
  await answerer(callee);
  await record(callee, "__answerer");
  const id = await ring(caller, p.room);
  await record(caller, "__ringer");
  await sendOn(callee, "__answerer", { t: "accept", call_id: id });
  await frameOn(caller, "__ringer", "accepted");
  await sendOn(caller, "__ringer", { t: "offer", call_id: id, sdp: SDP });
  await frameOn(callee, "__answerer", "offer");
  await sendOn(callee, "__answerer", { t: "answer", call_id: id, sdp: SDP });
  await frameOn(caller, "__ringer", "answer");
  // The audio connected (a browser in the call says so once).
  await sendOn(callee, "__answerer", { t: "connected", call_id: id });
  await hangUp(caller, id);

  // The caller, in the Birebir: one line, the other person and the length.
  const mine = caller.locator("#feed .callline");
  await expect(mine).toHaveCount(1);
  await expect(mine).toContainText(/^You talked with Selin Kaya · 0:0\d/);
  // The person called: no unread count and no chime for a conversation
  // they were in.
  await callee.evaluate(() => { window.__soundLog = []; return refreshRooms(); });
  await expect.poll(() => callee.evaluate(room => state.roomLatest[room] || 0, p.room)).toBeGreaterThan(0);
  await expect(callee.locator("#dmList .unreadbadge")).toHaveCount(0);
  expect(await callee.evaluate(() => window.__soundLog.length)).toBe(0);
  await callee.evaluate(room => joinRoom(room), p.room);
  await expect(callee.locator("#feed .callline")).toContainText(/^You talked with Deniz Aksoy · 0:0\d/);
  await expect(callee.locator("#feed .callline .visuallyhidden")).toHaveText(/^You talked with Deniz Aksoy, 0:0\d, at /);

  // Call back: a quiet phone, seen on hover or focus, named for the person,
  // and pressing it is pressing the header's phone (this browser then asks
  // for the microphone, which the person refused here).
  const back = mine.locator(".callback");
  await expect(back).toHaveAttribute("aria-label", "Call Selin Kaya back");
  expect(await back.evaluate(b => getComputedStyle(b).opacity)).toBe("0");
  await mine.hover();
  await expect.poll(() => back.evaluate(b => getComputedStyle(b).opacity)).toBe("1");
  await caller.mouse.move(5, 5);
  await back.focus();
  await expect(back).toBeFocused();
  await expect.poll(() => back.evaluate(b => getComputedStyle(b).opacity)).toBe("1");
  await back.press("Enter");
  await expect(caller.locator("#audioCallStatus")).toContainText("Microphone permission was denied");
  for (const page of [caller, callee]) await page.context().close();
});

test("Call back is offered only where a call can start: not while a call rings", async ({ browser, request }) => {
  const p = await pair(request);
  const callee = await openAs(browser, p.callee, p.room);
  const caller = await openAs(browser, p.caller, p.room);
  await ring(caller, p.room).then(id => hangUp(caller, id));
  const line = callee.locator("#feed .callline");
  await expect(line).toHaveCount(1);
  await expect.poll(() => callee.evaluate(() => document.body.classList.contains("audio-call-back"))).toBe(true);
  await expect(line.locator(".callback")).toBeAttached();
  expect(await line.locator(".callback").evaluate(b => getComputedStyle(b).display)).not.toBe("none");
  // A call ringing in this tab: Call back steps aside. (The server spaces
  // one person's invites two seconds apart.)
  await caller.waitForTimeout(2_100); // real: the server's clock spaces the invites
  const id = await ring(caller, p.room);
  await expect(callee.locator("#audioCallAccept")).toBeVisible();
  expect(await line.locator(".callback").evaluate(b => getComputedStyle(b).display)).toBe("none");
  await hangUp(caller, id);
  for (const page of [caller, callee]) await page.context().close();
});
