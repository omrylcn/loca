const fs = require("node:fs");
const { test, expect } = require("./support/suite")(__filename);
const { personKnown } = require("./support/ready");

// Contact info → Floors: the row that adds the person to a floor. It was a
// bare browser <select> (the browser's own background and font, 19 px tall)
// glued to "Add to floor", and a long floor name pushed the row past the
// card's edge. Now the picker is drawn with the panel's tokens in every
// theme, in the card's font and size, at the height of the card's buttons,
// with a gap, and a long name is cut inside the row.

const MASTER = { "x-admin-token": "MASTER" };
// 42 characters, then the run's tag: well under the 64 a floor name may have.
const LONG_FLOOR = "pcf-floor-with-a-long-name-that-cannot-fit";

async function smasterSession(request, name) {
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function openAs(browser, info, name, viewport) {
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await personKnown(page);
  return page;
}

// The row's measures, and the theme's --panel as the browser computes it.
function measureRow(page) {
  return page.evaluate(() => {
    const select = document.getElementById("personCardGroup");
    const button = document.getElementById("personCardAdd");
    const message = document.querySelector('#personCardActions [data-card-action="message"]');
    // The card's own text: a floor row's name, or the line that says there is none.
    const text = document.querySelector("#personCardBody .grpmember .pname b, #personCardBody .bbempty");
    const card = document.querySelector("#personCard .personcard");
    const row = select.parentElement;
    const probe = document.createElement("div");
    probe.style.background = "var(--panel)";
    card.appendChild(probe);
    const panel = getComputedStyle(probe).backgroundColor;
    probe.remove();
    const s = select.getBoundingClientRect();
    const b = button.getBoundingClientRect();
    const c = card.getBoundingClientRect();
    const pad = parseFloat(getComputedStyle(card).paddingRight);
    return {
      background: getComputedStyle(select).backgroundColor, panel,
      selectHeight: Math.round(s.height), buttonHeight: Math.round(b.height),
      messageHeight: Math.round(message.getBoundingClientRect().height),
      selectFont: getComputedStyle(select).fontFamily, buttonFont: getComputedStyle(button).fontFamily,
      selectSize: getComputedStyle(select).fontSize, cardTextSize: getComputedStyle(text).fontSize,
      sameLine: Math.abs(s.top - b.top) < 1,
      gap: Math.round(b.left - s.right),
      selectWidth: Math.round(s.width),
      rowRight: Math.round(Math.max(s.right, b.right)), cardInnerRight: Math.round(c.right - pad),
      rowOverflows: row.scrollWidth > row.clientWidth + 1,
    };
  });
}

const CASES = [
  { title: "on no floor yet", onFloor: false },
  { title: "already on one floor, with its Remove row above", onFloor: true },
];

for (const viewport of [{ width: 1280, height: 900 }, { width: 390, height: 844 }]) {
  for (const { title, onFloor } of CASES) {
    test(`Contact info at ${viewport.width}, ${title}: the add-to-floor picker matches the card and fits beside its button`, async ({ browser, request }, testInfo) => {
      // Unique per run, so the spec passes again on the same server (--repeat-each).
      const tag = `${viewport.width}-${Date.now().toString(36)}${testInfo.repeatEachIndex}`;
      const founder = `pcf-founder-${tag}`;
      const other = `pcf-other-${tag}`;
      const shortFloor = `pcf-short-${tag}`;
      const longFloor = `${LONG_FLOOR}-${tag}`;
      const page = await openAs(browser, await smasterSession(request, founder), founder, viewport);
      await smasterSession(request, other);
      const ids = {};
      for (const name of [shortFloor, longFloor]) {
        const created = await page.evaluate(async (name) => {
          const response = await fetch("/groups", {
            method: "POST", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify({ name }),
          });
          return { status: response.status, id: (await response.json()).id };
        }, name);
        expect([200, 201]).toContain(created.status);
        ids[name] = created.id;
      }
      await page.evaluate(() => switchTab("people"));
      await expect(page.locator("#peopleList .prow", { hasText: other })).toHaveCount(1);
      // A card is always one principal's (personref.js).
      const otherId = await page.evaluate(name => [...(state.people || []), ...(state.ranks || [])]
        .find(p => p.name === name)?.principal_id, other);
      expect(otherId).toBeTruthy();
      if (onFloor) {
        const error = await page.evaluate(([group, id]) => addToGroup(group, id), [ids[shortFloor], otherId]);
        expect(error || "").toBe("");
      }
      await page.evaluate(id => openPersonCardById(id), otherId);
      const card = page.locator("#personCard");
      await expect(card).toBeVisible();
      await expect(card.locator("#personCardAdd")).toBeVisible();
      await expect(card.locator('[data-card-action="message"]')).toBeVisible();
      if (onFloor) {
        await expect(card.locator(".grpmember", { hasText: shortFloor }).locator("[data-card-remove]")).toBeVisible();
      }
      // The longest floor is the one shown: its name is what must not push the row out.
      await card.locator("#personCardGroup").selectOption(ids[longFloor]);

      for (const theme of ["console", "loca", "calm"]) {
        await page.evaluate(theme => applyAppearance({ ...cachedAppearance(), theme, font_family: "sans", font_size: "normal" }), theme);
        const row = await measureRow(page);
        fs.writeFileSync(testInfo.outputPath(`row-${theme}.json`), JSON.stringify(row, null, 2));
        await card.locator(".personcard").screenshot({ path: testInfo.outputPath(`card-${theme}.png`) });
        expect.soft(row.background, `${theme}: the picker's background is the panel token`).toBe(row.panel);
        expect.soft(row.selectFont, `${theme}: the picker has the button's font`).toBe(row.buttonFont);
        expect.soft(row.selectSize, `${theme}: the picker's text is the card's size`).toBe(row.cardTextSize);
        expect.soft(row.sameLine, `${theme}: picker and button on one line`).toBe(true);
        expect.soft(row.selectHeight, `${theme}: picker and button share one height`).toBe(row.buttonHeight);
        expect.soft(row.buttonHeight, `${theme}: Add to floor is as tall as Message`).toBe(row.messageHeight);
        expect.soft(row.gap, `${theme}: a gap between picker and button`).toBeGreaterThanOrEqual(6);
        expect.soft(row.rowOverflows, `${theme}: the row does not overflow`).toBe(false);
        expect.soft(row.rowRight, `${theme}: the row stays inside the card`).toBeLessThanOrEqual(row.cardInnerRight);
      }
      await page.context().close();
    });
  }
}
