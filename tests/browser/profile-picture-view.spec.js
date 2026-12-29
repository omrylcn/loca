// A person's picture opened large: the person card's and the Profile panel's
// big avatar, when it wears a picture, is a button that shows the picture in
// a dialog over the page; Escape or × closes it and the card stays open.
const { test, expect } = require("./support/suite")(__filename);
const zlib = require("zlib");
const { provisionRooms } = require("./support/building");

const ROOM = "picture-view-room";
const MASTER = { "x-admin-token": "MASTER" };

function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(kind, data) {
  const head = Buffer.alloc(4);
  head.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(kind, "ascii"), data]);
  const tail = Buffer.alloc(4);
  tail.writeUInt32BE(crc32(body));
  return Buffer.concat([head, body, tail]);
}

// A decodable grey PNG of `size` x `size`, built here (no file from elsewhere).
function png(size, shade) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(size, 0);
  header.writeUInt32BE(size, 4);
  header.set([8, 0, 0, 0, 0], 8);
  const rows = [];
  for (let y = 0; y < size; y++) rows.push(Buffer.from([0, ...Array.from({ length: size }, (_, x) => (x + y + shade) % 256)]));
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk("IHDR", header), pngChunk("IDAT", zlib.deflateSync(Buffer.concat(rows))), pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

async function signInAsMaster(page, request) {
  const paired = await request.post("/pairings?ttl_hours=1", { headers: MASTER });
  const { pairing_code: pairingCode } = await paired.json();
  await page.goto("/");
  await page.locator("#masterEntryButton").click();
  await page.locator("#pairingCode").fill(pairingCode);
  await page.evaluate(room => window.doConnect(room), ROOM);
  await expect(page.locator("#whoami")).toContainText("MASTER");
}

// A member seated in ROOM through its own session, as an agent runtime is.
async function seatMember(request, name) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok()).toBeTruthy();
  const { token } = await admitted.json();
  expect((await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  const session = await (await request.post("/sessions", {
    headers: { "x-room-token": token }, data: { name, kind: "agent" },
  })).json();
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${ROOM}&name=${name}&type=agent`,
    ["loca.v1", `loca.session.${session.session_token}`]);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  return { name, session: session.session_token, socket };
}

// The member's icon and picture; the picture's sha.
async function dress(request, who, icon, picture) {
  const headers = { "x-session-token": who.session };
  expect((await request.put("/profile/card", { headers, data: { icon } })).ok()).toBeTruthy();
  const saved = await request.put("/profile/picture", {
    headers: { ...headers, "content-type": "application/octet-stream" }, data: picture,
  });
  expect(saved.ok(), await saved.text()).toBeTruthy();
  return (await saved.json()).picture;
}

test.beforeEach(async ({ request }) => {
  await provisionRooms(request, [ROOM]);
});

async function openPage(browser, width = 1280, height = 800) {
  const context = await browser.newContext({ viewport: { width, height } });
  await context.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
  });
  return { context, page: await context.newPage() };
}

// Open `who`'s person card the way a click on their name does.
async function openCardOf(page, request, who) {
  const profile = await (await request.get("/profile", { headers: { "x-session-token": who.session } })).json();
  const id = profile.principal.id || profile.principal.principal_id;
  await page.evaluate(() => Promise.all([fetchGroups(false), fetchDms()]));
  await expect.poll(() => page.evaluate(id => !!personIdentityById(id), id)).toBe(true);
  await page.evaluate(id => openPersonCardById(id), id);
  await expect(page.locator("#personCard")).toBeVisible();
}

for (const [label, width, height] of [["wide", 1280, 800], ["phone", 390, 844]]) {
  test(`${label}: the person card's picture opens large and closes back to the card`, async ({ browser, request }) => {
    test.setTimeout(60_000);
    const tag = Date.now().toString(36);
    const ada = await seatMember(request, `view-ada-${tag}`);
    const bo = await seatMember(request, `view-bo-${tag}`);
    const sha = await dress(request, ada, "owl", png(300, 0));
    const { context, page } = await openPage(browser, width, height);
    await signInAsMaster(page, request);

    await openCardOf(page, request, ada);
    const holder = page.locator("#personCardHero .personcardavatar");
    await expect(holder.locator(`.avatar[data-picture="${sha}"] img.avpicture`)).toHaveCount(1);
    await expect(holder).toHaveAttribute("role", "button");
    await expect(holder).toHaveAttribute("aria-label", `Show @${ada.name}'s picture larger`);
    const size = await holder.locator(".avatar").boundingBox();
    expect(Math.round(size.width)).toBe(128);
    await page.screenshot({ path: test.info().outputPath(`card-${label}.png`) });

    await holder.click();
    const dialog = page.locator("dialog.pictureview");
    await expect(dialog).toBeVisible();
    await expect(dialog.locator("strong")).toHaveText(`@${ada.name}'s picture`);
    const image = dialog.locator("img");
    await expect(image).toBeVisible();
    expect(await image.evaluate(img => [img.src.slice(0, 5), img.naturalWidth])).toEqual(["blob:", 300]);
    const shown = await image.boundingBox();
    expect(shown.width).toBeGreaterThan(Math.min(300, width - 80));
    await page.screenshot({ path: test.info().outputPath(`open-${label}.png`) });

    // Escape closes the picture only; the card is still there, focus on the face.
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(page.locator("#personCard")).toBeVisible();
    await expect(holder).toBeFocused();

    // From the keyboard: Enter opens it, × closes it.
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Close picture" }).click();
    await expect(dialog).toHaveCount(0);

    // A card with no picture has nothing to open.
    await openCardOf(page, request, bo);
    await expect(page.locator("#personCardHero .personcardhandle")).toHaveText(`@${bo.name}`);
    await expect(page.locator("#personCardHero .personcardavatar")).not.toHaveAttribute("role", "button");
    await page.locator("#personCardHero .personcardavatar").click();
    await expect(dialog).toHaveCount(0);

    await context.close();
    for (const who of [ada, bo]) who.socket.close();
  });
}

// In the Profile panel the picture is over the panel: closing it leaves the
// panel open (a click outside the panel, or Escape on a phone, closes it).
for (const [label, width, height, close] of [["wide", 1280, 800, "x"], ["phone", 390, 844, "Escape"]]) {
  test(`${label}: closing one's own picture in the Profile panel keeps the panel open`, async ({ browser, request }) => {
    const { context, page } = await openPage(browser, width, height);
    await signInAsMaster(page, request);
    const session = await page.evaluate(() => state.session);
    const saved = await request.put("/profile/picture", {
      headers: { "x-session-token": session, "content-type": "application/octet-stream" }, data: png(300, 3),
    });
    expect(saved.ok(), await saved.text()).toBeTruthy();
    await page.evaluate(() => fetchProfile(true));
    if (width < 700) await page.evaluate(() => setMobileSidebar(true));
    const menu = page.locator("#whoami details.profilemenu");
    await page.locator("#whoami .profilemenu > summary").click();
    const holder = page.locator("#whoami .profileavatar.picopens");
    await expect(holder).toBeVisible();
    await holder.click();
    const dialog = page.locator("dialog.pictureview");
    await expect(dialog.locator("img")).toBeVisible();
    if (close === "x") await dialog.locator("button").click();
    else await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(menu).toHaveAttribute("open", "");
    await expect(holder).toBeVisible();
    await context.close();
  });
}
