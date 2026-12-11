"use strict";
// The person card's sections under its hero and actions: Coworker (coworker.js) and Floors, drawn by renderPersonCard.
//
// profile.js draws the card's frame (who, the badges, Message and Call) and
// calls `renderPersonCardSections` each time it draws, and
// `clearPersonCardSections` when it closes, which can happen while the page
// is still loading (a sign-in restored on reload). Each section registers
// itself here (`addPersonCardSection`) when its file loads, so a section
// that is not there yet is simply not drawn; each is called on its own, so
// one that fails is reported and the others are still drawn. A section
// paints its own part and leaves it alone when nothing in it changed, so a
// key resting on a control keeps its focus. Floors only lists the floors
// this viewer was given (`state.groups`); the add and remove clicks are
// profile.js's (`personCardClick`).

const personCardSections = [];

/// `{name, render(id, name, role), clear()}`: one part of the card.
function addPersonCardSection(section) {
  personCardSections.push(section);
}

function eachPersonCardSection(act) {
  for (const section of personCardSections) {
    try {
      act(section);
    } catch (error) {
      console.error(`person card: the ${section.name} section failed`, error);
    }
  }
}

function renderPersonCardSections(id, name, role) {
  eachPersonCardSection(section => section.render(id, name, role));
}

function clearPersonCardSections() {
  eachPersonCardSection(section => section.clear());
}

// The floors this person is on, as far as this viewer sees them, and, for
// whoever manages a floor they are not on, the picker that adds them.
function renderPersonCardFloors(id, name, role) {
  // Memberships remain limited to floors returned to this viewer. Resolve by
  // principal where possible so a reused display name never gains a floor.
  const theirs = id
    ? (state.groups || []).filter(g => (g.members || []).some(m => m.principal_id === id))
    : groupsOfPerson(name);
  const chips = theirs.length ? theirs.map(g => {
    const founder = !g.owned_by_master && id && g.owner_id === id;
    const remove = g.can_manage && !founder && id
      ? `<button type="button" class="btn danger grpremove" data-card-remove="${esc(g.id)}" aria-label="Remove ${esc(name)} from ${esc(g.name)}" title="Remove from ${esc(g.name)}">${GROUP_REMOVE_ICON}<span>Remove</span></button>`
      : "";
    return `<div class="grpmember"><span class="pname">${GROUP_ICON}<b>${esc(g.name)}</b>${founder ? `<span class="pkind">founder</span>` : ""}</span><span class="pacts">${remove}</span></div>`;
  }).join("") : `<div class="bbempty">No shared floors to show.</div>`;
  let add = "";
  if (role === "master") {
    add = `<p class="extnote">The Master sees every floor and is never a member of one.</p>`;
  } else if (id && id !== state.principalId) {
    const open = (state.groups || []).filter(g =>
      g.can_manage && !g.archived && !(g.members || []).some(m => m.principal_id === id));
    if (open.length) {
      add = `<div class="grpadd"><select id="personCardGroup" aria-label="Floor to add ${esc(name)} to">` +
        open.map(g => `<option value="${esc(g.id)}">${esc(g.name)}</option>`).join("") +
        `</select><button type="button" class="btn primary" id="personCardAdd">Add to floor</button></div>`;
    }
  }
  const body = `<div class="extsectionhead">Floors</div><div class="grpmembers">${chips}</div>${add}`;
  if ($("personCardBody").innerHTML !== body) {
    const focused = $("personCardBody").contains(document.activeElement) ? document.activeElement : null;
    const focusedId = focused?.id;
    const focusedFloor = focused?.dataset.cardRemove;
    $("personCardBody").innerHTML = body;
    const next = focusedId ? $(focusedId)
      : focusedFloor ? Array.from($("personCardBody").querySelectorAll("[data-card-remove]"))
        .find(button => button.dataset.cardRemove === focusedFloor) : null;
    if (focused) (next || $("personCardClose")).focus({ preventScroll: true });
  }
}

addPersonCardSection({
  name: "floors",
  render: renderPersonCardFloors,
  clear: () => { $("personCardBody").innerHTML = ""; },
});
