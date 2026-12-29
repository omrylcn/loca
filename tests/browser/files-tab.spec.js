const { test, expect } = require("./support/suite")(__filename);
const { provisionRooms } = require("./support/building");
const { smasterKey, freshDoor, signInWithKey, expectSignedInAs, switchTo } = require("./support/switch");
const { finished } = require("./support/finished");
const { personKnown } = require("./support/ready");

// The Files tab: every file shared in a loca's messages, newest first,
// found by name, opened, saved, and shown in Chat. It reads the list when it
// is opened (GET /rooms/:id/attachments, behind the history's door) and keeps
// it current from the `msg` frames the page already receives.

const MASTER = { "x-admin-token": "MASTER" };
// Screenshots go to this test's own output directory (test-results/).
const shot = name => test.info().outputPath(name);
// An 8×8 green PNG: a real image, so its preview draws.
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAgAAAAICAIAAABLbSncAAAAEUlEQVR4nGPQ6w7HihiGlgQAiA5EAZSjA9sAAAAASUVORK5CYII=", "base64");
const HOSTILE = `<img src=x onerror="window.__pwned=1">.txt`;
const TURKISH = "İzmir ğüşöç ÇĞİÖŞÜ\n";

async function rankSession(request, name) {
  if (name === "MASTER") {
    const { pairing_code } = await (await request.post("/pairings?ttl_hours=1", { headers: MASTER })).json();
    return (await request.post("/sessions", { headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" } })).json();
  }
  const { token } = await (await request.post("/smasters", { headers: MASTER, data: { name } })).json();
  return (await request.post("/sessions", { headers: { "x-admin-token": token }, data: { name, kind: "user" } })).json();
}

async function openAs(browser, info, name, viewport = { width: 1280, height: 860 }, options = {}) {
  const page = await browser.newPage({ viewport, ...options });
  await page.addInitScript(({ token, expiresAt, name }) => {
    localStorage.setItem("loca-gs-seen", "1");
    localStorage.setItem("loca-admin-session", JSON.stringify({ token, expiresAt, name }));
  }, { token: info.session_token, expiresAt: info.expires_at, name });
  await page.goto("/");
  await personKnown(page);
  return page;
}

async function upload(request, session, room, name, mimeType, buffer) {
  const r = await request.post(`/rooms/${encodeURIComponent(room)}/attachments`, {
    headers: { "x-session-token": session, "content-type": mimeType, "x-filename": encodeURIComponent(name) },
    data: buffer,
  });
  expect(r.status(), await r.text()).toBe(201);
  return (await r.json()).id;
}

async function say(request, session, room, text, attachments = []) {
  const r = await request.post(`/rooms/${encodeURIComponent(room)}/messages`, {
    headers: { "x-session-token": session }, data: { sender: "Master", sender_type: "user", text, attachments },
  });
  expect(r.status(), await r.text()).toBe(201);
  return (await r.json()).id;
}

async function openLoca(page, room) {
  await page.evaluate((room) => joinRoom(room), room);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState)).toBe(1);
}

// A name no earlier run on the same server has used.
const tagOf = () => `${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

const rowNames = page => page.locator("#filesList .filename");
// The visible tabs other than Chat and Files: the loca's extensions.
const extensionTabs = async page => (await page.locator(".tabs [role=tab]:visible").allTextContents())
  .filter(name => name !== "Chat" && name !== "Files");
const rowOf = (page, name) => page.locator("#filesList .filerow", { has: page.locator(".filename", { hasText: name }) });

async function theme(page, name) {
  await page.evaluate((name) => applyAppearance({ ...cachedAppearance(), theme: name }), name);
}

test("the Files tab lists, finds and shows in chat what was shared; a hostile name stays text", async ({ browser, request }) => {
  await provisionRooms(request, ["files-shared", "files-empty"]);
  const master = await rankSession(request, "MASTER");
  const s = master.session_token;
  const plan = await upload(request, s, "files-shared", "plan.pdf", "application/pdf", Buffer.from("%PDF-1.4\n% plan\n"));
  const first = await say(request, s, "files-shared", "the plan", [plan]);
  await say(request, s, "files-shared", "words in between");
  const photo = await upload(request, s, "files-shared", "site photo.png", "image/png", PNG);
  const data = await upload(request, s, "files-shared", "rapor İzmir.csv", "text/csv", Buffer.from("a,b\n1,2\n"));
  const bad = await upload(request, s, "files-shared", HOSTILE, "text/plain", Buffer.from("hostile\n"));
  const archive = await upload(request, s, "files-shared", "build.zip", "application/zip", Buffer.concat([Buffer.from("PK\x05\x06"), Buffer.alloc(18)]));
  const many = await say(request, s, "files-shared", "four at once", [photo, data, bad, archive]);

  const page = await openAs(browser, master, "Master");
  await openLoca(page, "files-shared");
  // The list is read when the tab opens, not before.
  const asked = [];
  page.on("request", r => { if (/\/rooms\/[^/]+\/attachments(\?|$)/.test(r.url()) && r.method() === "GET") asked.push(r.url()); });
  await expect(page.locator("#tabFiles")).toBeVisible();
  await expect(page.locator("#tabFiles")).toHaveAttribute("role", "tab");
  await page.waitForTimeout(300);
  expect(asked).toEqual([]);
  await page.locator("#tabFiles").click();
  await expect(page.locator("#tabFiles")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#filesPanel")).toBeVisible();
  await expect(page.locator("#feed")).toBeHidden();
  // Newest message first, its files in the order they were attached.
  await expect(rowNames(page)).toHaveText(["site photo.png", "rapor İzmir.csv", HOSTILE, "build.zip", "plan.pdf"]);
  expect(asked.length).toBe(1);
  await expect(page.locator("#filesStatus")).toHaveText("5 files");
  const planRow = rowOf(page, "plan.pdf");
  await expect(planRow.locator(".filemeta")).toContainText("PDF document");
  await expect(planRow.locator(".filemeta")).toContainText("B · shared by");
  await expect(planRow.locator(".filetile")).toHaveText("PDF");
  // Names are isolated text: shown as written, run never.
  await expect(page.locator("#filesList .filename bdi", { hasText: "onerror" })).toHaveText(HOSTILE);
  expect(await page.evaluate(() => window.__pwned)).toBeUndefined();
  // Only the small image has a preview, drawn through Chat's typed fetch.
  await expect(page.locator("#filesList .filetile img")).toHaveCount(1);
  await expect(page.locator(`#filesList .filerow[data-key="${many}:${photo}"] .filetile img`)).toHaveAttribute("src", /^blob:/);

  await theme(page, "loca");
  await page.screenshot({ path: shot("files-light.png") });
  await theme(page, "console");
  await page.screenshot({ path: shot("files-dark.png") });
  await theme(page, "loca");

  // Find by name: any case, the dotted capital I folds; nothing found says so.
  await page.locator("#filesQuery").fill("izmir");
  await expect(rowNames(page)).toHaveText(["rapor İzmir.csv"]);
  await expect(page.locator("#filesStatus")).toHaveText("1 file matching “izmir”");
  await page.screenshot({ path: shot("files-filter-light.png") });
  await theme(page, "console");
  await page.screenshot({ path: shot("files-filter-dark.png") });
  await theme(page, "loca");
  await page.locator("#filesQuery").fill("<script>nothing");
  await expect(page.locator("#filesStatus")).toHaveText("No file name here contains “<script>nothing”.");
  await expect(rowNames(page)).toHaveCount(0);
  // A search longer than any name is said, and not sent.
  const before = asked.length;
  await page.locator("#filesQuery").fill("ğ".repeat(128));
  await expect(page.locator("#filesStatus")).toHaveText("A file name is at most 255 bytes long; shorten the search.");
  expect(asked.length).toBe(before);
  await page.locator("#filesQuery").press("Escape");
  await expect(rowNames(page)).toHaveCount(5);

  // A file shared while the tab is open appears at the top, no reload.
  const late = await upload(request, s, "files-shared", "late note.md", "text/markdown", Buffer.from("# late\n"));
  await say(request, s, "files-shared", "one more", [late]);
  await expect(rowNames(page).first()).toHaveText("late note.md");
  await expect(rowNames(page)).toHaveCount(6);
  // The open, three searches and the cleared one; none for the live file.
  expect(asked.length).toBe(4);
  // A sender's name from a frame is text too, and a rename relabels it.
  await page.evaluate((id) => filesHearFrame({ t: "msg", message: {
    id: 999999, room: state.room, sender: "<b>bold</b>", sender_type: "agent", ts: Date.now(),
    attachments: [{ id, sha256: id, name: "frame.txt", mime: "text/plain", size: 3 }],
  } }), "f".repeat(64));
  await expect(page.locator("#filesList .filewho").first()).toHaveText("* <b>bold</b>");
  await expect(page.locator("#filesList b")).toHaveCount(0);
  await page.evaluate(() => filesHearFrame({ t: "relabelled", to: "renamed-agent", ids: [999999], reply_ids: [] }));
  await expect(page.locator("#filesList .filewho").first()).toHaveText("* renamed-agent");

  // Show in chat: Chat opens on that message.
  await planRow.getByRole("button", { name: /Show the message with plan\.pdf/ }).click();
  await expect(page.locator("#tabChat")).toHaveAttribute("aria-selected", "true");
  const target = page.locator(`#feed .row[data-id="${first}"]`);
  await expect(target).toHaveClass(/searchfound/);
  await expect(target).toBeInViewport();

  // Keyboard: the tab is a button in the tab strip; Enter opens it.
  await page.locator("#tabFiles").focus();
  await page.keyboard.press("Enter");
  await expect(page.locator("#filesPanel")).toBeVisible();

  // Another loca: its own list. One with nothing shared says so.
  await openLoca(page, "files-empty");
  await expect(page.locator("#filesPanel")).toBeVisible();
  await expect(page.locator("#filesStatus")).toHaveText("No files have been shared here yet. A file attached to a message in Chat appears here.");
  await expect(rowNames(page)).toHaveCount(0);
  await page.locator("#filesQuery").blur();
  await page.screenshot({ path: shot("files-empty-light.png") });
  await theme(page, "console");
  await page.screenshot({ path: shot("files-empty-dark.png") });
  await page.close();
});

test("opening: text reads as UTF-8 and images preview in place; a PDF or a ZIP downloads; failures are said at the row", async ({ browser, request }) => {
  await provisionRooms(request, ["files-open"]);
  const master = await rankSession(request, "MASTER");
  const s = master.session_token;
  const notes = await upload(request, s, "files-open", "notlar.txt", "text/plain", Buffer.from(TURKISH));
  const photo = await upload(request, s, "files-open", "photo.png", "image/png", PNG);
  const plan = await upload(request, s, "files-open", "plan.pdf", "application/pdf", Buffer.from("%PDF-1.4\n% plan\n"));
  const archive = await upload(request, s, "files-open", "build.zip", "application/zip", Buffer.concat([Buffer.from("PK\x05\x06"), Buffer.alloc(18)]));
  await say(request, s, "files-open", "four kinds", [notes, photo, plan, archive]);
  const page = await openAs(browser, master, "Master");
  await openLoca(page, "files-open");
  await page.locator("#tabFiles").click();
  await expect(rowNames(page)).toHaveCount(4);
  const context = page.context();

  // Text: the file viewer of this page, which reads the bytes as UTF-8, not
  // as the browser guesses; no tab opens.
  const textTabs = context.pages().length;
  await page.getByRole("button", { name: "Open notlar.txt", exact: true }).click();
  const textView = page.getByRole("dialog", { name: "notlar.txt", exact: true });
  await expect(textView.locator(".fvplain")).toHaveText(TURKISH.trim());
  expect(context.pages().length).toBe(textTabs);
  await page.keyboard.press("Escape");
  await expect(textView).toHaveCount(0);
  // An image: Files shares Chat's authenticated preview, without leaving.
  const imageTabs = context.pages().length;
  await page.getByRole("button", { name: "Open photo.png", exact: true }).click();
  const preview = page.getByRole("dialog", { name: "photo.png", exact: true });
  await expect(preview).toBeVisible();
  await expect.poll(() => preview.locator("img").evaluate(img => img.naturalWidth)).toBe(8);
  expect(context.pages().length).toBe(imageTabs);
  await preview.getByRole("button", { name: "Close image preview" }).click();
  await expect(preview).toHaveCount(0);
  // A PDF and a ZIP: the name downloads under the real name, no tab at all.
  const tabs = context.pages().length;
  for (const name of ["plan.pdf", "build.zip"]) {
    const downloading = page.waitForEvent("download");
    await page.getByRole("button", { name: `Save ${name}` }).click();
    expect((await downloading).suggestedFilename()).toBe(name);
  }
  await page.waitForTimeout(300);
  expect(context.pages().length).toBe(tabs);

  // Busy while the bytes load; a refused fetch closes the viewer and is said
  // at the row, not in the hidden Chat feed.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(`**/rooms/files-open/attachments/${notes}`, async route => { await held; await route.fulfill({ status: 404, body: "no such attachment in this loca" }); });
  await page.getByRole("button", { name: "Open notlar.txt", exact: true }).click();
  const row = rowOf(page, "notlar.txt");
  await expect(row.locator(".filerowstatus")).toHaveText("Opening…");
  await expect(row.locator(".filename")).toBeDisabled();
  release();
  await expect(row.locator(".filerowstatus")).toHaveText("Could not open notlar.txt.");
  await expect(row.locator(".filename")).toBeEnabled();
  await expect(textView).toHaveCount(0);
  expect(context.pages().length).toBe(tabs);
  await expect(page.locator("#feed")).not.toContainText("could not open");
  // Download failing: said at the row too.
  const downloadButton = row.getByRole("button", { name: "Download notlar.txt" });
  await page.unroute(`**/rooms/files-open/attachments/${notes}`);
  await page.route(`**/rooms/files-open/attachments/${notes}`, route => route.fulfill({ status: 404, body: "gone" }));
  await downloadButton.click();
  await expect(row.locator(".filerowstatus")).toHaveText("Could not download notlar.txt.");
  await page.unroute(`**/rooms/files-open/attachments/${notes}`);

  // Image previews do not need a pop-up permission.
  await page.evaluate(() => { window.open = () => null; });
  await page.getByRole("button", { name: "Open photo.png", exact: true }).click();
  await expect(preview).toBeVisible();
  await expect(rowOf(page, "photo.png").locator(".filerowstatus")).toHaveText("");
  await page.keyboard.press("Escape");
  await page.close();
});

test("loading, failure, refusal and Load more are each said; a phone shows the same list", async ({ browser, request }) => {
  await provisionRooms(request, ["files-many"]);
  const master = await rankSession(request, "MASTER");
  const s = master.session_token;
  // 60 files, four to a message: a first page of whole messages (52), then the rest.
  for (let i = 0; i < 60; i += 4) {
    const ids = [];
    for (let j = i; j < i + 4; j++) {
      ids.push(await upload(request, s, "files-many", `report-${String(j).padStart(2, "0")}.txt`, "text/plain", Buffer.from(`report ${j}\n`)));
    }
    await say(request, s, "files-many", `batch ${i}`, ids);
  }
  const page = await openAs(browser, master, "Master", { width: 390, height: 844 });
  await openLoca(page, "files-many");

  // Loading, then a failure that Refresh recovers from.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  await page.route(/\/rooms\/files-many\/attachments\?/, async route => { await held; await route.fulfill({ status: 503, body: "busy" }); });
  await page.evaluate(() => switchTab("files"));
  await expect(page.locator("#filesStatus")).toHaveText("Loading files…");
  release();
  await expect(page.locator("#filesStatus")).toHaveText("The files could not be read. Refresh to try again.");
  await page.unroute(/\/rooms\/files-many\/attachments\?/);
  await page.locator("#filesRefresh").click();
  await expect(rowNames(page)).toHaveCount(52);
  await expect(page.locator("#filesStatus")).toHaveText("52+ files");
  await expect(rowNames(page).first()).toHaveText("report-56.txt");
  await page.screenshot({ path: shot("files-phone-light.png") });
  await theme(page, "console");
  await page.screenshot({ path: shot("files-phone-dark.png") });
  await theme(page, "loca");
  // The page fits the phone: no sideways scroll.
  expect(await page.evaluate(() => document.querySelector("#filesPanel").scrollWidth <= document.querySelector("#filesPanel").clientWidth)).toBe(true);

  await page.locator("#filesMore").click();
  await expect(rowNames(page)).toHaveCount(60);
  await expect(rowNames(page).last()).toHaveText("report-03.txt");
  await expect(page.locator("#filesMore")).toBeHidden();
  await expect(page.locator("#filesStatus")).toHaveText("60 files");

  // Refused by the door: said, not shown as empty.
  await page.route(/\/rooms\/files-many\/attachments\?/, route => route.fulfill({ status: 404, body: "no such loca" }));
  await page.locator("#filesRefresh").click();
  await expect(page.locator("#filesStatus")).toHaveText("You cannot read this loca's files.");
  await expect(rowNames(page)).toHaveCount(0);
  await page.close();
});

test("a sparse search reads on past the server's scan window until it finds the file", async ({ browser, request }) => {
  test.setTimeout(240_000);
  await provisionRooms(request, ["files-sparse"]);
  const master = await rankSession(request, "MASTER");
  const s = master.session_token;
  const needle = await upload(request, s, "files-sparse", "the-needle.txt", "text/plain", Buffer.from("found\n"));
  await say(request, s, "files-sparse", "the oldest", [needle]);
  const hay = [];
  for (let k = 0; k < 4; k++) hay.push(await upload(request, s, "files-sparse", `hay-${k}.txt`, "text/plain", Buffer.from(`hay ${k}\n`)));
  // 1,260 messages citing the same four files: 5,040 rows above the needle,
  // more than one request reads (5,000).
  for (let i = 0; i < 1260; i += 20) {
    await Promise.all(Array.from({ length: 20 }, (_, k) => say(request, s, "files-sparse", `hay ${i + k}`, hay)));
  }
  const page = await openAs(browser, master, "Master");
  await openLoca(page, "files-sparse");
  const reads = [];
  page.on("request", r => { if (/\/attachments\?.*q=needle/.test(r.url())) reads.push(r.url()); });
  await page.locator("#tabFiles").click();
  await page.locator("#filesQuery").fill("needle");
  await expect(rowNames(page)).toHaveText(["the-needle.txt"], { timeout: 20_000 });
  await expect(page.locator("#filesStatus")).toHaveText("1 file matching “needle”");
  expect(reads.length).toBe(2);
  expect(reads[1]).toMatch(/before=\d+/);
  await page.close();
});

test("the files door is the history's door; the Lobby keeps its Chat alone", async ({ browser, request }) => {
  await provisionRooms(request, ["files-door", "files-other"]);
  const master = await rankSession(request, "MASTER");
  const s = master.session_token;
  const kept = await upload(request, s, "files-door", "kept.txt", "text/plain", Buffer.from("kept\n"));
  await say(request, s, "files-door", "a file", [kept]);
  // Someone invited to another loca only: refused here exactly as the history refuses them.
  await request.post("/members", { headers: MASTER, data: { name: "files-guest", kind: "user" } });
  const invited = await request.post("/rooms/files-other/invites", { headers: MASTER, data: { name: "files-guest", kind: "user" } });
  const { token } = await invited.json();
  const guest = await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name: "files-guest", kind: "user" } })).json();
  for (const auth of [{}, { "x-session-token": guest.session_token }]) {
    const history = await request.get("/rooms/files-door/messages", { headers: auth });
    const files = await request.get("/rooms/files-door/attachments", { headers: auth });
    expect(history.ok()).toBe(false);
    expect(files.status()).toBe(history.status());
    expect(await files.text()).toBe(await history.text());
  }
  const own = await request.get("/rooms/files-other/attachments", { headers: { "x-session-token": guest.session_token } });
  expect(own.status()).toBe(200);

  // The Lobby room offers no Files: from a loca's open Files, it lands on Chat.
  const name = `files-lobby-${tagOf()}`;
  const sa = await openAs(browser, await rankSession(request, name), name);
  await openLoca(sa, "files-door");
  await expect(sa.locator("#tabFiles")).toBeVisible();
  await sa.locator("#tabFiles").click();
  await expect(sa.locator("#filesPanel")).toBeVisible();
  await sa.evaluate(() => joinRoom(LOBBY_ROOM));
  await expect.poll(() => sa.evaluate(() => isLobbyRoom(state.room))).toBe(true);
  await expect(sa.locator("#tabChat")).toBeVisible();
  await expect(sa.locator("#tabFiles")).toBeHidden();
  await expect.poll(() => sa.evaluate(() => state.tab)).toBe("chat");
  await expect(sa.locator("#filesPanel")).toBeHidden();
  await expect(sa.locator("#feed")).toBeVisible();
  await sa.close();
});

test("a direct message offers Files beside Chat and Notes: its two people list, find and open what either shared", async ({ browser, request }) => {
  const tag = tagOf();
  const a = `files-dm-a-${tag}`, b = `files-dm-b-${tag}`, loca = `files-dm-loca-${tag}`;
  await provisionRooms(request, [loca]);
  const aInfo = await rankSession(request, a);
  const bInfo = await rankSession(request, b);
  const as = aInfo.session_token, bs = bInfo.session_token;
  const master = await rankSession(request, "MASTER");
  const lone = await upload(request, master.session_token, loca, "loca-only.txt", "text/plain", Buffer.from("loca\n"));
  await say(request, master.session_token, loca, "a loca file", [lone]);

  // The same person on a phone (390 px), in a page of its own: the strip
  // holds Chat, Files and Notes, the list fits without sideways scroll.
  const phoneShows = async (count, name) => {
    const phone = await openAs(browser, aInfo, a, { width: 390, height: 844 }, { hasTouch: true });
    await openLoca(phone, loca);
    await expect.poll(() => extensionTabs(phone)).not.toEqual([]);
    await finished(phone, (peer) => openDm(peer), b);
    await expect.poll(() => phone.evaluate(() => isDm(state.room))).toBe(true);
    await phone.locator("#tabFiles").tap();
    await expect.poll(() => phone.locator(".tabs [role=tab]:visible").allTextContents()).toEqual(["Chat", "Files", "Notes"]);
    await expect(phone.locator("#tabFiles")).toBeInViewport();
    if (count) await expect(rowNames(phone)).toHaveCount(count);
    else await expect(phone.locator("#filesStatus")).toHaveText("No files have been shared here yet. A file attached to a message in Chat appears here.");
    await expect(phone.locator("#dmBar")).toBeHidden();
    expect(await phone.evaluate(() => document.querySelector("#filesPanel").scrollWidth <= document.querySelector("#filesPanel").clientWidth)).toBe(true);
    await phone.screenshot({ path: shot(name), animations: "disabled" });
    await phone.close();
  };

  const page = await openAs(browser, aInfo, a);
  const asked = [];
  page.on("request", r => { if (/\/rooms\/[^/]+\/attachments(\?|$)/.test(r.url()) && r.method() === "GET") asked.push(r.url()); });
  await openLoca(page, loca);
  // The loca shows extension tabs, so Notes alone beside Chat and Files
  // below is the direct message's strip, not an empty catalog.
  await expect.poll(() => extensionTabs(page)).not.toEqual([]);
  await page.locator("#tabFiles").click();
  await expect(rowNames(page)).toHaveText(["loca-only.txt"]);

  // From a loca's open Files into the conversation: the strip holds Chat,
  // Files and Notes only, Files stays open, and nothing of the loca's list
  // stays.
  await finished(page, (peer) => openDm(peer), b);
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(true);
  const room = await page.evaluate(() => state.room);
  await expect.poll(() => page.locator(".tabs [role=tab]:visible").allTextContents()).toEqual(["Chat", "Files", "Notes"]);
  await expect(page.locator("#tabFiles")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#filesPanel")).toBeVisible();
  await expect(page.locator("#filesStatus")).toHaveText("No files have been shared here yet. A file attached to a message in Chat appears here.");
  await expect(page.locator("#filesPanel .pageintro")).toContainText("Every file shared in this conversation's messages");
  await expect(page.locator("#filesList")).toHaveAttribute("aria-label", "Files shared in this conversation");
  expect(await page.locator("#filesPanel").textContent()).not.toContain("loca-only");
  // The privacy bar is the conversation's: with Chat, not over Files.
  await expect(page.locator("#dmBar")).toBeHidden();
  await expect(page.locator("#feed")).toBeHidden();
  await page.locator("#filesQuery").blur();
  await page.screenshot({ path: shot("dm-files-empty-desktop.png") });
  await phoneShows(0, "dm-files-empty-phone.png");

  // Loading and a failed read are said; Refresh recovers.
  let release;
  const held = new Promise(resolve => { release = resolve; });
  const listUrl = new RegExp(`/rooms/${room}/attachments\\?`);
  await page.route(listUrl, async route => { await held; await route.fulfill({ status: 503, body: "busy" }); });
  await page.locator("#filesRefresh").click();
  await expect(page.locator("#filesStatus")).toHaveText("Loading files…");
  release();
  await expect(page.locator("#filesStatus")).toHaveText("The files could not be read. Refresh to try again.");
  await page.unroute(listUrl);
  await page.route(listUrl, route => route.fulfill({ status: 404, body: "no such loca" }));
  await page.locator("#filesRefresh").click();
  await expect(page.locator("#filesStatus")).toHaveText("You cannot read this conversation's files.");
  await page.unroute(listUrl);
  await page.locator("#filesRefresh").click();
  await expect(page.locator("#filesStatus")).toHaveText("No files have been shared here yet. A file attached to a message in Chat appears here.");

  // Files either side shares while the tab is open arrive at the top, read
  // from the frames; a hostile name stays text.
  const before = asked.length;
  const sketch = await upload(request, as, room, "sketch.txt", "text/plain", Buffer.from(TURKISH));
  const first = await say(request, as, room, "my sketch", [sketch]);
  await expect(rowNames(page)).toHaveText(["sketch.txt"]);
  const photo = await upload(request, bs, room, "photo.png", "image/png", PNG);
  const bad = await upload(request, bs, room, HOSTILE, "text/plain", Buffer.from("hostile\n"));
  await say(request, bs, room, "two back", [photo, bad]);
  await expect(rowNames(page)).toHaveText(["photo.png", HOSTILE, "sketch.txt"]);
  expect(asked.length).toBe(before);
  await expect(rowOf(page, "photo.png").locator(".filewho")).toHaveText(b);
  await expect(rowOf(page, "sketch.txt").locator(".filewho")).toHaveText(a);
  expect(await page.evaluate(() => window.__pwned)).toBeUndefined();
  await expect(page.locator("#filesList .filetile img")).toHaveAttribute("src", /^blob:/);

  // The other side closes the conversation in their own Messages: this side's
  // Files is untouched, and what they share afterwards still arrives.
  const peer = await openAs(browser, bInfo, b);
  await expect.poll(() => peer.evaluate((room) => !!dmOf(room), room)).toBe(true);
  peer.on("dialog", dialog => dialog.accept());
  await peer.evaluate(({ room, a }) => deleteDm(room, a), { room, a });
  await expect.poll(() => peer.evaluate((room) => loadRoomPreferences().hidden.includes(room), room)).toBe(true);
  await peer.close();
  const later = await upload(request, bs, room, "later.md", "text/markdown", Buffer.from("# later\n"));
  await say(request, bs, room, "one more", [later]);
  await expect(rowNames(page)).toHaveText(["later.md", "photo.png", HOSTILE, "sketch.txt"]);

  // Find: none, then one; Escape brings the whole list back.
  await page.locator("#filesQuery").fill("nothing-here");
  await expect(page.locator("#filesStatus")).toHaveText("No file name here contains “nothing-here”.");
  await expect(rowNames(page)).toHaveCount(0);
  await page.locator("#filesQuery").fill("SKETCH");
  await expect(rowNames(page)).toHaveText(["sketch.txt"]);
  await page.locator("#filesQuery").press("Escape");
  await expect(rowNames(page)).toHaveCount(4);

  // Open: text in the viewer, read as UTF-8.
  await page.getByRole("button", { name: "Open sketch.txt", exact: true }).click();
  const textView = page.getByRole("dialog", { name: "sketch.txt", exact: true });
  await expect(textView.locator(".fvplain")).toHaveText(TURKISH.trim());
  await page.keyboard.press("Escape");
  await expect(textView).toHaveCount(0);

  await page.locator("#filesQuery").blur();
  await page.screenshot({ path: shot("dm-files-desktop.png") });
  await phoneShows(4, "dm-files-phone.png");

  // Show in chat: the conversation's Chat, its privacy bar back above the box.
  await rowOf(page, "sketch.txt").getByRole("button", { name: /Show the message with sketch\.txt/ }).click();
  await expect(page.locator("#tabChat")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(`#feed .row[data-id="${first}"]`)).toHaveClass(/searchfound/);
  await expect(page.locator("#dmBar")).toBeVisible();
  await page.locator("#tabFiles").click();
  await expect(page.locator("#dmBar")).toBeHidden();
  await expect(rowNames(page)).toHaveCount(4);

  // Back to the loca and into the conversation again: each its own list.
  await openLoca(page, loca);
  await expect(rowNames(page)).toHaveText(["loca-only.txt"]);
  await expect(page.locator("#filesPanel .pageintro")).toContainText("Every file shared in this loca's messages");
  expect(await page.locator("#filesPanel").textContent()).not.toContain("sketch.txt");
  await page.evaluate((room) => joinRoom(room), room);
  await expect(rowNames(page)).toHaveText(["later.md", "photo.png", HOSTILE, "sketch.txt"]);

  // Leaving the conversation (closing it here) with Files open: the loca it
  // returns to shows its own files; no name or preview of the conversation stays.
  page.on("dialog", dialog => dialog.accept());
  await page.evaluate(({ room, b }) => deleteDm(room, b), { room, b });
  await expect.poll(() => page.evaluate(() => isDm(state.room))).toBe(false);
  await expect(page.locator("#dmBar")).toBeHidden();
  const text = await page.locator("#filesPanel").textContent();
  for (const gone of ["sketch.txt", "photo.png", "later.md"]) expect(text).not.toContain(gone);
  await expect(page.locator("#filesList .filetile img")).toHaveCount(0);
  expect(await page.evaluate(() => filesPreviewUrls.size)).toBe(0);
  await page.close();
});

test("signing out leaves no file name or preview, and the next person on the tab sees none", async ({ browser, request }) => {
  await provisionRooms(request, ["files-private", "files-next"]);
  const master = await rankSession(request, "MASTER");
  const s = master.session_token;
  const photo = await upload(request, s, "files-private", "first-persons-photo.png", "image/png", PNG);
  const note = await upload(request, s, "files-private", "first-persons-note.txt", "text/plain", Buffer.from("mine\n"));
  await say(request, s, "files-private", "mine", [photo, note]);
  const firstKey = await smasterKey(request, "files-first");
  const secondKey = await smasterKey(request, "files-second");
  const { page } = await freshDoor(browser);
  await signInWithKey(page, firstKey);
  await expectSignedInAs(page, "files-first");
  await openLoca(page, "files-private");
  await page.locator("#tabFiles").click();
  await expect(rowNames(page)).toHaveCount(2);
  await expect(page.locator("#filesList .filetile img")).toHaveAttribute("src", /^blob:/);

  await switchTo(page, secondKey, "files-second");
  await expect(page.locator("#filesList li")).toHaveCount(0);
  await expect(page.locator("#filesList img")).toHaveCount(0);
  expect(await page.locator("#filesPanel").textContent()).not.toContain("first-persons");
  await openLoca(page, "files-next");
  await page.locator("#tabFiles").click();
  await expect(page.locator("#filesStatus")).toHaveText("No files have been shared here yet. A file attached to a message in Chat appears here.");
  expect(await page.locator("#filesPanel").textContent()).not.toContain("first-persons");
  await page.context().close();
});

test("a search reading on stops when the tab is left, the loca changes or the person signs out", async ({ browser, request }) => {
  await provisionRooms(request, ["files-stop", "files-stop-other"]);
  const firstKey = await smasterKey(request, "files-stopper");
  const secondKey = await smasterKey(request, "files-after");
  const { page } = await freshDoor(browser);
  await signInWithKey(page, firstKey);
  await expectSignedInAs(page, "files-stopper");
  // Every read of this search comes back empty with more to read, a little late.
  const reads = [];
  await page.route(/\/attachments\?.*q=nowhere/, async route => {
    reads.push(route.request().url());
    await new Promise(resolve => setTimeout(resolve, 150));
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ files: [], next: "100" }) });
  });
  const settled = async () => {
    let last = -1;
    while (last !== reads.length) { last = reads.length; await page.waitForTimeout(700); }
    return reads.length;
  };
  const search = async () => {
    await page.locator("#tabFiles").click();
    await page.locator("#filesQuery").fill("nowhere");
    await expect.poll(() => reads.length).toBeGreaterThanOrEqual(2);
  };

  await openLoca(page, "files-stop");
  await search();
  await page.locator("#tabChat").click();
  let at = reads.length;
  expect(await settled()).toBeLessThanOrEqual(at + 1);
  expect(reads.length).toBeLessThan(12);

  reads.length = 0;
  await search();
  await openLoca(page, "files-stop-other");
  at = reads.length;
  expect(await settled()).toBeLessThanOrEqual(at + 1);
  expect(reads.length).toBeLessThan(12);

  reads.length = 0;
  await search();
  await switchTo(page, secondKey, "files-after");
  at = reads.length;
  expect(await settled()).toBeLessThanOrEqual(at + 1);
  expect(reads.length).toBeLessThan(12);
  await page.context().close();
});
