"use strict";
// The Outbox where everyone sees it: a loca's wordless waiting lines, the "checked by" mark on a message, and an agent's policy on its card.
//
// The lines come from outbox.js (the `outbox` frame, and GET
// /rooms/{id}/outbox on every (re)connect): "@agent's reply waits for
// @approver's approval", never the words. A message that was held and then
// sent carries `checked_by` (and `checked_edited`, `checked_model`,
// `checked_advised`): chat.js, threads.js and the Meeting's answer card put
// `outboxCheckedHtml` beside its time. The card's Outbox section is drawn
// on an agent's card for its approver alone, read only: its policy, how it
// is checked, its rules, and the way to Building › Coworker where they are
// changed; anyone else sees no section. A policy that could not be read is
// said, not hidden.

(function outboxLines() {
  const box = document.createElement("div");
  box.className = "outboxlines hidden";
  box.id = "outboxLines";
  box.setAttribute("role", "status");
  box.setAttribute("aria-live", "polite");
  $("typing").before(box);

  function paint() {
    const lines = state.room ? outbox.linesOf(state.room) : [];
    // One line per agent: its later messages wait behind the first.
    const seen = new Set();
    const html = lines.filter(line => !seen.has(line.agent) && seen.add(line.agent)).map(line =>
      `<p class="outboxline" data-outbox-line="${esc(line.agent)}">@${esc(line.agent)}'s reply waits for ${line.approver ? `@${esc(line.approver)}'s approval` : "approval"}</p>`).join("");
    if (box.innerHTML !== html) box.innerHTML = html;
    box.classList.toggle("hidden", !html);
  }
  document.addEventListener("loca-outbox", (e) => { if (e.detail.what === "lines") paint(); });
  document.addEventListener("loca-view", paint);
})();

// Beside a message's time: who let it out of the Outbox, and how (a
// person, the Outbox model for its approver, a person after the model's
// verdict; edited or not). outboxCore.mark says it.
function outboxCheckedHtml(m) {
  const said = outboxCore.mark(m);
  return said ? `<span class="outboxchecked" title="${esc(said.title)}">${esc(said.text)}</span>` : "";
}

// ---- The person card's Outbox section ----------------------------------
(function outboxCardSection() {
  let key = "";
  let sequence = 0;
  let agent = null;

  function slot() {
    let el = $("personCardOutbox");
    if (!el) {
      el = document.createElement("div");
      el.id = "personCardOutbox";
      el.className = "personcardoutbox";
      $("personCardBody").before(el);
    }
    return el;
  }

  const head = `<div class="extsectionhead" id="personCardOutboxHead">Outbox</div>`;
  function draw(view) {
    const el = slot();
    if (!view?.mine || !view.available) { el.replaceChildren(); return; }
    const line = outboxCore.cardLine(view, (cwView?.outbox?.building?.rules || []).length);
    el.innerHTML = head +
      `<p class="outboxcardline" id="personCardOutboxPolicy"><b>${esc(line.policy)}</b>${line.check ? ` · ${esc(line.check)}` : ""}</p>` +
      `<p class="extnote" id="personCardOutboxSays">${esc(line.says)}</p>` +
      `<p class="extnote">${line.rules ? `${esc(line.rules)} ` : ""}` +
      `<button type="button" class="cwlink" data-open-coworker-desk>Change in Building › Coworker</button></p>`;
  }
  function drawUnread() {
    slot().innerHTML = head + `<p class="extnote" role="status">Its Outbox policy could not be read. Open the card again to try again.</p>`;
  }

  // A person's card does not ask (they have no Outbox policy); a card
  // whose kind is not known asks, and is answered 404 if it is no agent.
  async function render(id) {
    const kind = id ? (personIdentityById(id)?.kind || personIdentityById(id)?.type) : null;
    const next = id && id !== state.principalId && (!kind || kind === "agent") ? `${state.buildingGen}|${state.principalId}|${id}` : "";
    if (next === key) return;
    key = next;
    agent = next ? id : null;
    const mine = ++sequence;
    if (!agent) { slot().replaceChildren(); return; }
    try {
      const read = await outbox.readPolicy(agent);
      if (mine !== sequence) return;
      if (!read.error) draw(read.view); else if (outboxWorks(cwView)) drawUnread(); else slot().replaceChildren();
    } catch (error) {
      if (mine !== sequence) return;
      console.warn("outbox: an agent's policy could not be read", error);
      if (outboxWorks(cwView)) drawUnread(); else slot().replaceChildren();
    }
  }

  addPersonCardSection({
    name: "outbox",
    render: id => { render(id); },
    clear: () => { render(null); },
  });
})();
