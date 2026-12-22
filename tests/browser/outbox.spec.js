// The Outbox in the page: an agent whose coworker asks to see its messages
// outside their places writes in a Ground loca; everyone there sees one
// wordless line that it waits; the coworker finds the message at the top of
// People › Coworker (from the notice too), and approves it, edits it or
// discards it. A sent one arrives once with "checked by @coworker" (and
// "edited"); a discarded one never arrives. Only the approver sees the list
// and sets the policy (on the agent's row there), and the policy is kept. Every name is
// invented per test, so the spec runs again on a server already used.
const { test, expect } = require("@playwright/test");
const { doorEmail } = require("./support/door");
const { agentInvite } = require("./support/lobby");

const MASTER = { "x-admin-token": "MASTER" };
// The Outbox holds only where every writer is proven (invite-only entry, an
// admin key, sessions required): the suite's invite-only server
// (playwright.config.js). The main one shares a Building key, so there the
// approver is told the Outbox cannot work.
const BASE = process.env.INVITE_ONLY_URL;
const MAIN = `http://127.0.0.1:${process.env.PLAYWRIGHT_PORT || "18787"}`;
test.use({ baseURL: BASE });
// A notice rides the 5 s health poll: allow a couple of ticks.
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).token;
}

async function sessionOf(request, key, name, kind) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return { "x-session-token": (await r.json()).session_token };
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

// A person signed in through the door with their key, on My loca.
async function signIn(browser, name, key) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 860 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(key);
  await page.locator("#doorEmail").fill(doorEmail(key));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
  return { page, errors };
}

// A person seated in `room` through its invite, the loca open.
async function seatedReader(browser, request, room, name) {
  await admit(request, name, "user");
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name, kind: "user" } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const { token } = await invited.json();
  const context = await browser.newContext({ viewport: { width: 1280, height: 860 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.evaluate(r => window.doConnect(r), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return { page, errors };
}

// A person signed in with their own key and called into `room`, the loca open.
async function seatedMember(browser, request, room, name) {
  const key = await admit(request, name, "user");
  const signedIn = await signIn(browser, name, key);
  const called = await request.post(`/rooms/${room}/call`, { headers: MASTER, data: { name } });
  expect(called.status(), await called.text()).toBe(201);
  await expect.poll(() => signedIn.page.evaluate(r => (state.rooms || []).some(x => x.room === r), room), TICK).toBe(true);
  await signedIn.page.evaluate(r => joinRoom(r), room);
  await expect.poll(() => signedIn.page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
  return signedIn;
}

// The stage: the approver (coworker of the agent), the agent seated in a
// Ground loca with its own loca session, the agent's policy as given.
async function stage(request, policy = "outside") {
  const t = tag();
  const names = { approver: `ob-ada-${t}`, agent: `ob-atlas-${t}`, reader: `ob-mert-${t}`, room: `ob-room-${t}` };
  const approverKey = await admit(request, names.approver, "user");
  const agentKey = await admit(request, names.agent, "agent");
  const approverH = await sessionOf(request, approverKey, names.approver, "user");
  const agentH = await sessionOf(request, agentKey, names.agent, "agent");
  const asked = await request.put("/profile/coworker", { headers: agentH, data: { name: names.approver } });
  expect(asked.status(), await asked.text()).toBe(202);
  const accepted = await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: approverH });
  expect(accepted.ok(), await accepted.text()).toBeTruthy();
  const made = await request.post("/rooms", { headers: MASTER, data: { name: names.room } });
  expect(made.status(), await made.text()).toBe(201);
  const invited = await request.post(`/rooms/${names.room}/invites`, { headers: MASTER, data: { name: names.agent } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const invite = await agentInvite(BASE, agentKey, names.room);
  const seated = await request.post("/sessions", {
    headers: { "x-room-token": invite }, data: { name: names.agent, kind: "agent", loca: names.room },
  });
  expect(seated.ok(), await seated.text()).toBeTruthy();
  const agentLoca = { "x-session-token": (await seated.json()).session_token };
  const agentId = await principalOf(request, names.agent);
  if (policy !== "free") {
    const set = await request.put(`/people/${agentId}/outbox-policy`, { headers: approverH, data: { policy } });
    expect(set.ok(), await set.text()).toBeTruthy();
  }
  return { names, approverKey, approverH, agentKey, agentId, agentLoca };
}

async function agentSays(request, s, text) {
  const r = await request.post(`/rooms/${s.names.room}/messages`, {
    headers: s.agentLoca, data: { sender: s.names.agent, sender_type: "agent", text },
  });
  return r;
}

// The approver's People › Coworker, the list read again.
async function openDesk(page) {
  await page.evaluate(() => fetchCoworkerDesk());
  await page.locator("#tabPeople").click();
  await page.locator("#btabCoworker").click();
  await expect(page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true");
}
// The approver's Outbox: at the top of People › Coworker.
async function openOutbox(page) {
  await openDesk(page);
  await expect(page.locator("#obxPanel")).toBeVisible();
}

// The reader says something and sees it arrive: frames come in order, so
// what was not shown before it was never sent.
async function readerMark(reader) {
  const mark = `mark ${tag()}`;
  await reader.page.locator("#msg").fill(mark);
  await reader.page.locator("#sendBtn").click();
  await expect(reader.page.locator("#feed .row", { hasText: mark })).toHaveCount(1);
}

// The agent at the table, so its card opens from the roster; closed by the caller.
async function seatAgent(s) {
  const host = new URL(BASE).host;
  const seat = new WebSocket(`ws://${host}/ws?room=${s.names.room}&name=${s.names.agent}&type=agent`,
    ["loca.v1", `loca.session.${s.agentLoca["x-session-token"]}`]);
  await new Promise((resolve, reject) => {
    seat.addEventListener("message", e => { if (JSON.parse(e.data).t === "history") resolve(); });
    seat.addEventListener("close", e => reject(new Error(`the agent's seat closed (${e.code})`)));
    seat.addEventListener("error", () => reject(new Error("the agent's seat was refused")));
  });
  return seat;
}

const rowOf = (page, text) => page.locator("#obxList .obxrow", { hasText: text });
const waitLine = (s) => `@${s.names.agent}'s reply waits for @${s.names.approver}'s approval`;

test("a held reply waits with a wordless line, and its approver's Approve sends it once, checked", async ({ browser, request }) => {
  const s = await stage(request);
  const reader = await seatedReader(browser, request, s.names.room, s.names.reader);
  const words = `the build passed on ${tag()}`;
  const held = await agentSays(request, s, words);
  expect(held.status(), await held.text()).toBe(202);

  // Everyone there sees that it waits, never the words.
  await expect(reader.page.locator("#outboxLines")).toHaveText(waitLine(s));
  await readerMark(reader);
  await expect(reader.page.locator("#feed")).not.toContainText(words);

  // The approver: the notice opens the Outbox; the tab carries the count.
  const approver = await signIn(browser, s.names.approver, s.approverKey);
  await expect.poll(() => approver.page.evaluate(() => state.notif.items.some(n => n.action === "outbox")), TICK).toBe(true);
  await approver.page.locator("#notifBell").click();
  await approver.page.locator(".notifitem", { hasText: `Outbox: @${s.names.agent} waits` })
    .getByRole("button", { name: "Open your Outbox" }).click();
  await expect(approver.page.locator("#obxPanel")).toBeVisible();
  await expect(approver.page.locator("#btabCoworker")).toHaveAttribute("aria-selected", "true");
  await expect(approver.page.locator("#btabCoworkerOutbox [aria-hidden]")).toHaveText("1");
  await expect(approver.page.locator("#btabCoworkerOutbox .visuallyhidden")).toHaveText(" (1 message waiting for your approval)");
  const row = rowOf(approver.page, words);
  await expect(row).toContainText(`@${s.names.agent}`);
  await expect(row).toContainText(`in ${s.names.room}`);
  await expect(row).toContainText("read by 1 person");
  await expect(row).toContainText(/expires in (23|24) hours/);
  await expect(row.locator(".obxtext")).toHaveText(words);

  await row.getByRole("button", { name: "Approve" }).click();
  await expect(approver.page.locator("#obxStatus")).toContainText(`Sent: @${s.names.agent}'s message`);
  await expect(approver.page.locator("#btabCoworkerOutbox")).toBeHidden();

  // The reader: the line goes, the message comes once, checked.
  const arrived = reader.page.locator("#feed .row", { hasText: words });
  await expect(arrived).toHaveCount(1);
  await expect(arrived.locator(".outboxchecked")).toHaveText(`checked by @${s.names.approver}`);
  await expect(reader.page.locator("#outboxLines")).toBeHidden();
  // A late page reads the same: no line, the mark kept.
  await reader.page.reload();
  await reader.page.evaluate(r => joinRoom(r), s.names.room);
  await expect(reader.page.locator("#feed .row", { hasText: words }).locator(".outboxchecked")).toHaveText(`checked by @${s.names.approver}`);
  await expect(reader.page.locator("#outboxLines")).toBeHidden();
  expect([...reader.errors, ...approver.errors]).toEqual([]);
});

test("a late page sees the waiting line, and Edit sends the edited words marked edited", async ({ browser, request }) => {
  const s = await stage(request);
  const words = `draft words ${tag()}`;
  expect((await agentSays(request, s, words)).status()).toBe(202);
  // Opened after it was held: the line is read with the loca.
  const reader = await seatedReader(browser, request, s.names.room, s.names.reader);
  await expect(reader.page.locator("#outboxLines")).toHaveText(waitLine(s));

  const approver = await signIn(browser, s.names.approver, s.approverKey);
  await openOutbox(approver.page);
  const row = rowOf(approver.page, words);
  await row.getByRole("button", { name: "Edit" }).click();
  const box = approver.page.locator(`#obxList textarea`);
  await expect(box).toBeFocused();
  await expect(box).toHaveValue(words);
  const edited = `checked words ${tag()}`;
  await box.fill(edited);
  await approver.page.getByRole("button", { name: "Send edited" }).click();
  await expect(approver.page.locator("#obxStatus")).toContainText("Sent as edited");

  const arrived = reader.page.locator("#feed .row", { hasText: edited });
  await expect(arrived).toHaveCount(1);
  await expect(arrived.locator(".outboxchecked")).toHaveText(`checked by @${s.names.approver} · edited`);
  await expect(reader.page.locator("#feed")).not.toContainText(words);
  await expect(reader.page.locator("#outboxLines")).toBeHidden();
  expect([...reader.errors, ...approver.errors]).toEqual([]);
});

test("Discard is asked once in the row, sends nothing, and the line goes; a later message waits behind", async ({ browser, request }) => {
  const s = await stage(request);
  const reader = await seatedReader(browser, request, s.names.room, s.names.reader);
  const first = `first words ${tag()}`, second = `second words ${tag()}`;
  expect((await agentSays(request, s, first)).status()).toBe(202);
  expect((await agentSays(request, s, second)).status()).toBe(202);
  await expect(reader.page.locator("#outboxLines")).toHaveText(waitLine(s));

  const approver = await signIn(browser, s.names.approver, s.approverKey);
  await openOutbox(approver.page);
  await expect(approver.page.locator("#btabCoworkerOutbox [aria-hidden]")).toHaveText("2");
  // Oldest first; only the first may be approved or edited.
  await expect(approver.page.locator("#obxList .obxrow").first()).toContainText(first);
  const behind = rowOf(approver.page, second);
  await expect(behind).toContainText(`Waits behind an earlier message of @${s.names.agent}`);
  await expect(behind.getByRole("button", { name: "Approve" })).toHaveCount(0);
  await expect(behind.getByRole("button", { name: "Edit" })).toHaveCount(0);

  const row = rowOf(approver.page, first);
  await row.getByRole("button", { name: "Discard" }).click();
  await expect(row).toContainText("Discard it?");
  await expect(row.getByRole("button", { name: "Keep" })).toBeFocused();
  await row.getByRole("button", { name: "Keep" }).click();
  await expect(row.getByRole("button", { name: "Approve" })).toBeVisible();
  await row.getByRole("button", { name: "Discard" }).click();
  await row.getByRole("button", { name: "Discard" }).click();
  await expect(approver.page.locator("#obxStatus")).toContainText("was not sent");
  await expect(rowOf(approver.page, first)).toHaveCount(0);
  // The second is first in line now.
  await expect(rowOf(approver.page, second).getByRole("button", { name: "Approve" })).toBeVisible();
  await rowOf(approver.page, second).getByRole("button", { name: "Discard" }).click();
  await rowOf(approver.page, second).getByRole("button", { name: "Discard" }).click();
  await expect(approver.page.locator("#obxList")).toContainText("Nothing waits for your approval.");

  await expect(reader.page.locator("#outboxLines")).toBeHidden();
  await readerMark(reader);
  await expect(reader.page.locator("#feed")).not.toContainText(first);
  await expect(reader.page.locator("#feed")).not.toContainText(second);
  expect([...reader.errors, ...approver.errors]).toEqual([]);
});

test("only the approver sees the list and the policy; the policy is saved and kept", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const s = await stage(request, "free");
  const approver = await signIn(browser, s.names.approver, s.approverKey);
  // Nothing waits: no section; the agent's row offers the three policies.
  await openDesk(approver.page);
  const select = approver.page.locator("#coworkerPane .cwagent", { hasText: `@${s.names.agent}` }).locator("[data-ob-part=policy]");
  await expect(select).toHaveValue("free");
  await expect(select.locator("option")).toHaveText(["Send freely", "Ask me outside our places", "Ask me always"]);
  // What the chosen policy does, said under the row, as the server words it.
  const says = approver.page.locator("#coworkerPane .cwagent", { hasText: `@${s.names.agent}` }).locator(".obsays");
  await expect(says).toHaveText("Its messages go out at once, wherever it writes.");
  await expect(approver.page.locator("#obxPanel")).toBeHidden();
  await select.selectOption("outside");
  await expect(approver.page.locator("#coworkerPane .cwagent", { hasText: `@${s.names.agent}` }).locator(".cwoutbox .cwsaid")).toHaveText("Saved.");
  await expect(says).toContainText("except in the approver's Birebir with it and in the approver's My loca");
  const kept = await (await request.get(`/people/${s.agentId}/outbox-policy`, { headers: s.approverH })).json();
  expect(kept.policy).toBe("outside");

  // Kept across a reload; the agent's card says it, read only.
  await approver.page.reload();
  await openDesk(approver.page);
  await expect(select).toHaveValue("outside");
  await approver.page.locator("#homeLink").click();
  await approver.page.locator("#tabAgents").click();
  await approver.page.locator(`#mlAgentsHere [data-ml-row="${s.names.agent}"] [data-person-ref]`).click();
  await expect(approver.page.locator("#personCardOutboxPolicy")).toHaveText("Ask me outside our places · you check every message");
  await expect(approver.page.locator("#personCardOutboxSays")).toContainText("except in the approver's Birebir with it");
  await expect(approver.page.locator("#personCardOutbox select")).toHaveCount(0);

  // Someone else: a message waits, and they see no list, no count, no control.
  expect((await agentSays(request, s, `for the approver only ${tag()}`)).status()).toBe(202);
  const reader = await seatedMember(browser, request, s.names.room, s.names.reader);
  await expect(reader.page.locator("#outboxLines")).toHaveText(waitLine(s));
  const seat = await seatAgent(s);
  await expect.poll(() => reader.page.evaluate(id => !!personIdentityById(id), s.agentId), TICK).toBe(true);
  // The card asks for the policy and is refused: no section.
  const refused = reader.page.waitForResponse(r => r.url().endsWith(`/people/${s.agentId}/outbox-policy`));
  await reader.page.evaluate(id => openPersonCardById(id), s.agentId);
  await expect(reader.page.locator("#personCard")).toBeVisible();
  expect((await refused).status()).toBe(403);
  await expect(reader.page.locator("#personCardOutbox")).toBeEmpty();
  await expect(reader.page.locator("#personCardOutboxPolicy")).toHaveCount(0);
  // Their own list, read: nothing in it, no count, and no Coworker tab to show it.
  await expect.poll(() => reader.page.evaluate(() => outbox.describe().status)).toBe("ready");
  expect(await reader.page.evaluate(() => outbox.describe().count)).toBe(0);
  await reader.page.locator("#personCardClose").click();
  await expect(reader.page.locator("#tabPeople")).toBeHidden();
  await expect(reader.page.locator("#btabCoworkerOutbox")).toBeHidden();
  await expect(reader.page.locator("#obxPanel")).toBeHidden();
  seat.close();
  expect([...reader.errors, ...approver.errors]).toEqual([]);
});

test("a decision in another tab leaves with its reason; an open edit says it was not sent; the focus stays in the list", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stage(request);
  const first = `tab words ${tag()}`, second = `later words ${tag()}`;
  expect((await agentSays(request, s, first)).status()).toBe(202);
  expect((await agentSays(request, s, second)).status()).toBe(202);
  const a = await signIn(browser, s.names.approver, s.approverKey);
  const b = await signIn(browser, s.names.approver, s.approverKey);
  await openOutbox(a.page);
  await openOutbox(b.page);
  await expect(a.page.locator("#obxList .obxrow")).toHaveCount(2);
  await expect(b.page.locator("#obxList .obxrow")).toHaveCount(2);

  // In B: Approve the first; the focus goes to the next row's Approve.
  await b.page.bringToFront();
  await rowOf(b.page, first).getByRole("button", { name: "Approve" }).click();
  await expect(b.page.locator("#obxStatus")).toContainText("Sent:");
  await expect(rowOf(b.page, second).getByRole("button", { name: "Approve" })).toBeFocused();

  // A reads its list again: the row goes, and A is told why.
  await a.page.locator("#btabCoworker").click();
  await expect(rowOf(a.page, first)).toHaveCount(0);
  await expect(a.page.locator("#obxStatus")).toHaveText(`@${s.names.agent}'s message in ${s.names.room} was decided elsewhere or expired.`);

  // A edits the second while B discards it: A's edit is said not to be sent.
  await rowOf(a.page, second).getByRole("button", { name: "Edit" }).click();
  await a.page.locator("#obxList textarea").fill("words that never go");
  const discard = rowOf(b.page, second);
  await b.page.bringToFront();
  await discard.getByRole("button", { name: "Discard" }).click();
  await discard.getByRole("button", { name: "Discard" }).click();
  await expect(b.page.locator("#obxList")).toContainText("Nothing waits for your approval.");
  // Its sentence keeps the section there: the focus is on its title.
  await expect(b.page.locator("#obxTitle")).toBeFocused();
  // A reads its list on its own every 15 s while it is on screen.
  await expect(a.page.locator("#obxStatus")).toHaveText(
    `@${s.names.agent}'s message in ${s.names.room} expired or was decided elsewhere; your edit was not sent.`, { timeout: 25_000 });
  await expect(a.page.locator("#obxList textarea")).toHaveCount(0);
  expect([...a.errors, ...b.errors]).toEqual([]);
});

test("a refused decision says why in words; one press sends one request; a file and a reply are shown; sign-out leaves nothing", async ({ browser, request }) => {
  const s = await stage(request, "free");
  // Something to reply to, said while its words went out freely.
  const said = await agentSays(request, s, `the question ${tag()}`);
  expect(said.status()).toBe(201);
  const asked = await said.json();
  const set = await request.put(`/people/${s.agentId}/outbox-policy`, { headers: s.approverH, data: { policy: "outside" } });
  expect(set.ok()).toBeTruthy();
  const upload = await request.post(`/rooms/${s.names.room}/attachments`, {
    headers: { ...s.agentLoca, "x-filename": "notes-for-ada.txt", "content-type": "text/plain" },
    data: Buffer.from("plain notes\n"),
  });
  expect(upload.ok(), await upload.text()).toBeTruthy();
  const words = `with a file ${tag()}`;
  const held = await request.post(`/rooms/${s.names.room}/messages`, {
    headers: s.agentLoca,
    data: { sender: s.names.agent, sender_type: "agent", text: words, reply_to: asked.id, attachments: [(await upload.json()).id] },
  });
  expect(held.status(), await held.text()).toBe(202);

  const approver = await signIn(browser, s.names.approver, s.approverKey);
  await openOutbox(approver.page);
  const row = rowOf(approver.page, words);
  await expect(row.locator(".obxfile")).toContainText("notes-for-ada.txt");
  await expect(row).toContainText(`replies to @${s.names.agent}'s message`);

  // The server refuses: its reason, in words, and the row stays.
  const approveUrl = /\/outbox\/\d+\/approve$/;
  await approver.page.route(approveUrl, r => r.fulfill({ status: 409, body: "not first in line" }));
  await row.getByRole("button", { name: "Approve" }).click();
  await expect(approver.page.locator("#obxStatus")).toHaveText(`An earlier message of @${s.names.agent} in ${s.names.room} waits first: decide that one first.`);
  await expect(row.locator(".obxerr")).toHaveText(`An earlier message of @${s.names.agent} in ${s.names.room} waits first: decide that one first.`);
  await expect(row.getByRole("button", { name: "Approve" })).toBeFocused();
  await approver.page.unroute(approveUrl);
  await approver.page.route(approveUrl, r => r.fulfill({ status: 401, body: "session token required (POST /sessions)" }));
  await row.getByRole("button", { name: "Approve" }).click();
  await expect(approver.page.locator("#obxStatus")).toHaveText("You are signed out. Sign in again to decide.");
  await expect(approver.page.locator("#coworkerPane")).not.toContainText("POST /sessions");
  await approver.page.unroute(approveUrl);

  // The agent left: said so, and Discard is still there.
  await approver.page.route(approveUrl, r => r.fulfill({ status: 409, body: "the agent left" }));
  await row.getByRole("button", { name: "Approve" }).click();
  await expect(approver.page.locator("#obxStatus")).toHaveText(
    `@${s.names.agent} is no longer in the Building or in ${s.names.room}, so it cannot be sent. You can still discard it.`);
  await expect(row.getByRole("button", { name: "Discard" })).toBeVisible();
  await approver.page.unroute(approveUrl);

  // A double press sends one request. The list read after it is held back,
  // so a read that brought the decided row back would show it; once it is
  // let go, the row stays gone, and another press finds nothing to send.
  const posts = [];
  approver.page.on("request", r => { if (r.method() === "POST" && approveUrl.test(r.url())) posts.push(r.url()); });
  let letGo;
  const gate = new Promise(resolve => { letGo = resolve; });
  const isList = u => new URL(u).pathname === "/outbox";
  await approver.page.route(isList, async r => { await gate; await r.continue(); });
  await row.getByRole("button", { name: "Approve" }).dblclick();
  await expect(approver.page.locator("#obxStatus")).toHaveText(`Sent: @${s.names.agent}'s message in ${s.names.room}.`);
  await expect(rowOf(approver.page, words)).toHaveCount(0);
  const listed = approver.page.waitForResponse(r => new URL(r.url()).pathname === "/outbox");
  letGo();
  await listed;
  await approver.page.unroute(isList);
  const again = rowOf(approver.page, words).getByRole("button", { name: "Approve" });
  if (await again.count()) await again.click();
  await expect(rowOf(approver.page, words)).toHaveCount(0);
  expect(posts.length).toBe(1);

  // An expired one (410), answered by a stand-in server: it goes, and says so.
  const later = `later ${tag()}`;
  expect((await agentSays(request, s, later)).status()).toBe(202);
  await approver.page.locator("#btabCoworker").click();
  await expect(rowOf(approver.page, later)).toHaveCount(1);
  await approver.page.route(approveUrl, r => r.fulfill({ status: 410, body: "expired" }));
  await rowOf(approver.page, later).getByRole("button", { name: "Approve" }).click();
  await expect(approver.page.locator("#obxStatus")).toHaveText(`@${s.names.agent}'s message in ${s.names.room} expired and was not sent.`);
  await approver.page.unroute(approveUrl);

  await expect(rowOf(approver.page, later)).toHaveCount(0);

  // Signing out leaves no word of a waiting message in the page.
  const kept = `kept ${tag()}`;
  expect((await agentSays(request, s, kept)).status()).toBe(202);
  await approver.page.locator("#btabCoworker").click();
  await expect(rowOf(approver.page, kept)).toHaveCount(1);
  await approver.page.evaluate(() => signOutHere());
  await expect.poll(() => approver.page.evaluate(() => document.getElementById("obxList").innerHTML)).toBe("");
  await expect(approver.page.locator("#btabCoworkerOutbox")).toBeHidden();
  expect(await approver.page.evaluate(words => document.body.innerHTML.includes(words), kept)).toBe(false);
  expect(approver.errors).toEqual([]);
});

test("a page that approves nothing reads no list on a frame, and a reconnect draws the line it missed", async ({ browser, request }) => {
  const s = await stage(request);
  // A person with their own key: their list is read, and holds nothing.
  const reader = await seatedMember(browser, request, s.names.room, s.names.reader);
  await expect.poll(() => reader.page.evaluate(() => outbox.describe().status)).toBe("ready");
  const reads = [];
  reader.page.on("request", r => { if (new URL(r.url()).pathname === "/outbox") reads.push(r.url()); });

  const held = await agentSays(request, s, `framed ${tag()}`);
  expect(held.status()).toBe(202);
  await expect(reader.page.locator("#outboxLines")).toHaveText(waitLine(s));
  const decided = await request.post(`/outbox/${(await held.json()).hold_id}/discard`, { headers: s.approverH });
  expect(decided.ok(), await decided.text()).toBeTruthy();
  await expect(reader.page.locator("#outboxLines")).toBeHidden();
  expect(reads).toEqual([]);

  // Away from the loca's socket while a message is held: no frame reaches
  // the page; the reconnect reads the line with the history.
  await reader.page.evaluate(() => { state.ws.onclose = null; state.ws.close(); });
  await expect.poll(() => reader.page.evaluate(() => state.ws.readyState)).toBe(3);
  expect((await agentSays(request, s, `missed ${tag()}`)).status()).toBe(202);
  await reader.page.evaluate(() => openWs());
  await expect(reader.page.locator("#outboxLines")).toHaveText(waitLine(s));
  expect(reads).toEqual([]);
  expect(reader.errors).toEqual([]);
});

// A one-pixel PNG, a real image the server's sniff accepts.
const PIXEL = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");

test("the approver opens a held file before deciding: an image in place, text in a tab, from the hold", async ({ browser, request }) => {
  const s = await stage(request);
  const ids = [];
  for (const [name, type, data] of [["pixel.png", "image/png", PIXEL], ["plan.txt", "text/plain", Buffer.from("the plan in plain words\n")]]) {
    const up = await request.post(`/rooms/${s.names.room}/attachments`, { headers: { ...s.agentLoca, "x-filename": name, "content-type": type }, data });
    expect(up.ok(), await up.text()).toBeTruthy();
    ids.push((await up.json()).id);
  }
  const words = `two files ${tag()}`;
  const held = await request.post(`/rooms/${s.names.room}/messages`, {
    headers: s.agentLoca, data: { sender: s.names.agent, sender_type: "agent", text: words, attachments: ids },
  });
  expect(held.status(), await held.text()).toBe(202);
  const holdId = (await held.json()).hold_id;

  const approver = await signIn(browser, s.names.approver, s.approverKey);
  const reads = [];
  approver.page.on("request", r => { if (/\/outbox\/\d+\/attachments\//.test(r.url())) reads.push(new URL(r.url()).pathname); });
  await openOutbox(approver.page);
  const row = rowOf(approver.page, words);

  // The image opens in place, read from the hold with the session.
  await row.getByRole("button", { name: "Open pixel.png" }).click();
  const preview = approver.page.locator("dialog.imagepreview img");
  await expect(preview).toBeVisible();
  expect(await preview.evaluate(img => img.naturalWidth)).toBe(1);
  await approver.page.getByRole("button", { name: "Close image preview" }).click();
  await expect(approver.page.locator("dialog.imagepreview")).toHaveCount(0);

  // A file whose hold was decided meanwhile (a stand-in answer): said so.
  const fileUrl = new RegExp(`/outbox/${holdId}/attachments/${ids[0]}$`);
  await approver.page.route(fileUrl, r => r.fulfill({ status: 410, body: "gone" }));
  await row.getByRole("button", { name: "Open pixel.png" }).click();
  await expect(approver.page.locator("#obxStatus")).toHaveText("That message was decided; its files are no longer held.");
  await approver.page.unroute(fileUrl);

  // Text opens in a tab of its own.
  const tab = approver.page.context().waitForEvent("page");
  await row.getByRole("button", { name: "Open plan.txt" }).click();
  await expect((await tab).locator("body")).toContainText("the plan in plain words");
  expect(reads).toEqual([`/outbox/${holdId}/attachments/${ids[0]}`, `/outbox/${holdId}/attachments/${ids[0]}`, `/outbox/${holdId}/attachments/${ids[1]}`]);
  expect(approver.errors).toEqual([]);
});

test("each agent's policy comes with the Coworker tab's one list, with no policy read per agent", async ({ browser, request }) => {
  const s = await stage(request);
  const approver = await signIn(browser, s.names.approver, s.approverKey);
  const policyReads = [];
  approver.page.on("request", r => { if (r.url().includes("/outbox-policy")) policyReads.push(r.url()); });
  const listed = approver.page.waitForResponse(r => new URL(r.url()).pathname === "/coworker/agents");
  await openDesk(approver.page);
  await listed;
  const row = approver.page.locator("#coworkerPane .cwagent", { hasText: `@${s.names.agent}` }).locator(".cwoutbox");
  await expect(row.locator("[data-ob-part=policy]")).toHaveValue("outside");
  await expect(approver.page.locator("#obxPanel")).toBeHidden();
  expect(policyReads).toEqual([]);
  expect(approver.errors).toEqual([]);
});

test.describe("where writers are not proven", () => {
  test.use({ baseURL: MAIN });

  test("the approver sees the policy, not offered, and why", async ({ browser, request }) => {
    const t = tag();
    const human = `ob-una-${t}`, agentName = `ob-vega-${t}`;
    const humanKey = await admit(request, human, "user");
    const agentKey = await admit(request, agentName, "agent");
    const humanH = await sessionOf(request, humanKey, human, "user");
    const agentH = await sessionOf(request, agentKey, agentName, "agent");
    const asked = await request.put("/profile/coworker", { headers: agentH, data: { name: human } });
    expect(asked.status(), await asked.text()).toBe(202);
    expect((await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: humanH })).ok()).toBeTruthy();
    const agentId = await principalOf(request, agentName);
    // The server refuses to turn it on here, with its sentence.
    const refused = await request.put(`/people/${agentId}/outbox-policy`, { headers: humanH, data: { policy: "outside" } });
    expect(refused.status()).toBe(409);

    const page = (await signIn(browser, human, humanKey)).page;
    const why = "The Outbox needs a Building where every writer is proven: invite-only entry, an admin key and sessions required.";
    // Its row in People › Coworker: the policy shown, not offered, and why.
    await openDesk(page);
    const row = page.locator("#coworkerPane .cwagent", { hasText: `@${agentName}` }).locator(".cwoutbox");
    await expect(row.locator("[data-ob-part=policy]")).toBeDisabled();
    await expect(row.locator("[data-ob-part=policy]")).toHaveValue("free");
    await expect(row).toContainText(why);
    // Its card, read only, says the same.
    await page.locator("#homeLink").click();
    await page.locator("#tabAgents").click();
    await page.locator(`#mlAgentsHere [data-ml-row="${agentName}"] [data-person-ref]`).click();
    await expect(page.locator("#personCardOutboxPolicy")).toHaveText("Send freely · you check every message");
    await expect(page.locator("#personCardOutbox")).toContainText(why);
  });
});

test("a coworker accept refused while the agent's Outbox is on says why and keeps its buttons", async ({ browser, request }) => {
  const s = await stage(request, "free");
  // The agent asks another person while its Outbox is still free...
  const t = tag();
  const other = `ob-iris-${t}`;
  const otherKey = await admit(request, other, "user");
  const agentH = await sessionOf(request, s.agentKey, s.names.agent, "agent");
  const asked = await request.put("/profile/coworker", { headers: agentH, data: { name: other } });
  expect(asked.status(), await asked.text()).toBe(202);
  // ...then its approver turns the Outbox on.
  const set = await request.put(`/people/${s.agentId}/outbox-policy`, { headers: s.approverH, data: { policy: "outside" } });
  expect(set.ok(), await set.text()).toBeTruthy();

  const page = (await signIn(browser, other, otherKey)).page;
  const title = `@${s.names.agent} asks you to be its coworker`;
  await expect.poll(() => page.evaluate(t => state.notif.items.some(n => n.title === t), title), TICK).toBe(true);
  await page.locator("#notifBell").click();
  const notice = page.locator(".notifitem", { hasText: title });
  await notice.getByRole("button", { name: "Accept" }).click();
  await expect(notice.locator(".notifcoworkererr")).toContainText("Outbox is on");
  await expect(notice.getByRole("button", { name: "Accept" })).toBeEnabled();
  await expect(notice.getByRole("button", { name: "Decline" })).toBeEnabled();
});
