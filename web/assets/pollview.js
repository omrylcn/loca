"use strict";
// What a poll looks like on the page: the bar above the chat, the card in its message's place, the sidebar mark and the open dialog.
//
// polls.js holds the polls; this file draws them again on each `loca-polls`
// event. The bar sits where the personal pinned message sits, above it, and
// shows while the loca on screen has an open poll: one the reader has not
// voted in asks for a vote (Vote opens its choices in the bar); once all
// are voted in, it is one slim line, until the poll closes. The card takes
// the place of a `poll` message's words: one click votes in a one-choice
// poll; a several-choice poll is ticked, then sent with Vote. A named poll
// shows who chose each option, and who added one; an anonymous one only
// counts. While a poll is open, whoever has not added an option yet may add
// one under its options (the server's sentence shows on a refusal). Close is shown
// to the opener, the loca's Operator and the ranks; the server decides.
// The composer's poll button is shown where the server would let this
// person open one: the Operator and the ranks, in a loca with polls.

const pollView = (() => {
  const ICON = '<svg viewBox="0 0 24 24" width="16" height="16" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20h16"/><rect x="5" y="10" width="3" height="7" rx="1"/><rect x="10.5" y="5" width="3" height="12" rx="1"/><rect x="16" y="13" width="3" height="4" rx="1"/></svg>';
  const MARK = '<svg viewBox="0 0 24 24" width="12" height="12" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 19v-6M12 19V5M18 19v-9"/></svg>';
  const OPTIONS_MAX = 10;
  const bar = { pollId: null, expanded: false };
  let marksSig = "";
  let composing = null;      // the add field an input method is composing a word in
  let drawingHeld = false;   // a card was not drawn for that field's sake
  let pressing = false, drawAfterPress = false;   // a pointer is down; a drawing waits until it is up

  // How far away `ms` is, in the words of the poll's own line (protocol::poll span).
  function span(ms) {
    const minutes = Math.max(1, Math.ceil(ms / 60000));
    if (minutes < 60) return `${minutes} min`;
    if (minutes < 48 * 60) return `${Math.ceil(minutes / 60)} h`;
    return `${Math.ceil(minutes / (24 * 60))} days`;
  }
  function tagsHtml(poll) {
    const tags = [poll.multiple ? "Several choices" : "One choice", poll.anonymous ? "Anonymous" : "Names shown"];
    if (!polls.isOpen(poll)) tags.push(poll.closed_by ? `Closed by ${poll.closed_by}` : "Closed");
    else if (poll.closes_at) tags.push(`Closes in ${span(Number(poll.closes_at) - Date.now())}`);
    return tags.map((tag, n) => `<span class="polltag${n === 2 && !polls.isOpen(poll) ? " closed" : ""}">${esc(tag)}</span>`).join("");
  }
  function mayClose(poll) {
    return polls.takesVotes(poll) && (poll.opened_by === state.name || isLocaOperator());
  }

  // The poll's choices, counts and actions: in the feed and in the open bar.
  function cardHtml(entry) {
    const { poll, voted, mine } = entry;
    const open = polls.takesVotes(poll);
    const picked = poll.multiple ? polls.draft(poll.id) : new Set(mine);
    // An option's fill is its share of the voters (several choices: of those who chose it).
    const total = Math.max(1, Number(poll.voters || 0), ...poll.options.map(o => Number(o.count || 0)));
    const role = poll.multiple ? "checkbox" : "radio";
    const options = poll.options.map((option, i) => {
      const count = Number(option.count || 0);
      const chosen = picked.has(i);
      const names = !poll.anonymous && Array.isArray(option.voters) && option.voters.length
        ? `<div class="pollvoters" data-idx="${i}">${option.voters.map(esc).join(", ")}</div>` : "";
      return `<button type="button" class="pollopt${chosen ? " chosen" : ""}${mine.includes(i) ? " mine" : ""}" role="${role}" ` +
        `aria-checked="${chosen}" data-poll="${poll.id}" data-idx="${i}"${open ? "" : " disabled"}>` +
        `<span class="pollfill" style="width:${Math.round((count / total) * 100)}%"></span>` +
        `<span class="pollbox ${role}" aria-hidden="true"></span><span class="polltext">${esc(inlineWords(option.text))}${addedBy(poll, option)}</span>` +
        `<span class="pollcount">${count}</span></button>${names}`;
    }).join("");
    const sent = [...picked].sort().join(",") === [...mine].sort().join(",");
    const acts = [
      open && poll.multiple ? `<button type="button" class="btn primary pollsubmit" data-poll="${poll.id}"${sent ? " disabled" : ""}>${voted ? "Change vote" : "Vote"}</button>` : "",
      open && voted ? `<button type="button" class="btn pollwithdraw" data-poll="${poll.id}">Take back</button>` : "",
      mayClose(poll) ? `<button type="button" class="btn pollclose" data-poll="${poll.id}">Close poll</button>` : "",
    ].join("");
    const note = polls.note(poll.id);
    return `<div class="pollcard" data-poll="${poll.id}">` +
      `<div class="pollhead"><span class="pollicon">${ICON}</span><div class="pollq">${esc(inlineWords(poll.question))}</div></div>` +
      `<div class="polltags">${tagsHtml(poll)}</div>` +
      `<div class="pollopts" role="${poll.multiple ? "group" : "radiogroup"}" aria-label="${esc(inlineWords(poll.question))}">${options}</div>` +
      addHtml(entry) +
      `<div class="pollfoot"><span class="polltotal">${Number(poll.voters || 0)} voted${voted && open ? " · you voted" : ""}</span>${acts}</div>` +
      (note ? `<div class="pollnote" role="alert">${esc(note)}</div>` : "") +
      `</div>`;
  }

  // Who added an option, in a named poll only (an anonymous one names nobody).
  function addedBy(poll, option) {
    return !poll.anonymous && option.added_by ? `<span class="polladdedby">added by ${esc(option.added_by)}</span>` : "";
  }
  // The field that adds one option, for a reader who may still add one.
  function addHtml(entry) {
    if (!polls.mayAdd(entry)) return "";
    const id = Number(entry.poll.id);
    const off = polls.sending(id) ? " disabled" : "";
    return `<form class="polladdform" data-poll="${id}" novalidate>` +
      `<input class="polladdinput" type="text" maxlength="80" autocomplete="off" placeholder="Add an option" ` +
      `aria-label="Add an option to this poll" data-poll="${id}" value="${esc(polls.adding(id))}" />` +
      `<button type="submit" class="btn polladdsubmit" data-poll="${id}"${off}>Add</button></form>`;
  }

  // Draw `html` in `el` only when it changed, and give the focus back to the
  // control that had it (an option by its number, a button by its class): a
  // count that moves, or a tick, must not send a keyboard user to the top.
  // The field that adds an option keeps its caret and selection too; while an
  // input method is composing a word in it, the drawing waits for the word.
  function setHtml(el, html) {
    if (el.pollHtml === html && el.firstChild) return;
    const had = el.contains(document.activeElement) ? document.activeElement : null;
    if (had && had === composing) { drawingHeld = true; return; }
    const key = !had ? "" : had.dataset.idx !== undefined ? `.pollopt[data-idx="${Number(had.dataset.idx)}"]`
      : [...had.classList].filter(c => c.startsWith("poll")).map(c => `.${c}`).join("");
    el.pollHtml = html;
    el.innerHTML = html;
    const back = key ? el.querySelector(key) : null;
    back?.focus({ preventScroll: true });
    if (back?.matches(".polladdinput") && back.dataset.poll === had.dataset.poll) {
      back.setSelectionRange(had.selectionStart, had.selectionEnd, had.selectionDirection);
    }
  }

  // A `poll` message's row: the card in place of its words, once the poll is
  // known (a poll closed more than a day ago keeps its words).
  function drawRow(row) {
    const entry = polls.get(row.dataset.poll);
    const body = row.querySelector(".body");
    if (!entry || !body) return;
    body.classList.add("pollbody");
    setHtml(body, cardHtml(entry));
  }
  function drawCards() {
    document.querySelectorAll("#feed .row[data-poll]").forEach(drawRow);
  }
  document.addEventListener("loca-message", event => {
    const m = event.detail?.message;
    if (m?.kind !== "poll" || !m.id) return;
    const row = document.querySelector(`#feed .row[data-id="${Number(m.id)}"]`);
    if (!row) return;
    row.dataset.poll = String(m.id);
    drawRow(row);
  });

  // ---- the bar ---------------------------------------------------------
  function barEl() {
    let el = $("pollBar");
    if (el) return el;
    el = document.createElement("div");
    el.className = "pinnedbar pollbar hidden";
    el.id = "pollBar";
    el.setAttribute("role", "region");
    el.setAttribute("aria-label", "Open polls");
    $("pinnedBar").before(el);
    return el;
  }
  function drawBar() {
    const el = barEl();
    const open = state.tab === "chat" ? polls.here({ open: true }) : [];
    const waiting = open.filter(entry => !entry.voted);
    const list = waiting.length ? waiting : open;
    if (!list.length) {
      el.classList.add("hidden");
      bar.pollId = null;
      bar.expanded = false;
      return;
    }
    let at = list.findIndex(entry => Number(entry.poll.id) === Number(bar.pollId));
    if (at < 0) { at = 0; bar.expanded = false; }
    const entry = list[at];
    bar.pollId = entry.poll.id;
    const slim = !waiting.length && !bar.expanded;
    el.classList.remove("hidden");
    el.classList.toggle("slim", slim);
    el.classList.toggle("expanded", bar.expanded);
    const several = list.length > 1;
    const nav = several
      ? `<button type="button" class="pollprev" aria-label="Previous poll">‹</button><span class="pollat">${at + 1} of ${list.length}</span>` +
        `<button type="button" class="pollnext" aria-label="Next poll">›</button>` : "";
    const count = `${Number(entry.poll.voters || 0)} voted`;
    const meta = waiting.length
      ? [several ? `${list.length} open polls` : "Poll", `by ${entry.poll.opened_by}`, count]
      : ["You voted", count];
    const action = bar.expanded
      ? `<button type="button" class="btn pollfold">Hide</button>`
      : waiting.length
        ? `<button type="button" class="btn primary pollvote">Vote</button>`
        : `<button type="button" class="btn pollshow">Results</button>`;
    setHtml(el, `<span class="pinmark pollmarkicon">${ICON}</span>` +
      `<div class="pincontent pollbarcontent"><div class="pinmeta">${meta.map(esc).join(" · ")}</div>` +
      `<div class="pintext">${esc(inlineWords(entry.poll.question))}</div></div>` +
      `<div class="pinactions">${nav}<button type="button" class="pollgoto" aria-label="Show the poll in the chat">source ↳</button>${action}</div>` +
      (bar.expanded ? `<div class="pollbarcard">${cardHtml(entry)}</div>` : ""));
  }
  function step(by) {
    const open = polls.here({ open: true });
    const waiting = open.filter(entry => !entry.voted);
    const list = waiting.length ? waiting : open;
    const at = list.findIndex(entry => Number(entry.poll.id) === Number(bar.pollId));
    bar.pollId = list[(Math.max(0, at) + by + list.length) % list.length]?.poll.id ?? null;
    bar.expanded = false;
    drawBar();
  }

  // ---- the sidebar's mark ------------------------------------------------
  // Beside a loca's name in the list (state.js renderRooms) while it holds
  // an open poll this reader has not voted in. Apart from the unread count.
  function markHtml(room) {
    if (!polls.waitsInLoca(room)) return "";
    return `<span class="pollmark" title="An open poll you have not voted in" aria-label="open poll to vote in">${MARK}</span>`;
  }
  function drawMarks() {
    const sig = (state.rooms || []).filter(rm => polls.waitsInLoca(rm.room)).map(rm => rm.room).join("|");
    if (sig === marksSig) return;
    marksSig = sig;
    renderRooms();
  }

  // ---- opening a poll ----------------------------------------------------
  // Where the server would let this person open one: the Operator and the
  // ranks (isLocaOperator), in a loca that has polls and is open.
  function mayOpenHere() {
    return !!state.room && polls.hasPolls(state.room) && !mentatRoomHere()
      && !state.settings?.archived && isLocaOperator();
  }
  function openButton() {
    let button = $("pollOpenBtn");
    if (button) return button;
    button = document.createElement("button");
    button.type = "button";
    button.className = "ctl tool hidden";
    button.id = "pollOpenBtn";
    button.setAttribute("aria-label", "Open a poll");
    button.setAttribute("aria-haspopup", "dialog");
    button.dataset.tip = "Poll";
    button.dataset.tipDetail = "Ask everyone at the table a question with options to vote on.";
    button.innerHTML = ICON;
    button.addEventListener("click", openDialog);
    document.querySelector("#composer .composertools")?.prepend(button);
    return button;
  }
  function drawOpenButton() {
    openButton().classList.toggle("hidden", !mayOpenHere());
  }

  let dialogRoom = null;   // the loca the open dialog is for
  function dialogEl() {
    let el = $("pollDialog");
    if (el) return el;
    el = document.createElement("div");
    el.className = "extoverlay hidden";
    el.id = "pollDialog";
    el.setAttribute("role", "dialog");
    el.setAttribute("aria-modal", "true");
    el.setAttribute("aria-labelledby", "pollDialogTitle");
    el.innerHTML = `<button class="extbackdrop" type="button" aria-label="Close" tabindex="-1" data-poll-dismiss></button>
      <form class="extcard calldialog polldialog" id="pollForm" novalidate>
        <div class="cdhead"><h2 id="pollDialogTitle">Open a poll</h2><button type="button" class="cdclose" aria-label="Close" data-poll-dismiss>×</button></div>
        <div class="cdbody pollform">
          <label class="pollfield"><span class="pollfieldname">Question</span><input id="pollQuestion" type="text" autocomplete="off" placeholder="What do you want to ask?" /></label>
          <fieldset class="pollfield"><legend class="pollfieldname">Options</legend><div id="pollOptions"></div>
            <button type="button" class="btn polladd" id="pollAddOption">Add option</button></fieldset>
          <label class="pollcheck"><input type="checkbox" id="pollMultiple" /> Allow several choices</label>
          <label class="pollcheck"><input type="checkbox" id="pollAnonymous" /> Anonymous: nobody sees who chose what</label>
          <label class="pollfield"><span class="pollfieldname">Closes</span><select id="pollCloses">
            <option value="">When someone closes it</option><option value="60">In 1 hour</option><option value="240">In 4 hours</option>
            <option value="1440">In 1 day</option><option value="4320">In 3 days</option><option value="10080">In 1 week</option></select></label>
        </div>
        <div class="cdfoot"><span class="pollerror" id="pollError" role="alert"></span>
          <button type="button" class="btn" data-poll-dismiss>Cancel</button>
          <button type="submit" class="btn primary" id="pollSubmit">Open poll</button></div>
      </form>`;
    document.body.append(el);
    el.addEventListener("click", event => {
      if (event.target.closest("[data-poll-dismiss]")) closeDialog();
      else if (event.target.closest("#pollAddOption")) addOption();
      else if (event.target.closest(".polloptremove")) removeOption(event.target.closest(".polloptrow"));
    });
    el.addEventListener("keydown", event => {
      if (event.key === "Escape") { event.preventDefault(); closeDialog(); }
    });
    el.querySelector("#pollForm").addEventListener("submit", event => { event.preventDefault(); submit(); });
    return el;
  }
  function optionRows() { return [...$("pollOptions").querySelectorAll(".polloptrow")]; }
  function numberOptions() {
    const rows = optionRows();
    rows.forEach((row, n) => {
      const input = row.querySelector(".polloptinput");
      input.placeholder = `Option ${n + 1}`;
      input.setAttribute("aria-label", `Option ${n + 1}`);
      row.querySelector(".polloptremove").setAttribute("aria-label", `Remove option ${n + 1}`);
      row.querySelector(".polloptremove").classList.toggle("hidden", rows.length <= 2);
    });
    $("pollAddOption").classList.toggle("hidden", rows.length >= OPTIONS_MAX);
  }
  function addOption(focus = true) {
    if (optionRows().length >= OPTIONS_MAX) return;
    const row = document.createElement("div");
    row.className = "polloptrow";
    row.innerHTML = `<input class="polloptinput" type="text" autocomplete="off" /><button type="button" class="polloptremove">×</button>`;
    $("pollOptions").append(row);
    numberOptions();
    if (focus) row.querySelector("input").focus();
  }
  function removeOption(row) {
    if (!row || optionRows().length <= 2) return;
    row.remove();
    numberOptions();
  }
  function openDialog() {
    dialogEl();
    $("pollQuestion").value = "";
    $("pollOptions").innerHTML = "";
    addOption(false);
    addOption(false);
    $("pollMultiple").checked = false;
    $("pollAnonymous").checked = false;
    $("pollCloses").value = "";
    $("pollError").textContent = "";
    $("pollSubmit").disabled = false;
    dialogRoom = state.room;
    $("pollDialogTitle").textContent = `Open a poll in ${locaName(dialogRoom)}`;
    openExtDialog("pollDialog", "pollQuestion");
  }
  function closeDialog() {
    // Nothing to close while it was never opened (the page calls this on every sign-out).
    if (!$("pollDialog") || $("pollDialog").classList.contains("hidden")) return;
    closeExtDialog("pollDialog");
  }
  // What the form asks, or why it cannot be sent (the server's bounds).
  function asked() {
    const question = $("pollQuestion").value.trim();
    const options = optionRows().map(row => row.querySelector("input").value.trim()).filter(Boolean);
    if (!question) return "Write the question.";
    if ([...question].length > 200) return "A question is at most 200 characters.";
    if (options.length < 2) return "Give at least two options.";
    if (options.some(o => [...o].length > 80)) return "An option is at most 80 characters.";
    if (new Set(options.map(o => o.toLowerCase())).size !== options.length) return "Two options say the same.";
    const minutes = Number($("pollCloses").value || 0);
    return {
      question, options, multiple: $("pollMultiple").checked, anonymous: $("pollAnonymous").checked,
      ...(minutes ? { closes_at: Date.now() + minutes * 60000 } : {}),
    };
  }
  async function submit() {
    const body = asked();
    if (typeof body === "string") { $("pollError").textContent = body; return; }
    $("pollError").textContent = "";
    $("pollSubmit").disabled = true;
    const why = await polls.open(dialogRoom, body);
    $("pollSubmit").disabled = false;
    if (why) { $("pollError").textContent = why; return; }
    closeDialog();
  }

  // A vote from the open bar folds it once the vote is taken; refused, the
  // bar stays open with the server's sentence under its card.
  async function voteFrom(target, id, choices) {
    const inBar = !!target.closest("#pollBar");
    const why = await polls.vote(id, choices);
    if (inBar && !why) { bar.expanded = false; drawBar(); }
  }

  // ---- what a click does ---------------------------------------------------
  document.addEventListener("click", event => {
    const target = event.target.closest(".pollopt, .pollsubmit, .pollwithdraw, .pollclose, #pollBar button");
    if (!target || target.disabled) return;
    const id = Number(target.dataset.poll || bar.pollId);
    const entry = polls.get(id);
    if (target.classList.contains("pollopt")) {
      if (!entry || !polls.isOpen(entry.poll)) return;
      const index = Number(target.dataset.idx);
      if (entry.poll.multiple) { polls.toggleDraft(id, index); return; }
      if (entry.voted && entry.mine.length === 1 && entry.mine[0] === index) return;
      voteFrom(target, id, [index]);
    } else if (target.classList.contains("pollsubmit")) {
      voteFrom(target, id, [...polls.draft(id)].sort((a, b) => a - b));
    } else if (target.classList.contains("pollwithdraw")) {
      polls.vote(id, []);
    } else if (target.classList.contains("pollclose")) {
      polls.close(id);
    } else if (target.classList.contains("pollvote") || target.classList.contains("pollshow")) {
      bar.expanded = true; drawBar();
    } else if (target.classList.contains("pollfold")) {
      bar.expanded = false; drawBar();
    } else if (target.classList.contains("pollnext")) {
      step(1);
    } else if (target.classList.contains("pollprev")) {
      step(-1);
    } else if (target.classList.contains("pollgoto")) {
      gotoMsg(bar.pollId);
    }
  });

  // ---- adding an option ----------------------------------------------------
  document.addEventListener("input", event => {
    const input = event.target.closest?.(".polladdinput");
    if (input) polls.setAdding(input.dataset.poll, input.value);
  });
  document.addEventListener("submit", async event => {
    const form = event.target.closest?.(".polladdform");
    if (!form) return;
    event.preventDefault();
    const input = form.querySelector(".polladdinput");
    const text = input.value.trim();
    if (!text) { input.focus(); return; }
    const id = Number(form.dataset.poll);
    await polls.addOption(id, text);
    // Refused, sent from the button's own focus: back to the words.
    if (document.activeElement === document.body) document.querySelector(`.polladdinput[data-poll="${id}"]`)?.focus({ preventScroll: true });
  });
  document.addEventListener("compositionstart", event => { composing = event.target.closest?.(".polladdinput") || null; });
  document.addEventListener("compositionend", event => {
    if (event.target !== composing) return;
    composing = null;
    polls.setAdding(event.target.dataset.poll, event.target.value);
    if (!drawingHeld) return;
    drawingHeld = false;
    // A press on Add ends the word too: its button must still be there when
    // the press becomes a click.
    if (pressing) drawAfterPress = true; else drawAll();
  });
  document.addEventListener("pointerdown", () => { pressing = true; }, true);
  for (const kind of ["pointerup", "pointercancel"]) document.addEventListener(kind, () => {
    pressing = false;
    if (drawAfterPress) { drawAfterPress = false; setTimeout(drawAll); }
  }, true);

  function drawAll() {
    drawCards();
    drawBar();
    drawMarks();
    drawOpenButton();
  }
  document.addEventListener("loca-polls", drawAll);
  document.addEventListener("loca-settings", drawAll);
  // The dialog is for the loca it was opened in, and for the person who opened it.
  document.addEventListener("loca-view", () => { if (state.room !== dialogRoom) closeDialog(); drawBar(); drawOpenButton(); });
  document.addEventListener("loca-building-cleared", closeDialog);
  for (const kind of ["loca-rooms", "loca-members", "loca-history"]) document.addEventListener(kind, drawOpenButton);
  barEl();
  openButton();

  return { markHtml, openDialog, closeDialog };
})();
