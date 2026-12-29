const { test, expect } = require("./support/suite")(__filename);
const fs = require("node:fs");

test("HTML attachment downloads without navigation and carries authentication", async ({ page }) => {
  await page.goto("/");
  // Exercise the shipped attachment functions with only the surrounding app mocked.
  const source = fs.readFileSync("web/assets/chat.js", "utf8");
  const section = source.slice(source.indexOf("const inlineAttachmentUrls"), source.indexOf("/* ---- @mention tab flash"));
  await page.evaluate((section) => {
    window.__auth = false;
    window.__opened = false;
    window.open = () => { window.__opened = true; };
    window.fetch = (url, opts) => {
      window.__auth = opts.headers["x-test-auth"] === "fixture";
      return Promise.resolve(new Response("<html>download fixture</html>", { headers: { "content-type": "text/html" } }));
    };
    const install = new Function("serverBase", "adminHeaders", "esc", "fmtBytes", "addSys", section + '\nreturn attachmentChip("fixture", {id:"fixture", name:"sample.html", size:42, mime:"text/html"});');
    document.body.appendChild(install(() => "", () => ({"x-test-auth":"fixture"}), s => s, s => String(s), () => {}));
  }, section);
  const downloadEvent = page.waitForEvent("download");
  await page.getByRole("button", { name: "Download sample.html", exact: true }).click();
  const download = await downloadEvent;
  expect(download.suggestedFilename()).toBe("sample.html");
  expect(await download.failure()).toBeNull();
  expect(await page.evaluate(() => window.__auth)).toBe(true);
  expect(await page.evaluate(() => window.__opened)).toBe(false);
});

// Images use the same in-page preview in both shells. These assertions also
// exercise feed.css: the dialog and its close control must fit a small screen.
for (const desktop of [true, false]) {
  test(`image preview stays in ${desktop ? "the desktop shell" : "the browser tab"} and releases its bytes on close`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 700 });
    await page.goto("/");
    const source = fs.readFileSync("web/assets/chat.js", "utf8");
    const section = source.slice(source.indexOf("const inlineAttachmentUrls"), source.indexOf("/* ---- @mention tab flash"));
    await page.evaluate(({ section, desktop }) => {
      window.__LOCA_DESKTOP__ = desktop;
      window.__opened = 0;
      window.__notes = [];
      window.__pageState = { buildingGen: 0, room: "fixture" };
      window.__urls = new Set();
      const create = URL.createObjectURL.bind(URL), revoke = URL.revokeObjectURL.bind(URL);
      URL.createObjectURL = blob => { const url = create(blob); window.__urls.add(url); return url; };
      URL.revokeObjectURL = url => { window.__urls.delete(url); revoke(url); };
      window.open = () => { window.__opened += 1; return { opener: window, close() {}, location: { replace(url) { window.__shown = url; } } }; };
      const bytes = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGPQ6w7HihiGlgQAiA5EAZSjA9sAAAAASUVORK5CYII="), c => c.charCodeAt(0));
      window.fetch = (_url, opts) => {
        window.__auth = opts.headers["x-test-auth"] === "fixture";
        return Promise.resolve(new Response(bytes, { headers: { "content-type": "image/png" } }));
      };
      const install = new Function("serverBase", "adminHeaders", "esc", "fmtBytes", "addSys", "state", "buildingStale",
        section + '\nreturn { open: () => openAttachment("fixture", {id:"fixture", name:"photo.png", size:4, mime:"image/png"}), clear: revokeInlineAttachmentUrls };');
      window.__preview = install(() => "", () => ({ "x-test-auth": "fixture" }), s => s, s => String(s), t => window.__notes.push(t), window.__pageState, () => false);
      const trigger = document.createElement("button");
      trigger.textContent = "Show fixture image";
      trigger.onclick = () => window.__preview.open();
      document.body.appendChild(trigger);
    }, { section, desktop });
    const downloads = [];
    page.on("download", download => downloads.push(download));
    const trigger = page.getByRole("button", { name: "Show fixture image" });
    // The surrounding unauthenticated page may have its welcome overlay;
    // these isolated feature controls are clicked directly, like its unit fixtures.
    await trigger.evaluate(button => { button.focus(); button.click(); });
    const dialog = page.getByRole("dialog", { name: "photo.png", exact: true });
    await expect(dialog).toBeVisible();
    await expect.poll(() => dialog.locator("img").evaluate(img => img.naturalWidth)).toBe(8);
    expect(await page.evaluate(() => [window.__opened, window.__auth, window.__urls.size])).toEqual([0, true, 1]);
    const box = await dialog.boundingBox();
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(390);
    expect(box.y + box.height).toBeLessThanOrEqual(700);
    expect((await dialog.getByRole("button", { name: "Close image preview" }).boundingBox()).height).toBeGreaterThanOrEqual(44);
    if (!desktop) await page.screenshot({ path: test.info().outputPath("image-preview-mobile.png") });
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    // Escape hides the dialog first and tells the page, which lets go of the bytes, a moment later.
    await expect.poll(() => page.evaluate(() => window.__urls.size)).toBe(0);
    await expect(trigger).toBeFocused();
    await trigger.evaluate(button => button.click());
    await expect(dialog).toBeVisible();
    await page.mouse.click(1, 1);
    await expect(dialog).toHaveCount(0);
    await trigger.evaluate(button => button.click());
    await expect(dialog).toBeVisible();
    await page.evaluate(() => window.__preview.clear());
    await expect(dialog).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.__urls.size)).toBe(0);
    // Closing during a fetch must discard its eventual response too.
    await page.evaluate(() => {
      window.fetch = () => new Promise(resolve => { window.__late = resolve; });
      window.__preview.open();
    });
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Close image preview" }).click();
    await page.evaluate(() => window.__late(new Response(new Uint8Array([1]), { headers: { "content-type": "image/png" } })));
    await expect(dialog).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => window.__urls.size)).toBe(0);
    expect(downloads).toEqual([]);
    expect(await page.evaluate(() => window.__notes)).toEqual([]);
  });
}
