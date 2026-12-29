const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { inLoca } = require("./support/ready");
const MASTER = { "x-admin-token": "MASTER" };

// Copy text in a message's ⋯ menu (messagecopy.js) puts the words as they
// were written, Markdown and all, on the clipboard: for a person's message
// and an agent's, over https/localhost (the Clipboard API) and over plain
// http on a LAN address (no secure context, no navigator.clipboard).
let room;
test.beforeEach(async ({ page, request }, info) => {
  room = `copy-${Date.now().toString(36)}-${info.testId.slice(-5).replace(/[^a-z0-9]/gi, "a")}`;
  await provisionRooms(request, [room]);
  await page.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) { console.warn(e); }
  });
});

async function signIn(page, request) {
  const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
  await page.goto("/");
  await page.locator("#name").fill("operator");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairing_code);
  await page.evaluate(room => window.doConnect(room), room);
  await expect(page.locator("body")).not.toHaveClass(/locked/);
  await inLoca(page, room);
}
async function say(page, message) {
  await page.evaluate(m => window.onFrame({ t: "msg", message: { ts: Date.now(), ...m } }), message);
  await expect(page.locator(`#feed .row[data-id="${message.id}"]`)).toBeVisible();
}
const row = (page, id) => page.locator(`#feed .row[data-id="${id}"]`);
const menu = page => page.locator("#msgMenu");
async function openMenu(page, id) {
  await row(page, id).hover();
  await row(page, id).locator("[data-msg-more]").click();
  await expect(menu(page)).toBeVisible();
}
const copyItem = page => menu(page).getByRole("menuitem", { name: /^Copy the text of / });

const AGENT_TEXT = "**Done.** See `make quick`:\n\n- [x] one\n- [ ] two\n\n```sh\necho hi\n```";
const PERSON_TEXT = "Can you check _this_ link? [docs](https://example.test/a)";

test("Copy text puts a person's and an agent's words, as written, on the clipboard", async ({ page, request }) => {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await signIn(page, request);
  await say(page, { id: 7601, sender: "alice", sender_type: "agent", text: AGENT_TEXT });
  await say(page, { id: 7602, sender: "bob", sender_type: "user", text: PERSON_TEXT, target: "operator" });

  await openMenu(page, 7601);
  await expect(copyItem(page)).toHaveText("Copy text");
  await expect(copyItem(page).locator("svg")).toHaveCount(1);
  await page.screenshot({ path: test.info().outputPath("menu-1280.png") });
  await copyItem(page).click();
  await expect(menu(page)).toHaveCount(0);
  await expect(row(page, 7601).locator(".lineacts [role='status']")).toHaveText("Copied");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(AGENT_TEXT);
  await page.screenshot({ path: test.info().outputPath("copied-1280.png") });

  // A person's message: the words, not the address the chat writes in front.
  await openMenu(page, 7602);
  await copyItem(page).click();
  await expect(row(page, 7602).locator(".lineacts [role='status']")).toHaveText("Copied");
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(PERSON_TEXT);
  // The word goes after a moment.
  await expect(row(page, 7602).locator(".lineacts [role='status']")).toHaveCount(0, { timeout: 5_000 });
});

test("Copy text works without a secure context, and on a phone", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => {
    // Behave like http://192.168.x.x: no secure context, no navigator.clipboard.
    Object.defineProperty(window, "isSecureContext", { value: false });
    Object.defineProperty(navigator, "clipboard", { value: undefined });
    window.__copied = null;
    const real = document.execCommand.bind(document);
    document.execCommand = (cmd, ...rest) => {
      if (cmd === "copy") {
        const area = [...document.querySelectorAll("body > textarea[readonly]")].pop();
        window.__copied = area ? area.value : null;
        return true;
      }
      return real(cmd, ...rest);
    };
  });
  await signIn(page, request);
  await say(page, { id: 7611, sender: "alice", sender_type: "agent", text: AGENT_TEXT });
  await say(page, { id: 7612, sender: "bob", sender_type: "user", text: PERSON_TEXT });

  await openMenu(page, 7611);
  await page.screenshot({ path: test.info().outputPath("menu-390.png") });
  await copyItem(page).click();
  await expect(row(page, 7611).locator(".lineacts [role='status']")).toHaveText("Copied");
  expect(await page.evaluate(() => window.__copied)).toBe(AGENT_TEXT);
  await page.screenshot({ path: test.info().outputPath("copied-390.png") });

  await openMenu(page, 7612);
  await copyItem(page).click();
  await expect.poll(() => page.evaluate(() => window.__copied)).toBe(PERSON_TEXT);
});

test("a message with no words offers no Copy text; a failed copy says to press Ctrl+C", async ({ page, request }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, "isSecureContext", { value: false });
    Object.defineProperty(navigator, "clipboard", { value: undefined });
    document.execCommand = () => false;
  });
  await signIn(page, request);
  await say(page, { id: 7621, sender: "bob", sender_type: "user", text: "   " });
  await openMenu(page, 7621);
  await expect(copyItem(page)).toHaveCount(0);
  await page.keyboard.press("Escape");

  await say(page, { id: 7622, sender: "bob", sender_type: "user", text: "keep this" });
  await openMenu(page, 7622);
  await copyItem(page).click();
  await expect(row(page, 7622).locator(".lineacts [role='status']")).toHaveText("Selected — press Ctrl+C");
  expect(await page.evaluate(() => String(window.getSelection()))).toContain("keep this");
});
