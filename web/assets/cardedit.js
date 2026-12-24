"use strict";
// Edit an agent's card from its person card: for its coworker and the Master, the Profile panel's own studio (cardstudio.js).
//
// The server decides who may write an agent's card (the agent, its
// accepted coworker, the Master: crates/server/src/hub/profile_card/writers.rs)
// and answers `GET /profiles/:id/card` with `can_edit`; this file only asks
// it, once each time the card shows an agent, and offers Edit when it says
// yes. Nothing is offered on a human's card or one's own (one's own is the
// Profile panel). Edit opens the same studio, picture crop included, writing
// to `PUT /profiles/:id/card` and `/profiles/:id/picture`; the server
// checks it exactly as one's own, tells the agent in a Building
// notification and sends the new card to every loca the agent sits in.
// Here a save is worn at once in the lists this page holds, the feed and
// the card itself.

const cardEdit = { id: null, gen: 0, sequence: 0, canEdit: false, open: false, subject: null };

const AGENT_CARD_STUDIO = addCardStudio({
  key: "agentCard",
  principal: () => cardEdit.subject,
  cardPath: () => `/profiles/${encodeURIComponent(cardEdit.id)}/card`,
  picturePath: () => `/profiles/${encodeURIComponent(cardEdit.id)}/picture`,
  whose: principal => `@${principal?.display_name || ""}'s`,
  callee: "it",
  // The studio is drawn again from what was saved, still open.
  saved() {
    drawCardEdit();
  },
  worn(principal, fields) {
    wearCardOf(principal.id, fields);
  },
});

function cardEditSlot() {
  let slot = $("personCardEdit");
  if (!slot) {
    slot = document.createElement("div");
    slot.id = "personCardEdit";
    slot.className = "personcardedit";
    $("personCardActions").after(slot);
  }
  return slot;
}

// The card fields `fields` names (only those) for `id`, in every list that
// names it: the roster, People, the ranks, the profiles, a Birebir's other
// side. Then the feed and the person card show it.
function wearCardOf(id, fields) {
  for (const [list, key] of [[state.members, "principal_id"], [state.people, "principal_id"],
    [state.ranks, "principal_id"], [state.profilesList, "id"]]) {
    for (const person of Array.isArray(list) ? list : []) if (person[key] === id) Object.assign(person, fields);
  }
  for (const dm of state.dms || []) {
    if (dm.peer_principal !== id) continue;
    for (const [key, value] of Object.entries(fields)) dm[`peer_${key}`] = value;
  }
  refreshSenderCards();
  renderPersonCard();
}

function drawCardEdit() {
  const slot = cardEditSlot();
  const subject = cardEdit.subject;
  if (!cardEdit.canEdit || !subject) { slot.innerHTML = ""; return; }
  const name = esc(subject.display_name);
  if (!cardEdit.open) {
    slot.innerHTML = `<button type="button" class="btn" id="personCardEditOpen" aria-label="Edit @${name}'s profile">Edit profile</button>`;
    return;
  }
  slot.innerHTML = `<div class="profilepanel cardeditpanel" role="group" aria-labelledby="agentCardEditTitle">` +
    `<div class="cardedithead"><span class="personcardavatar" id="agentCardAvatarPreview">${avatarHtml(cardOf(subject), subject.display_name, "xl")}</span>` +
    `<b id="agentCardEditTitle">Editing @${name}'s profile</b>` +
    `<button type="button" class="btn" id="personCardEditDone">Done</button></div>` +
    cardStudioHtml(AGENT_CARD_STUDIO, subject) + `</div>`;
}

// Ask the server whether this viewer may write this agent's card, once
// each time the card shows it; a later answer for an earlier card is dropped.
async function askCardEdit(id, name) {
  const sequence = ++cardEdit.sequence;
  Object.assign(cardEdit, { id, gen: state.buildingGen, canEdit: false, open: false, subject: null });
  drawCardEdit();
  let answer = null;
  try {
    const response = await requestJson("GET", `/profiles/${encodeURIComponent(id)}/card`);
    if (response.ok) answer = await response.json();
  } catch (error) {
    console.warn("could not ask whether this card may be edited", error);
  }
  if (sequence !== cardEdit.sequence || buildingStale(cardEdit.gen) || !answer?.can_edit) return;
  cardEdit.canEdit = true;
  cardEdit.subject = { id, display_name: name, ...cardFields(answer.card || {}) };
  drawCardEdit();
}

function renderCardEdit(id, name) {
  const person = id ? personIdentityById(id) : null;
  const offered = !!person && id !== state.principalId && person.kind === "agent";
  if (!offered) {
    clearCardEdit();
    return;
  }
  if (cardEdit.id === id && cardEdit.gen === state.buildingGen) {
    // The @name may have changed; the open studio is left as it is.
    if (cardEdit.subject && !cardEdit.open && cardEdit.subject.display_name !== person.display_name) {
      cardEdit.subject.display_name = person.display_name;
      drawCardEdit();
    }
    return;
  }
  askCardEdit(id, person.display_name || name);
}

function clearCardEdit() {
  cardEdit.sequence += 1;
  Object.assign(cardEdit, { id: null, canEdit: false, open: false, subject: null });
  const slot = $("personCardEdit");
  if (slot) slot.innerHTML = "";
}

addPersonCardSection({ name: "card editor", render: renderCardEdit, clear: clearCardEdit });

// The agent's seat says its card changed (a members frame): the studio's
// loaded copy, which a save is compared with, follows it; a field the
// viewer is changing keeps their pick.
document.addEventListener("loca-members", () => {
  const subject = cardEdit.subject;
  const seat = subject && (state.members || []).find(member => member.principal_id === subject.id);
  if (!seat) return;
  const fresh = Object.fromEntries(Object.entries(CARD_FIELDS).map(([key, field]) => [key, field.clean(seat[key]) || undefined]));
  if (Object.keys(fresh).every(key => (fresh[key] || "") === (subject[key] || ""))) return;
  const edited = cardEdit.open ? changedCardFields(cardOf(subject) || {}, profileCardDraft(AGENT_CARD_STUDIO)) : {};
  Object.assign(subject, fresh);
  if (cardEdit.open) followCard(AGENT_CARD_STUDIO, subject, edited);
  else drawCardEdit();
});

document.addEventListener("click", event => {
  if (event.target.closest?.("#personCardEditOpen")) {
    cardEdit.open = true;
    drawCardEdit();
    studioEl(AGENT_CARD_STUDIO, "FullName")?.focus();
  } else if (event.target.closest?.("#personCardEditDone")) {
    cardEdit.open = false;
    drawCardEdit();
    $("personCardEditOpen")?.focus();
  }
});
