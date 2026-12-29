// One's own picture set from the Profile panel: choose an image, crop it
// square in the panel, save. The browser sends what the server's allowlist
// takes (read back from the server), says every refusal in one sentence
// beside the row, and the new picture is worn at once in the panel, the
// account menu and one's own messages. Every image is built here. Each
// test signs in a new member at a new loca: the server allows a person 30
// uploads in ten minutes, and a loca has seven seats, so the spec can run
// again and again on one server.
const { test, expect } = require("./support/suite")(__filename);
const zlib = require("zlib");
const { provisionRooms } = require("./support/building");
const { doorEmail } = require("./support/door");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

const MASTER = { "x-admin-token": "MASTER" };
const CAP = 262144;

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

function pngHeader(width, height, colourType) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, colourType, 0, 0, 0], 8);
  return pngChunk("IHDR", header);
}

const SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

// A decodable RGB PNG whose pixel (x, y) is `pixel(x, y)`.
function rgbPng(width, height, pixel) {
  const rows = [];
  for (let y = 0; y < height; y++) {
    const row = Buffer.alloc(1 + width * 3);
    for (let x = 0; x < width; x++) row.set(pixel(x, y), 1 + x * 3);
    rows.push(row);
  }
  return Buffer.concat([SIGNATURE, pngHeader(width, height, 2),
    pngChunk("IDAT", zlib.deflateSync(Buffer.concat(rows))), pngChunk("IEND", Buffer.alloc(0))]);
}

const RED = [220, 30, 30];
const BLUE = [30, 60, 220];
const GREEN = [30, 170, 60];
const YELLOW = [230, 200, 40];
// Left half red, right half blue: a crop of the right half is all blue.
const HALVES = rgbPng(300, 150, x => x < 150 ? RED : BLUE);
// Four quadrants: red, green / blue, yellow.
const QUADRANTS = rgbPng(200, 200, (x, y) => y < 100 ? (x < 100 ? RED : GREEN) : (x < 100 ? BLUE : YELLOW));
const GREY = rgbPng(96, 96, (x, y) => [(x + y) % 256, (x + y) % 256, (x + y) % 256]);
const file = (name, buffer, mimeType = "image/png") => ({ name, mimeType, buffer });
const LANDSCAPE = rgbPng(600, 300, (x, y) => [x % 256, y % 256, 120]);

let ROOM = "";
let serial = 0;
const unique = prefix => `${prefix}-${Date.now().toString(36)}${(serial++).toString(36)}`;

async function newPage(browser, options = {}) {
  const context = await browser.newContext(options);
  await context.addInitScript(() => {
    try { localStorage.setItem("loca-gs-seen", "1"); } catch (e) {}
  });
  const page = await context.newPage();
  page.on("dialog", dialog => { throw new Error(`no dialog is asked: ${dialog.message()}`); });
  return { context, page };
}

// A new member seated at this test's loca; the headers of its session.
async function signInAsMember(page, request, name = unique("pic")) {
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  expect((await request.post(`/rooms/${ROOM}/invites`, { headers: MASTER, data: { name } })).ok()).toBeTruthy();
  await page.goto("/");
  await page.locator("#entryKind").selectOption("human");
  await page.locator("#name").fill(name);
  await page.locator("#roomToken").fill(token);
  await page.locator("#doorEmail").fill(doorEmail(token));
  await page.locator("#connectBtn").click();
  await expect.poll(() => page.evaluate(() => state.profile?.principal?.display_name)).toBe(name);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(ROOM);
  return { "x-session-token": await page.evaluate(() => state.session) };
}

async function openPanel(page) {
  await page.locator("#whoami .profilemenu > summary").click();
  await expect(page.locator("#whoami .profilepanel")).toBeVisible();
}

const panelOpen = page => expect(page.locator("#whoami details.profilemenu")).toHaveAttribute("open", "");

// The PUT /profile/picture requests the page sends.
function countUploads(page) {
  const sent = [];
  page.on("request", r => {
    if (r.method() === "PUT" && new URL(r.url()).pathname === "/profile/picture") sent.push(r);
  });
  return sent;
}

// The type and size of each blob the page hands the request layer.
async function recordSentBlobs(page) {
  await page.evaluate(() => {
    const send = window.sendBytes;
    window.sentBlobs = [];
    window.sendBytes = (method, path, blob) => {
      window.sentBlobs.push({ type: blob.type, size: blob.size });
      return send(method, path, blob);
    };
  });
  return () => page.evaluate(() => window.sentBlobs);
}

async function ownPicture(request, headers) {
  return (await (await request.get("/profile", { headers })).json()).principal.picture;
}

async function putPicture(request, headers, bytes) {
  const saved = await request.put("/profile/picture", { headers: { ...headers, "content-type": "application/octet-stream" }, data: bytes });
  expect(saved.ok(), await saved.text()).toBeTruthy();
  return (await saved.json()).picture;
}

// The picture the server stores for whoever `headers` sign in: its type and
// size, and as the browser decodes it, its sides and the colour at its
// middle and corner.
async function storedPicture(page, request, headers) {
  const sha = await ownPicture(request, headers);
  expect(sha).toBeTruthy();
  const response = await request.get(`/profile/pictures/${sha}`, { headers });
  expect(response.ok()).toBeTruthy();
  const bytes = await response.body();
  const type = response.headers()["content-type"];
  const decoded = await page.evaluate(async ({ b64, type }) => {
    const raw = Uint8Array.from(atob(b64), c => c.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([raw], { type }));
    const canvas = document.createElement("canvas");
    canvas.width = bitmap.width;
    canvas.height = bitmap.height;
    const context = canvas.getContext("2d");
    context.drawImage(bitmap, 0, 0);
    const at = (x, y) => Array.from(context.getImageData(x, y, 1, 1).data.slice(0, 3));
    return { width: bitmap.width, height: bitmap.height, middle: at(bitmap.width >> 1, bitmap.height >> 1), corner: at(3, 3) };
  }, { b64: bytes.toString("base64"), type });
  return { sha, type, size: bytes.length, bytes, ...decoded };
}

// Close enough to `rgb` that a lossy export still reads as that colour.
function near(actual, rgb) {
  return actual.every((value, i) => Math.abs(value - rgb[i]) <= 40);
}

// The open crop's frame in source pixels, to a thousandth.
const cropFrame = page => page.evaluate(() => pictureCrop && Object.fromEntries(
  Object.entries(pictureCrop.frame).map(([key, value]) => [key, Math.round(value * 1000) / 1000])));

test.beforeEach(async ({ request }) => {
  ROOM = unique("pic-ed");
  await provisionRooms(request, [ROOM]);
});

test("the crop's geometry: clamped, zoomed about a point and pinched, for every shape of image", async ({ page }) => {
  await page.goto("/");
  const results = await page.evaluate(() => {
    const out = {};
    const sizes = { landscape: [600, 300], portrait: [300, 600], tenToOne: [1000, 100], square: [256, 256], tiny: [40, 40] };
    for (const [name, [width, height]] of Object.entries(sizes)) {
      const image = cropImage(width, height);
      const start = cropStart(image);
      out[name] = {
        image, start,
        // Out of bounds and too large or too small: held inside, side first.
        big: cropClamp(image, { x: -50, y: -50, side: 10_000 }),
        small: cropClamp(image, { x: width, y: height, side: 1 }),
        // Zoom 2 about the centre keeps the centre; about a corner keeps it.
        zoomCentre: cropZoomAbout(image, start, 2),
        zoomCorner: cropZoomAbout(image, start, 2, start.x, start.y),
        zoomPast: cropZoomAbout(image, start, 100),
        moved: cropMove(image, start, 10_000, 10_000),
      };
    }
    // Finding 1: a pinch in at zoom 1 on a landscape image stays put; a
    // spread past the most zoom keeps the frame's centre.
    const landscape = cropImage(600, 300);
    const at1 = cropStart(landscape);
    out.pinchIn = cropPinch(landscape, at1, [[100, 50], [220, 50]], [[140, 50], [180, 50]], 0.5);
    const square = cropImage(600, 600);
    const sq = cropStart(square);
    out.spreadPast = cropPinch(square, sq, [[140, 50], [180, 50]], [[-40, 50], [360, 50]], 0.5);
    out.squareImage = square;
    // One finger drags: 20 screen px at scale 0.5 is 40 source px.
    out.drag = cropPinch(landscape, at1, [[100, 50]], [[120, 50]], 0.5);
    // The stage takes the image's aspect, held to 3:1.
    out.stages = Object.fromEntries(Object.entries(sizes).map(([name, [w, h]]) => [name, cropStage(cropImage(w, h), 300)]));
    return out;
  });
  const centre = frame => [frame.x + frame.side / 2, frame.y + frame.side / 2];
  for (const [name, r] of Object.entries(results).filter(([, r]) => r.image)) {
    const { width, height, full, least, maxZoom } = r.image;
    expect(full, name).toBe(Math.min(width, height));
    expect(maxZoom, name).toBe(Math.max(1, Math.min(8, full / 64)));
    expect(r.start, name).toEqual({ x: (width - full) / 2, y: (height - full) / 2, side: full });
    expect(r.big, name).toEqual({ x: 0, y: 0, side: full });
    expect(r.small, name).toEqual({ x: width - least, y: height - least, side: least });
    for (const frame of [r.zoomCentre, r.zoomCorner, r.zoomPast, r.moved]) {
      expect(frame.x, name).toBeGreaterThanOrEqual(0);
      expect(frame.y, name).toBeGreaterThanOrEqual(0);
      expect(frame.x + frame.side, name).toBeLessThanOrEqual(width + 1e-9);
      expect(frame.y + frame.side, name).toBeLessThanOrEqual(height + 1e-9);
    }
    expect(r.zoomCentre.side, name).toBeCloseTo(full / Math.min(2, maxZoom));
    if (maxZoom >= 2) {
      expect(centre(r.zoomCentre)[0], name).toBeCloseTo(centre(r.start)[0]);
      expect(centre(r.zoomCentre)[1], name).toBeCloseTo(centre(r.start)[1]);
      expect([r.zoomCorner.x, r.zoomCorner.y], name).toEqual([r.start.x, r.start.y]);
    }
    expect(r.zoomPast.side, name).toBeCloseTo(least);
    expect(r.moved, name).toEqual({ x: width - r.start.side, y: height - r.start.side, side: r.start.side });
  }
  expect(results.tiny.image.maxZoom).toBe(1);
  expect(results.tenToOne.start).toEqual({ x: 450, y: 0, side: 100 });
  expect(results.pinchIn).toEqual({ x: 150, y: 0, side: 300 });
  expect(results.spreadPast.side).toBeCloseTo(results.squareImage.least);
  expect(centre(results.spreadPast)[0]).toBeCloseTo(300);
  expect(centre(results.spreadPast)[1]).toBeCloseTo(300);
  expect(results.drag).toEqual({ x: 190, y: 0, side: 300 });
  const stages = results.stages;
  expect([stages.landscape.width, stages.landscape.height]).toEqual([300, 150]);
  expect([stages.portrait.width, stages.portrait.height]).toEqual([150, 300]);
  expect([stages.square.width, stages.square.height]).toEqual([300, 300]);
  // 10:1 is shown letterboxed in a 3:1 stage.
  expect([stages.tenToOne.width, stages.tenToOne.height]).toEqual([300, 100]);
  expect(stages.tenToOne.top).toBeCloseTo(35);
  for (const name of ["landscape", "portrait", "square", "tiny"]) {
    expect([stages[name].left, stages[name].top], name).toEqual([0, 0]);
  }
});

test("choose, crop and save: the cropped part is stored at 256 px and worn at once in the panel, the account menu and one's message", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  const said = `a line before the picture ${Date.now()}`;
  await page.locator("#msg").fill(said);
  await page.locator("#msg").press("Enter");
  const line = page.locator("#feed .row", { hasText: said });
  await expect(line.locator(".face .avatar")).toBeVisible();
  await expect(line.locator("img.avpicture")).toHaveCount(0);

  await openPanel(page);
  const choose = page.locator("#profilePictureChoose");
  await expect(choose).toHaveText("Choose picture…");
  await expect(page.locator("#profilePictureFile")).toHaveAttribute("accept", "image/png,image/jpeg,image/webp");
  const uploads = countUploads(page);
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));

  // The stage has the image's own 2:1 shape; Choose stands aside.
  const stage = page.locator("#profilePictureStage");
  await expect(stage).toBeFocused();
  await expect(choose).toBeHidden();
  const stageBox = await stage.boundingBox();
  expect(Math.round(stageBox.width / stageBox.height)).toBe(2);
  // The frame starts square in the middle, over both halves; dragged right
  // it stops at the image's edge, over the blue half only.
  const frame = page.locator("#profilePictureCrop .pictframe");
  const before = await frame.boundingBox();
  expect(Math.round(before.width)).toBe(Math.round(before.height));
  await page.mouse.move(before.x + before.width / 2, before.y + before.height / 2);
  await page.mouse.down();
  await page.mouse.move(before.x + before.width * 2, before.y + before.height / 2, { steps: 8 });
  await page.mouse.up();
  await expect.poll(() => cropFrame(page)).toEqual({ x: 150, y: 0, side: 150 });
  // The previews show what the frame holds.
  const previewMiddle = () => page.locator("#profilePictureCrop .pictpreviews .av-xl canvas").evaluate(canvas =>
    Array.from(canvas.getContext("2d").getImageData(64, 64, 1, 1).data.slice(0, 3)));
  await expect.poll(async () => near(await previewMiddle(), BLUE)).toBe(true);
  await expect(page.locator("#profilePictureCrop .pictpreviews .avatar")).toHaveCount(4);

  await page.locator("#profilePictureSave").click();
  await expect(page.locator("#profilePictureNote")).toHaveText("Saved.");
  await expect(page.locator("#profilePictureCrop")).toHaveCount(0);
  expect(uploads).toHaveLength(1);

  const stored = await storedPicture(page, request, headers);
  expect([stored.width, stored.height]).toEqual([256, 256]);
  expect(stored.size).toBeLessThanOrEqual(CAP);
  expect(stored.type).toBe("image/webp");
  expect(near(stored.middle, BLUE), `middle ${stored.middle}`).toBe(true);
  expect(near(stored.corner, BLUE), `corner ${stored.corner}`).toBe(true);
  console.log(`accepted export: ${stored.type}, ${stored.size} bytes, colour profile ${stored.bytes.includes("ICCP") ? "present" : "absent"}`);

  // Worn at once: the row, the big avatar, the account button, the line.
  for (const where of ["#profilePicture .pictface", "#profileAvatarPreview", "#whoami .profilemenu > summary .profileglyph"]) {
    await expect(page.locator(`${where} .avatar[data-picture="${stored.sha}"] img.avpicture`), where).toHaveCount(1);
  }
  await expect(line.locator(`.face .avatar[data-picture="${stored.sha}"] img.avpicture`)).toBeVisible();
  await expect(page.locator("#profilePictureChoose")).toHaveText("Change…");
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  await context.close();
});

test("a crop of more than 512 source pixels is stored at 512 px, the most the server takes, so it can be opened large", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  await openPanel(page);
  const big = rgbPng(800, 800, (x, y) => [x % 256, y % 256, (x + y) % 256]);
  await page.locator("#profilePictureFile").setInputFiles(file("big.png", big));
  await expect.poll(() => cropFrame(page)).toEqual({ x: 0, y: 0, side: 800 });
  await page.locator("#profilePictureSave").click();
  await expect(page.locator("#profilePictureNote")).toHaveText("Saved.");
  const stored = await storedPicture(page, request, headers);
  expect([stored.width, stored.height]).toEqual([512, 512]);
  expect(stored.size).toBeLessThanOrEqual(CAP);
  await context.close();
});

test("every export Chromium's canvas makes is taken by the server's allowlist", async ({ browser, request }) => {
  const { context, page } = await newPage(browser);
  await signInAsMember(page, request);
  const results = await page.evaluate(async () => {
    const out = [];
    for (const step of PICTURE_EDIT_EXPORTS) {
      // A crop-sized step is tried at its largest, the server's most.
      const side = step.side === "crop" ? PICTURE_EDIT_SIDE_MOST : step.side;
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = side;
      const context = canvas.getContext("2d");
      // A gradient with fine noise: an export that is not trivially small.
      for (let y = 0; y < side; y += 4) {
        for (let x = 0; x < side; x += 4) {
          context.fillStyle = `rgb(${x % 256},${(y * 3) % 256},${((x * y) >> 3) % 256})`;
          context.fillRect(x, y, 4, 4);
        }
      }
      const blob = await toBlobOf(canvas, step.type, step.quality);
      const bytes = new Uint8Array(await blob.arrayBuffer());
      const text = String.fromCharCode(...bytes.subarray(0, Math.min(bytes.length, 4096)));
      const response = await sendBytes("PUT", "/profile/picture", blob);
      out.push({
        asked: `${step.type} ${step.quality ?? ""} ${side}px`, type: blob.type, size: blob.size,
        profile: text.includes("ICCP") || text.includes("ICC_PROFILE"), status: response.status, said: await response.text(),
      });
    }
    return out;
  });
  for (const result of results) {
    console.log(`export ${result.asked}: ${result.type}, ${result.size} bytes, colour profile ${result.profile ? "present" : "absent"}, server ${result.status}`);
  }
  for (const result of results) {
    expect(result.status, `${result.asked}: ${result.said}`).toBe(200);
    expect(result.size).toBeLessThanOrEqual(CAP);
  }
  await context.close();
});

test("a browser that cannot write WebP sends a JPEG, and exports over the limit step down to a PNG of 192 px", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  // As Safari may: a WebP asked for comes back as a PNG; or every lossy
  // export is too large.
  await page.evaluate(() => {
    const real = HTMLCanvasElement.prototype.toBlob;
    HTMLCanvasElement.prototype.toBlob = function (done, type, quality) {
      if (window.exportMode === "no-webp" && type === "image/webp") return real.call(this, done, "image/png");
      if (window.exportMode === "heavy" && type !== "image/png") return done(new Blob([new Uint8Array(300_000)], { type }));
      return real.call(this, done, type, quality);
    };
  });
  await openPanel(page);
  const sentBlobs = await recordSentBlobs(page);

  await page.evaluate(() => { window.exportMode = "no-webp"; });
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  await page.locator("#profilePictureSave").click();
  await expect(page.locator("#profilePictureNote")).toHaveText("Saved.");
  const jpeg = await storedPicture(page, request, headers);
  expect([jpeg.type, jpeg.width, jpeg.height]).toEqual(["image/jpeg", 256, 256]);
  expect((await sentBlobs()).map(blob => blob.type)).toEqual(["image/jpeg"]);
  console.log(`accepted export without WebP: ${jpeg.type}, ${jpeg.size} bytes`);

  await page.evaluate(() => { window.exportMode = "heavy"; });
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  await page.locator("#profilePictureSave").click();
  await expect(page.locator("#profilePictureNote")).toHaveText("Saved.");
  const png = await storedPicture(page, request, headers);
  expect([png.type, png.width, png.height]).toEqual(["image/png", 192, 192]);
  // Nothing over the limit was ever sent.
  const sent = await sentBlobs();
  expect(sent.map(blob => blob.type)).toEqual(["image/jpeg", "image/png"]);
  for (const blob of sent) expect(blob.size).toBeLessThanOrEqual(CAP);
  await context.close();
});

test("by keyboard alone: choose, move and zoom the frame, save; Escape leaves the crop and keeps the panel", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  // Kept for the whole test: the browser is told of the first listener in a
  // message of its own, and a key pressed before it lands opens no chooser.
  page.on("filechooser", () => {});
  const headers = await signInAsMember(page, request);
  await page.locator("#whoami .profilemenu > summary").focus();
  await page.keyboard.press("Enter");
  await page.locator("#profileFullName").focus();
  for (let i = 0; i < 12 && !(await page.locator("#profilePictureChoose").evaluate(b => b === document.activeElement)); i++) {
    await page.keyboard.press("Tab");
  }
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  const uploads = countUploads(page);
  let chooser = page.waitForEvent("filechooser");
  await page.keyboard.press("Enter");
  await (await chooser).setFiles(file("quadrants.png", QUADRANTS));

  await expect(page.locator("#profilePictureStage")).toBeFocused();
  const zoom = page.locator("#profilePictureZoom");
  await expect(zoom).toHaveAccessibleName("Zoom");
  for (let i = 0; i < 8; i++) await page.keyboard.press("+");
  await expect.poll(async () => Number(await zoom.inputValue())).toBeGreaterThan(2);
  // To the top left corner: the red quadrant.
  for (let i = 0; i < 25; i++) {
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("ArrowUp");
  }
  await page.keyboard.press("Tab");
  await expect(zoom).toBeFocused();
  const zoomed = Number(await zoom.inputValue());
  await page.keyboard.press("ArrowLeft");
  await expect.poll(async () => Number(await zoom.inputValue())).toBeLessThan(zoomed);
  await page.keyboard.press("Tab");
  await expect(page.locator("#profilePictureSave")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("#profilePictureNote")).toHaveText("Saved.");
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  const stored = await storedPicture(page, request, headers);
  expect(near(stored.middle, RED), `middle ${stored.middle}`).toBe(true);
  expect(near(stored.corner, RED), `corner ${stored.corner}`).toBe(true);

  // Escape in the crop step cancels it; the panel stays open, nothing is sent.
  chooser = page.waitForEvent("filechooser");
  await page.keyboard.press("Enter");
  await (await chooser).setFiles(file("halves.png", HALVES));
  await expect(page.locator("#profilePictureStage")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator("#profilePictureCrop")).toHaveCount(0);
  await panelOpen(page);
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  // Cancel does the same.
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  await page.locator("#profilePictureCancel").click();
  await expect(page.locator("#profilePictureCrop")).toHaveCount(0);
  await panelOpen(page);
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  expect(uploads).toHaveLength(1);
  expect(await ownPicture(request, headers)).toBe(stored.sha);
  await context.close();
});

test("while uploading Save waits; a failed save says why and keeps the crop to try again, and the old picture stays", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  const old = await putPicture(request, headers, GREY);
  await page.evaluate(() => fetchProfile(true));
  await openPanel(page);
  const row = page.locator(`#profilePicture .pictface .avatar[data-picture="${old}"]`);
  await expect(row).toHaveCount(1);
  const note = page.locator("#profilePictureNote");
  const crop = page.locator("#profilePictureCrop");
  const save = page.locator("#profilePictureSave");

  const answers = {
    square: "a profile picture is square: crop it to equal width and height",
    full: "the building's file storage is full",
    busy: "too many picture uploads; try again in 60s",
    down: "this server cannot store pictures now",
  };
  let release;
  const held = new Promise(resolve => { release = resolve; });
  let answer = "hold";
  const uploadUrl = url => new URL(url).pathname === "/profile/picture";
  await page.route(uploadUrl, async route => {
    if (route.request().method() !== "PUT") return route.continue();
    if (answer === "hold") { await held; return route.fulfill({ status: 400, body: answers.square }); }
    if (answer === "offline") return route.abort("internetdisconnected");
    const status = { full: 413, busy: 429, down: 503 }[answer];
    return route.fulfill({ status, body: answers[answer] });
  });
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  // Uploading: the crop's controls wait, with a short status.
  await save.click();
  await expect(note).toHaveText("Uploading…");
  await expect(save).toBeDisabled();
  await expect(page.locator("#profilePictureCancel")).toBeDisabled();
  release();
  // The server's 400 sentence; the crop stays to try again, the picture
  // the server had stays.
  await expect(note).toHaveText(answers.square);
  await expect(crop).toHaveCount(1);
  await expect(save).toBeEnabled();
  await expect(save).toBeFocused();
  await expect(row).toHaveCount(1);

  // Storage full, too many uploads, a server that cannot store now, no
  // connection: each said, the crop kept.
  for (const [kind, said] of [["full", answers.full], ["busy", answers.busy], ["down", answers.down],
    ["offline", "Could not reach the server: not saved."]]) {
    answer = kind;
    await save.click();
    await expect(note, kind).toHaveText(said);
    await expect(crop, kind).toHaveCount(1);
    await expect(save, kind).toBeEnabled();
  }
  await page.unroute(uploadUrl);

  // A failure while the picture is drawn leaves nothing waiting.
  await page.evaluate(() => {
    window.realToBlob = HTMLCanvasElement.prototype.toBlob;
    HTMLCanvasElement.prototype.toBlob = function () { throw new Error("canvas lost"); };
  });
  await save.click();
  await expect(note).toHaveText("The picture could not be prepared: try Save again.");
  await expect(save).toBeEnabled();
  await expect(page.locator("#profilePictureZoom")).toBeEnabled();

  // A bad file through the request layer, refused by the real server: a
  // canvas that answers a picture of 64 x 32.
  const wide = rgbPng(64, 32, () => RED).toString("base64");
  await page.evaluate(b64 => {
    const bytes = Uint8Array.from(atob(b64), c => c.charCodeAt(0));
    HTMLCanvasElement.prototype.toBlob = function (done, type) { done(new Blob([bytes], { type })); };
  }, wide);
  const refused = page.waitForResponse(r => uploadUrl(r.url()) && r.request().method() === "PUT");
  await save.click();
  expect((await refused).status()).toBe(400);
  await expect(note).toHaveText(answers.square);
  await expect(row).toHaveCount(1);
  expect(await ownPicture(request, headers)).toBe(old);

  // Tried again with the same crop: saved.
  await page.evaluate(() => { HTMLCanvasElement.prototype.toBlob = window.realToBlob; });
  await save.click();
  await expect(note).toHaveText("Saved.");
  await expect(crop).toHaveCount(0);
  expect(await ownPicture(request, headers)).not.toBe(old);
  await context.close();
});

test("a file that is not a picture, a damaged one and a huge one are refused in one sentence, and nothing is sent", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  await context.addInitScript(() => {
    const real = window.createImageBitmap;
    window.decodes = 0;
    window.createImageBitmap = function (...args) { window.decodes += 1; return real.apply(this, args); };
  });
  await signInAsMember(page, request);
  await openPanel(page);
  const uploads = countUploads(page);
  const note = page.locator("#profilePictureNote");
  const cannotOpen = "This picture could not be opened: it may be damaged, or too large for this browser.";

  await page.locator("#profilePictureFile").setInputFiles(file("notes.png", Buffer.from("a few words, not an image")));
  await expect(note).toHaveText("That file is not a PNG, JPEG or WebP image: choose one of those.");
  expect(await page.evaluate(() => window.decodes)).toBe(0);

  // A PNG header with nothing decodable after it.
  const damaged = Buffer.concat([SIGNATURE, pngHeader(100, 100, 2), pngChunk("IDAT", Buffer.from("not deflated")), pngChunk("IEND", Buffer.alloc(0))]);
  await page.locator("#profilePictureFile").setInputFiles(file("damaged.png", damaged));
  await expect.poll(() => page.evaluate(() => window.decodes)).toBe(1);
  await expect(note).toHaveText(cannotOpen);

  // 9000 x 9000 is 81 megapixels: refused from its header, never decoded.
  const huge = Buffer.concat([SIGNATURE, pngHeader(9000, 9000, 2), pngChunk("IEND", Buffer.alloc(0))]);
  await page.locator("#profilePictureFile").setInputFiles(file("huge.png", huge));
  await expect(note).toHaveText("That image is too large to open here (over 40 megapixels): choose a smaller one.");
  expect(await page.evaluate(() => window.decodes)).toBe(1);

  // A JPEG whose frame header stands beyond the bytes read for its size
  // (five full Exif-sized blocks first): its size is not known, the decode
  // fails, and it is not called "not a picture".
  const block = Buffer.concat([Buffer.from([0xff, 0xe1, 0xff, 0xff]), Buffer.alloc(0xfffd)]);
  const frame = Buffer.from([0xff, 0xc0, 0x00, 0x11, 0x08, 0x23, 0x28, 0x23, 0x28, 0x03, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
  const farJpeg = Buffer.concat([Buffer.from([0xff, 0xd8]), block, block, block, block, block, frame, Buffer.from([0xff, 0xd9])]);
  expect(farJpeg.length).toBeGreaterThan(256 * 1024);
  await page.locator("#profilePictureFile").setInputFiles(file("far.jpg", farJpeg, "image/jpeg"));
  await expect.poll(() => page.evaluate(() => window.decodes)).toBe(2);
  await expect(note).toHaveText(cannotOpen);

  await expect(page.locator("#profilePictureCrop")).toHaveCount(0);
  expect(uploads).toHaveLength(0);
  await context.close();
});

test("a second file chosen while the first still opens: one crop, of the second, and the first let go", async ({ browser, request }) => {
  const { context, page } = await newPage(browser);
  await context.addInitScript(() => {
    const real = window.createImageBitmap;
    window.bitmaps = [];
    window.holdFirst = new Promise(resolve => { window.releaseFirst = resolve; });
    let calls = 0;
    window.createImageBitmap = async function (...args) {
      const first = calls++ === 0;
      const bitmap = await real.apply(this, args);
      window.bitmaps.push(bitmap);
      if (first) await window.holdFirst;
      return bitmap;
    };
  });
  await signInAsMember(page, request);
  await openPanel(page);
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  await expect(page.locator("#profilePictureNote")).toHaveText("Opening…");
  await page.locator("#profilePictureFile").setInputFiles(file("quadrants.png", QUADRANTS));
  await expect(page.locator("#profilePictureCrop")).toHaveCount(1);
  await page.evaluate(() => window.releaseFirst());
  await expect.poll(() => page.evaluate(() => window.bitmaps[0]?.width)).toBe(0);
  await expect(page.locator("#profilePictureCrop")).toHaveCount(1);
  expect(await page.evaluate(() => document.querySelectorAll("[id=profilePictureStage]").length)).toBe(1);
  expect(await page.evaluate(() => [pictureCrop.bitmap.width, pictureCrop.bitmap.height])).toEqual([200, 200]);
  await expect(page.locator("#profilePictureNote")).toHaveText("");
  await context.close();
});

test("a crop taken off the page by a redraw lets its image go", async ({ browser, request }) => {
  const { context, page } = await newPage(browser);
  await signInAsMember(page, request);
  await openPanel(page);
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  await expect(page.locator("#profilePictureCrop")).toHaveCount(1);
  await page.evaluate(() => { window.cropBitmap = pictureCrop.bitmap; });
  // Saving the full name redraws the panel.
  await page.locator("#profileFullName").fill("Wren Abbot");
  await page.locator("#profileCardSave").click();
  await expect(page.locator("#profileCardNote")).toHaveText("Saved.");
  await expect(page.locator("#profilePictureCrop")).toHaveCount(0);
  expect(await page.evaluate(() => [pictureCrop, window.cropBitmap.width])).toEqual([null, 0]);
  await expect(page.locator("#profilePictureChoose")).toBeVisible();
  await context.close();
});

test("a save answered after a redraw took the crop away is still worn in the row and the account menu", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  // The seat's card would carry the new picture too: kept from the editor
  // here, so only the save's own answer can show it.
  await page.evaluate(() => {
    document.addEventListener("loca-members", event => event.stopImmediatePropagation(), true);
  });
  await openPanel(page);
  let release;
  const held = new Promise(resolve => { release = resolve; });
  const uploadUrl = url => new URL(url).pathname === "/profile/picture";
  await page.route(uploadUrl, async route => {
    if (route.request().method() === "PUT") await held;
    return route.continue();
  });
  await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
  const sent = page.waitForRequest(r => uploadUrl(r.url()) && r.method() === "PUT");
  await page.locator("#profilePictureSave").click();
  await sent;
  // Saving the full name redraws the panel while the picture is on its way.
  await page.locator("#profileFullName").fill("Wren Abbot");
  await page.locator("#profileCardSave").click();
  await expect(page.locator("#profileCardNote")).toHaveText("Saved.");
  await expect(page.locator("#profilePictureCrop")).toHaveCount(0);
  const answered = page.waitForResponse(r => uploadUrl(r.url()) && r.request().method() === "PUT");
  release();
  expect((await answered).ok()).toBeTruthy();
  const sha = await ownPicture(request, headers);
  expect(sha).toBeTruthy();
  for (const where of ["#profilePicture .pictface", "#whoami .profilemenu > summary .profileglyph"]) {
    await expect(page.locator(`${where} .avatar[data-picture="${sha}"] img.avpicture`), where).toHaveCount(1);
  }
  await context.close();
});

test("the stage is drawn again when its room changes", async ({ browser, request }) => {
  const { context, page } = await newPage(browser, { viewport: { width: 1280, height: 860 } });
  await signInAsMember(page, request);
  await openPanel(page);
  await page.locator("#profilePictureFile").setInputFiles(file("landscape.png", LANDSCAPE));
  const drawn = () => page.locator("#profilePictureStage").evaluate(stage => {
    const canvas = stage.querySelector("canvas");
    return { stage: stage.getBoundingClientRect().width, canvas: canvas.width, ratio: window.devicePixelRatio };
  });
  const wide = await drawn();
  expect(wide.canvas).toBe(Math.round(wide.stage * wide.ratio));
  // At phone width the panel is narrower than the stage was drawn: the stage
  // is drawn again for the room it has, not held at its old width.
  await page.setViewportSize({ width: 330, height: 760 });
  await page.evaluate(() => setMobileSidebar(true));
  await expect.poll(async () => (await drawn()).stage).toBeLessThan(wide.stage);
  const narrow = await drawn();
  expect(narrow.canvas).toBe(Math.round(narrow.stage * narrow.ratio));
  await context.close();
});

test("the row is shown where the server keeps pictures, and not where it keeps none", async ({ browser, request }) => {
  for (const available of [true, false]) {
    const { context, page } = await newPage(browser);
    await page.route(url => new URL(url).pathname === "/profile", async route => {
      if (route.request().method() !== "GET") return route.continue();
      const response = await route.fetch();
      const json = await response.json();
      expect(json.pictures_available).toBe(true);
      json.pictures_available = available;
      return route.fulfill({ response, json });
    });
    await signInAsMember(page, request);
    await openPanel(page);
    await expect(page.locator("#profileCard .avicons")).toBeVisible();
    await expect(page.locator("#profilePicture")).toHaveCount(available ? 1 : 0);
    await context.close();
  }
});

test("Remove asks once in the row (Keep or Escape takes it back), then the icon avatar returns", async ({ browser, request }) => {
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  expect((await request.put("/profile/card", { headers, data: { icon: "owl" } })).ok()).toBeTruthy();
  await putPicture(request, headers, GREY);
  await page.evaluate(() => fetchProfile(true));
  await openPanel(page);
  await expect(page.locator("#profileAvatarPreview img.avpicture")).toHaveCount(1);

  // An earlier note (a save's) does not stand under the question.
  await page.evaluate(() => pictureNote("Saved."));
  await page.locator("#profilePictureRemove").click();
  await expect(page.locator("#profilePictureControls")).toContainText("Remove your picture?");
  await expect(page.locator("#profilePictureNote")).toHaveText("");
  await expect(page.locator("#profilePictureRemoveNo")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("#profilePictureRemove")).toBeVisible();
  await panelOpen(page);
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  await page.locator("#profilePictureRemove").click();
  await page.keyboard.press("Escape");
  await expect(page.locator("#profilePictureRemove")).toBeVisible();
  await panelOpen(page);
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  expect(await ownPicture(request, headers)).toBeTruthy();

  await page.locator("#profilePictureRemove").click();
  await page.locator("#profilePictureRemoveYes").click();
  await expect(page.locator("#profilePictureNote")).toHaveText("Removed.");
  await expect(page.locator("#profilePictureChoose")).toHaveText("Choose picture…");
  await expect(page.locator("#profilePictureChoose")).toBeFocused();
  await expect(page.locator("#profileAvatarPreview img.avpicture")).toHaveCount(0);
  await expect(page.locator("#profileAvatarPreview svg.picon")).toHaveCount(1);
  await expect(page.locator("#whoami .profilemenu > summary .profileglyph svg.picon")).toHaveCount(1);
  expect(await ownPicture(request, headers)).toBeUndefined();
  await context.close();
});

test("seated in the loca: a picture set elsewhere, then cleared by the Master while the panel is open, and the row follows", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  await openPanel(page);
  await expect(page.locator("#profilePictureChoose")).toHaveText("Choose picture…");
  const id = await page.evaluate(() => state.profile.principal.id);

  // The kit (another client) sets one: the open row shows it.
  await putPicture(request, headers, GREY);
  await expect(page.locator("#profilePicture .pictface img.avpicture")).toHaveCount(1);
  await expect(page.locator("#profileAvatarPreview img.avpicture")).toHaveCount(1);

  expect((await request.delete(`/profiles/${id}/picture`, { headers: MASTER })).status()).toBe(204);
  await expect(page.locator("#profilePictureChoose")).toHaveText("Choose picture…");
  await expect(page.locator("#profileAvatarPreview img.avpicture")).toHaveCount(0);
  await expect(page.locator("#whoami .profilemenu > summary .profileglyph img.avpicture")).toHaveCount(0);
  await panelOpen(page);
  await context.close();
});

// A Smaster lands in Care and a member in a loca or the Lobby room, so a
// seat's card would carry the change; the seat's word is kept from the
// editor here, as where no seat carries the card: only the notice can say.
test("where no seat says so, the Master's clear is followed when its notice arrives", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser);
  const headers = await signInAsMember(page, request);
  await page.evaluate(() => {
    document.addEventListener("loca-members", event => event.stopImmediatePropagation(), true);
  });
  const id = await page.evaluate(() => state.profile.principal.id);
  await putPicture(request, headers, GREY);
  await page.evaluate(() => fetchProfile(true));
  await openPanel(page);
  await expect(page.locator("#profilePicture .pictface img.avpicture")).toHaveCount(1);
  // The page has read its notices once: what comes after is news.
  await expect.poll(() => page.evaluate(() => state.notif.loaded)).toBe(true);

  expect((await request.delete(`/profiles/${id}/picture`, { headers: MASTER })).status()).toBe(204);
  await expect(page.locator("#profilePictureChoose")).toHaveText("Choose picture…", { timeout: 20_000 });
  await expect(page.locator("#profileAvatarPreview img.avpicture")).toHaveCount(0);
  await expect(page.locator("#whoami .profilemenu > summary .profileglyph img.avpicture")).toHaveCount(0);
  await panelOpen(page);
  await context.close();
});

test("at phone width the crop fits the image's shape, a pinch zooms without throwing the frame, and Save works", async ({ browser, request }) => {
  test.setTimeout(60_000);
  const { context, page } = await newPage(browser, { viewport: { width: 390, height: 844 }, hasTouch: true });
  const headers = await signInAsMember(page, request);
  await page.evaluate(() => setMobileSidebar(true));
  await openPanel(page);
  await page.locator("#profilePictureFile").setInputFiles(file("landscape.png", LANDSCAPE));
  const stage = page.locator("#profilePictureStage");
  await stage.scrollIntoViewIfNeeded();
  const panel = page.locator("#whoami .profilepanel");
  const [stageBox, panelBox] = [await stage.boundingBox(), await panel.boundingBox()];
  expect(stageBox.x).toBeGreaterThanOrEqual(panelBox.x);
  expect(stageBox.x + stageBox.width).toBeLessThanOrEqual(panelBox.x + panelBox.width);
  expect(Math.round(stageBox.width / stageBox.height)).toBe(2);
  expect(await panel.evaluate(p => p.scrollWidth - p.clientWidth)).toBeLessThanOrEqual(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
  await expect(page.locator("#profilePictureCrop .pictpreviews")).toBeVisible();

  const cdp = await context.newCDPSession(page);
  const x = stageBox.x + stageBox.width / 2;
  const y = stageBox.y + stageBox.height / 2;
  const pinch = async (from, to) => {
    const points = apart => [{ x: x - apart, y, id: 1 }, { x: x + apart, y, id: 2 }];
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: points(from) });
    for (let step = 1; step <= 4; step++) {
      await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: points(from + (to - from) * step / 4) });
    }
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  };
  // Fingers closing at zoom 1: the frame cannot grow, and stays where it is.
  expect(await cropFrame(page)).toEqual({ x: 150, y: 0, side: 300 });
  await pinch(60, 20);
  await expect.poll(() => cropFrame(page)).toEqual({ x: 150, y: 0, side: 300 });
  // Spread past the most zoom: the frame shrinks to its least about its centre.
  await pinch(20, 120);
  await expect.poll(async () => (await cropFrame(page)).side).toBeCloseTo(64);
  const zoomed = await cropFrame(page);
  expect(zoomed.x + zoomed.side / 2).toBeCloseTo(300, 0);
  expect(zoomed.y + zoomed.side / 2).toBeCloseTo(150, 0);
  expect(Number(await page.locator("#profilePictureZoom").inputValue())).toBeGreaterThan(4);

  await page.locator("#profilePictureSave").tap();
  await expect(page.locator("#profilePictureNote")).toHaveText("Saved.");
  const stored = await storedPicture(page, request, headers);
  expect([stored.width, stored.height]).toEqual([256, 256]);
  await context.close();
});

test("with reduced motion the frame moves without a transition", async ({ browser, request }) => {
  const durations = {};
  for (const reducedMotion of ["no-preference", "reduce"]) {
    const { context, page } = await newPage(browser, { reducedMotion });
    await signInAsMember(page, request);
    await openPanel(page);
    await page.locator("#profilePictureFile").setInputFiles(file("halves.png", HALVES));
    durations[reducedMotion] = await page.locator("#profilePictureCrop .pictframe")
      .evaluate(frame => getComputedStyle(frame).transitionDuration);
    await context.close();
  }
  expect(durations["no-preference"]).not.toMatch(/^0s(, 0s)*$/);
  expect(durations.reduce).toMatch(/^0s(, 0s)*$/);
});
