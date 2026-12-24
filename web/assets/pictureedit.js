"use strict";
// The card studio's Picture row: choose an image, crop it square in place, upload it as the card's picture, or remove it.
// The row stands in a card studio (cardstudio.js cardStudioHtml: one's own
// in the Profile panel, an agent's on its person card) and writes where the
// studio says; its element ids start with the studio's key. It is
// hidden where the server keeps no pictures (`GET /profile` says
// `pictures_available`). A chosen file is read before it is decoded: only a
// PNG, JPEG or WebP is opened, and one whose header names more than
// PICTURE_EDIT_MAX_PIXELS is refused unopened. The crop is a square frame
// over the whole image, moved by pointer, touch or the arrow keys and sized
// by zoom (a slider, + and -, pinch or the wheel), with the avatar's sizes
// previewed live; its geometry is the pure crop* functions below. Save draws
// the frame and sends the first export that comes back as asked and within
// the server's limit (crates/server/src/picture_format.rs) through the
// request layer (session.js sendBytes); the server's answer is worn at once
// in the panel, the account menu and the feed. A failed save keeps the crop
// open to try again. Display only, like the rest of the card
// (docs/concepts.md "Full name and profile icon").

// The server's largest picture file, in bytes.
const PICTURE_EDIT_MAX_BYTES = 256 * 1024;
// A source with more pixels than this is not opened.
const PICTURE_EDIT_MAX_PIXELS = 40_000_000;
// How much of a file is read to find its size: a JPEG's frame header can
// stand after a large Exif block.
const PICTURE_EDIT_HEAD_BYTES = 256 * 1024;
// The most a crop zooms in, and the fewest source pixels a frame spans.
const PICTURE_EDIT_MAX_ZOOM = 8;
const PICTURE_EDIT_MIN_SPAN = 64;
// The stage's longer side in CSS px, the most it is stretched one way
// (an image longer than 3:1 is shown letterboxed in a 3:1 stage), and the
// least the frame is drawn at, so a thin image's frame stays visible.
const PICTURE_EDIT_STAGE = 300;
const PICTURE_EDIT_STAGE_ASPECT = 3;
const PICTURE_EDIT_FRAME_LEAST = 24;
// Each export is tried in turn. A browser that cannot write WebP answers a
// PNG instead (Safari may): the WebP steps are skipped then. A `side` of
// "crop" is the frame's own span in source pixels, between 256 and the
// server's 512 (PICTURE_MAX_SIDE), so a picture opened large (pictureview.js)
// keeps the detail it was chosen with, and a small crop is not blown up.
const PICTURE_EDIT_EXPORTS = [
  { type: "image/webp", quality: 0.9, side: "crop" },
  { type: "image/webp", quality: 0.8, side: "crop" },
  { type: "image/jpeg", quality: 0.85, side: "crop" },
  { type: "image/webp", quality: 0.8, side: 256 },
  { type: "image/webp", quality: 0.7, side: 256 },
  { type: "image/jpeg", quality: 0.85, side: 256 },
  { type: "image/png", quality: undefined, side: 192 },
];
const PICTURE_EDIT_SIDE_LEAST = 256;
const PICTURE_EDIT_SIDE_MOST = 512;
// What the client itself says beside the row; the server's sentences are
// shown as they come.
const PICTURE_EDIT_SAID = {
  notPicture: "That file is not a PNG, JPEG or WebP image: choose one of those.",
  tooBig: "That image is too large to open here (over 40 megapixels): choose a smaller one.",
  cannotOpen: "This picture could not be opened: it may be damaged, or too large for this browser.",
  opening: "Opening…",
  uploading: "Uploading…",
  saved: "Saved.",
  removed: "Removed.",
  notPrepared: "The picture could not be prepared: try Save again.",
  tooHeavy: "The picture could not be made small enough to send: choose another image.",
  offline: "Could not reach the server: not saved.",
  offlineRemove: "Could not reach the server: not removed.",
};

// The crop in progress: the decoded image, its geometry (`image`), the frame
// in source pixels (`frame`) and the pointers on the stage; null when none
// is open. `pictureChoice` counts files chosen: a file still decoding when
// another is chosen is let go.
let pictureCrop = null;
let pictureChoice = 0;
// Counts saves and removals sent and answered: one's own card read before
// the latest of them is older than what the row shows.
let pictureWrites = 0;

// ---- Crop geometry ------------------------------------------------------------
// Pure: a frame is {x, y, side} in source pixels, inside an image described
// by cropImage. Nothing here reads the page.
function cropImage(width, height) {
  const full = Math.min(width, height);
  const maxZoom = Math.max(1, Math.min(PICTURE_EDIT_MAX_ZOOM, full / PICTURE_EDIT_MIN_SPAN));
  return { width, height, full, maxZoom, least: full / maxZoom };
}

// The largest square, in the middle.
function cropStart(image) {
  return { x: (image.width - image.full) / 2, y: (image.height - image.full) / 2, side: image.full };
}

// The side held to the zoom's range first, then the frame inside the image.
function cropClamp(image, frame) {
  const side = Math.min(image.full, Math.max(image.least, frame.side));
  return {
    side,
    x: Math.min(image.width - side, Math.max(0, frame.x)),
    y: Math.min(image.height - side, Math.max(0, frame.y)),
  };
}

function cropZoomOf(image, frame) {
  return image.full / frame.side;
}

// The frame at `zoom`, the source point (px, py) staying where it was in the
// frame; the frame's centre unless a point is given.
function cropZoomAbout(image, frame, zoom, px = frame.x + frame.side / 2, py = frame.y + frame.side / 2) {
  const side = image.full / Math.min(image.maxZoom, Math.max(1, zoom));
  const fx = (px - frame.x) / frame.side;
  const fy = (py - frame.y) / frame.side;
  return cropClamp(image, { side, x: px - fx * side, y: py - fy * side });
}

function cropMove(image, frame, dx, dy) {
  return cropClamp(image, { side: frame.side, x: frame.x + dx, y: frame.y + dy });
}

// A drag or a pinch: `start` is the frame when the pointers went down, `from`
// and `to` the pointers then and now (screen points, one or two), `scale`
// screen px per source px. Two pointers size the frame by how far apart they
// are; the frame's centre follows their middle.
function cropPinch(image, start, from, to, scale) {
  const middle = points => points.length > 1
    ? [(points[0][0] + points[1][0]) / 2, (points[0][1] + points[1][1]) / 2] : points[0];
  const apart = points => Math.hypot(points[0][0] - points[1][0], points[0][1] - points[1][1]) || 1;
  const wanted = from.length > 1 && to.length > 1 ? start.side * apart(from) / apart(to) : start.side;
  const side = Math.min(image.full, Math.max(image.least, wanted));
  const [fromX, fromY] = middle(from);
  const [toX, toY] = middle(to);
  const cx = start.x + start.side / 2 + (toX - fromX) / scale;
  const cy = start.y + start.side / 2 + (toY - fromY) / scale;
  return cropClamp(image, { side, x: cx - side / 2, y: cy - side / 2 });
}

// The stage for an image: its size in CSS px (the image's own aspect, held
// to PICTURE_EDIT_STAGE_ASPECT either way, its longer side `room`), and
// where the whole image lies in it.
function cropStage(image, room) {
  const aspect = Math.min(PICTURE_EDIT_STAGE_ASPECT, Math.max(1 / PICTURE_EDIT_STAGE_ASPECT, image.width / image.height));
  const [width, height] = aspect >= 1 ? [room, room / aspect] : [room * aspect, room];
  const scale = Math.min(width / image.width, height / image.height);
  return { width, height, scale, left: (width - image.width * scale) / 2, top: (height - image.height * scale) / 2 };
}

// ---- The row ----------------------------------------------------------------
function pictureRowHtml(studio, principal) {
  if (state.profile?.pictures_available !== true) return "";
  const k = studio.key;
  return `<div class="pictedit" id="${k}Picture">` +
    `<div class="avrow pictrow"><small id="${k}PictureLabel">Picture</small>` +
    `<div class="pictcontrols" id="${k}PictureControls">${pictureControlsHtml(studio, principal)}</div></div>` +
    `<input type="file" id="${k}PictureFile" class="visuallyhidden" tabindex="-1" aria-hidden="true"` +
    ` accept="image/png,image/jpeg,image/webp" data-picture-act="file" />` +
    `<div class="profilerenamenote" id="${k}PictureNote" role="status"></div></div>`;
}

// With a picture, Remove asks once in the row: the question is drawn
// hidden beside the buttons and shown in their place.
function pictureControlsHtml(studio, principal) {
  const k = studio.key;
  const whose = esc(studio.whose(principal));
  const card = cardOf(principal);
  const cropping = pictureCrop?.studio === studio;
  if (!card?.picture) {
    return `<button type="button" class="pbtn small" id="${k}PictureChoose" data-picture-act="choose" aria-describedby="${k}PictureLabel"${cropping ? " hidden" : ""}>Choose picture…</button>`;
  }
  return `<span class="pictface">${avatarHtml(card, principal.display_name, "md")}</span>` +
    `<span class="pictbuttons" id="${k}PictureButtons"${cropping ? " hidden" : ""}>` +
      `<button type="button" class="pbtn small" id="${k}PictureChoose" data-picture-act="choose" aria-label="Change ${whose} picture">Change…</button>` +
      `<button type="button" class="pbtn small ghost" id="${k}PictureRemove" data-picture-act="remove" aria-label="Remove ${whose} picture">Remove</button></span>` +
    `<span class="pictbuttons" id="${k}PictureAsk" hidden><span class="pictask" id="${k}PictureAskText">Remove ${whose} picture?</span>` +
      `<button type="button" class="pbtn small danger" id="${k}PictureRemoveYes" data-picture-act="remove-yes" aria-describedby="${k}PictureAskText">Remove</button>` +
      `<button type="button" class="pbtn small ghost" id="${k}PictureRemoveNo" data-picture-act="remove-no">Keep</button></span>`;
}

function pictureNote(studio, text) {
  const note = studioEl(studio, "PictureNote");
  if (note) note.textContent = text;
}

// The row's Choose or Change (and Remove) stand aside while a crop is open.
function showPictureButtons(studio, shown) {
  const buttons = studioEl(studio, "PictureButtons") || studioEl(studio, "PictureChoose");
  if (buttons) buttons.hidden = !shown;
}

function focusPictureRow(studio) {
  studioEl(studio, "PictureChoose")?.focus();
}

// The card the server answered (a save, a removal, or one's own card read
// again after a seat or a notice says it changed): the row, the big avatar,
// the account button and the feed show it, and what is picked in the studio
// but not saved stays as it is. Worn on the person it was for (`held`,
// cardstudio.js holdStudio); the studio shows it only while it still edits
// them. `keys`: the fields the answer speaks for (a removal answered with
// no card speaks for the picture only).
function wearSavedCard(held, saved, keys = Object.keys(CARD_FIELDS)) {
  if (!held) return;
  const { studio } = held;
  const principal = held.current() ? studio.principal() : held.principal;
  const fields = Object.fromEntries(keys.map(key => [key, saved[key] || undefined]));
  Object.assign(principal, fields);
  if (held.current()) {
    const controls = studioEl(studio, "PictureControls");
    if (controls) controls.innerHTML = pictureControlsHtml(studio, principal);
    previewProfileCard(studio);
  }
  studio.worn?.(principal, fields);
  refreshSenderCards();
}

// ---- Choosing a file --------------------------------------------------------
// What a file's first bytes say it is ("png", "jpeg", "webp" or "") and the
// width and height its header names, when they can be read.
function pictureSourceHead(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const has = (at, n) => at + n <= bytes.length;
  const text = (at, n) => has(at, n) ? String.fromCharCode(...bytes.subarray(at, at + n)) : "";
  if (text(1, 3) === "PNG" && bytes[0] === 0x89) {
    return { kind: "png", size: has(16, 8) ? [view.getUint32(16), view.getUint32(20)] : null };
  }
  if (bytes[0] === 0xff && bytes[1] === 0xd8) {
    let at = 2;
    while (has(at, 4) && bytes[at] === 0xff) {
      const marker = bytes[at + 1];
      if (marker === 0xff) { at += 1; continue; }
      if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd8)) { at += 2; continue; }
      const frame = marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker);
      if (frame) return { kind: "jpeg", size: has(at + 5, 4) ? [view.getUint16(at + 7), view.getUint16(at + 5)] : null };
      at += 2 + view.getUint16(at + 2);
    }
    return { kind: "jpeg", size: null };
  }
  if (text(0, 4) === "RIFF" && text(8, 4) === "WEBP") {
    const chunk = text(12, 4);
    const le24 = at => bytes[at] | (bytes[at + 1] << 8) | (bytes[at + 2] << 16);
    let size = null;
    if (chunk === "VP8X" && has(24, 6)) size = [le24(24) + 1, le24(27) + 1];
    if (chunk === "VP8 " && has(26, 4)) size = [view.getUint16(26, true) & 0x3fff, view.getUint16(28, true) & 0x3fff];
    if (chunk === "VP8L" && has(21, 4)) {
      const bits = view.getUint32(21, true);
      size = [(bits & 0x3fff) + 1, ((bits >>> 14) & 0x3fff) + 1];
    }
    return { kind: "webp", size };
  }
  return { kind: "", size: null };
}

async function openPictureFile(studio, file) {
  const choice = ++pictureChoice;
  closePictureCrop();
  const say = text => pictureNote(studio, text);
  say("");
  if (!file) return;
  const gen = state.buildingGen;
  // Still the latest choice, by the same person, with the row on the page.
  const current = () => choice === pictureChoice && !buildingStale(gen) && !!studioEl(studio, "Picture");
  let head;
  try {
    head = pictureSourceHead(new Uint8Array(await file.slice(0, PICTURE_EDIT_HEAD_BYTES).arrayBuffer()));
  } catch (error) {
    console.warn("picture not read", error);
    if (current()) say(PICTURE_EDIT_SAID.cannotOpen);
    return;
  }
  if (!current()) return;
  if (!head.kind) { say(PICTURE_EDIT_SAID.notPicture); return; }
  if (head.size && head.size[0] * head.size[1] > PICTURE_EDIT_MAX_PIXELS) { say(PICTURE_EDIT_SAID.tooBig); return; }
  say(PICTURE_EDIT_SAID.opening);
  let bitmap;
  try {
    // Upright as the camera meant it (a phone photo's Exif orientation).
    bitmap = await createImageBitmap(file, { imageOrientation: "from-image" });
  } catch (error) {
    // Damaged, or too large for this browser to decode (a size the bytes
    // read did not name): said, nothing sent.
    console.warn("picture not opened", error);
    if (current()) say(PICTURE_EDIT_SAID.cannotOpen);
    return;
  }
  if (!current()) { bitmap.close(); return; }
  if (bitmap.width * bitmap.height > PICTURE_EDIT_MAX_PIXELS) {
    bitmap.close();
    say(PICTURE_EDIT_SAID.tooBig);
    return;
  }
  say("");
  startPictureCrop(studio, bitmap);
}

// ---- The crop step ----------------------------------------------------------
function pictureCropHtml(studio, name, shape) {
  const k = studio.key;
  const preview = size => `<span class="avatar av-${size} av-${shape} av-filled"><canvas class="avpicture" width="128" height="128"></canvas></span>`;
  return `<div class="pictcrop" id="${k}PictureCrop" role="group" aria-labelledby="${k}PictureCropLabel">` +
    `<span class="plabel" id="${k}PictureCropLabel">Crop ${esc(studio.whose({ display_name: name }))} picture</span>` +
    `<div class="pictstage" id="${k}PictureStage" tabindex="0" role="group" aria-roledescription="crop frame"` +
    ` aria-label="Crop frame: arrow keys move it, plus and minus zoom" aria-describedby="${k}PictureCropHint">` +
    `<canvas class="pictsource" aria-hidden="true"></canvas><span class="pictframe" aria-hidden="true"></span></div>` +
    `<div class="pictzoom"><label for="${k}PictureZoom">Zoom</label>` +
    `<input type="range" id="${k}PictureZoom" min="1" max="1" step="0.01" value="1" /></div>` +
    `<div class="pictpreviews" aria-hidden="true">${preview("xl")}${preview("md")}${preview("sm")}` +
    `<span class="pictline">${preview("xs")}@${esc(name)}</span></div>` +
    `<p class="profilecardhint" id="${k}PictureCropHint">Drag the frame or use the arrow keys; pinch, scroll, + or − to zoom.</p>` +
    `<div class="profilerenamerow"><button type="button" class="pbtn primary" id="${k}PictureSave" data-picture-act="save">Save</button>` +
    `<button type="button" class="pbtn ghost" id="${k}PictureCancel" data-picture-act="cancel">Cancel</button></div></div>`;
}

function startPictureCrop(studio, bitmap) {
  closePictureCrop();
  const principal = studio.principal();
  const note = studioEl(studio, "PictureNote");
  if (!principal || !note) { bitmap.close(); return; }
  const shape = profileCardDraft(studio).avatar_shape || "circle";
  note.insertAdjacentHTML("beforebegin", pictureCropHtml(studio, principal.display_name, shape));
  const image = cropImage(bitmap.width, bitmap.height);
  pictureCrop = {
    // The person the crop is for, held from its start (cardstudio.js holdStudio).
    studio, held: holdStudio(studio), bitmap, image, frame: cropStart(image),
    element: studioEl(studio, "PictureCrop"), pointers: new Map(), gesture: null, drawn: "", queued: false, busy: false,
    // The crop's own width changes (the window, the panel's layout): the
    // stage is drawn again.
    resized: new ResizeObserver(schedulePictureCrop),
  };
  pictureCrop.resized.observe(pictureCrop.element);
  const zoom = studioEl(studio, "PictureZoom");
  zoom.max = String(image.maxZoom);
  zoom.disabled = image.maxZoom === 1;
  showPictureButtons(studio, false);
  listenPictureCrop(pictureCrop);
  paintPictureCrop();
  studioEl(studio, "PictureStage").focus();
}

// The crop leaves: its decoded image is let go, and the row's buttons return.
function closePictureCrop() {
  if (!pictureCrop) return;
  const crop = pictureCrop;
  pictureCrop = null;
  crop.resized.disconnect();
  crop.bitmap.close();
  crop.element.remove();
  showPictureButtons(crop.studio, true);
}

function cancelPictureCrop() {
  if (!pictureCrop || pictureCrop.busy) return;
  const studio = pictureCrop.studio;
  closePictureCrop();
  pictureNote(studio, "");
  focusPictureRow(studio);
}

function setPictureFrame(crop, frame) {
  crop.frame = frame;
  schedulePictureCrop();
}

function schedulePictureCrop() {
  if (!pictureCrop || pictureCrop.queued) return;
  pictureCrop.queued = true;
  requestAnimationFrame(paintPictureCrop);
}

// The stage holds the whole image at its own aspect, the frame over it, and
// the previews what the frame holds.
function paintPictureCrop() {
  const crop = pictureCrop;
  if (!crop) return;
  crop.queued = false;
  const stage = crop.element.querySelector(".pictstage");
  const box = getComputedStyle(crop.element);
  const inside = crop.element.clientWidth - parseFloat(box.paddingLeft) - parseFloat(box.paddingRight);
  const room = Math.min(PICTURE_EDIT_STAGE, inside || 0);
  if (!stage || room <= 0) return;
  const { bitmap, image, frame } = crop;
  const place = cropStage(image, room);
  crop.place = place;
  const ratio = window.devicePixelRatio || 1;
  const drawn = `${place.width}x${place.height}@${ratio}`;
  if (crop.drawn !== drawn) {
    stage.style.width = `${place.width}px`;
    stage.style.height = `${place.height}px`;
    const canvas = stage.querySelector(".pictsource");
    canvas.width = Math.round(place.width * ratio);
    canvas.height = Math.round(place.height * ratio);
    const context = canvas.getContext("2d");
    context.imageSmoothingQuality = "high";
    context.drawImage(bitmap, place.left * ratio, place.top * ratio, image.width * place.scale * ratio, image.height * place.scale * ratio);
    crop.drawn = drawn;
  }
  const shown = Math.max(PICTURE_EDIT_FRAME_LEAST, frame.side * place.scale);
  const style = stage.querySelector(".pictframe").style;
  style.left = `${place.left + (frame.x + frame.side / 2) * place.scale - shown / 2}px`;
  style.top = `${place.top + (frame.y + frame.side / 2) * place.scale - shown / 2}px`;
  style.width = style.height = `${shown}px`;
  const zoom = cropZoomOf(image, frame);
  const range = crop.element.querySelector(".pictzoom input");
  range.value = String(zoom);
  range.setAttribute("aria-valuetext", `${zoom.toFixed(1)} times`);
  for (const canvas of crop.element.querySelectorAll(".pictpreviews canvas")) {
    const context = canvas.getContext("2d");
    context.imageSmoothingQuality = "high";
    context.clearRect(0, 0, canvas.width, canvas.height);
    context.drawImage(bitmap, frame.x, frame.y, frame.side, frame.side, 0, 0, canvas.width, canvas.height);
  }
}

const PICTURE_EDIT_MOVES = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

function listenPictureCrop(crop) {
  const stage = crop.element.querySelector(".pictstage");
  stage.addEventListener("keydown", event => {
    // Ctrl, Cmd or Alt with + or - is the browser's own (page zoom).
    if (crop.busy || event.ctrlKey || event.metaKey || event.altKey) return;
    const { image, frame } = crop;
    const move = PICTURE_EDIT_MOVES[event.key];
    const zoom = cropZoomOf(image, frame);
    if (move) {
      const step = Math.max(1, frame.side * (event.shiftKey ? 0.2 : 0.05));
      setPictureFrame(crop, cropMove(image, frame, move[0] * step, move[1] * step));
    } else if (event.key === "+" || event.key === "=") {
      setPictureFrame(crop, cropZoomAbout(image, frame, zoom * 1.1));
    } else if (event.key === "-" || event.key === "_") {
      setPictureFrame(crop, cropZoomAbout(image, frame, zoom / 1.1));
    } else {
      return;
    }
    event.preventDefault();
  });
  crop.element.querySelector(".pictzoom input").addEventListener("input", event => {
    setPictureFrame(crop, cropZoomAbout(crop.image, crop.frame, Number(event.target.value)));
  });
  // The wheel zooms about the point under the pointer.
  stage.addEventListener("wheel", event => {
    event.preventDefault();
    if (crop.busy || !crop.place) return;
    const box = stage.getBoundingClientRect();
    const px = (event.clientX - box.left - crop.place.left) / crop.place.scale;
    const py = (event.clientY - box.top - crop.place.top) / crop.place.scale;
    const zoom = cropZoomOf(crop.image, crop.frame) * Math.exp(-event.deltaY * 0.002);
    setPictureFrame(crop, cropZoomAbout(crop.image, crop.frame, zoom, px, py));
  }, { passive: false });
  // Pressed anywhere on the stage, one pointer drags the frame and two pinch
  // it: a thin image's small frame is as easy to move as a large one.
  const begin = () => {
    crop.gesture = { frame: crop.frame, points: [...crop.pointers.values()] };
    stage.classList.toggle("dragging", crop.pointers.size > 0);
  };
  stage.addEventListener("pointerdown", event => {
    if (crop.busy) return;
    event.preventDefault();
    stage.focus();
    stage.setPointerCapture(event.pointerId);
    crop.pointers.set(event.pointerId, [event.clientX, event.clientY]);
    begin();
  });
  stage.addEventListener("pointermove", event => {
    if (crop.busy) return;
    if (!crop.pointers.has(event.pointerId) || !crop.gesture || !crop.place) return;
    crop.pointers.set(event.pointerId, [event.clientX, event.clientY]);
    const { frame, points } = crop.gesture;
    setPictureFrame(crop, cropPinch(crop.image, frame, points, [...crop.pointers.values()], crop.place.scale));
  });
  const end = event => {
    if (crop.pointers.delete(event.pointerId)) begin();
  };
  stage.addEventListener("pointerup", end);
  stage.addEventListener("pointercancel", end);
}

// ---- Saving and removing ----------------------------------------------------
function toBlobOf(canvas, type, quality) {
  return new Promise(resolve => canvas.toBlob(resolve, type, quality));
}

// The frame drawn at `side` px. A JPEG has no transparency: what is clear
// in the image is drawn over white.
function pictureCanvas(crop, side, opaque) {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = side;
  const context = canvas.getContext("2d");
  if (opaque) {
    context.fillStyle = "#ffffff";
    context.fillRect(0, 0, side, side);
  }
  context.imageSmoothingQuality = "high";
  const { x, y, side: span } = crop.frame;
  context.drawImage(crop.bitmap, x, y, span, span, 0, 0, side, side);
  return canvas;
}

// The first export that comes back as the type asked and within the
// server's limit, or null: nothing larger is ever sent.
async function exportPictureCrop(crop) {
  let webp = true;
  for (const step of PICTURE_EDIT_EXPORTS) {
    if (step.type === "image/webp" && !webp) continue;
    const side = step.side === "crop"
      ? Math.min(PICTURE_EDIT_SIDE_MOST, Math.max(PICTURE_EDIT_SIDE_LEAST, Math.round(crop.frame.side))) : step.side;
    const blob = await toBlobOf(pictureCanvas(crop, side, step.type === "image/jpeg"), step.type, step.quality);
    if (blob && blob.type !== step.type && step.type === "image/webp") webp = false;
    if (blob && blob.type === step.type && blob.size <= PICTURE_EDIT_MAX_BYTES) return blob;
  }
  return null;
}

function setPictureBusy(crop, busy) {
  crop.busy = busy;
  for (const control of crop.element.querySelectorAll("button, input")) control.disabled = busy;
  // The crop's own slider: the crop may have left the page meanwhile.
  if (!busy) crop.element.querySelector(".pictzoom input").disabled = crop.image.maxZoom === 1;
}

// Save: a refusal or a failure keeps the crop as it was, to try again; the
// crop never stays waiting, whatever is thrown.
async function savePictureCrop() {
  const crop = pictureCrop;
  if (!crop || crop.busy) return;
  const { studio, held } = crop;
  const say = text => pictureNote(studio, text);
  const gen = state.buildingGen;
  setPictureBusy(crop, true);
  say(PICTURE_EDIT_SAID.uploading);
  let said = PICTURE_EDIT_SAID.notPrepared;
  let saved = null;
  try {
    const blob = await exportPictureCrop(crop);
    if (!blob) {
      said = PICTURE_EDIT_SAID.tooHeavy;
    } else {
      said = PICTURE_EDIT_SAID.offline;
      pictureWrites += 1;
      const response = await sendBytes("PUT", held.picturePath, blob);
      if (response.ok) saved = await response.json();
      // The server's own sentence, as it comes.
      else said = (await response.text()) || `Not saved (status ${response.status}).`;
    }
  } catch (error) {
    console.warn("picture not saved", error);
  } finally {
    pictureWrites += 1;
    setPictureBusy(crop, false);
  }
  if (buildingStale(gen)) return;
  // A saved picture is worn even when a redraw took the crop away meanwhile.
  if (saved) wearSavedCard(held, saved);
  if (pictureCrop !== crop || !held.current()) return;
  if (saved) {
    closePictureCrop();
    say(PICTURE_EDIT_SAID.saved);
    focusPictureRow(studio);
    return;
  }
  say(said);
  studioEl(studio, "PictureSave")?.focus();
}

// Remove asks once, in the row itself; Keep (or Escape) takes it back.
function askRemovePicture(studio, asking) {
  const [buttons, ask] = [studioEl(studio, "PictureButtons"), studioEl(studio, "PictureAsk")];
  if (!buttons || !ask) return;
  buttons.hidden = asking;
  ask.hidden = !asking;
  for (const button of ask.querySelectorAll("button")) button.disabled = false;
  // The question stands alone: an earlier note (Saved.) is not about it.
  if (asking) {
    pictureNote(studio, "");
    studioEl(studio, "PictureRemoveNo").focus();
  } else {
    focusPictureRow(studio);
  }
}

async function removePicture(studio) {
  const held = holdStudio(studio);
  if (!held) return;
  const gen = state.buildingGen;
  const say = text => pictureNote(studio, text);
  for (const part of ["PictureRemoveYes", "PictureRemoveNo"]) if (studioEl(studio, part)) studioEl(studio, part).disabled = true;
  let said = PICTURE_EDIT_SAID.offlineRemove;
  let saved = null;
  let keys;
  pictureWrites += 1;
  try {
    const response = await requestJson("DELETE", held.picturePath);
    // Someone else's picture cleared answers no card: only the picture is
    // known gone, and nothing else of the card this studio loaded is worn.
    if (response.status === 204) [saved, keys] = [{ picture: "" }, ["picture"]];
    else if (response.ok) saved = await response.json();
    // The server's own sentence, as it comes.
    else said = (await response.text()) || `Not removed (status ${response.status}).`;
  } catch (error) {
    console.warn("picture not removed", error);
  }
  pictureWrites += 1;
  if (buildingStale(gen)) return;
  if (saved) wearSavedCard(held, saved, keys);
  if (!held.current()) return;
  if (saved) {
    say(PICTURE_EDIT_SAID.removed);
    focusPictureRow(studio);
    return;
  }
  // Whatever went wrong, the question gives way and the buttons return.
  askRemovePicture(studio, false);
  say(said);
}

// One's own card read again, worn when its picture changed (a rank cleared
// it, or another client set one).
async function readOwnPicture() {
  const gen = state.buildingGen;
  const writes = pictureWrites;
  const id = state.profile?.principal?.id;
  if (!id || state.profile.pictures_available !== true) return;
  let response;
  try {
    response = await requestJson("GET", "/profile");
  } catch (error) {
    console.warn("own card not read", error);
    return;
  }
  if (!response.ok || buildingStale(gen)) return;
  const principal = (await response.json()).principal;
  const own = state.profile?.principal;
  // A save or removal since this read began: its answer is newer.
  if (buildingStale(gen) || writes !== pictureWrites || principal?.id !== id || !own) return;
  if ((principal.picture || "") !== (own.picture || "")) wearSavedCard(holdStudio(OWN_CARD_STUDIO), principal);
}

// ---- Wiring: every studio's row, by its `data-picture-act` -----------------
// (Never `data-picture`: that marks an avatar whose picture picture.js fetches.)
document.addEventListener("click", event => {
  const control = event.target.closest?.("[data-picture-act]");
  const studio = studioOf(control);
  if (!control || !studio) return;
  const act = control.dataset.pictureAct;
  if (act === "choose") studioEl(studio, "PictureFile")?.click();
  else if (act === "remove") askRemovePicture(studio, true);
  else if (act === "remove-yes") removePicture(studio);
  else if (act === "remove-no") askRemovePicture(studio, false);
  else if (act === "save") savePictureCrop();
  else if (act === "cancel") cancelPictureCrop();
});

document.addEventListener("change", event => {
  if (event.target.dataset?.pictureAct !== "file") return;
  const studio = studioOf(event.target);
  const file = event.target.files?.[0];
  // The same file chosen again is a new choice.
  event.target.value = "";
  if (studio) openPictureFile(studio, file);
});

// A studio drawn again (a card saved, a redraw that waited for the menu to
// close, a sign-out, the person card closed) takes the crop off the page:
// its image is let go.
new MutationObserver(() => {
  if (pictureCrop && !pictureCrop.element.isConnected) closePictureCrop();
}).observe(document.body, { childList: true, subtree: true });

// Escape in the crop step leaves the crop, and in the Remove question keeps
// the picture; neither closes the panel, the person card or the sidebar
// (their own Escape listeners on the document never hear it).
window.addEventListener("keydown", event => {
  if (event.key !== "Escape") return;
  const studio = studioOf(event.target);
  const ask = studioEl(studio, "PictureAsk");
  const asking = ask && !ask.hidden && ask.contains(event.target);
  if (!asking && !pictureCrop?.element.contains(event.target)) return;
  event.preventDefault();
  event.stopPropagation();
  if (asking) askRemovePicture(studio, false);
  else cancelPictureCrop();
}, true);

// One's picture changed elsewhere while the panel is open: a seat's card
// says so where one is seated; a notice (a rank's clear tells the person)
// is followed by reading one's own card again, seated or not.
document.addEventListener("loca-members", () => {
  const principal = state.profile?.principal;
  const seat = principal && (state.members || []).find(member => member.principal_id === principal.id);
  if (!seat) return;
  const picture = CARD_FIELDS.picture.clean(seat.picture);
  if (picture === (principal.picture || "")) return;
  wearSavedCard(holdStudio(OWN_CARD_STUDIO), { ...cardFields(principal), picture });
});
document.addEventListener("loca-notices", readOwnPicture);
