const { test, expect } = require("./support/suite")(__filename);
const { personKnown } = require("./support/ready");

// People: a member row's actions (Message · Suspend · Revoke) stay inside
// their own column. They used to spill left out of a 170px column and lie
// over the Location column beside them.

const MASTER = { "x-admin-token": "MASTER" };

async function masterPage(browser, request, viewport) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const signed = await (await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "pa-master", kind: "user" },
  })).json();
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "pa-master" }));
  }, { token: signed.session_token, expiresAt: signed.expires_at });
  await page.goto("/");
  await personKnown(page);
  await expect.poll(() => page.evaluate(() => state.profile?.building_role)).toBe("master");
  return page;
}

// Every member row whose actions overflow their box or reach into Location.
function rowsWithCoveredLocation(page) {
  return page.evaluate(() => [...document.querySelectorAll("#peopleList .prow")].map(row => {
    const acts = row.querySelector(".pacts");
    const where = row.querySelector(".pwhere");
    if (!acts || !where || !acts.children.length) return null;
    const a = acts.getBoundingClientRect();
    const w = where.getBoundingClientRect();
    const overflows = acts.scrollWidth > acts.clientWidth + 1
      || [...acts.children].some(b => b.getBoundingClientRect().left < a.left - 1);
    const overlaps = [...acts.children].some(b => {
      const r = b.getBoundingClientRect();
      return r.left < w.right - 1 && r.right > w.left + 1 && r.top < w.bottom - 1 && r.bottom > w.top + 1;
    });
    return overflows || overlaps ? row.querySelector(".pnametext")?.textContent || "?" : null;
  }).filter(Boolean));
}

for (const viewport of [{ width: 1280, height: 900 }, { width: 390, height: 844 }]) {
  test(`People at ${viewport.width}: a member's three actions never cover their location`, async ({ browser, request }) => {
    for (const name of ["pa-agent-with-a-long-name", "pa-human"]) {
      const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
      expect([200, 201, 409]).toContain(admitted.status());
    }
    const page = await masterPage(browser, request, viewport);
    await page.evaluate(() => switchTab("people"));
    const row = page.locator(".prow", { hasText: "pa-agent-with-a-long-name" });
    await expect(row.locator(".pacts .btn")).toHaveText(["Message", "Suspend", "Revoke"]);
    expect(await rowsWithCoveredLocation(page)).toEqual([]);
    // On a desk they fit on one line, not folded under each other.
    const tops = await row.locator(".pacts .btn").evaluateAll(bs => bs.map(b => Math.round(b.getBoundingClientRect().top)));
    expect(new Set(tops).size).toBe(1);
    await page.close();
  });
}

// A person with an e-mail showed only "@" and the address: the address sat
// beside the name and squeezed it out. And with the Joined column a full
// name was cut short ("Deniz K…"). The name and @name keep the line; the
// e-mail is a line under them.
test("People at 1280: a full name and @name show whole, with the e-mail under them", async ({ browser, request }) => {
  // The last is long enough that name and @name do not fit side by side:
  // the @name goes under the full name, and neither is cut ("Bui…").
  const people = [["lale-a", "Lale Arın", "lale-a@example.test"], ["deniz-k", "Deniz Kaya", null], ["mira-t", "Mira Toprak", null],
    ["pa-builder-agent", "Builder Agent", null]];
  for (const [name, fullName, email] of people) {
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
    expect(admitted.status(), await admitted.text()).toBe(201);
    const { token } = await admitted.json();
    const signed = await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "user" } });
    expect(signed.ok(), await signed.text()).toBeTruthy();
    const headers = { "x-session-token": (await signed.json()).session_token };
    expect((await request.put("/profile/card", { headers, data: { full_name: fullName } })).ok()).toBeTruthy();
    if (!email) continue;
    const { principal } = await (await request.get("/profile", { headers })).json();
    const set = await request.put(`/people/${principal.id}/email`, { headers: MASTER, data: { email } });
    expect(set.ok(), await set.text()).toBeTruthy();
  }
  const page = await masterPage(browser, request, { width: 1280, height: 900 });
  // The default look, whatever another test saved for the Master.
  await page.evaluate(() => applyAppearance({ ...cachedAppearance(), theme: "loca", font_family: "sans", font_size: "normal" }));
  await page.evaluate(() => switchTab("people"));
  const lale = page.locator("#peopleList .prow", { hasText: "lale-a@example.test" });
  await expect(lale.locator(".fullname")).toHaveText("Lale Arın");
  await expect(lale.locator(".fullname")).toBeVisible();
  await expect(lale.locator(".atname")).toHaveText("@lale-a");
  await expect(lale.locator(".atname")).toBeVisible();
  await expect(lale.locator(".pemail")).toBeVisible();
  // The e-mail is under the name, not beside it.
  const [name, mail] = await Promise.all([lale.locator(".pnametext").boundingBox(), lale.locator(".pemail").boundingBox()]);
  expect(mail.y).toBeGreaterThanOrEqual(name.y + name.height - 1);
  for (const [handle] of people) {
    await expect(page.locator("#peopleList .prow", { hasText: `@${handle}` })).toHaveCount(1);
  }
  const cut = await page.evaluate(names => names.flatMap(handle => {
    const row = [...document.querySelectorAll("#peopleList .prow")].find(r => r.textContent.includes(`@${handle}`));
    return [...row.querySelectorAll(".pnametext, .pnametext .fullname, .pnametext .atname")]
      .filter(el => el.scrollWidth > el.clientWidth)
      .map(el => `${handle}: ${el.textContent.trim()} (${el.scrollWidth} > ${el.clientWidth})`);
  }), people.map(([handle]) => handle));
  expect(cut).toEqual([]);
  await page.close();
});
