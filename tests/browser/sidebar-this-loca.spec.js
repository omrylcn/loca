const { test, expect } = require("@playwright/test");
const { provisionRooms } = require("./support/building");

// The sidebar has no Your Locas | This Loca switch. Below the width where
// This Loca stands beside the chat, the header's Info puts it in the
// sidebar's place and takes it away again; the Building view (People), which
// belongs to no loca, always shows Your Locas.

const MASTER = { "x-admin-token": "MASTER" };
const ROOM = "sidebar-this-loca";

test("Info opens This Loca in the sidebar and closes it; People shows Your Locas", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
  await page.evaluate(room => joinRoom(room), ROOM);
  await expect(page.locator(".sideviewtabs")).toHaveCount(0);
  await expect(page.locator("#sideBuildingView")).toBeVisible();

  const infoBtn = page.locator("#locaInfoBtn");
  await infoBtn.click();
  await expect(page.locator("#sideLocaView")).toBeVisible();
  await expect(page.locator("#sideBuildingView")).toBeHidden();
  await expect(infoBtn).toHaveAttribute("aria-pressed", "true");
  await infoBtn.click();
  await expect(page.locator("#sideBuildingView")).toBeVisible();
  await expect(page.locator("#sideLocaView")).toBeHidden();

  await infoBtn.click();
  await page.evaluate(() => switchTab("people"));
  await expect(page.locator("#sideBuildingView")).toBeVisible();
  await expect(page.locator("#sideLocaView")).toBeHidden();
  await page.close();
});

// At the table in the sidebar (1280px): the lead's name was cut to "@revi…"
// while the LEAD badge and the kit version kept their room. The kit version
// takes only the room that is left; a name keeps its @name whole, and no
// badge lies under an action.
test("At the table in the sidebar keeps a full-named lead's @name whole", async ({ browser, request }) => {
  await provisionRooms(request, [ROOM]);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  })).json();
  for (const theme of ["loca", "console"]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    await page.addInitScript(({ token, expiresAt }) => {
      localStorage.setItem("loca-gs-seen", "1");
      localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "" }));
    }, { token: info.session_token, expiresAt: info.expires_at });
    await page.goto("/");
    await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
    await page.evaluate(t => applyAppearance({ ...cachedAppearance(), theme: t }), theme);
    await page.evaluate(room => joinRoom(room), ROOM);
    await page.locator("#locaInfoBtn").click();
    await expect(page.locator("#sideLocaView")).toBeVisible();
    // Seats as the roster frame gives them: agents with a card and a kit.
    await page.evaluate(() => {
      state.settings = { ...state.settings, lead: "reviewer" };
      state.members = [...state.members.filter(m => m.name === state.name),
        { name: "reviewer", type: "agent", full_name: "Code Reviewer", kit_version: "0.32.8" },
        { name: "builder-agent", type: "agent", full_name: "Builder Agent", kit_version: "0.32.8" },
        { name: "kit-sliver-agent", type: "agent", kit_version: "0.32.8" }];
      state.seatedAway = [];
      renderMembers();
    });
    await expect(page.locator("#onlineList .omem.is-lead")).toBeVisible();
    const rows = await page.evaluate(() => [...document.querySelectorAll("#sideLocaView #onlineList .omem")].map(row => {
      const at = row.querySelector(".oname .atname");
      const name = row.querySelector(".oname").getBoundingClientRect();
      const acts = row.querySelector(".seatacts").getBoundingClientRect();
      const parts = [...row.querySelectorAll(".obadges, .okit")].map(el => el.getBoundingClientRect()).filter(r => r.width > 0);
      return {
        text: row.textContent.trim().slice(0, 24),
        // Its full name too: the @name goes under it where both do not fit,
        // and the word LEAD gives them its room.
        fullWhole: [...row.querySelectorAll("bdi.fullname")].every(el => el.scrollWidth <= el.clientWidth + 1),
        atWhole: !at || (at.getBoundingClientRect().right <= name.right + 0.5 && at.scrollWidth <= at.clientWidth),
        overlap: name.right > acts.left + 0.5 || parts.some(r => r.right > acts.left + 0.5),
        // The kit version shows whole or not at all: never a sliver ("k").
        kitWhole: [...row.querySelectorAll(".okit > *")].every(el => {
          const box = row.querySelector(".okit").getBoundingClientRect(), r = el.getBoundingClientRect();
          return r.top >= box.bottom - 0.5 || (r.left >= box.left - 0.5 && r.right <= box.right + 0.5);
        }),
      };
    }));
    for (const row of rows) expect(row, `${theme}: ${row.text}`).toEqual({ text: row.text, fullWhole: true, atWhole: true, overlap: false, kitWhole: true });
    await page.close();
  }
});
