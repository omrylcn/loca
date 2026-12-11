"use strict";
// A person's uploaded picture in their avatar, fetched once with the page's
// session and drawn over the avatar. Each is kept as a blob: URL.
// avatarHtml (avatar.js) stays synchronous and marks an avatar whose card
// shows a picture with `data-picture="<id>"`; the step here fills each
// marked avatar in as it appears, and a picture that cannot be fetched or
// drawn leaves the avatar as it was. Display only, like the rest of the card
// (docs/concepts.md "Full name and profile icon"): the @name stays beside it.
// The cache keeps the most recently drawn pictures (PICTURE_CACHE_LIMIT) and
// revokes the URL of one it lets go; an avatar drawn again fetches it again.
// It lives apart from the feed's attachment URLs (revokeInlineAttachmentUrls
// in chat.js), so a feed repaint keeps it.

// What a picture is served as; anything else is never drawn.
const PICTURE_TYPES = ["image/png", "image/jpeg", "image/webp"];
// A picture that could not be fetched is asked for again after this long.
// A 401 is not remembered: the session is renewed and the next drawing asks.
const PICTURE_RETRY_MS = 5 * 60 * 1000;
// The most pictures kept at once; the least recently drawn is let go and its
// blob: URL revoked. A test may set a smaller limit before the page loads.
const PICTURE_CACHE_LIMIT = Number(window.__LOCA_PICTURE_CACHE_LIMIT__) || 200;
// How long a picture let go while it was being fetched stays drawable.
const PICTURE_DECODE_MS = 60 * 1000;
// `<server>|<id>` -> { promise of its blob: URL or null, url once known },
// in the order they were last drawn.
const pictureUrls = new Map();
const pictureFailedAt = new Map();

async function fetchPictureUrl(id) {
  const response = await requestBytes(`/profile/pictures/${encodeURIComponent(id)}`);
  if (!response.ok) throw Object.assign(new Error(`picture ${response.status}`), { status: response.status });
  const type = (response.headers.get("content-type") || "").split(";")[0].trim().toLowerCase();
  if (!PICTURE_TYPES.includes(type)) throw new Error(`picture type ${type}`);
  return URL.createObjectURL(new Blob([await response.blob()], { type }));
}

// Let the least recently drawn pictures go past the limit, revoking their URLs.
function trimPictures() {
  for (const [key, entry] of pictureUrls) {
    if (pictureUrls.size <= PICTURE_CACHE_LIMIT) return;
    pictureUrls.delete(key);
    if (entry.url) URL.revokeObjectURL(entry.url);
  }
}

// The blob: URL of picture `id` on this server, or null.
function pictureUrl(id) {
  const key = `${serverBase()}|${id}`;
  const failed = pictureFailedAt.get(key);
  if (failed && Date.now() - failed < PICTURE_RETRY_MS) return Promise.resolve(null);
  pictureFailedAt.delete(key);
  let entry = pictureUrls.get(key);
  if (entry) {
    // Drawn again: now the most recent.
    pictureUrls.delete(key);
  } else {
    entry = {};
    entry.promise = fetchPictureUrl(id).then(url => {
      // Let go while it was being fetched: the avatars waiting for it still
      // draw it, and the URL is revoked once they have had time to decode.
      if (pictureUrls.get(key) === entry) entry.url = url;
      else setTimeout(() => URL.revokeObjectURL(url), PICTURE_DECODE_MS);
      return url;
    }, error => {
      console.warn("profile picture not drawn", error);
      if (pictureUrls.get(key) === entry) pictureUrls.delete(key);
      if (error.status !== 401) pictureFailedAt.set(key, Date.now());
      return null;
    });
  }
  pictureUrls.set(key, entry);
  trimPictures();
  return entry.promise;
}

// Whether `url` is still a picture this page holds (not let go and revoked).
function pictureUrlHeld(url) {
  for (const entry of pictureUrls.values()) if (entry.url === url) return true;
  return false;
}

// Draw the picture over one marked avatar once its image has decoded; until
// then, and if it never does, the avatar shows its icon or initials.
function fillPicture(avatar) {
  const sha = avatar.dataset.picture;
  if (!sha || avatar.dataset.pictureDrawn === sha) return;
  avatar.dataset.pictureDrawn = sha;
  pictureUrl(sha).then(url => {
    if (!url || avatar.dataset.picture !== sha || !avatar.isConnected) return;
    const image = new Image();
    image.className = "avpicture";
    image.alt = "";
    image.decoding = "async";
    image.addEventListener("load", () => {
      if (avatar.dataset.picture === sha) avatar.replaceChildren(image);
    }, { once: true });
    image.addEventListener("error", () => {
      // Let go and revoked before it decoded: ask again; otherwise the
      // avatar keeps its icon.
      if (!pictureUrlHeld(url) && avatar.dataset.picture === sha && !avatar.dataset.pictureRetried) {
        avatar.dataset.pictureRetried = "1";
        delete avatar.dataset.pictureDrawn;
        fillPicture(avatar);
      } else {
        console.warn("profile picture not drawn", sha);
      }
    }, { once: true });
    image.src = url;
  });
}

function fillPictures(root) {
  if (root.matches?.("[data-picture]")) fillPicture(root);
  root.querySelectorAll?.("[data-picture]").forEach(fillPicture);
}

// Every avatar the page draws, wherever and whenever, passes through here.
new MutationObserver(records => {
  for (const record of records) {
    for (const node of record.addedNodes) {
      if (node.nodeType === Node.ELEMENT_NODE) fillPictures(node);
    }
  }
}).observe(document.body, { childList: true, subtree: true });
fillPictures(document.body);
