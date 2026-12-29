const { test, expect } = require("./support/suite")(__filename);
const { personKnown } = require("./support/ready");

// The sidebar's three kinds, told apart: a floor is a named group holding
// its locas, Messages is a group of its own, and Hidden locas close the
// floors rather than sit under Messages.

const MASTER = { "x-admin-token": "MASTER" };

async function masterSession(request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  return { signed, as: { "x-session-token": signed.session_token } };
}

async function openAsMaster(browser, signed, viewport) {
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await personKnown(page);
  await page.evaluate(() => refreshRooms());
  return page;
}

async function floor(request, as, name, locas) {
  const made = await (await request.post("/groups", { headers: as, data: { name } })).json();
  expect(made.id, name).toBeTruthy();
  for (const loca of locas) {
    const r = await request.post("/rooms", { headers: as, data: { name: loca, group: made.id } });
    expect(r.ok(), await r.text()).toBeTruthy();
  }
  return made;
}

test("each floor and Messages is a named group, and a loca row is inside its floor's", async ({ browser, request }) => {
  const tag = Date.now().toString(36);
  const { signed, as } = await masterSession(request);
  const ai = await floor(request, as, `grpname-${tag}`, [`grpname-${tag}-loca`]);
  const ground = `grpname-ground-${tag}`;
  expect((await request.post("/rooms", { headers: as, data: { name: ground } })).ok()).toBeTruthy();
  const page = await openAsMaster(browser, signed, { width: 1280, height: 900 });
  const floorGroup = page.getByRole("group", { name: `grpname-${tag} floor`, exact: true });
  await expect(floorGroup).toHaveCount(1);
  await expect(floorGroup).toHaveAttribute("data-floor", ai.id);
  await expect(floorGroup.getByRole("button", { name: new RegExp(`grpname-${tag}-loca`) })).toHaveCount(1);
  const groundGroup = page.getByRole("group", { name: "Ground floor", exact: true });
  await expect(groundGroup.getByRole("button", { name: new RegExp(ground) })).toHaveCount(1);
  await expect(groundGroup.getByRole("button", { name: new RegExp(`grpname-${tag}-loca`) })).toHaveCount(0);
  await expect(page.getByRole("group", { name: "Messages", exact: true })).toHaveAttribute("id", "dmFold");
  // Hidden locas close the floors; they are not under Messages.
  await expect(page.locator("#roomList ~ #hiddenLocas")).toHaveCount(1);
  await expect(page.locator("#dmSection #hiddenLocas")).toHaveCount(0);
  // Folded, a floor is still its group, named the same.
  await floorGroup.locator(":scope > summary").click();
  await expect(floorGroup.locator(":scope > summary")).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("group", { name: `grpname-${tag} floor`, exact: true })).toHaveCount(1);
  await page.close();
});
