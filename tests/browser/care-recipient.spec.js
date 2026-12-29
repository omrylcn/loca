const { test, expect } = require("./support/suite")(__filename);
const { resetMasterSeats } = require("./support/master-seats");
const { personKnown } = require("./support/ready");

// In Care the line above the box is the one word on whom a message reaches:
// one that names nobody asks nobody, the caretaker included (PRINCIPLES: it
// speaks when named or at @all). Named, it is on the line although it is
// not at the table now, as the @ list offers it.

const MASTER = { "x-admin-token": "MASTER" };

async function masterSession(request, name) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signedIn = await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name, kind: "user" },
  });
  expect(signedIn.ok()).toBe(true);
  return signedIn.json();
}

const sentTarget = (page, text) => page.evaluate(
  (text) => { const m = [...msgById.values()].find(x => x.text === text); return m ? (m.target ?? "none") : "unsent"; },
  text,
);

test("in Care a message that names nobody asks nobody; the caretaker's name puts it on the line", async ({ page, request }) => {
  const boss = `care-line-${Date.now().toString(36)}`;
  const info = await masterSession(request, boss);
  try {
    await page.addInitScript(({ token, expiresAt, name }) => {
      localStorage.setItem("loca-gs-seen", "1");
      localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
    }, { token: info.session_token, expiresAt: info.expires_at, name: boss });
    await page.goto("/");
    await personKnown(page);
    const health = await (await request.get("/health")).json();
    const care = health.loca_agent_room, keeper = health.loca_agents[0];
    await page.evaluate((room) => joinRoom(room), care);
    await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
    await expect(page.locator("#msg")).toBeEnabled();
    // The caretaker is not at the table.
    expect(await page.evaluate((name) => state.members.some(m => m.name === name), keeper)).toBe(false);

    const line = page.locator("#addressLine"), composer = page.locator("#composer");
    await expect(line).toHaveText("To everyone · nobody is asked to answer");
    await expect(composer).not.toContainText(`*${keeper}`);
    await expect(page.locator("#roomNote")).toHaveText(`The ranks' own loca; @${keeper} answers when named.`);
    const plain = `care plain ${Date.now()}`;
    await page.locator("#msg").fill(plain);
    await page.locator("#sendBtn").click();
    await expect.poll(() => sentTarget(page, plain)).toBe("none");

    await page.locator("#msg").fill(`@${keeper} s, why is it slow?`);
    await expect(line).toHaveText(`→ @${keeper}`);
    await page.locator("#msg").fill("@all look here");
    await expect(line).toHaveText("→ @all · every agent is asked");
  } finally {
    await resetMasterSeats(request);
  }
});
