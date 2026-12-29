"use strict";
// The Leaderboard tab as drawn: a card per board with its rules and ranked table, each row's attempts, the submit and rules forms.
//
// leaderboard.js holds the boards; this file draws them again on each
// `loca-leaderboard` event, and only the cards that changed. What someone has
// under way on a card (an attempt being typed, a row opened, a question to
// answer) is kept here between draws; nothing is drawn while a pointer is down
// or an input method is composing. New leaderboard and Edit rules open the
// rules form, a dialog apart from the list (like the routine form), so nothing
// that changes there takes away what is being typed. A change sends only what
// was changed; a refused save says the server's sentence and keeps every field.

const leaderboardView = (() => {
  const ui = new Map();      // board id -> what is under way on its card
  let uiRoom = null;
  let composing = false, pressing = false, held = false;
  const CHEVRON = '<svg class="lbchev" viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg>';
  const CROSS = '<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>';
  const TAKERS = { everyone: "Everyone seated here", agents: "Agents only", people: "People only", named: "Named members" };

  function under(id) {
    if (!ui.has(id)) ui.set(id, { open: new Set(), taking: false, values: [], note: "", asking: false, said: "" });
    return ui.get(id);
  }

  // ---- words ---------------------------------------------------------------
  // Every digit that was submitted: rounded, two places would look alike. A
  // number too small or too large to read takes an exponent.
  function number(value) {
    const n = Number(value);
    const readable = n === 0 || (Math.abs(n) >= 1e-6 && Math.abs(n) < 1e15);
    return readable ? n.toLocaleString("en-GB", { maximumSignificantDigits: 15 }) : n.toExponential().replace("e+", "e");
  }
  // The number typed in a field, or NaN: digits with a point, or an exponent.
  function typed(text) {
    return /^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(text) ? Number(text) : NaN;
  }
  function valueText(value, metric) {
    return `${number(value)}${metric.unit ? (metric.unit === "%" ? "%" : ` ${metric.unit}`) : ""}`;
  }
  function when(ts) {
    const day = dayInLine(ts);
    if (day === "today" || day === "yesterday") return `${day} ${fmtTime(ts)}`;
    return new Date(Number(ts)).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  }
  function rulesText(board) {
    const metrics = board.metrics.map((m, n) => `${n ? "then " : ""}${m.name}${m.unit ? ` (${m.unit})` : ""}, ${m.better} is better`);
    const named = board.takers === "named"
      ? `: ${board.named.map(id => leaderboards.person(id)?.name || "someone who left").join(", ")}` : "";
    const limit = board.attempt_limit ? ` · at most ${board.attempt_limit} attempt${board.attempt_limit === 1 ? "" : "s"} each` : "";
    return { ranked: `Ranked by ${metrics.join("; ")}.`, who: `${TAKERS[board.takers] || ""}${named}${limit}` };
  }

  // ---- a card --------------------------------------------------------------
  function button(board, act, label, { cls = "", say = `${label}: ${board.title}`, more = "" } = {}) {
    const off = leaderboards.sending(board.id) ? " disabled" : "";
    return `<button type="button" class="btn${cls ? ` ${cls}` : ""}" data-lb-act="${act}" data-lb-id="${board.id}" aria-label="${esc(say)}"${more}${off}>${label}</button>`;
  }
  function whoHtml(attempt) {
    const kind = attempt.kind === "agent" ? "Agent" : "Person";
    return `${personRefHtml(attempt.by, attempt.name, `@${esc(attempt.name)}`)} <span class="lbkind">${kind}</span>`;
  }
  function historyHtml(board, by, cols) {
    leaderboards.history(board.id); // read again only when the board moved past what is held
    const all = leaderboards.attemptsOf(board.id);
    const mine = (all || []).filter(a => a.by === by);
    const failed = leaderboards.unread(board.id);
    const said = failed ? `<li class="lbhnone">Could not read the attempts. ${esc(failed)} ${button(board, "history", "Try again")}</li>`
      : all ? "" : `<li class="lbhnone">Loading…</li>`;
    const rows = said + mine.map(a => {
      const values = a.values.map((v, n) => valueText(v, board.metrics[n] || {})).join(" · ");
      const out = leaderboards.mayWithdraw(a)
        ? `<button type="button" class="btn quiet" data-lb-act="withdraw" data-lb-id="${board.id}" data-lb-attempt="${a.id}" aria-label="${a.by === leaderboards.me() ? "Withdraw" : "Remove"} the attempt of ${esc(when(a.at))}">${a.by === leaderboards.me() ? "Withdraw" : "Remove"}</button>` : "";
      return `<li><span class="lbhvals">${esc(values)}</span><span class="lbhwhen">${esc(when(a.at))}</span>${out}` +
        `${a.note ? `<span class="lbhnote" dir="auto">${esc(a.note)}</span>` : ""}</li>`;
    }).join("");
    return `<tr class="lbhist"><td colspan="${cols}"><ol class="lbhlist" aria-label="Attempts">${rows}</ol></td></tr>`;
  }
  function tableHtml(board) {
    const at = under(board.id);
    if (!board.standings.length) return `<p class="lbnone">No attempts yet.</p>`;
    const cols = board.metrics.length + 4;
    const head = `<tr><th scope="col" class="lbrank">#</th><th scope="col">Participant</th>` +
      board.metrics.map(m => `<th scope="col" class="lbnum">${esc(m.name)}${m.unit ? ` <span class="lbunit">${esc(m.unit)}</span>` : ""}</th>`).join("") +
      `<th scope="col" class="lbnum lbtries">Tries</th><th scope="col" class="lbwhen">Best</th></tr>`;
    const body = board.standings.map(s => {
      const open = at.open.has(s.best.by);
      const row = `<tr class="lbrow${open ? " open" : ""}${s.best.by === leaderboards.me() ? " mine" : ""}">` +
        `<td class="lbrank">${s.rank}</td>` +
        `<td class="lbwho"><button type="button" class="lbexpand" data-lb-act="row" data-lb-id="${board.id}" data-lb-by="${esc(s.best.by)}" aria-expanded="${open}" aria-label="Attempts of ${esc(s.best.name)}">${CHEVRON}</button>${whoHtml(s.best)}</td>` +
        s.best.values.map((v, n) => `<td class="lbnum">${esc(valueText(v, board.metrics[n] || {}))}</td>`).join("") +
        `<td class="lbnum lbtries">${s.attempts}</td><td class="lbwhen">${esc(when(s.best.at))}</td></tr>`;
      return row + (open ? historyHtml(board, s.best.by, cols) : "");
    }).join("");
    return `<div class="lbscroll"><table class="lbtable" aria-label="Table of ${esc(board.title)}"><thead>${head}</thead><tbody>${body}</tbody></table></div>`;
  }
  function submitHtml(board) {
    const at = under(board.id);
    const fields = board.metrics.map((m, n) => `<label class="lbfield"><span>${esc(m.name)}${m.unit ? ` (${esc(m.unit)})` : ""}</span>` +
      `<input type="text" inputmode="decimal" autocomplete="off" data-lb-value="${n}" value="${esc(at.values[n] ?? "")}" /></label>`).join("");
    return `<form class="lbsubmit" data-lb-form="${board.id}" novalidate><div class="lbvalues">${fields}</div>` +
      `<label class="lbfield lbnotefield"><span>How it was measured (optional)</span><input type="text" autocomplete="off" data-lb-note placeholder="Test command, commit, short output" value="${esc(at.note)}" /></label>` +
      `<div class="lbformfoot">${button(board, "cancel", "Cancel", { say: "Cancel" })}<button type="submit" class="btn primary">Submit attempt</button></div></form>`;
  }
  function footHtml(board) {
    const at = under(board.id);
    if (at.asking) {
      return `<div class="lbfoot lbask"><span class="lbquestion">Delete this leaderboard? Its attempts go with it.</span>` +
        `${button(board, "keep", "Cancel", { say: "Cancel" })}${button(board, "delete", "Delete", { cls: "danger" })}</div>`;
    }
    const take = leaderboards.mayTake(board) && !at.taking ? button(board, "take", "Submit an attempt", { cls: "primary" }) : "";
    const manage = leaderboards.mayManage()
      ? `<span class="lbmanage">${button(board, "edit", "Edit rules")}${button(board, board.open ? "close" : "reopen", board.open ? "Close" : "Reopen")}` +
        `${button(board, "ask", "Delete", { cls: "danger" })}</span>` : "";
    return take || manage ? `<div class="lbfoot">${take}${manage}</div>` : "";
  }
  function cardHtml(board) {
    const at = under(board.id);
    const rules = rulesText(board);
    return `<div class="lbhead"><h3 class="lbtitle" id="lbTitle${board.id}" tabindex="-1" dir="auto">${esc(board.title)}</h3>` +
      `<span class="lbstate ${board.open ? "open" : "closed"}">${board.open ? "Open" : "Closed"}</span></div>` +
      (board.description ? `<p class="lbdesc" dir="auto">${esc(board.description)}</p>` : "") +
      `<p class="lbrules">${esc(rules.ranked)}</p><p class="lbrules lbwhoruns">${esc(rules.who)}</p>` +
      tableHtml(board) + (at.taking && leaderboards.mayTake(board) ? submitHtml(board) : "") + footHtml(board) +
      (at.said ? `<p class="lbsaid" role="alert">${esc(at.said)}</p>` : "");
  }

  // ---- the panel -------------------------------------------------------------
  function panel() {
    let el = $("leaderboardPanel");
    if (el) return el;
    el = document.createElement("div");
    el.className = "notes hidden";
    el.id = "leaderboardPanel";
    el.innerHTML = `<div class="lbintrorow"><p class="lbintro">Attempts at one piece of work, each with the results its submitter reports, ranked by the board's metrics.</p>
        <button type="button" id="leaderboardNew" class="lbnew hidden">New leaderboard</button></div>
      <p class="lbsaid hidden" id="leaderboardError" role="alert"></p>
      <p class="lbempty hidden" id="leaderboardEmpty"></p>
      <div id="leaderboardList" role="list" aria-label="Leaderboards"></div>
      <span class="lbspoken" id="leaderboardSpoken" role="status"></span>`;
    $("vaultPanel").after(el);
    el.addEventListener("click", pressed);
    el.addEventListener("submit", event => {
      const form = event.target.closest("[data-lb-form]");
      if (!form) return;
      event.preventDefault();
      submit(Number(form.dataset.lbForm), form);
    });
    el.addEventListener("input", event => {
      const form = event.target.closest("[data-lb-form]");
      if (!form) return;
      const at = under(Number(form.dataset.lbForm));
      if (event.target.dataset.lbValue !== undefined) at.values[Number(event.target.dataset.lbValue)] = pointed(event);
      if (event.target.matches("[data-lb-note]")) at.note = event.target.value;
    });
    el.addEventListener("compositionstart", () => { composing = true; });
    el.addEventListener("compositionend", () => { composing = false; release(); });
    return el;
  }
  // In some languages a phone's decimal key writes a comma: the field shows
  // the point it stands for, so what is sent is what is seen. One pasted
  // ("1,234") may group thousands: it stays, and is refused on submit.
  function pointed({ target: field, inputType = "" }) {
    const caret = field.selectionStart;
    if (field.value[caret - 1] === "," && inputType.startsWith("insert") && !inputType.startsWith("insertFrom")) {
      field.value = `${field.value.slice(0, caret - 1)}.${field.value.slice(caret)}`;
      field.setSelectionRange(caret, caret);
    }
    return field.value;
  }
  function control(id, act) { return $("leaderboardList").querySelector(`[data-lb-act="${act}"][data-lb-id="${id}"]`); }
  function focusOn(id, act) { (control(id, act) || $(`lbTitle${id}`))?.focus({ preventScroll: true }); }

  function drawCards(list) {
    const box = $("leaderboardList");
    const focus = heldFocus(box);
    const cards = new Map([...box.children].map(card => [Number(card.dataset.board), card]));
    const wanted = list.map(board => {
      let card = cards.get(board.id);
      if (!card) {
        card = document.createElement("article");
        card.className = "lbcard";
        card.dataset.board = String(board.id);
        card.setAttribute("role", "listitem");
        card.setAttribute("aria-labelledby", `lbTitle${board.id}`);
      }
      cards.delete(board.id);
      card.classList.toggle("closed", !board.open);
      const html = cardHtml(board);
      if (card.drawnAs !== html) { card.drawnAs = html; card.innerHTML = html; }
      return card;
    });
    for (const [id, card] of cards) { card.remove(); ui.delete(id); }
    wanted.forEach((card, n) => { if (box.children[n] !== card) box.insertBefore(card, box.children[n] || null); });
    if (focus && !box.contains(document.activeElement)) giveFocusBack(box, focus);
  }
  function draw() {
    const el = panel();
    if (uiRoom !== state.room) { ui.clear(); uiRoom = state.room; }
    if (el.classList.contains("hidden")) return;
    if (composing || pressing) { held = true; return; }
    const { status, error } = leaderboards.status();
    const list = leaderboards.list();
    $("leaderboardNew").classList.toggle("hidden", !leaderboards.mayManage());
    const failed = $("leaderboardError");
    failed.classList.toggle("hidden", !error);
    const sentence = error ? `Could not read the leaderboards. ${error}` : "";
    if (failed.dataset.said !== sentence) {
      failed.dataset.said = sentence;
      failed.innerHTML = error ? `${esc(sentence)} <button type="button" class="btn" data-lb-act="reload">Try again</button>` : "";
    }
    const empty = $("leaderboardEmpty");
    empty.classList.toggle("hidden", !!list.length || status === "failed");
    empty.textContent = status === "ready" ? "No leaderboards here yet." : "Loading…";
    drawCards(list);
  }
  function release() {
    if (!held || composing || pressing) return;
    held = false;
    draw();
  }

  // ---- what a press does -------------------------------------------------------
  function spoken(text) { $("leaderboardSpoken").textContent = text; }
  // One change of a board: `ask` sends it; a refusal stays on its card.
  async function change(id, ask, after) {
    if (leaderboards.sending(id)) return undefined;
    const [room, at] = [state.room, under(id)];
    at.said = "";
    const why = await ask();
    if (state.room !== room) return undefined;
    if (!why) after?.(at);
    at.said = why || "";
    draw();
    return why;
  }
  async function submit(id, form) {
    const board = leaderboards.get(id);
    const at = under(id);
    if (!board) return;
    const values = board.metrics.map((_, n) => String(at.values[n] ?? "").trim());
    const missing = values.findIndex(v => !Number.isFinite(typed(v)));
    if (missing >= 0) {
      at.said = `Give a number for ${board.metrics[missing].name}${values[missing] ? ", like 97.1" : ""}.`;
      draw();
      $("leaderboardList").querySelector(`[data-lb-form="${id}"] [data-lb-value="${missing}"]`)?.focus();
      return;
    }
    const note = at.note.trim();
    if ([...note].length > 500) { at.said = "A note is at most 500 characters."; draw(); return; }
    const asked = { values: values.map(Number), ...(note ? { note } : {}) };
    const why = await change(id, () => leaderboards.submit(id, asked), () => Object.assign(at, { taking: false, values: [], note: "" }));
    if (why === "") { spoken(`Attempt submitted: ${board.title}`); focusOn(id, "take"); }
    else if (why) form.querySelector("button[type=submit]")?.focus();
  }
  async function pressed(event) {
    if (event.target.closest("#leaderboardNew")) { rulesForm.open(null); return; }
    const target = event.target.closest("[data-lb-act]");
    if (!target || target.disabled) return;
    const act = target.dataset.lbAct;
    if (act === "reload") { leaderboards.load(); return; }
    const id = Number(target.dataset.lbId);
    const board = leaderboards.get(id);
    if (!board) return;
    const at = under(id);
    if (act === "row") {
      const by = target.dataset.lbBy;
      if (at.open.has(by)) at.open.delete(by);
      else { at.open.add(by); leaderboards.history(id, true); }
      draw();
      $("leaderboardList").querySelector(`[data-lb-act="row"][data-lb-id="${id}"][data-lb-by="${CSS.escape(by)}"]`)?.focus();
    } else if (act === "history") { leaderboards.history(id, true); draw(); focusOn(id, act); }
    else if (act === "take") {
      at.taking = true; at.said = ""; draw();
      $("leaderboardList").querySelector(`[data-lb-form="${id}"] [data-lb-value="0"]`)?.focus();
    } else if (act === "cancel") { Object.assign(at, { taking: false, said: "" }); draw(); focusOn(id, "take"); }
    else if (act === "withdraw") {
      const why = await change(id, () => leaderboards.withdraw(id, Number(target.dataset.lbAttempt)));
      if (why === "") { spoken(`Attempt withdrawn: ${board.title}`); leaderboards.history(id); }
    } else if (act === "edit") rulesForm.open(board);
    else if (act === "close" || act === "reopen") {
      await change(id, () => leaderboards.edit(id, { open: act === "reopen" }));
      focusOn(id, act === "close" ? "reopen" : "close");
    } else if (act === "ask") { at.asking = true; at.said = ""; draw(); focusOn(id, "keep"); }
    else if (act === "keep") { at.asking = false; draw(); focusOn(id, "ask"); }
    else if (act === "delete") {
      const why = await change(id, () => leaderboards.remove(id));
      if (why === "") { spoken(`Deleted: ${board.title}`); $("leaderboardNew").focus({ preventScroll: true }); }
    }
  }

  // ---- the rules form ----------------------------------------------------------
  const rulesForm = (() => {
    let from = null;  // the board being changed; null: a new one
    let room = null;
    let locked = false;
    let opening = null; // the loca whose list is being read for a form about to open

    function box() {
      let el = $("leaderboardDialog");
      if (el) return el;
      el = document.createElement("div");
      el.className = "extoverlay hidden";
      el.id = "leaderboardDialog";
      el.setAttribute("role", "dialog");
      el.setAttribute("aria-modal", "true");
      el.setAttribute("aria-labelledby", "lbDialogTitle");
      el.innerHTML = `<button class="extbackdrop" type="button" aria-label="Close" tabindex="-1"></button>
        <form class="extcard calldialog lbdialog" id="lbRules" novalidate>
          <div class="cdhead"><h2 id="lbDialogTitle"></h2><button type="button" class="cdclose" aria-label="Close" data-lb-dismiss>${CROSS}</button></div>
          <div class="cdbody lbform">
            <label class="lbfield"><span>What is attempted</span><input id="lbTitleInput" type="text" autocomplete="off" maxlength="80" placeholder="Fund return calculation accuracy" /></label>
            <label class="lbfield"><span>Description (optional)</span><textarea id="lbDescInput" rows="2" maxlength="500" placeholder="The reference set, how to run the tests"></textarea></label>
            <fieldset class="lbfield"><legend>Metrics: the first ranks, the next break ties</legend>
              <p class="lbformnote hidden" id="lbLocked">This leaderboard has attempts: its metrics may be renamed, but not added, removed, turned or given another unit.</p>
              <div id="lbMetrics"></div>
              <button type="button" class="btn quiet" id="lbAddMetric">Add a metric</button></fieldset>
            <label class="lbfield"><span>Who may take part</span><select id="lbTakers">${Object.entries(TAKERS).map(([k, v]) => `<option value="${k}">${v}</option>`).join("")}</select></label>
            <fieldset class="lbfield hidden" id="lbNamedBox"><legend>Members who may take part</legend><div id="lbNamed"></div></fieldset>
            <label class="lbfield lblimit"><span>Attempts each (optional)</span><input id="lbLimit" type="number" min="1" max="1000" step="1" inputmode="numeric" placeholder="No limit" /></label>
          </div>
          <div class="cdfoot"><span class="lbsaid" id="lbRulesError" role="alert"></span>
            <button type="button" class="btn" data-lb-dismiss>Cancel</button>
            <button type="submit" class="btn primary" id="lbRulesSave"></button></div>
        </form>`;
      document.body.append(el);
      el.addEventListener("click", event => {
        if (event.target.closest("[data-lb-dismiss]")) close();
        const drop = event.target.closest("[data-lb-drop]");
        if (drop) { const rows = metricRows(); rows.splice(Number(drop.dataset.lbDrop), 1); drawMetrics(rows); }
      });
      el.addEventListener("keydown", event => {
        if (event.key === "Escape") { event.preventDefault(); close(); }
        if (event.key === "Tab") trapExtDialogFocus("leaderboardDialog", event);
      });
      $("lbAddMetric").addEventListener("click", () => {
        drawMetrics([...metricRows(), { name: "", unit: "", better: "higher" }]);
        $("lbMetrics").querySelector(".lbmetric:last-child input")?.focus();
      });
      $("lbTakers").addEventListener("change", () => drawNamed(ticked()));
      $("lbRules").addEventListener("submit", event => { event.preventDefault(); save(); });
      return el;
    }
    function metricRows() {
      return [...$("lbMetrics").querySelectorAll(".lbmetric")].map(row => ({
        name: row.querySelector("[data-m=name]").value, unit: row.querySelector("[data-m=unit]").value, better: row.querySelector("[data-m=better]").value,
      }));
    }
    function drawMetrics(rows) {
      $("lbMetrics").innerHTML = rows.map((m, n) => `<div class="lbmetric">` +
        `<input type="text" data-m="name" autocomplete="off" maxlength="40" placeholder="${n ? "runtime" : "accuracy"}" aria-label="Metric ${n + 1} name" value="${esc(m.name)}" />` +
        `<input type="text" data-m="unit" autocomplete="off" maxlength="12" placeholder="unit" aria-label="Metric ${n + 1} unit" value="${esc(m.unit || "")}"${locked ? " disabled" : ""} />` +
        `<select data-m="better" aria-label="Metric ${n + 1}: which way is better"${locked ? " disabled" : ""}><option value="higher"${m.better === "higher" ? " selected" : ""}>Higher is better</option>` +
        `<option value="lower"${m.better === "lower" ? " selected" : ""}>Lower is better</option></select>` +
        `<button type="button" class="btn quiet lbdrop" data-lb-drop="${n}" aria-label="Remove metric ${n + 1}"${locked || rows.length < 2 ? " disabled" : ""}>${CROSS}</button></div>`).join("");
      $("lbAddMetric").classList.toggle("hidden", locked || rows.length >= 5);
    }
    function ticked() { return [...$("lbNamed").querySelectorAll("input:checked")].map(b => b.value); }
    function drawNamed(chosen) {
      const named = $("lbTakers").value === "named";
      $("lbNamedBox").classList.toggle("hidden", !named);
      if (!named) return;
      // Someone named who left stays named until they are unticked.
      const seated = leaderboards.candidates();
      const left = chosen.filter(id => !seated.some(p => p.id === id))
        .map(id => ({ id, name: leaderboards.person(id)?.name || "Someone", left: true }));
      const rows = [...seated, ...left].map(p => `<label class="lbcheck"><input type="checkbox" value="${esc(p.id)}"${chosen.includes(p.id) ? " checked" : ""} />` +
        `<span>${esc(p.name)} <small>${p.left ? "left" : p.kind === "agent" ? "Agent" : "Person"}</small></span></label>`);
      $("lbNamed").innerHTML = rows.join("") || `<p class="lbformnote">Nobody has a seat here.</p>`;
    }
    // A second press while the list is read would empty the form that opened.
    async function open(board) {
      const here = state.room;
      if (opening === here) return;
      opening = here;
      await leaderboards.load();
      if (opening === here) opening = null;
      if (state.room !== here || state.tab !== "leaderboard" || !leaderboards.mayManage()) return;
      box();
      from = board ? leaderboards.get(board.id) || board : null;
      room = here;
      locked = !!from && from.standings.length > 0;
      $("lbDialogTitle").textContent = from ? "Edit rules" : "New leaderboard";
      $("lbRulesSave").textContent = from ? "Save" : "Create leaderboard";
      $("lbRulesSave").disabled = false;
      $("lbTitleInput").value = from?.title || "";
      $("lbDescInput").value = from?.description || "";
      $("lbLocked").classList.toggle("hidden", !locked);
      drawMetrics(from ? from.metrics : [{ name: "", unit: "", better: "higher" }]);
      $("lbTakers").value = from?.takers || "everyone";
      drawNamed(from?.named || []);
      $("lbLimit").value = from?.attempt_limit || "";
      $("lbRulesError").textContent = "";
      openExtDialog("leaderboardDialog", "lbTitleInput");
    }
    function close() {
      if (!$("leaderboardDialog") || $("leaderboardDialog").classList.contains("hidden")) return;
      closeExtDialog("leaderboardDialog");
      from = null;
    }
    // What the form says, or [the sentence that keeps it from being sent, the field].
    function said() {
      const title = $("lbTitleInput").value.trim();
      if (!title) return ["Write what is attempted.", "lbTitleInput"];
      const metrics = metricRows().map(m => ({ name: m.name.trim(), ...(m.unit.trim() ? { unit: m.unit.trim() } : {}), better: m.better }));
      const blank = metrics.findIndex(m => !m.name);
      if (blank >= 0) return ["Give every metric a name.", null];
      const takers = $("lbTakers").value;
      const named = takers === "named" ? ticked() : [];
      if (takers === "named" && !named.length) return ["Choose who may take part.", "lbTakers"];
      const limit = $("lbLimit").value.trim();
      if (limit && !(Number.isInteger(Number(limit)) && Number(limit) >= 1 && Number(limit) <= 1000)) return ["Attempts each: a whole number from 1 to 1000, or empty.", "lbLimit"];
      return { title, description: $("lbDescInput").value.trim(), metrics, takers, named, attempt_limit: limit ? Number(limit) : 0 };
    }
    function changes(asked) {
      const out = {};
      if (asked.title !== from.title) out.title = asked.title;
      if (asked.description !== (from.description || "")) out.description = asked.description;
      if (JSON.stringify(asked.metrics) !== JSON.stringify(from.metrics)) out.metrics = asked.metrics;
      if (asked.takers !== from.takers || [...asked.named].sort().join() !== [...(from.named || [])].sort().join()) Object.assign(out, { takers: asked.takers, named: asked.named });
      if (asked.attempt_limit !== (from.attempt_limit || 0)) out.attempt_limit = asked.attempt_limit;
      return out;
    }
    async function save() {
      if ($("lbRulesSave").disabled) return;
      const asked = said();
      $("lbRulesError").textContent = "";
      if (Array.isArray(asked)) {
        $("lbRulesError").textContent = asked[0];
        (asked[1] ? $(asked[1]) : $("lbMetrics").querySelector("input"))?.focus();
        return;
      }
      const sent = from ? changes(asked) : { ...asked, ...(asked.description ? {} : { description: undefined }) };
      if (from && !Object.keys(sent).length) { close(); return; }
      const was = from;
      $("lbRulesSave").disabled = true;
      const why = await (from ? leaderboards.edit(from.id, sent) : leaderboards.create(sent));
      $("lbRulesSave").disabled = false;
      if (from !== was || $("leaderboardDialog").classList.contains("hidden")) return;
      if (why) { $("lbRulesError").textContent = why; if (document.activeElement === document.body) $("lbRulesSave").focus(); return; }
      close();
    }
    function leave() { if (state.room !== room || state.tab !== "leaderboard") close(); }
    document.addEventListener("loca-view", leave);
    document.addEventListener("loca-building-cleared", close);
    return { open, close };
  })();

  // The tab itself: switchTab (focus.js) says which one is on screen.
  function shown(event) {
    const here = event.detail?.tab === "leaderboard";
    panel().classList.toggle("hidden", !here);
    $("tabLeaderboard").classList.toggle("active", here);
    draw();
  }

  $("tabLeaderboard").onclick = () => switchTab("leaderboard");
  document.addEventListener("loca-view", shown);
  for (const kind of ["loca-leaderboard", "loca-members"]) document.addEventListener(kind, draw);
  // Signed out, or another account's page: nothing of the last one stays, a
  // hidden tab's cards and half-written attempts included.
  document.addEventListener("loca-building-cleared", () => {
    ui.clear();
    uiRoom = null;
    $("leaderboardList").replaceChildren();
    spoken("");
  });
  document.addEventListener("pointerdown", event => { pressing = !!event.target.closest?.("#leaderboardList"); }, true);
  for (const kind of ["pointerup", "pointercancel"]) document.addEventListener(kind, () => { pressing = false; setTimeout(release); }, true);
  panel();

  return { draw, rulesForm };
})();
