"use strict";
// A person's picture shown large: a big avatar that wears one opens it in a dialog.
// Those are the person card's, the Profile panel's and the card editor's
// (all "xl"); a click, Enter or Space opens it, as an image in Chat opens.
// The picture comes from picture.js's cache, so nothing is fetched twice;
// the dialog is the one Chat opens an image in (`.imagepreview`, feed.css).

// The avatars that open: only the big ones. A small avatar beside a name
// already opens that person's card.
const PICTURE_VIEW_AVATARS = ".av-xl[data-picture]";
// The holders the big avatars sit in, which take the click and the focus.
const PICTURE_VIEW_HOLDERS = ".personcardavatar, .profileavatar";

let pictureView = null;

function closePictureView() {
  const view = pictureView;
  if (!view) return;
  pictureView = null;
  view.dialog.close();
  view.dialog.remove();
  // The card may have been drawn again meanwhile: its new avatar, else its Close.
  const back = view.focus?.isConnected ? view.focus
    : document.querySelector("#personCardHero .picopens") || document.getElementById("personCardClose");
  back?.focus({ preventScroll: true });
}
document.addEventListener("loca-locked", closePictureView);

// The name the picture belongs to, as the holder's card says it.
function pictureViewTitle(holder) {
  const hero = holder.closest("#personCardHero, .profilehero");
  const full = hero?.querySelector(".personcardfull, .phfull")?.textContent.trim();
  const handle = hero?.querySelector(".personcardhandle, .phat b")?.textContent.trim().replace(/^@/, "");
  const name = full || (handle ? `@${handle}` : "");
  return name ? `${name}'s picture` : "Profile picture";
}

async function openPictureView(holder) {
  const avatar = holder.querySelector(PICTURE_VIEW_AVATARS);
  const sha = avatar?.dataset.picture;
  if (!sha) return false;
  closePictureView();
  const title = pictureViewTitle(holder);
  const dialog = document.createElement("dialog");
  dialog.className = "imagepreview pictureview";
  dialog.setAttribute("aria-label", title);
  dialog.innerHTML = '<header><strong></strong><button type="button" aria-label="Close picture">×</button></header><p role="status">Loading picture…</p><img hidden>';
  dialog.querySelector("strong").textContent = title;
  const image = dialog.querySelector("img"), status = dialog.querySelector("p");
  image.alt = title;
  const view = { dialog, focus: holder };
  pictureView = view;
  dialog.querySelector("button").onclick = closePictureView;
  dialog.addEventListener("close", () => { if (pictureView === view) closePictureView(); });
  // A click in the dialog is the dialog's: the Profile panel under it takes
  // a click outside itself as leaving it.
  dialog.addEventListener("click", event => {
    event.stopPropagation();
    if (event.target === dialog) closePictureView();
  });
  document.body.appendChild(dialog);
  dialog.showModal();
  const url = await pictureUrl(sha);
  if (pictureView !== view) return false;
  if (!url) { status.textContent = "The picture could not be loaded."; return false; }
  image.src = url;
  try { await image.decode(); } catch (_) {
    if (pictureView === view) status.textContent = "The picture could not be shown.";
    return false;
  }
  if (pictureView !== view) return false;
  status.hidden = true;
  image.hidden = false;
  return true;
}

// Escape closes the picture only, not the card, the panel or the sidebar
// under it: their listeners never hear it (the dialog still closes itself).
window.addEventListener("keydown", event => {
  if (event.key === "Escape" && pictureView) event.stopPropagation();
}, true);

// A holder whose big avatar wears a picture is a button; one without is not.
function markPictureHolder(holder) {
  const opens = !!holder.querySelector(PICTURE_VIEW_AVATARS);
  if (opens) {
    holder.setAttribute("role", "button");
    holder.tabIndex = 0;
    const title = pictureViewTitle(holder);
    holder.setAttribute("aria-label", title === "Profile picture" ? "Show the profile picture larger" : `Show ${title} larger`);
    holder.removeAttribute("aria-hidden");
    holder.classList.add("picopens");
  } else if (holder.classList.contains("picopens")) {
    holder.removeAttribute("role");
    holder.removeAttribute("tabindex");
    holder.removeAttribute("aria-label");
    holder.classList.remove("picopens");
  }
}

function markPictureHolders(root) {
  if (root.matches?.(PICTURE_VIEW_HOLDERS)) markPictureHolder(root);
  root.querySelectorAll?.(PICTURE_VIEW_HOLDERS).forEach(markPictureHolder);
}

document.addEventListener("click", event => {
  const holder = event.target.closest?.(PICTURE_VIEW_HOLDERS);
  if (holder?.classList.contains("picopens")) openPictureView(holder);
});
document.addEventListener("keydown", event => {
  if (event.key !== "Enter" && event.key !== " ") return;
  const holder = event.target.closest?.(PICTURE_VIEW_HOLDERS);
  if (!holder?.classList.contains("picopens") || event.target !== holder) return;
  event.preventDefault();
  openPictureView(holder);
});

// Heroes are redrawn whenever a card changes: mark each as it appears, and
// again when its avatar is redrawn inside it (a picture set or removed).
new MutationObserver(records => {
  for (const record of records) {
    const holder = record.target.closest?.(PICTURE_VIEW_HOLDERS);
    if (holder) markPictureHolder(holder);
    for (const node of record.addedNodes) if (node.nodeType === Node.ELEMENT_NODE) markPictureHolders(node);
  }
}).observe(document.body, { childList: true, subtree: true });
markPictureHolders(document.body);
