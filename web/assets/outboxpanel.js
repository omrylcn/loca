"use strict";
// The Outbox section atop Building › Coworker, its count on the tab, and the way in from its notice: draws what outbox.describe() says.
//
// Only the person who approves an agent's messages has a list (outbox.js
// reads it). The section shows while something waits; hidden, it holds
// nothing (no words, no draft). Each row is the message as it would be
// sent, where, to how many readers, what it answers and when it expires,
// the Outbox model's verdict on it (outboxpolicy.js), with Approve, Edit
// and Discard. Only an agent's oldest waiting
// message in a loca (`head`) may be approved or edited; the others wait
// behind it. Edit opens the words in place; Discard is asked once, in the
// row. While a decision runs the buttons say so (aria-disabled) and keep
// the focus; after it, the focus stays in the row, or goes to the next one,
// or to the title. One status line speaks; rows are drawn again only when
// they change. Every name and word is escaped.

// The rows of one agent's waiting messages, for its window's Waiting tab
// (agentwindow.js): drawn and answered as the section's own.
let outboxAgentRows = null;

(function outboxPanel() {
  const section = document.createElement("section");
  section.className = "obx hidden";
  section.id = "obxPanel";
  section.setAttribute("aria-labelledby", "obxTitle");
  section.innerHTML = `
    <h2 class="obxtitle" id="obxTitle" tabindex="-1">Outbox <span class="obxcount hidden" id="obxCount" aria-hidden="true"></span></h2>
    <p class="obxlead">Agents' messages that wait for your approval, oldest first. Nothing here is sent until you approve it; a message not decided in 24 hours is not sent.</p>
    <ul class="obxitems obxlist" id="obxList" aria-label="Messages waiting for your approval"></ul>
    <p class="obxstatus" id="obxStatus" role="status" aria-live="polite"></p>`;
  $("cwOutboxSlot").append(section);
  const list = $("obxList");

  // The count on the Coworker tab, as Join requests shows its own; its words
  // for a screen reader, and a line that says so when it rises.
  const count = document.createElement("span");
  count.className = "tabcount hidden";
  count.id = "btabCoworkerOutbox";
  count.innerHTML = `<span aria-hidden="true"></span><span class="visuallyhidden"></span>`;
  $("btabCoworker").append(count);
  const told = document.createElement("p");
  told.className = "visuallyhidden";
  told.id = "outboxCountSaid";
  told.setAttribute("role", "status");
  document.body.append(told);
  let lastCount = null;

  const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
  function put(el, text) { if (el.textContent !== text) el.textContent = text; }
  function readersText(readers) {
    const people = Number(readers?.people || 0), agents = Number(readers?.agents || 0);
    if (!people && !agents) return "nobody else reads it there";
    return `read by ${[people ? plural(people, "person", "people") : "", agents ? plural(agents, "agent") : ""]
      .filter(Boolean).join(" and ")}`;
  }
  function expiresText(at) {
    const minutes = Math.max(0, Math.round((Number(at || 0) - Date.now()) / 60_000));
    if (minutes < 1) return "expires now";
    if (minutes < 60) return `expires in ${plural(minutes, "minute")}`;
    return `expires in ${plural(Math.round(minutes / 60), "hour")}`;
  }
  // A file as the readers would get it: its kind, name and size. It opens
  // as a file opens in the chat (an image in place, text in a tab, others
  // saved), read from the hold before anyone else can.
  function fileHtml(a, holdId) {
    const ext = (/\.([a-z0-9]{1,4})$/i.exec(a.name || "")?.[1] || "file").toLowerCase();
    return `<button type="button" class="attachchip obxfile" data-ext="${esc(ext)}" data-outbox-file="${esc(a.id)}" data-outbox-hold="${Number(holdId)}"` +
      ` aria-label="Open ${esc(a.name || "file")}"><span class="aglyph" aria-hidden="true">${esc(ext.toUpperCase())}</span>` +
      `<span class="aname">${esc(a.name || "file")}</span><span class="asize">${esc(fmtBytes(a.size))}</span></button>`;
  }
  const button = (act, id, label, look, busy) =>
    `<button type="button" class="obxbtn${look}" data-outbox-act="${act}" data-outbox-hold="${Number(id)}"${busy ? ` aria-disabled="true"` : ""}>${esc(label)}</button>`;

  // `place` keeps a row's ids apart from the same row drawn elsewhere.
  function rowHtml(h, model, place = "") {
    const id = Number(h.id);
    const busy = model.busy !== null;
    const where = h.room_title || h.room;
    const about = [
      `in <b class="obxloca">${esc(where)}</b>`,
      h.target ? `to @${esc(h.target)}` : "",
      h.reply_to ? `replies to ${h.reply_to_sender ? `@${esc(h.reply_to_sender)}'s message` : "an earlier message"}` : "",
      esc(readersText(h.readers)),
      esc(expiresText(h.expires_at)),
    ].filter(Boolean).join(" · ");
    const head = `<div class="obxhead"><span class="obxmark" aria-hidden="true">✱</span>` +
      `<span class="obxwho">${personRefHtml(h.agent_principal, h.agent, `@${esc(h.agent)}`, "obxname")}` +
      `<span class="obxsub">${about}</span></span></div>`;
    const files = (h.attachments || []).length
      ? `<div class="obxfiles" aria-label="Files it sends">${h.attachments.map(a => fileHtml(a, id)).join("")}</div>` : "";
    const note = model.notes.get(id);
    const said = note ? `<p class="obxerr">${esc(note)}</p>` : "";
    if (model.editing?.id === id) {
      return `<li class="obxitem obxrow editing" data-outbox-row="${id}">${head}` +
        `<label class="obxeditlabel" for="obxEdit${place}${id}">Edit the message @${esc(h.agent)} sends</label>` +
        `<textarea class="obxedit" id="obxEdit${place}${id}" data-outbox-draft="${id}" rows="5">${esc(model.editing.draft)}</textarea>` +
        files + said +
        `<div class="obxacts">${button("send-edit", id, "Send edited", " add", busy)}${button("cancel-edit", id, "Cancel", "", busy)}</div></li>`;
    }
    const words = `<div class="obxtext markdown chatmarkdown">${renderChatMarkdown(h.text || "")}</div>${outboxVerdictHtml(h, place)}`;
    let acts;
    if (model.asking === id) {
      acts = `<div class="obxacts ask"><span>Discard it? @${esc(h.agent)} is told it was not sent; its words are not kept.</span>` +
        `${button("keep", id, "Keep", "", busy)}${button("discard", id, "Discard", " danger", busy)}</div>`;
    } else if (h.head) {
      acts = `<div class="obxacts">${button("approve", id, "Approve", " add", busy)}${button("edit", id, "Edit", "", busy)}` +
        `${button("ask-discard", id, "Discard", "", busy)}</div>`;
    } else {
      acts = `<div class="obxacts"><span class="obxbehind">Waits behind an earlier message of @${esc(h.agent)} in ${esc(where)}.</span>` +
        `${button("ask-discard", id, "Discard", "", busy)}</div>`;
    }
    return `<li class="obxitem obxrow${h.head ? "" : " behind"}" data-outbox-row="${id}">${head}${words}${files}${said}${acts}</li>`;
  }

  // Where the person's focus is in the list (kept across a redraw), or null
  // once it went somewhere else.
  let place = null;
  section.addEventListener("focusin", (e) => {
    const control = e.target.closest("[data-outbox-act], [data-outbox-draft]");
    const row = e.target.closest("[data-outbox-row]");
    place = control ? {
      hold: control.dataset.outboxHold || control.dataset.outboxDraft, act: control.dataset.outboxAct || null,
      index: [...list.children].indexOf(row),
    } : { title: true };
  });
  section.addEventListener("focusout", (e) => { if (e.relatedTarget && !section.contains(e.relatedTarget)) place = null; });
  // After a redraw took away the control that had the focus: the same
  // control of the same row, else that row, else the row now in its place,
  // else the title (the tab when the section went).
  function refocus(had) {
    if (!had || !place || section.contains(document.activeElement)) return;
    const at = place;
    const row = list.querySelector(`[data-outbox-row="${CSS.escape(String(at.hold || ""))}"]`);
    const target = (row && (at.act ? row.querySelector(`[data-outbox-act="${CSS.escape(at.act)}"]`) : row.querySelector("[data-outbox-draft]")))
      || row?.querySelector("[data-outbox-act]")
      || (at.index >= 0 && list.children[Math.min(at.index, list.children.length - 1)]?.querySelector("[data-outbox-act]"))
      || (section.classList.contains("hidden") ? $("btabCoworker") : $("obxTitle"));
    if (target !== document.activeElement) target.focus({ preventScroll: true });
  }

  // Rows are drawn again only when their own markup changed; words being
  // edited are left alone while their hold is still there.
  let drawn = [];
  function paintRows(model) {
    const rows = model.holds.map(h => ({ id: Number(h.id), html: rowHtml(h, model) }));
    if (!rows.length) {
      const empty = `<li class="obxempty">Nothing waits for your approval.</li>`;
      if (drawn.length || !list.firstElementChild?.classList.contains("obxempty")) list.innerHTML = empty;
      drawn = [];
      return;
    }
    const sameOrder = rows.length === drawn.length && rows.every((r, i) => r.id === drawn[i].id);
    if (!sameOrder) {
      list.innerHTML = rows.map(r => r.html).join("");
    } else {
      rows.forEach((r, i) => {
        if (r.html === drawn[i].html) return;
        const li = list.children[i];
        const box = li.querySelector("[data-outbox-draft]");
        // Left as drawn, and remembered as drawn, so it is drawn when let go.
        if (box && box === document.activeElement && model.editing?.id === r.id) { rows[i] = drawn[i]; return; }
        li.outerHTML = r.html;
      });
    }
    drawn = rows;
  }

  function paintCount(n) {
    put(count.firstElementChild, n ? String(n) : "");
    put(count.lastElementChild, n ? ` (${plural(n, "message")} waiting for your approval)` : "");
    count.classList.toggle("hidden", !n);
    put($("obxCount"), n ? String(n) : "");
    $("obxCount").classList.toggle("hidden", !n);
    if (lastCount !== null && n > lastCount) put(told, `Outbox: ${plural(n, "message")} ${n === 1 ? "waits" : "wait"} for your approval.`);
    lastCount = n;
  }

  function paint() {
    const model = outbox.describe();
    const had = section.contains(document.activeElement);
    paintCount(model.count);
    // Shown while something waits, or there is something to say.
    const on = model.count > 0 || !!model.note;
    section.classList.toggle("hidden", !on);
    outbox.setShown(on && outboxDeskOpen());
    if (!on) {
      // Nothing of it stays in the page: no words, no draft, no sentence.
      list.innerHTML = "";
      drawn = [];
      put($("obxStatus"), "");
      refocus(had);
      return;
    }
    paintRows(model);
    const unread = model.status === "error" ? "Could not read your Outbox; it is read again shortly." : "";
    put($("obxStatus"), [unread, model.note].filter(Boolean).join(" "));
    refocus(had);
  }

  // A button of a row in `rows` (this list, or an agent window's).
  function act(e, rows) {
    const file = e.target.closest("[data-outbox-file]");
    if (file) { openFile(Number(file.dataset.outboxHold), file.dataset.outboxFile); return; }
    const b = e.target.closest("[data-outbox-act]");
    if (!b || b.getAttribute("aria-disabled") === "true") return;
    const id = Number(b.dataset.outboxHold);
    const act = b.dataset.outboxAct;
    const draft = () => rows.querySelector(`[data-outbox-draft="${id}"]`);
    if (act === "approve") outbox.decide(id, "approve");
    else if (act === "discard") outbox.decide(id, "discard");
    else if (act === "send-edit") outbox.decide(id, "edit", draft()?.value ?? "");
    else if (act === "edit") {
      outbox.startEdit(id);
      const box = draft();
      if (box) { box.focus(); box.setSelectionRange(box.value.length, box.value.length); }
    } else if (act === "cancel-edit") {
      outbox.cancelEdit();
      rows.querySelector(`[data-outbox-hold="${id}"][data-outbox-act="edit"]`)?.focus();
    } else if (act === "ask-discard") {
      outbox.askDiscard(id);
      rows.querySelector(`[data-outbox-hold="${id}"][data-outbox-act="keep"]`)?.focus();
    } else if (act === "keep") {
      outbox.keep();
      rows.querySelector(`[data-outbox-hold="${id}"][data-outbox-act="ask-discard"]`)?.focus();
    }
  }
  function typed(e) {
    const box = e.target.closest("[data-outbox-draft]");
    if (box) outbox.draft(Number(box.dataset.outboxDraft), box.value);
  }
  section.addEventListener("click", (e) => act(e, list));
  section.addEventListener("input", typed);
  outboxAgentRows = {
    // The agent's rows, oldest first, or a line that nothing waits.
    html(agentId) {
      const model = outbox.describe();
      const holds = model.holds.filter(h => h.agent_principal === agentId);
      const status = model.status === "error" ? `<p class="obxstatus" role="status">Could not read your Outbox; it is read again shortly.</p>` : "";
      return status + (holds.length
        ? `<ul class="obxitems obxlist" aria-label="Its messages waiting for your approval">${holds.map(h => rowHtml(h, model, "aw")).join("")}</ul>`
        : `<ul class="obxitems"><li class="obxempty">Nothing of it waits for your approval.</li></ul>`) +
        (model.note ? `<p class="obxstatus" role="status">${esc(model.note)}</p>` : "");
    },
    bind(box) {
      box.addEventListener("click", (e) => { if (e.target.closest("[data-outbox-act], [data-outbox-file]")) act(e, box); });
      box.addEventListener("input", typed);
    },
  };

  async function openFile(holdId, fileId) {
    const h = outbox.describe().holds.find(x => x.id === holdId);
    const a = h?.attachments?.find(x => x.id === fileId);
    if (!a) return;
    await openAttachment(state.room, a, outbox.fileNotOpened(a), (_, id, mime) => outbox.fileBlob(holdId, id, mime));
  }

  // Building › Coworker is on screen.
  function outboxDeskOpen() {
    return state.tab === "people" && state.buildingTab === "coworker";
  }
  // The notice "Outbox: @agent waits" opens the section.
  async function open() {
    closeNotifPanel();
    await openCoworkerDesk();
    outbox.load().then(() => {
      if (section.classList.contains("hidden")) outbox.say("Nothing waits for your approval now: it was decided elsewhere or it expired.");
      if (section.classList.contains("hidden")) return;
      section.scrollIntoView({ block: "start" });
      $("obxTitle").focus({ preventScroll: true });
    });
  }
  document.addEventListener("click", (e) => { if (e.target.closest("[data-outbox-open]")) open(); });

  document.addEventListener("loca-outbox", (e) => { if (e.detail.what !== "lines") paint(); });
  // Nothing of the last person's count is said again.
  document.addEventListener("loca-building-cleared", () => { told.textContent = ""; lastCount = null; });
  const shown = () => outbox.setShown(!section.classList.contains("hidden") && outboxDeskOpen());
  document.addEventListener("loca-view", shown);
  // Another People tab: after it is chosen.
  document.addEventListener("loca-building-tab-left", () => queueMicrotask(shown));
  paint();
})();

// The approver's notice carries the way to the Outbox (personemail.js), while
// there is a tab to open.
function outboxNoticeHtml() {
  if (!coworkerTabShown()) return "";
  return `<button type="button" class="btn primary notifaction" data-outbox-open>Open your Outbox</button>`;
}
