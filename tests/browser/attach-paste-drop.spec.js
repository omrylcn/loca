const { test, expect } = require("./support/suite")(__filename);
const { doorEmail } = require("./support/door");
const { provisionRooms } = require("./support/building");
const { inLoca } = require("./support/ready");

// A file reaches the composer the way it does in other chat windows: pasted
// with Ctrl+V into the message box (a screenshot is an image on the
// clipboard), or dragged onto the message box as well as onto the feed. Each
// stages the file exactly as the 📎 picker does. A paste that carries only
// text is left to the browser.

let seq = 0;

test.beforeEach(async ({ page, request }) => {
  const name = `paster${Date.now().toString(36)}${seq++}`;
  await provisionRooms(request, ["e2e", "general"]);
  await page.addInitScript(() => {
    try {
      localStorage.setItem("loca-gs-seen", "1");
    } catch (e) {}
  });
  const admin = { "x-admin-token": "MASTER" };
  await request.post("/members", { headers: admin, data: { name, kind: "user" } });
  const invited = await request.post("/rooms/e2e/invites", {
    headers: admin,
    data: { name, kind: "user" },
  });
  const { token } = await invited.json();
  await page.goto("/");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.evaluate(() => window.doConnect("e2e"));
  await inLoca(page, "e2e");
});

// A real 1x1 PNG, so the server's sniff agrees with image/png.
const PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

// Dispatch `kind` ("paste" or "drop") on #msg carrying one file, and report
// whether the page took the event over.
async function sendFile(page, kind, name) {
  return page.evaluate(
    ({ kind, name, b64 }) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const dt = new DataTransfer();
      dt.items.add(new File([bytes], name, { type: "image/png" }));
      const init = { bubbles: true, cancelable: true };
      const ev =
        kind === "paste"
          ? new ClipboardEvent("paste", { ...init, clipboardData: dt })
          : new DragEvent("drop", { ...init, dataTransfer: dt });
      return !document.getElementById("msg").dispatchEvent(ev);
    },
    { kind, name, b64: PNG },
  );
}

test("an image pasted into the message box is staged to send", async ({ page }) => {
  await page.locator("#msg").fill("look");
  expect(await sendFile(page, "paste", "image.png")).toBe(true);
  const chip = page.locator("#attachStrip .pendingchip");
  await expect(chip).toHaveCount(1);
  await expect(chip.locator(".pname")).toHaveText("image.png");
  await expect(page.locator("#msg")).toHaveValue("look");
});

test("a file dropped on the message box is staged to send", async ({ page }) => {
  expect(await sendFile(page, "drop", "shot.png")).toBe(true);
  const chip = page.locator("#attachStrip .pendingchip");
  await expect(chip).toHaveCount(1);
  await expect(chip.locator(".pname")).toHaveText("shot.png");
});

test("a paste of text alone is left to the browser", async ({ page }) => {
  const taken = await page.evaluate(() => {
    const dt = new DataTransfer();
    dt.setData("text/plain", "hello");
    const ev = new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: dt });
    return !document.getElementById("msg").dispatchEvent(ev);
  });
  expect(taken).toBe(false);
  await expect(page.locator("#attachStrip")).toBeHidden();
});

test("a large file goes up where the server takes it, is refused with the server's own limit where it does not, and a cut upload is said", async ({ page }) => {
  const MB = 1024 * 1024;
  let most = 100 * MB, sent = null, cut = false, unread = false, offline = false;
  await page.route(url => new URL(url).pathname === "/rooms/e2e/attachments", async route => {
    if (offline) return route.abort();
    if (route.request().method() === "GET") return unread ? route.fulfill({ status: 503, body: "busy" }) : route.fulfill({ json: { files: [], next: null, max_bytes: most } });
    if (cut) return route.abort();
    sent = route.request().headers()["x-filename"];
    await route.fulfill({ status: 201, json: { id: "a".repeat(64), sha256: "a".repeat(64), name: "app.apk", mime: "application/zip", size: 11 * MB } });
  });
  const choose = name => page.locator("#attachInput").setInputFiles({ name, mimeType: "application/vnd.android.package-archive", buffer: Buffer.alloc(11 * MB, 1) });
  await choose("app.apk");
  await expect(page.locator("#attachStrip .pendingchip .pname")).toHaveText("app.apk");
  expect(sent).toBe("app.apk");
  await expect(page.locator("#feed")).not.toContainText("Uploading");
  most = 10 * MB;
  await choose("second.apk");
  await expect(page.locator("#feed")).toContainText('"second.apk" is 11.0 MB; this server takes files up to 10.0 MB');
  await expect(page.locator("#attachStrip .pendingchip")).toHaveCount(1);
  expect(sent).toBe("app.apk");
  most = 2 * MB;
  await choose("third.apk");
  await expect(page.locator("#feed")).toContainText('"third.apk" is 11.0 MB; this server takes files up to 2.0 MB');
  most = 100 * MB; cut = true;
  await choose("fourth.apk");
  await expect(page.locator("#feed")).toContainText('could not upload "fourth.apk". Check the connection and try again.');
  await expect(page.locator("#feed")).not.toContainText("Uploading");
  // A limit that could not be read refuses nothing: the upload's answer decides.
  cut = false; unread = true;
  await choose("fifth.apk");
  await expect.poll(() => sent).toBe("fifth.apk");
  await expect(page.locator("#feed")).not.toContainText('"fifth.apk" is');
  // Offline, the limit cannot even be asked: that is said too.
  offline = true;
  await choose("sixth.apk");
  await expect(page.locator("#feed")).toContainText('could not upload "sixth.apk". Check the connection and try again.');
});
