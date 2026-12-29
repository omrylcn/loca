// An agent's card edited from its person card: the Master and the agent's
// coworker get Edit profile, which opens the Profile panel's own studio (full
// name, avatar, the picture's crop) writing the agent's card; nobody else
// is offered it, and nothing is offered on a human's card. Every name is
// invented per test, so the spec runs again on a server already used.
const { test, expect } = require("./support/suite")(__filename);
const zlib = require("zlib");
const { provisionRooms } = require("./support/building");
const { doorEmail } = require("./support/door");
const { personKnown } = require("./support/ready");

const MASTER = { "x-admin-token": "MASTER" };
const TICK = { timeout: 15_000 };
const tag = () => Math.random().toString(36).slice(2, 7);

function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return (crc ^ 0xffffffff) >>> 0;
}
function pngChunk(kind, data) {
  const head = Buffer.alloc(4);
  head.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(kind, "ascii"), data]);
  const tail = Buffer.alloc(4);
  tail.writeUInt32BE(crc32(body));
  return Buffer.concat([head, body, tail]);
}
// A plain RGB PNG of two colours, left and right.
function halvesPng(side) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(side, 0);
  header.writeUInt32BE(side, 4);
  header.set([8, 2, 0, 0, 0], 8);
  const rows = [];
  for (let y = 0; y < side; y++) {
    const row = Buffer.alloc(1 + side * 3);
    for (let x = 0; x < side; x++) row.set(x < side / 2 ? [220, 30, 30] : [30, 60, 220], 1 + x * 3);
    rows.push(row);
  }
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), pngChunk("IHDR", header),
    pngChunk("IDAT", zlib.deflateSync(Buffer.concat(rows))), pngChunk("IEND", Buffer.alloc(0))]);
}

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

// A person the Master admits, signed in through the door with their key.
async function openPerson(browser, request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const page = await (await browser.newContext()).newPage();
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.notif.loaded), TICK).toBe(true);
  return page;
}

// An agent the Master admits, with a Building session of its own.
async function agent(request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  const session = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json();
  return { name, headers: { "x-session-token": session.session_token } };
}

async function principalOf(request, name) {
  const profiles = await (await request.get("/profiles", { headers: MASTER })).json();
  return profiles.find(p => p.display_name === name).id;
}

async function cardOfAgent(request, who) {
  return (await (await request.get("/profile", { headers: who.headers })).json()).principal;
}

async function openCard(page, id) {
  await page.evaluate(() => Promise.all([fetchGroups(false), fetchDms()]));
  await expect.poll(() => page.evaluate(id => !!personIdentityById(id), id)).toBe(true);
  await page.evaluate(id => openPersonCardById(id), id);
  await expect(page.locator("#personCard")).toBeVisible();
}

test("the Master edits an agent's card from its person card: full name, icon and picture, worn at once", async ({ browser, request }, testInfo) => {
  const t = tag();
  const bot = await agent(request, `ce-bot-${t}`);
  const botId = await principalOf(request, bot.name);
  const master = await masterPage(browser, request);
  // Every picture the page asks for is one a card names (a hash), never a
  // studio control's word.
  const pictureAsks = [];
  master.on("request", asked => {
    const id = asked.url().match(/\/profile\/pictures\/([^/?#]+)/)?.[1];
    if (id) pictureAsks.push(id);
  });
  await openCard(master, botId);

  const edit = master.locator("#personCardEditOpen");
  await expect(edit).toBeVisible();
  await expect(edit).toHaveText("Edit profile");
  await expect(edit).toHaveAttribute("aria-label", `Edit @${bot.name}'s profile`);
  await edit.click();
  const studio = master.locator("#agentCardCard");
  await expect(studio).toBeVisible();
  await expect(master.locator("#agentCardEditTitle")).toHaveText(`Editing @${bot.name}'s profile`);
  await master.locator("#agentCardFullName").fill("Robo Helper");
  await studio.locator("label.iconopt", { has: master.locator('input[value="owl"]') }).click();
  await master.locator("#agentCardCardSave").click();
  await expect(master.locator("#agentCardCardNote")).toHaveText("Saved.");
  await expect(master.locator("#personCardHero .personcardfull")).toHaveText("Robo Helper");
  const saved = await cardOfAgent(request, bot);
  expect(saved.full_name).toBe("Robo Helper");
  expect(saved.icon).toBe("owl");
  // One's own studio in the Profile panel is untouched.
  expect(await master.locator("#profileFullName").inputValue()).not.toBe("Robo Helper");

  // The picture: chosen, cropped and saved through the same crop step.
  await master.locator("#agentCardPictureFile").setInputFiles({ name: "halves.png", mimeType: "image/png", buffer: halvesPng(200) });
  await expect(master.locator("#agentCardPictureCrop")).toBeVisible();
  await expect(master.locator("#agentCardPictureCropLabel")).toHaveText(`Crop @${bot.name}'s picture`);
  await master.screenshot({ path: testInfo.outputPath("agent-card-crop.png") });
  await master.locator("#agentCardPictureSave").click();
  await expect(master.locator("#agentCardPictureNote")).toHaveText("Saved.", TICK);
  await expect.poll(async () => (await cardOfAgent(request, bot)).picture || "").not.toBe("");
  await expect(master.locator("#personCardHero .avpicture")).toHaveCount(1);
  await expect(master.locator("#agentCardPictureRemove")).toBeVisible();

  // The agent is told, in its own notifications.
  const notes = await (await request.get("/notifications", { headers: bot.headers })).json();
  const titles = notes.notifications.map(n => n.title);
  expect(titles).toContain("Your card was changed");
  expect(titles).toContain("Your profile picture was changed");

  // Remove asks once, then clears it.
  await master.locator("#agentCardPictureRemove").click();
  await master.locator("#agentCardPictureRemoveYes").click();
  await expect(master.locator("#agentCardPictureNote")).toHaveText("Removed.");
  await expect.poll(async () => (await cardOfAgent(request, bot)).picture || "").toBe("");

  await master.locator("#personCardEditDone").click();
  await expect(studio).toHaveCount(0);
  await expect(edit).toBeVisible();
  expect(pictureAsks.filter(id => !/^[0-9a-f]{64}$/.test(id))).toEqual([]);
  await master.context().close();
});

test("the coworker is offered Edit on its agent's card; another person is not, and no human's card offers it", async ({ browser, request }) => {
  const t = tag();
  const human = `ce-wren-${t}`, stranger = `ce-cy-${t}`;
  const page = await openPerson(browser, request, human);
  const other = await openPerson(browser, request, stranger);
  const bot = await agent(request, `ce-tern-${t}`);
  const [botId, humanId] = [await principalOf(request, bot.name), await principalOf(request, human)];
  const set = await request.put(`/people/${botId}/coworker`, { headers: MASTER, data: { principal_id: humanId } });
  expect(set.ok()).toBeTruthy();
  // All three hold a seat at one table (an invitation is a seat), so each
  // opens a Birebir with the agent: both pages know who it is.
  const room = `ce-table-${t}`;
  await provisionRooms(request, [room]);
  for (const name of [human, stranger, bot.name]) {
    const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
    expect(invited.ok(), await invited.text()).toBeTruthy();
  }
  for (const who of [page, other]) {
    const status = await who.evaluate(async name => (await requestJson("POST", "/birebirs", { name })).status, bot.name);
    expect(status).toBeLessThan(300);
  }

  await openCard(page, botId);
  await page.locator("#personCardEditOpen").click();
  await page.locator("#agentCardFullName").fill("Tern Assistant");
  await page.locator("#agentCardFullName").press("Enter");
  await expect(page.locator("#agentCardCardNote")).toHaveText("Saved.");
  expect((await cardOfAgent(request, bot)).full_name).toBe("Tern Assistant");

  await openCard(other, botId);
  await expect(other.locator("#personCardHero")).toContainText(`@${bot.name}`);
  // The answer has come and said no: nothing is drawn.
  await expect.poll(() => other.evaluate(() => cardEdit.sequence > 0 && !cardEdit.canEdit)).toBe(true);
  await expect(other.locator("#personCardEditOpen")).toHaveCount(0);
  await other.context().close();

  // A human's card, the Master's view of it included, offers no Edit.
  const master = await masterPage(browser, request);
  await openCard(master, humanId);
  await expect(master.locator("#personCardHero")).toContainText(`@${human}`);
  await expect(master.locator("#personCardEditOpen")).toHaveCount(0);
  await master.context().close();
  await page.context().close();
});

test("a save answered after the card moved to another agent is worn on the one it was for, and sends only what changed", async ({ browser, request }) => {
  const t = tag();
  const first = await agent(request, `ce-first-${t}`);
  const second = await agent(request, `ce-second-${t}`);
  const [firstId, secondId] = [await principalOf(request, first.name), await principalOf(request, second.name)];
  const master = await masterPage(browser, request);
  await openCard(master, firstId);
  await master.locator("#personCardEditOpen").click();
  await master.locator("#agentCardCard label.iconopt", { has: master.locator('input[value="owl"]') }).click();

  // The save is held at the network until the card shows the second agent.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  const sent = [];
  await master.route("**/profiles/*/card", async route => {
    if (route.request().method() !== "PUT") return route.continue();
    sent.push({ url: route.request().url(), body: route.request().postDataJSON() });
    await held;
    await route.continue();
  });
  await master.locator("#agentCardCardSave").click();
  await expect.poll(() => sent.length).toBe(1);
  await openCard(master, secondId);
  await expect(master.locator("#personCardEditOpen")).toBeVisible();
  release();

  // Only the icon was sent, to the first agent's card.
  expect(sent[0].url).toContain(`/profiles/${encodeURIComponent(firstId)}/card`);
  expect(sent[0].body).toEqual({ icon: "owl" });
  await expect.poll(async () => (await cardOfAgent(request, first)).icon).toBe("owl");
  expect((await cardOfAgent(request, second)).icon || "").toBe("");
  // The page wears it on the first agent only; the second's card says nothing of it.
  await expect.poll(() => master.evaluate(id => personIdentityById(id)?.icon || "", firstId)).toBe("owl");
  expect(await master.evaluate(id => personIdentityById(id)?.icon || "", secondId)).toBe("");
  await expect(master.locator("#agentCardCardNote")).toHaveCount(0);
  await master.context().close();
});

test("the open studio follows the agent's seat without undoing a pick, and a removal wears only the picture", async ({ browser, request }) => {
  const t = tag();
  const bot = await agent(request, `ce-follow-${t}`);
  const botId = await principalOf(request, bot.name);
  expect((await request.put("/profile/card", { headers: bot.headers, data: { full_name: "Old Name" } })).ok()).toBeTruthy();
  expect((await request.put(`/profiles/${botId}/picture`, { headers: { ...MASTER, "content-type": "image/png" }, data: halvesPng(96) })).ok()).toBeTruthy();
  const master = await masterPage(browser, request);
  await openCard(master, botId);
  await master.locator("#personCardEditOpen").click();
  await expect(master.locator("#agentCardFullName")).toHaveValue("Old Name");
  // The viewer picks a colour; then the agent's seat says its name and icon changed.
  await master.locator("#agentCardCard label.coloropt").nth(2).click();
  const picked = await master.locator("#agentCardCard input[data-avatar-color]:checked").inputValue();
  await master.evaluate(({ id, name }) => {
    state.members = [...(state.members || []).filter(m => m.principal_id !== id),
      { principal_id: id, name, display_name: name, kind: "agent", full_name: "New Name", icon: "fox", picture: cardEdit.subject.picture }];
    document.dispatchEvent(new CustomEvent("loca-members"));
  }, { id: botId, name: bot.name });
  await expect(master.locator("#agentCardFullName")).toHaveValue("New Name");
  await expect(master.locator('#agentCardCard input[data-profile-icon][value="fox"]')).toBeChecked();
  await expect(master.locator("#agentCardCard input[data-avatar-color]:checked")).toHaveValue(picked);

  // The page learns a fresher name elsewhere; removing the picture wears
  // only the picture, never the name the studio loaded.
  await master.evaluate(id => {
    for (const list of [state.members, state.profilesList]) for (const p of list || []) if ((p.principal_id || p.id) === id) p.full_name = "Freshest";
  }, botId);
  await master.locator("#agentCardPictureRemove").click();
  await master.locator("#agentCardPictureRemoveYes").click();
  await expect(master.locator("#agentCardPictureNote")).toHaveText("Removed.");
  expect(await master.evaluate(id => personIdentityById(id)?.full_name, botId)).toBe("Freshest");
  expect(await master.evaluate(id => personIdentityById(id)?.picture || "", botId)).toBe("");
  await master.context().close();
});
