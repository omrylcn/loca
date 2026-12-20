"use strict";
// The Outbox where everyone sees it: a loca's wordless waiting lines, the "checked by" mark on a message, and an agent's policy on its card.
//
// The lines come from outbox.js (the `outbox` frame, and GET
// /rooms/{id}/outbox on every (re)connect): "@agent's reply waits for
// @approver's approval", never the words. A message that was held and then
// sent carries `checked_by` (and `checked_edited`): chat.js and threads.js
// put `outboxCheckedHtml` beside its time. The card's Outbox section is
// drawn on an agent's card for its approver alone, with the three policies
// and one line saying what the chosen one does; anyone else sees no
// section. A policy that could not be read is said, not hidden.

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

// Beside a message's time: who let it out of the Outbox, and whether they
// changed its words.
function outboxCheckedHtml(m) {
  if (!m.checked_by) return "";
  const by = esc(m.checked_by);
  const title = m.checked_edited ? `Held for approval; @${by} edited and sent it` : `Held for approval; @${by} sent it as written`;
  return `<span class="outboxchecked" title="${title}">checked by @${by}${m.checked_edited ? " · edited" : ""}</span>`;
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
  function draw(view, said = "") {
    const el = slot();
    if (!view?.mine) { el.replaceChildren(); return; }
    const chosen = OUTBOX_POLICIES.find(p => p.value === view.policy) || OUTBOX_POLICIES[0];
    // Where writers are not proven, the Outbox cannot hold anything: the
    // choice is shown, not offered, with why.
    const html = head +
      `<div class="grpadd"><select id="personCardOutboxPolicy" aria-labelledby="personCardOutboxHead" aria-describedby="personCardOutboxSays"${view.available ? "" : " disabled"}>` +
      OUTBOX_POLICIES.map(p => `<option value="${p.value}"${p.value === chosen.value ? " selected" : ""}>${esc(p.label)}</option>`).join("") +
      `</select></div><p class="extnote outboxsays" id="personCardOutboxSays">${esc(view.available ? chosen.says : OUTBOX_UNAVAILABLE)}</p>` +
      `<p class="extnote" id="personCardOutboxSaid" role="status">${esc(said)}</p>`;
    const focused = el.contains(document.activeElement);
    el.innerHTML = html;
    if (focused) $("personCardOutboxPolicy").focus({ preventScroll: true });
  }
  function drawUnread() {
    slot().innerHTML = head + `<p class="extnote" role="status">Its Outbox policy could not be read. Open the card again to try again.</p>`;
  }

  // A person's card does not ask (they have no Outbox policy); a card
  // whose kind is not known asks, and is answered 404 if it is no agent.
  async function render(id, force = false) {
    const kind = id ? (personIdentityById(id)?.kind || personIdentityById(id)?.type) : null;
    const next = id && id !== state.principalId && (!kind || kind === "agent") ? `${state.buildingGen}|${state.principalId}|${id}` : "";
    if (!force && next === key) return;
    key = next;
    agent = next ? id : null;
    const mine = ++sequence;
    if (!agent) { slot().replaceChildren(); return; }
    try {
      const read = await outbox.readPolicy(agent);
      if (mine !== sequence) return;
      if (read.error) drawUnread(); else draw(read.view);
    } catch (error) {
      if (mine !== sequence) return;
      console.warn("outbox: an agent's policy could not be read", error);
      drawUnread();
    }
  }

  document.addEventListener("change", async (e) => {
    if (e.target.id !== "personCardOutboxPolicy" || !agent) return;
    const select = e.target;
    const id = agent;
    const mine = ++sequence;
    let result;
    try {
      result = await outbox.setPolicy(id, select.value);
    } catch (error) {
      result = { ok: false, said: "Could not reach the Building. Nothing was changed." };
    }
    if (mine !== sequence) return;
    if (result.ok) { draw(result.view, "Saved."); return; }
    let back = null;
    try {
      back = await outbox.readPolicy(id);
    } catch (error) {
      console.warn("outbox: the policy could not be read again", error);
    }
    if (mine !== sequence) return;
    if (back?.view) draw(back.view, result.said || "Could not change it.");
    else drawUnread();
  });

  addPersonCardSection({
    name: "outbox",
    render: id => { render(id); },
    clear: () => { render(null); },
  });
})();
