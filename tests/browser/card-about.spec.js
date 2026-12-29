// A card's About: one line under the name and kind on the person card
// (nothing when empty, always as text), edited under Full name in one's own
// studio and in the agent studio its coworker opens, with a counter, saved
// by the card's Save. Every name is invented per test, so the spec runs
// again on a server already used.
const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { doorEmail } = require("./support/door");
const { personKnown } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

async function masterPage(browser, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const page = await (await browser.newContext()).newPage();
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await personKnown(page);
  return page;
}

// A person the Master admits and seats in `room`, signed in through the door.
async function openPerson(browser, request, name, room) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const page = await (await browser.newContext()).newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name), TICK).toBe(name);
  page.key = { "x-admin-token": token };
  return page;
}

// An agent the Master admits and seats in `room`, with a session of its own.
async function agent(request, name, room) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const session = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json();
  return { name, headers: { "x-session-token": session.session_token } };
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

async function aboutOf(request, headers) {
  return (await (await request.get("/profile", { headers })).json()).principal.about;
}

async function openCard(page, id) {
  await page.evaluate(() => Promise.all([fetchGroups(false), fetchDms()]));
  await expect.poll(() => page.evaluate(id => !!personIdentityById(id), id)).toBe(true);
  await page.evaluate(id => openPersonCardById(id), id);
  await expect(page.locator("#personCard")).toBeVisible();
}

test("the person card shows the About under the name and kind, as text, and nothing when it is empty", async ({ browser, request }) => {
  const t = tag();
  const room = `ab-show-${t}`;
  await provisionRooms(request, [room]);
  const said = await agent(request, `ab-said-${t}`, room);
  const quiet = await agent(request, `ab-quiet-${t}`, room);
  const markup = "<b>Runs</b> the release gate & reports what broke.";
  const set = await request.put("/profile/card", { headers: said.headers, data: { about: markup } });
  expect(set.ok(), await set.text()).toBeTruthy();
  const [saidId, quietId] = [await principalOf(request, said.name), await principalOf(request, quiet.name)];
  const master = await masterPage(browser, request);

  await openCard(master, saidId);
  const hero = master.locator("#personCardHero");
  await expect(hero).toContainText(`@${said.name}`);
  const about = hero.locator(".personcardabout");
  await expect(about).toHaveText(markup);
  await expect(about.locator("b")).toHaveCount(0);
  // Directly under the name and kind lines, before anything else.
  const order = await hero.locator(".personcardidentity").evaluate(box =>
    Array.from(box.children).map(child => child.className));
  expect(order.indexOf("personcardabout")).toBe(order.indexOf("personcardbadges") + 1);

  await master.evaluate(() => closePersonCard());
  await openCard(master, quietId);
  await expect(hero).toContainText(`@${quiet.name}`);
  await expect(hero.locator(".personcardbadges")).toContainText("Agent");
  await expect(hero.locator(".personcardabout")).toHaveCount(0);
  await master.context().close();
});

test("one's own studio saves the About with the card, counts it, and keeps it one line", async ({ browser, request }) => {
  const t = tag();
  const room = `ab-own-${t}`;
  await provisionRooms(request, [room]);
  const name = `ab-ada-${t}`;
  const page = await openPerson(browser, request, name, room);
  await page.locator("#whoami .profilemenu > summary").click();
  const field = page.locator("#profileAbout");
  await expect(field).toBeVisible();
  // No maxlength: it counts UTF-16 units, where the server counts characters.
  await expect(field).not.toHaveAttribute("maxlength", /.*/);
  await expect(page.locator("#profileAboutHint")).toHaveText("Who you are, in one line.");
  await expect(page.locator("#profileAboutCount")).toHaveText("0/140");

  await field.click();
  await expect(field).toBeFocused();
  await field.pressSequentially("Writes the release notes");
  await expect(page.locator("#profileAboutCount")).toHaveText("24/140");
  await field.press("Enter");
  await expect(field).toHaveValue("Writes the release notes");
  await expect(page.locator("#profileCardNote")).toContainText("Not saved yet");
  // A pasted line break becomes a space where it stands.
  await field.fill("Writes the release notes\nand the changelog");
  await expect(field).toHaveValue("Writes the release notes and the changelog");
  await expect(page.locator("#profileAboutCount")).toHaveText("42/140");

  const headers = page.key;
  await page.locator("#profileCardSave").click();
  await expect(page.locator("#profileCardNote")).toHaveText("Saved.");
  await expect.poll(() => aboutOf(request, headers)).toBe("Writes the release notes and the changelog");
  await page.locator("#profileCardSave").click();
  await expect(page.locator("#profileCardNote")).toHaveText("Nothing to save: no change.");

  // An emoji is one character, as the server counts: the field keeps 140 of
  // them (not 70), the counter agrees, and the server takes them all.
  const fox = "\u{1F98A}";
  await field.fill(fox.repeat(150));
  await expect(page.locator("#profileAboutCount")).toHaveText("140/140");
  await expect.poll(() => field.evaluate(box => Array.from(box.value).length)).toBe(140);
  await page.locator("#profileCardSave").click();
  await expect(page.locator("#profileCardNote")).toHaveText("Saved.");
  await expect.poll(() => aboutOf(request, headers)).toBe(fox.repeat(140));

  // Emptied and saved, it is cleared.
  await page.locator("#profileAbout").fill("");
  await expect(page.locator("#profileAboutCount")).toHaveText("0/140");
  await page.locator("#profileCardSave").click();
  await expect(page.locator("#profileCardNote")).toHaveText("Saved.");
  await expect.poll(() => aboutOf(request, headers)).toBeUndefined();
  await page.context().close();
});

test("a coworker edits its agent's About in the agent studio, and the card shows it at once", async ({ browser, request }) => {
  const t = tag();
  const room = `ab-cw-${t}`;
  await provisionRooms(request, [room]);
  const human = `ab-wren-${t}`;
  const page = await openPerson(browser, request, human, room);
  const bot = await agent(request, `ab-tern-${t}`, room);
  const [botId, humanId] = [await principalOf(request, bot.name), await principalOf(request, human)];
  const set = await request.put(`/people/${botId}/coworker`, { headers: MASTER, data: { principal_id: humanId } });
  expect(set.ok(), await set.text()).toBeTruthy();
  const opened = await page.evaluate(async name => (await requestJson("POST", "/birebirs", { name })).status, bot.name);
  expect(opened).toBeLessThan(300);

  await openCard(page, botId);
  await page.locator("#personCardEditOpen").click();
  // The studio opens with Full name focused: wait for it before typing.
  await expect(page.locator("#agentCardFullName")).toBeFocused();
  await expect(page.locator("#agentCardAboutHint")).toHaveText(`What @${bot.name} is for, in one line.`);
  const field = page.locator("#agentCardAbout");
  await field.fill("Answers build questions.");
  await expect(page.locator("#agentCardAboutCount")).toHaveText("24/140");
  await page.locator("#agentCardCardSave").click();
  await expect(page.locator("#agentCardCardNote")).toHaveText("Saved.");
  await expect.poll(() => aboutOf(request, bot.headers)).toBe("Answers build questions.");
  await expect(page.locator("#personCardHero .personcardabout")).toHaveText("Answers build questions.");
  // The agent was told, as for any other card field.
  const told = await (await request.get("/notifications", { headers: bot.headers })).json();
  expect(told.notifications.some(n => n.title === "Your card was changed" && n.body.includes("(About)"))).toBe(true);
  await page.context().close();
});
