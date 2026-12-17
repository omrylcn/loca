"use strict";
// The one person object: a name on screen that opens its principal's card, its markup, and the one opener for every such name.
// A name is a label; the principal id is who it is. A name opens a card only
// when its id resolves to an identity this page knows (personIdentityById,
// profile.js): an old or unverified line never opens a later namesake, and a
// name with no id stays plain text. Never put one inside a button, link,
// <summary> or <label>: there the row has its own action.

const PERSON_REF_CONTROL = ["role", "tabindex", "aria-haspopup", "aria-controls", "aria-label"];

// The attributes for an element that already exists (a chat line's sender).
function personRefAttrs(id, name) {
  if (!id) return "";
  const attrs = `data-person-ref="${esc(id)}" data-person-name="${esc(name)}"`;
  if (!personIdentityById(id)) return attrs;
  return `${attrs} role="button" tabindex="0" aria-haspopup="dialog" aria-controls="personCard" aria-label="View profile of @${esc(name)}"`;
}

// A name as its own element. `inner` is HTML the caller escaped (the name by
// default); `cls` adds the place's own layout classes.
function personRefHtml(id, name, inner = esc(name), cls = "") {
  return `<span class="personref${cls ? ` ${cls}` : ""}" ${personRefAttrs(id, name)}>${inner}</span>`;
}

// An element a painter keeps (the call panel's name): set or clear its person.
function setPersonRef(el, id, name) {
  if (id) Object.assign(el.dataset, { personRef: id, personName: name || "" });
  else { delete el.dataset.personRef; delete el.dataset.personName; }
  markPersonRef(el);
}

function markPersonRef(el) {
  const id = el.dataset.personRef;
  const label = id && personIdentityById(id) ? `View profile of @${el.dataset.personName}` : null;
  if (el.getAttribute("aria-label") === label) return;
  for (const attr of PERSON_REF_CONTROL) el.removeAttribute(attr);
  if (!label) return;
  el.setAttribute("role", "button");
  el.tabIndex = 0;
  el.setAttribute("aria-haspopup", "dialog");
  el.setAttribute("aria-controls", "personCard");
  el.setAttribute("aria-label", label);
}

// People data arrived or changed: every name on the page opens a card exactly
// when its principal is known now.
function refreshPersonRefs() {
  for (const el of document.querySelectorAll("[data-person-ref]")) markPersonRef(el);
}

function openPersonRef(control) {
  control.focus({ preventScroll: true });
  openPersonCardById(control.dataset.personRef);
}

function personRefEvent(event) {
  const control = event.target.closest?.("[data-person-ref][role=button]");
  if (!control) return;
  if (event.type === "keydown" && (event.target !== control || !["Enter", " "].includes(event.key))) return;
  event.preventDefault();
  openPersonRef(control);
}

document.addEventListener("click", personRefEvent);
document.addEventListener("keydown", personRefEvent);
