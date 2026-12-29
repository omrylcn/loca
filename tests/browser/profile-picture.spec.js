// A person's uploaded picture in the browser: an avatar whose card shows a
// picture draws it, fetched with the page's session; when the picture cannot
// be fetched the avatar keeps the icon it had.
const { test, expect } = require("./support/suite")(__filename);
const zlib = require("zlib");
const { provisionRooms } = require("./support/building");

const ROOM = "picture-room";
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

const seat = (page, name) => page.locator("#onlineList .omem").filter({ hasText: name });

test.beforeEach(async ({ request }) => {
  await provisionRooms(request, [ROOM]);
});

test("an avatar draws its picture, and keeps its icon when the picture cannot be fetched", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const tag = Date.now().toString(36);
  const ada = await seatMember(request, `pic-ada-${tag}`);
  const bo = await seatMember(request, `pic-bo-${tag}`);
  const adaSha = await dress(request, ada, "owl", png(96, 0));
  const boSha = await dress(request, bo, "fox", png(96, 40));

  const context = await browser.newContext();
  await context.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
  });
  const page = await context.newPage();
  let refused = 0;
  await page.route(`**/profile/pictures/${boSha}`, route => {
    refused += 1;
    return route.fulfill({ status: 404, body: "no such picture" });
  });
  await signInAsMaster(page, request);

  const adaAvatar = seat(page, ada.name).locator(".avatar");
  await expect(adaAvatar).toHaveAttribute("data-picture", adaSha);
  const image = adaAvatar.locator("img.avpicture");
  await expect(image).toHaveCount(1);
  expect(await image.evaluate(img => [img.src.slice(0, 5), img.naturalWidth])).toEqual(["blob:", 96]);
  await expect(adaAvatar.locator("svg.picon")).toHaveCount(0);

  const boAvatar = seat(page, bo.name).locator(".avatar");
  await expect(boAvatar).toHaveAttribute("data-picture", boSha);
  await expect.poll(() => refused).toBeGreaterThan(0);
  await expect(boAvatar.locator("svg.picon")).toHaveCount(1);
  await expect(boAvatar.locator("img")).toHaveCount(0);

  await context.close();
  for (const who of [ada, bo]) who.socket.close();
});

test("an evicted picture is fetched again when its avatar is drawn again, and a refused one is retried", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const tag = `e${Date.now().toString(36)}`;
  const ada = await seatMember(request, `pic-ada-${tag}`);
  const bo = await seatMember(request, `pic-bo-${tag}`);
  const adaSha = await dress(request, ada, "owl", png(80, 10));
  const boSha = await dress(request, bo, "fox", png(80, 70));

  const context = await browser.newContext();
  await context.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
    // A cache of one picture, so the second evicts the first.
    window.__LOCA_PICTURE_CACHE_LIMIT__ = 1;
  });
  const page = await context.newPage();
  const asked = { [adaSha]: 0, [boSha]: 0 };
  let refuseAda = false;
  await page.route("**/profile/pictures/*", route => {
    const id = route.request().url().split("/").pop();
    asked[id] = (asked[id] || 0) + 1;
    if (refuseAda && id === adaSha) return route.fulfill({ status: 401, body: "session expired" });
    return route.continue();
  });
  await signInAsMaster(page, request);
  const image = name => seat(page, name).locator(".avatar img.avpicture");
  await expect(image(ada.name)).toHaveCount(1);
  await expect(image(bo.name)).toHaveCount(1);
  const first = await image(ada.name).getAttribute("src");

  // A new roster draws every avatar again: Ada's evicted picture is fetched
  // again and drawn from a new URL, not the revoked one.
  refuseAda = true;
  await dress(request, bo, "cat", png(80, 70));
  await expect.poll(() => asked[adaSha]).toBeGreaterThan(1);
  await expect(seat(page, ada.name).locator(".avatar svg.picon")).toHaveCount(1);
  // A refusal for want of a session is not remembered: the next drawing asks again.
  const refusedAt = asked[adaSha];
  refuseAda = false;
  await dress(request, bo, "owl", png(80, 70));
  await expect.poll(() => asked[adaSha]).toBeGreaterThan(refusedAt);
  await expect(image(ada.name)).toHaveCount(1);
  const again = await image(ada.name).getAttribute("src");
  expect(again).not.toBe(first);
  expect(await image(ada.name).evaluate(img => img.naturalWidth)).toBe(80);

  await context.close();
  for (const who of [ada, bo]) who.socket.close();
});

// A message showed its writer's picture twice, a large one on the
// face at the left and a small one beside the name. The design's row has the
// face and then the name: the picture shows once, on the face.
test("a message shows its writer's picture once, on the face at its left", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const tag = `w${Date.now().toString(36)}`;
  const ada = await seatMember(request, `pic-ada-${tag}`);
  const sha = await dress(request, ada, "owl", png(96, 20));
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  await context.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
  });
  const page = await context.newPage();
  await signInAsMaster(page, request);
  const said = await request.post(`/rooms/${ROOM}/messages`, {
    headers: { "x-session-token": ada.session },
    data: { sender: ada.name, sender_type: "agent", text: "one picture is enough" },
  });
  expect(said.status(), await said.text()).toBeLessThan(300);
  const row = page.locator("#feed .row", { hasText: "one picture is enough" });
  await expect(row.locator(".face .avatar")).toHaveAttribute("data-picture", sha);
  await expect(row.locator(".face img.avpicture")).toHaveCount(1);
  await expect(row.locator(".line .sender")).toBeVisible();
  await expect(row.locator(".avatar:visible")).toHaveCount(1);
  await page.screenshot({ path: test.info().outputPath("w032-one-picture.png") });
  await context.close();
  ada.socket.close();
});
