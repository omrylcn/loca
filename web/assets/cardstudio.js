"use strict";
// The card studio: full name, About, avatar colour, shape, icon and picture, for one's own card or an agent's (cardedit.js).
//
// One studio, two places. A studio object says whose card it edits and
// where it writes: `OWN_CARD_STUDIO` is one's own (PUT /profile/card,
// /profile/picture, drawn in the Profile panel by profile.js); cardedit.js
// makes one for an agent whose card the viewer may write (its coworker, the
// Master: PUT /profiles/:id/card and /profiles/:id/picture). Its elements'
// ids start with the studio's key (`profileFullName`, `agentCardFullName`),
// so both may stand in the page at once; the server decides who may write
// and checks every value the same way for both (docs/concepts.md "Full name
// and profile icon"). The picture row is pictureedit.js's.

// The studios on the page, by key: an element finds its own through the
// `data-studio` of the studio around it.
const CARD_STUDIOS = {};

function addCardStudio(studio) {
  CARD_STUDIOS[studio.key] = studio;
  return studio;
}

function studioOf(element) {
  return CARD_STUDIOS[element?.closest?.("[data-studio]")?.dataset.studio] || null;
}

// Whose card the studio edits, held when a write starts: its answer is worn
// on that person even when the studio has moved to someone else meanwhile,
// and only then drawn in the studio (`current`).
function holdStudio(studio) {
  const principal = studio?.principal();
  if (!principal) return null;
  return {
    studio, principal, cardPath: studio.cardPath(), picturePath: studio.picturePath(),
    current: () => studio.principal()?.id === principal.id,
  };
}

// One of the studio's elements, by the part of its id after the key.
function studioEl(studio, part) {
  return studio ? $(studio.key + part) : null;
}

const OWN_CARD_STUDIO = addCardStudio({
  key: "profile",
  principal: () => state.profile?.principal,
  cardPath: () => "/profile/card",
  picturePath: () => "/profile/picture",
  whose: () => "your",
  callee: "you",
  // One's own card saved: the panel is drawn again, still open.
  saved() {
    renderProfile(true);
    const menu = $("whoami").querySelector("details.profilemenu");
    if (menu) menu.open = true;
  },
  // The account button wears it too.
  worn(principal) {
    const glyph = $("whoami").querySelector(".profilemenu > summary .profileglyph");
    if (glyph) glyph.innerHTML = avatarHtml(cardOf(principal), principal.display_name, "sm");
  },
});

// ---- About: one line on the card, at most ABOUT_MAX characters ------------
// The server checks it (one line, trimmed, its length in characters) and
// says why it refuses; here a typed or pasted line break becomes a space,
// Enter adds none, and the field keeps at most ABOUT_MAX characters, counted
// as the server counts them (code points, not UTF-16 units: an emoji is one).
// The person card's About line is avatar.js's (cardAboutHtml).
const ABOUT_MAX = 140;

// White space as the server reads it (Rust's char::is_whitespace): each run
// is one space. Not JS `\s`, which also takes U+FEFF, a mark the server refuses.
const ABOUT_SPACE = /[\t\n\v\f\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/g;

// The line as the server will keep it.
function aboutLine(text) {
  return String(text || "").replace(ABOUT_SPACE, " ").trim();
}

// What the hint under the field asks: an agent's card says what it is for,
// a person's own who they are.
function aboutHint(studio, principal) {
  const agent = studio !== OWN_CARD_STUDIO || principal.kind === "agent";
  return agent ? `What @${principal.display_name} is for, in one line.` : "Who you are, in one line.";
}

function aboutFieldHtml(studio, principal, about) {
  const k = studio.key;
  return `<label for="${k}About">About</label>` +
    `<textarea id="${k}About" class="pfield cardabout" rows="2" spellcheck="true"` +
    ` aria-describedby="${k}AboutHint ${k}AboutCount">${esc(about)}</textarea>` +
    `<div class="cardaboutfoot"><span class="profilecardhint" id="${k}AboutHint">${esc(aboutHint(studio, principal))}</span>` +
    `<span class="cardaboutcount" id="${k}AboutCount">${Array.from(about).length}/${ABOUT_MAX}</span></div>`;
}

function countAbout(studio) {
  const field = studioEl(studio, "About");
  const count = studioEl(studio, "AboutCount");
  if (field && count) count.textContent = `${Array.from(field.value).length}/${ABOUT_MAX}`;
}

// One radio of the avatar studio, drawn as what it would look like.
function avatarChoiceHtml(studio, group, value, checked, face, label) {
  return `<label class="appearanceopt avopt ${group}opt" title="${esc(label)}"><input type="radio" name="${studio.key}-${group}"` +
    ` data-${group === "icon" ? "profile-icon" : `avatar-${group}`} value="${esc(value)}"${checked ? " checked" : ""} />` +
    `<span>${face}<span class="visuallyhidden">${esc(label)}</span></span></label>`;
}
function iconLabel(icon) {
  return icon ? icon[0].toUpperCase() + icon.slice(1) : "No icon";
}

// The full name and avatar. The @name, and everything it decides, stays as
// it is. The big avatar previews each pick; Save keeps it.
function cardStudioHtml(studio, principal) {
  const k = studio.key;
  const card = cardOf(principal) || { full_name: "", about: "", icon: "", avatar_color: "", avatar_shape: "" };
  const name = principal.display_name;
  const icon = choice => choice === "initials"
    ? `<span class="avinitials small">${esc(avatarInitials(card.full_name, name))}</span>`
    : profileIconSvg(choice);
  const groups = AVATAR_ICON_GROUPS.map(([title, icons], index) => {
    const list = index === 0 ? ["", ...icons, "initials"] : icons;
    return `<div class="avgroup"><small>${title}</small><div class="appearanceopts profileicons">` +
      list.map(choice => avatarChoiceHtml(studio, "icon", choice, (card.icon || "") === choice,
        choice ? icon(choice) : "None", choice === "initials" ? "Initials" : iconLabel(choice))).join("") +
      `</div></div>`;
  }).join("");
  const colors = ["", ...Object.keys(AVATAR_COLORS)].map(color => avatarChoiceHtml(studio, "color", color,
    (card.avatar_color || "") === color,
    `<i class="avswatch${color ? "" : " none"}"${color ? ` style="--av-bg:${AVATAR_COLORS[color][0]}"` : ""}></i>`,
    color ? color[0].toUpperCase() + color.slice(1) : "No colour")).join("");
  const shapes = AVATAR_SHAPES.map(shape => avatarChoiceHtml(studio, "shape", shape,
    (card.avatar_shape || "circle") === shape, `<i class="avshape av-${shape}"></i>`,
    shape[0].toUpperCase() + shape.slice(1))).join("");
  return `<div class="profilerename profilecard" id="${k}Card" data-studio="${k}">` +
    `<label for="${k}FullName">Full name</label>` +
    `<div class="profilerenamerow"><input id="${k}FullName" class="pfield" maxlength="64" autocomplete="${studio === OWN_CARD_STUDIO ? "name" : "off"}" spellcheck="false"` +
    ` placeholder="e.g. Ada Lovelace" value="${esc(card.full_name)}" />` +
    `<button type="button" class="pbtn primary" id="${k}CardSave" data-studio-save>Save</button></div>` +
    `<div class="profilecardhint">Shown beside @${esc(name)}. People still call ${studio.callee} @${esc(name)}.</div>` +
    aboutFieldHtml(studio, principal, card.about || "") +
    `<div class="avstudio"><span class="plabel" id="${k}IconLabel">Avatar</span>` +
      `<div class="avrow" role="radiogroup" aria-label="Avatar colour"><small>Colour</small><div class="appearanceopts">${colors}</div></div>` +
      `<div class="avrow" role="radiogroup" aria-label="Avatar shape"><small>Shape</small><div class="appearanceopts">${shapes}</div></div>` +
      pictureRowHtml(studio, principal) +
      `<div class="avicons" role="radiogroup" aria-label="Profile icon">${groups}</div>` +
    `</div>` +
    `<div class="profilerenamenote" id="${k}CardNote" role="status"></div></div>`;
}

// What the studio holds now, saved or not.
function profileCardDraft(studio) {
  const box = studioEl(studio, "Card");
  const picked = selector => box?.querySelector(`${selector}:checked`)?.value || "";
  return {
    full_name: studioEl(studio, "FullName")?.value.trim() || "",
    about: aboutLine(studioEl(studio, "About")?.value),
    icon: picked("input[data-profile-icon]"),
    avatar_color: picked("input[data-avatar-color]"),
    avatar_shape: picked("input[data-avatar-shape]"),
  };
}

// The fields of `draft` that differ from `card`: only those are sent, so a
// save never puts back what someone else changed meanwhile. No shape is
// the circle.
function changedCardFields(card, draft) {
  const now = { ...card, avatar_shape: card?.avatar_shape || "circle" };
  const wanted = { ...draft, avatar_shape: draft.avatar_shape || "circle" };
  return Object.fromEntries(Object.keys(draft)
    .filter(key => String(now[key] || "").trim() !== String(wanted[key] || "").trim())
    .map(key => [key, draft[key]]));
}

// The card changed elsewhere while the studio is open: each field the
// viewer has not changed (`edited`, changedCardFields) shows the new value,
// and the picture row and the big avatar follow. A crop or a removal being
// asked is left as it is.
function followCard(studio, principal, edited) {
  const box = studioEl(studio, "Card");
  if (!box) return;
  const card = cardFields(principal);
  if (!("full_name" in edited) && studioEl(studio, "FullName")) studioEl(studio, "FullName").value = card.full_name || "";
  if (!("about" in edited) && studioEl(studio, "About")) studioEl(studio, "About").value = card.about || "";
  countAbout(studio);
  for (const [key, attr, none] of [["icon", "data-profile-icon", ""], ["avatar_color", "data-avatar-color", ""],
    ["avatar_shape", "data-avatar-shape", "circle"]]) {
    if (key in edited) continue;
    const radio = box.querySelector(`input[${attr}][value="${CSS.escape(card[key] || none)}"]`);
    if (radio) radio.checked = true;
  }
  const controls = studioEl(studio, "PictureControls");
  const busy = pictureCrop?.studio === studio || studioEl(studio, "PictureAsk")?.hidden === false;
  if (controls && !busy) controls.innerHTML = pictureControlsHtml(studio, principal);
  previewProfileCard(studio);
}

// The big avatar follows each pick before it is saved.
function previewProfileCard(studio) {
  const preview = studioEl(studio, "AvatarPreview");
  const principal = studio?.principal();
  if (!preview || !principal) return;
  const draft = profileCardDraft(studio);
  preview.innerHTML = avatarHtml({ ...cardOf(principal), ...draft }, principal.display_name, "xl");
  const changed = Object.keys(changedCardFields(cardOf(principal) || {}, draft)).length > 0;
  const note = studioEl(studio, "CardNote");
  if (note) note.textContent = changed ? "Not saved yet: Save keeps it." : "";
}

// Save what differs from the card as it was loaded. The answer is worn on
// the person the save was for; the studio says so only while it still edits
// them.
async function saveProfileCard(studio) {
  const input = studioEl(studio, "FullName");
  const held = holdStudio(studio);
  if (!input || !held) return;
  const note = text => { if (held.current() && studioEl(studio, "CardNote")) studioEl(studio, "CardNote").textContent = text; };
  const changes = changedCardFields(cardOf(held.principal) || {}, profileCardDraft(studio));
  if (!Object.keys(changes).length) { note("Nothing to save: no change."); return; }
  if ("full_name" in changes) changes.full_name = input.value;
  const gen = state.buildingGen;
  let response;
  try {
    response = await requestJson("PUT", held.cardPath, changes);
  } catch (e) {
    if (!buildingStale(gen)) note("could not reach the server — not saved");
    return;
  }
  if (buildingStale(gen)) return;
  if (!response.ok) {
    const why = await response.text();
    if (!buildingStale(gen)) note(why);
    return;
  }
  const saved = await response.json();
  if (buildingStale(gen)) return;
  const principal = held.current() ? studio.principal() : held.principal;
  const fields = Object.fromEntries(Object.keys(CARD_FIELDS).map(key => [key, saved[key] || undefined]));
  Object.assign(principal, fields);
  studio.worn?.(principal, fields);
  if (held.current()) {
    studio.saved();
    note("Saved.");
  }
  refreshSenderCards();
}

// ---- Wiring: the same in every studio -------------------------------------
document.addEventListener("click", event => {
  const save = event.target.closest?.("[data-studio-save]");
  if (save) saveProfileCard(studioOf(save));
});
document.addEventListener("keydown", event => {
  // About is one line: Enter adds no line break there.
  if (event.key === "Enter" && !event.isComposing && event.target.id?.endsWith("About") && studioOf(event.target)) event.preventDefault();
  if (event.key !== "Enter" || !event.target.id?.endsWith("FullName")) return;
  const studio = studioOf(event.target);
  if (studio && event.target === studioEl(studio, "FullName")) saveProfileCard(studio);
});
document.addEventListener("change", event => {
  if (!event.target.matches?.("input[data-profile-icon], input[data-avatar-color], input[data-avatar-shape]")) return;
  previewProfileCard(studioOf(event.target));
});
document.addEventListener("input", event => {
  const studio = studioOf(event.target);
  if (studio && event.target === studioEl(studio, "FullName")) previewProfileCard(studio);
  if (!studio || event.target !== studioEl(studio, "About")) return;
  const field = event.target;
  // A pasted line break becomes a space where it stands, and the field keeps
  // its first ABOUT_MAX characters (code points, as the counter and server).
  const kept = Array.from(field.value.replace(/\r\n|[\r\n]/g, " ")).slice(0, ABOUT_MAX).join("");
  if (kept !== field.value) {
    const at = field.selectionStart;
    field.value = kept;
    field.setSelectionRange(Math.min(at, kept.length), Math.min(at, kept.length));
  }
  countAbout(studio);
  previewProfileCard(studio);
});
