const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { personKnown, inLoca } = require("./support/ready");

// The note reader and the file viewer open roomy, and go full screen with a
// button in their head or F; the choice is kept for each of them in this
// browser, so the next note or file opens the same way. On a phone both are
// already a full sheet, so the button is not there, and nothing runs wider
// than the screen. A wide table keeps its short cells on one line and scrolls
// sideways.

const MASTER = { "x-admin-token": "MASTER" };
const shot = name => test.info().outputPath(name);

const README = [
  "# Atlas",
  "",
  "A small service that keeps the **release plan** in one place. Start with `make quick`, then read the notes below, which run long on purpose so that a line of the note shows how wide the reader lets it go before it wraps.",
  "",
  "## Getting started",
  "",
  "1. Clone the repository.",
  "2. Copy `.env.example` to `.env`.",
  "3. Run the server:",
  "",
  "```",
  "cargo run -p server --release -- --data ./data --listen 127.0.0.1:8080 --log info",
  "```",
  "",
  "| Part | Where | Who |",
  "|---|---|---|",
  "| server | `crates/` | the core team |",
  "| page | `web/` | anyone |",
  "",
  ...Array.from({ length: 30 }, (_, i) => `Line ${i + 1} of the plan keeps the note longer than one screen, so the reader scrolls.\n`),
].join("\n");

const COLUMNS = ["id", "city", "region", "population", "area_km2", "founded", "mayor", "coast", "airport", "rail", "note", "updated"];
const WIDE_CSV = [COLUMNS.join(","), ...Array.from({ length: 40 }, (_, i) => [
  i + 1, `City ${i + 1}`, ["west", "east", "north", "south"][i % 4], 100000 + i * 3571, 500 + i * 17, 1200 + i * 9,
  `Mayor ${i + 1}`, i % 2 ? "yes" : "no", i % 3 ? "yes" : "no", i % 5 ? "yes" : "no",
  `"a longer note about city ${i + 1}, so this column wraps"`, `2026-0${1 + (i % 9)}-1${i % 10}`,
].join(","))].join("\r\n");

async function signedIn(browser, request, room, viewport) {
  await provisionRooms(request, [room]);
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  const info = await (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  const headers = { "x-session-token": info.session_token };
  expect((await request.post(`/rooms/${room}/notes`, { headers, data: { key: "README", body: README, by: "ignored" } })).ok()).toBeTruthy();
  const up = await request.post(`/rooms/${room}/attachments`, {
    headers: { ...headers, "content-type": "text/csv", "x-filename": "wide.csv" }, data: Buffer.from(WIDE_CSV),
  });
  expect(up.status(), await up.text()).toBe(201);
  const said = await request.post(`/rooms/${room}/messages`, {
    headers, data: { sender: "Master", sender_type: "user", text: "the cities", attachments: [(await up.json()).id] },
  });
  expect(said.status(), await said.text()).toBe(201);
  const page = await browser.newPage({ viewport });
  await page.addInitScript(({ token, expiresAt }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name: "Master" }));
  }, { token: info.session_token, expiresAt: info.expires_at });
  await page.goto("/");
  await enter(page, room);
  return page;
}

async function enter(page, room) {
  await personKnown(page);
  await page.evaluate((room) => joinRoom(room), room);
  await inLoca(page, room);
  if ((page.viewportSize()?.width || 0) < 760) await page.evaluate(() => document.body.classList.remove("sidebar-open"));
}

// Each reader: how it opens, its dialog, and its widest default.
const READERS = {
  note: {
    open: async page => {
      await page.locator("#tabNotes").click();
      await page.locator('[data-read="README"]').click();
      const dialog = page.locator("#noteReader");
      await expect(dialog.locator(".nbody h1")).toHaveText("Atlas");
      return dialog;
    },
    widest: 960,
  },
  csv: {
    open: async page => {
      await page.locator("#tabChat").click();
      await page.locator("#feed .attachchip").getByRole("button", { name: "Open wide.csv", exact: true }).click();
      const dialog = page.getByRole("dialog", { name: "wide.csv", exact: true });
      await expect(dialog.locator(".csvtable tbody tr")).toHaveCount(40);
      return dialog;
    },
    widest: 1040,
  },
};

const box = dialog => dialog.evaluate(el => {
  const r = el.getBoundingClientRect();
  return { x: r.x, y: r.y, width: r.width, height: r.height };
});
// The most lines any short cell of a table (a name, a date, a number) takes:
// one, so a wide table scrolls sideways rather than break "City 10" in two.
const shortCellLines = dialog => dialog.locator(".csvtable tbody td").evaluateAll(cells => Math.max(...cells
  .filter(cell => cell.textContent.length <= 24)
  .map(cell => {
    const range = document.createRange();
    range.selectNodeContents(cell);
    return new Set([...range.getClientRects()].map(rect => Math.round(rect.top))).size;
  })));
const W = 1280, H = 800;
const fills = async dialog => {
  const b = await box(dialog);
  return b.width >= W - 32 && b.height >= H - 32 && b.x >= 0 && b.y >= 0 && b.x + b.width <= W && b.y + b.height <= H;
};

for (const [kind, reader] of Object.entries(READERS)) {
  test(`the ${kind} reader goes full screen and back, keeps the choice and closes with Esc`, async ({ browser, request }) => {
    const room = `full-${kind}`;
    const page = await signedIn(browser, request, room, { width: W, height: H });
    let dialog = await reader.open(page);
    const toggle = () => dialog.getByRole("button", { name: "Full screen", exact: true });
    await expect(toggle()).toBeVisible();
    await expect(toggle()).toHaveAttribute("aria-pressed", "false");
    await expect(toggle()).toHaveAttribute("title", /full screen/i);

    // Roomier than a narrow card, and still inside the window with air around it.
    const roomy = await box(dialog);
    expect(roomy.width).toBeGreaterThanOrEqual(900);
    expect(roomy.width).toBeLessThanOrEqual(reader.widest);
    expect(await fills(dialog)).toBe(false);
    if (kind === "csv") await expect.poll(() => shortCellLines(dialog)).toBe(1);
    await page.screenshot({ path: shot(`${kind}-default-${W}.png`) });

    // Full screen: (nearly) the whole window.
    await toggle().click();
    await expect(toggle()).toHaveAttribute("aria-pressed", "true");
    await expect.poll(() => fills(dialog)).toBe(true);
    if (kind === "note") {
      // The note still reads at Chat's size.
      expect(await dialog.locator(".nbody").evaluate(el => getComputedStyle(el).fontSize)).toBe("13px");
    }
    await page.screenshot({ path: shot(`${kind}-full-${W}.png`) });

    // F toggles while the reader has the focus; back is the default again.
    await page.keyboard.press("f");
    await expect(toggle()).toHaveAttribute("aria-pressed", "false");
    await expect.poll(() => box(dialog)).toEqual(roomy);
    await page.keyboard.press("f");
    await expect.poll(() => fills(dialog)).toBe(true);

    // Esc still closes; the next one opens full screen.
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    dialog = await reader.open(page);
    await expect(toggle()).toHaveAttribute("aria-pressed", "true");
    await expect.poll(() => fills(dialog)).toBe(true);

    // ... after a reload too.
    await page.reload();
    await enter(page, room);
    dialog = await reader.open(page);
    await expect(toggle()).toHaveAttribute("aria-pressed", "true");
    await expect.poll(() => fills(dialog)).toBe(true);

    // Back to the default, and that is kept as well.
    await toggle().click();
    await expect.poll(() => box(dialog)).toEqual(roomy);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    dialog = await reader.open(page);
    await expect(toggle()).toHaveAttribute("aria-pressed", "false");
    await expect.poll(() => box(dialog)).toEqual(roomy);
    await page.close();
  });
}

test("the note reader and the file viewer choose full screen apart", async ({ browser, request }) => {
  const page = await signedIn(browser, request, "full-apart", { width: W, height: H });
  let dialog = await READERS.note.open(page);
  await dialog.getByRole("button", { name: "Full screen", exact: true }).click();
  await expect.poll(() => fills(dialog)).toBe(true);
  await page.keyboard.press("Escape");
  dialog = await READERS.csv.open(page);
  await expect(dialog.getByRole("button", { name: "Full screen", exact: true })).toHaveAttribute("aria-pressed", "false");
  expect(await fills(dialog)).toBe(false);
  // F typed into the table's filter is a letter, not the toggle.
  await dialog.locator(".csvfilter").fill("");
  await dialog.locator(".csvfilter").press("f");
  await expect(dialog.locator(".csvfilter")).toHaveValue("f");
  await expect(dialog.getByRole("button", { name: "Full screen", exact: true })).toHaveAttribute("aria-pressed", "false");
  await page.close();
});

// A phone: both are a full sheet already, with no button, at either choice.
test("at 390 px both readers are a full sheet with nothing wider than the screen", async ({ browser, request }) => {
  const width = 390, height = 844;
  const page = await signedIn(browser, request, "full-phone", { width, height });
  for (const chosen of ["default", "full"]) {
    if (chosen === "full") {
      await page.evaluate(() => { localStorage.setItem("loca-reader-full-note", "on"); localStorage.setItem("loca-reader-full-file", "on"); });
    }
    for (const [kind, reader] of Object.entries(READERS)) {
      const dialog = await reader.open(page);
      await expect(dialog.getByRole("button", { name: "Full screen", exact: true })).toBeHidden();
      const b = await box(dialog);
      expect(b.x).toBeGreaterThanOrEqual(0);
      expect(Math.round(b.width)).toBe(width);
      expect(Math.round(b.height)).toBe(height);
      expect(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      if (kind === "csv") await expect.poll(() => shortCellLines(dialog)).toBe(1);
      await page.screenshot({ path: shot(`${kind}-${chosen}-${width}.png`) });
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
    }
  }
  await page.close();
});
