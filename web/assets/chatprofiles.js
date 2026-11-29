"use strict";
// A chat line may open only the principal the server verified as its writer.
// Names are labels: old or unverified messages never open a later namesake.
function chatProfileAttrs(writer, name) {
  if (!writer) return "";
  const attrs = `data-profile-writer="${esc(writer)}" data-profile-name="${esc(name)}"`;
  if (!personIdentityById(writer)) return attrs;
  return `${attrs} role="button" tabindex="0" aria-haspopup="dialog" aria-controls="personCard" aria-label="View profile of @${esc(name)}"`;
}

function refreshChatProfileControls() {
  for (const el of document.querySelectorAll("#feed [data-profile-writer]")) {
    const available = !!personIdentityById(el.dataset.profileWriter);
    for (const attr of ["role", "tabindex", "aria-haspopup", "aria-controls", "aria-label"]) el.removeAttribute(attr);
    if (!available) continue;
    el.setAttribute("role", "button");
    el.tabIndex = 0;
    el.setAttribute("aria-haspopup", "dialog");
    el.setAttribute("aria-controls", "personCard");
    el.setAttribute("aria-label", `View profile of @${el.dataset.profileName}`);
  }
}

function openChatProfile(event) {
  const control = event.target.closest("[data-profile-writer][role=button]");
  if (!control) return;
  if (event.type === "keydown" && !["Enter", " "].includes(event.key)) return;
  event.preventDefault();
  control.focus();
  openPersonCardById(control.dataset.profileWriter);
}

$("feed").addEventListener("click", openChatProfile);
$("feed").addEventListener("keydown", openChatProfile);
