// My loca's Agents tab: the person sees the agent they work with, adds an
// agent that waits in the Lobby and works with no one, sees it listed as added
// by them, and removes it again; with the coworker rules off (as here) they
// remove the one they work with too (on: coworker-off.spec.js). The tab is
// Home's alone.
const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { agentInvite } = require("./support/lobby");
const { askCoworker } = require("./support/rules");
const { personKnown } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };
// An agent asks a person only where the coworker rules can be on.
test.use({ baseURL: process.env.INVITE_ONLY_URL });
const tag = () => Math.random().toString(36).slice(2, 7);

async function admit(request, name, kind) {
  const r = await request.post("/members", { headers: MASTER, data: { name, kind } });
  expect(r.ok()).toBeTruthy();
  return (await r.json()).token;
}

async function sessionOf(request, key, name, kind) {
  const r = await request.post("/sessions", { headers: { "x-room-token": key }, data: { name, kind } });
  expect(r.ok()).toBeTruthy();
  return { "x-session-token": (await r.json()).session_token };
}

test("the Agents tab adds an agent with no coworker, lists it and removes it", async ({ browser, request }) => {
  const t = tag();
  const person = `mla-wren-${t}`, coworker = `mla-tern-${t}`, lobbyAgent = `mla-orbit-${t}`;
  const personKey = await admit(request, person, "user");
  const coworkerKey = await admit(request, coworker, "agent");
  const lobbyKey = await admit(request, lobbyAgent, "agent");
  const personH = await sessionOf(request, personKey, person, "user");
  const coworkerH = await sessionOf(request, coworkerKey, coworker, "agent");
  const lobbyH = await sessionOf(request, lobbyKey, lobbyAgent, "agent");
  const asked = await askCoworker(request, coworkerH, person);
  expect(asked.status()).toBe(202);
  const accepted = await request.post(`/coworker-requests/${(await asked.json()).pending.id}/accept`, { headers: personH });
  expect(accepted.ok()).toBeTruthy();

  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", e => errors.push(String(e)));
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(person);
  await page.locator("#roomToken").fill(personKey);
  await page.locator("#doorEmail").fill(doorEmail(personKey));
  await page.locator("#connectBtn").click();
  await personKnown(page);
  await expect.poll(() => page.evaluate(() => !!myLocaRoom())).toBe(true);
  const room = await page.evaluate(() => myLocaRoom());

  // Home: My loca, Files, Notes and Agents.
  await page.locator("#homeLink").click();
  await expect(page.locator("#tabAgents")).toBeVisible();
  await page.locator("#tabAgents").click();
  const panel = page.locator("#agentsPanel");
  await expect(panel).toBeVisible();
  await expect(page.locator("#tabAgents")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#feed")).toBeHidden();
  await expect(panel.locator(".mlagentstitle")).toHaveText("Agents in your loca");
  const here = page.locator("#mlAgentsHere");
  const lobby = page.locator("#mlAgentsLobby");
  const coworkerRow = here.locator(`[data-ml-row="${coworker}"]`);
  await expect(coworkerRow).toContainText("works with you");
  await expect(lobby.locator(`[data-ml-row="${coworker}"]`)).toHaveCount(0);

  // Add the agent that waits in the Lobby with no coworker.
  const offered = lobby.locator(`[data-ml-row="${lobbyAgent}"]`);
  await expect(offered).toBeVisible();
  await offered.getByRole("button", { name: `Add ${lobbyAgent}` }).click();
  const added = here.locator(`[data-ml-row="${lobbyAgent}"]`);
  await expect(added).toContainText("added by you");
  await expect(added.getByRole("button", { name: `Remove ${lobbyAgent}` })).toBeVisible();
  await expect(lobby.locator(`[data-ml-row="${lobbyAgent}"]`)).toHaveCount(0);
  await expect(page.locator("#mlAgentsStatus")).toContainText(`@${lobbyAgent} is in your loca now.`);

  // The agent took its seat: its invite came over its Lobby line, and it
  // reads the loca; no coworker relation was made.
  await agentInvite(process.env.INVITE_ONLY_URL, lobbyKey, room);
  const read = await request.get(`/rooms/${encodeURIComponent(room)}/messages`, { headers: lobbyH });
  expect(read.status()).toBe(200);
  const card = await (await request.get("/profile/coworker", { headers: lobbyH })).json();
  expect(card.coworker?.master).toBe(true);

  // Remove it: it leaves, and it is one to add again.
  await added.getByRole("button", { name: `Remove ${lobbyAgent}` }).click();
  await expect(here.locator(`[data-ml-row="${lobbyAgent}"]`)).toHaveCount(0);
  await expect(lobby.locator(`[data-ml-row="${lobbyAgent}"]`)).toBeVisible();
  await expect(page.locator("#mlAgentsStatus")).toContainText(`@${lobbyAgent} left your loca.`);
  const after = await request.get(`/rooms/${encodeURIComponent(room)}/messages`, { headers: lobbyH });
  expect(after.status()).toBeGreaterThanOrEqual(400);

  // The rules are off here, so no Building › Coworker: Remove ends the
  // relation, the agent leaves, and it is one to add.
  await coworkerRow.getByRole("button", { name: `Remove ${coworker}` }).click();
  await expect(page.locator("#mlAgentsStatus")).toContainText(`@${coworker} left your loca.`);
  await expect(coworkerRow).toHaveCount(0);
  await expect(lobby.locator(`[data-ml-row="${coworker}"]`)).toBeVisible();
  expect((await (await request.get("/profile/coworker", { headers: coworkerH })).json()).coworker?.master).toBe(true);
  expect((await request.get(`/rooms/${encodeURIComponent(room)}/messages`, { headers: coworkerH })).status()).toBeGreaterThanOrEqual(400);

  // The tab is Home's alone: in another loca it is not there.
  await page.evaluate(() => joinRoom(LOBBY_ROOM));
  await expect(page.locator("#tabAgents")).toBeHidden();
  await expect(panel).toBeHidden();
  expect(errors).toEqual([]);
  await context.close();
});
