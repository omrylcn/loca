"use strict";
// The Meeting's look: the strip on a loca, the panel or its pill, the header's Start, the sidebar mark; paint() alone writes them.
//
// meeting.js says what is true (describe()); this file puts it on the page
// and hands every press back through onPress, by name. It keeps only what a
// look needs: which person's menu is open, and the elements it made. Text is
// written only when it changes, so a status a screen reader is on is not
// read out again, and the faces' rings change ten times a second without
// touching anything else. audiocall.css, the calls' styles, has a Meeting
// part that draws it from classes and data attributes.
const meetingPanel = (() => {
  const svg = (paths, cls = "") => `<svg${cls ? ` class="${cls}"` : ""} viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${paths}</svg>`;
  const ICON = {
    phone: svg('<path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/>'),
    people: svg('<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75"/>'),
    mic: svg('<path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/>'),
    micOff: svg('<line x1="2" y1="2" x2="22" y2="22"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12M15 9.34V5a3 3 0 0 0-5.94-.6"/><path d="M17 16.95A7 7 0 0 1 5 12v-2m14 0v2a7 7 0 0 1-.11 1.23"/><line x1="12" y1="19" x2="12" y2="22"/>'),
    hand: svg('<path d="M18 11V6a2 2 0 0 0-4 0v5M14 10V4a2 2 0 0 0-4 0v6M10 10.5V6a2 2 0 0 0-4 0v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/>'),
    sound: svg('<path d="M11 5 6 9H2v6h4l5 4V5z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>'),
    soundOff: svg('<path d="M11 5 6 9H2v6h4l5 4V5z"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/>'),
    up: svg('<path d="m18 15-6-6-6 6"/>'), down: svg('<path d="m6 9 6 6 6-6"/>'),
    more: svg('<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>'),
    check: svg('<path d="M20 6 9 17l-5-5"/>'), x: svg('<path d="M18 6 6 18M6 6l12 12"/>'),
  };
  const HANGUP = ICON.phone.replace("<svg", '<svg class="hangup"');
  let pressed = () => {};
  // confirming: "end", or the id of the person whose removal is asked once more.
  let menuFor = "", micMenu = false, confirming = "", spoken = 0, lastModel = null, announceTimer = null;

  function put(el, text) { if (el.textContent !== text) el.textContent = text; }
  function html(el, value) { if (el.__html !== value) { el.innerHTML = value; el.__html = value; } }
  function attr(el, name, value) {
    if (value === null || value === false) { if (el.hasAttribute(name)) el.removeAttribute(name); }
    else if (el.getAttribute(name) !== String(value)) el.setAttribute(name, String(value));
  }
  function show(el, on) { el.classList.toggle("hidden", !on); }
  function make(tag, props = {}, inner = "") {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) el.setAttribute(k, v);
    if (inner) el.innerHTML = inner;
    return el;
  }
  const people = n => `${n} ${n === 1 ? "person" : "people"}`;
  const key = (action, label, icon, { cls = "", caption = label, pressedState = null, arg = "" } = {}) =>
    `<button type="button" class="meeting-key${cls ? ` ${cls}` : ""}" data-meeting="${action}"${arg ? ` data-arg="${esc(arg)}"` : ""}`
    + ` aria-label="${esc(label)}" title="${esc(label)}"${pressedState === null ? "" : ` aria-pressed="${pressedState}"`}>`
    + `<span class="meeting-disc">${icon}</span><span class="meeting-caption" aria-hidden="true">${esc(caption)}</span></button>`;
  const face = (p, size) => `<span class="meeting-face">${avatarHtml(p.card, p.name || "?", size)}</span>`;

  // ---- The elements, made once ----
  const strip = make("section", { id: "meetingStrip", class: "meetingstrip hidden", "aria-label": "Meeting in this loca" });
  document.querySelector(".main > .top").after(strip);
  const start = make("button", { id: "meetingStartBtn", class: "iconbtn hidden", type: "button", "data-meeting": "join", "aria-label": "Start meeting" },
    `${ICON.people}<span class="meeting-startlabel" aria-hidden="true">Meeting</span>`);
  $("audioCallBtn").before(start);
  const barHost = make("div", { id: "meetingBarHost", class: "hidden" });
  document.querySelector(".main").prepend(barHost);
  const panel = make("aside", { id: "meetingPanel", class: "hidden", "aria-labelledby": "meetingTitle" });
  panel.innerHTML = `<div class="meeting-head"><h2 id="meetingTitle"></h2>${key("minimize", "Minimize meeting panel", ICON.up, { cls: "meeting-fold" })}</div>`
    + `<p class="meeting-line meeting-pillline" data-meeting="show"><span class="meeting-dot" aria-hidden="true"></span><span class="meeting-pillname"></span><span class="meeting-pillcount"></span><span class="meeting-pilltime"></span></p>`
    + `<div class="meeting-grid" role="list" aria-label="People in the meeting"></div><p class="meeting-mutednote hidden" role="note"></p>`
    + `<p class="meeting-elapsed"></p><p class="meeting-status"></p>`
    + `<p class="meeting-retry hidden"><button type="button" class="btn" data-meeting="retryNow">Try now</button></p>`
    + `<div class="meeting-hands hidden"><h3>Raised hands</h3><ol></ol></div>`
    + `<p class="meeting-warning" role="status"></p><div class="meeting-ask hidden"></div>`
    + `<div class="meeting-keys"></div><div class="meeting-menu meeting-micmenu hidden" role="menu" aria-label="Microphone"></div>`
    + `<div class="meeting-rank"></div>`
    + `<div class="meeting-foot"><details class="meeting-details"><summary>Call information</summary>`
    + `<p>Up to 12 people seated at this loca. Agents at the table do not join. Nobody is rung: the loca shows the meeting, and whoever wants joins.</p>`
    + `<p>Your voice goes through this Building's media service, which passes it on to the others in the meeting and keeps nothing: Loca makes no recording and no transcription. Whoever runs this Building's server could change that.</p>`
    + `<p>The microphone is asked for only when you join. Mute and Their sound act at once; a person muted by an Operator or a rank can unmute themselves.</p>`
    + `</details></div>`;
  const part = cls => panel.querySelector(`.${cls}`);
  const grid = part("meeting-grid"), keys = part("meeting-keys"), rank = part("meeting-rank"), hands = part("meeting-hands");
  const announce = make("p", { id: "meetingAnnounce", class: "meeting-sronly", role: "status", "aria-live": "polite" });
  document.body.append(announce);

  // ---- Presses, by name, back to the model ----
  document.addEventListener("click", event => {
    const target = event.target.closest("[data-meeting]");
    if (!target || target.disabled || target.getAttribute("aria-disabled") === "true") return;
    const name = target.dataset.meeting, arg = target.dataset.arg || "";
    if (name === "menu") { menuFor = menuFor === arg ? "" : arg; micMenu = false; confirming = ""; repaint(); focusMenu(); return; }
    if (name === "micmenu") { micMenu = !micMenu; menuFor = ""; if (micMenu) pressed("devices"); repaint(); focusMenu(); return; }
    // End for everyone and Remove are asked once more, here; only the second press goes to the model.
    if (name === "end" || name === "evict") { confirming = name === "end" ? "end" : arg; repaint(); panel.querySelector(".meeting-confirm [data-meeting=cancel]")?.focus(); return; }
    if (name === "confirm") { const what = confirming; confirming = ""; menuFor = ""; if (what === "end") pressed("end"); else if (what) pressed("evict", what); repaint(); return; }
    if (name === "cancel") { cancelConfirm(); return; }
    // A press inside the pill's line (not one of its keys) opens the panel.
    if (name === "show" && event.target.closest("button") && event.target.closest("button") !== target) return;
    const wasMenu = !!target.closest(".meeting-menu");
    menuFor = ""; micMenu = false;
    pressed(name, arg);
    if (wasMenu) keys.querySelector('[data-meeting="mute"]')?.focus();
  });
  function cancelConfirm() {
    const what = confirming;
    confirming = ""; menuFor = "";
    repaint();
    panel.querySelector(what === "end" ? '[data-meeting="end"]' : `[data-meeting="menu"][data-arg="${CSS.escape(what)}"]`)?.focus();
  }
  document.addEventListener("keydown", event => {
    if (event.key !== "Escape" || !panel.contains(document.activeElement)) return;
    if (confirming) { event.preventDefault(); cancelConfirm(); return; }
    if (menuFor || micMenu) { const back = micMenu ? '[data-meeting="micmenu"]' : `[data-meeting="menu"][data-arg="${CSS.escape(menuFor)}"]`; menuFor = ""; micMenu = false; repaint(); panel.querySelector(back)?.focus(); return; }
    if (!panel.classList.contains("minimized")) { event.preventDefault(); pressed("minimize"); barHost.querySelector('[data-meeting="show"]')?.focus(); }
  });
  function focusMenu() { panel.querySelector(".meeting-menu:not(.hidden) [role=menuitem], .meeting-menu:not(.hidden) [role=menuitemradio]")?.focus(); }
  function repaint() { if (lastModel) paint(lastModel); }

  // ---- The strip on the loca in front of the person ----
  function stripHtml(s) {
    if (s.resume) return `<span class="meetingstrip-text">This page was reloaded during the meeting.</span>`
      + `<span class="meetingstrip-acts"><button type="button" class="btn primary" data-meeting="rejoin">Rejoin</button><button type="button" class="btn" data-meeting="forget">Leave</button></span>`;
    if (s.notice !== undefined) {
      const again = s.action === "replace" ? `<button type="button" class="btn primary" data-meeting="replace">Join here</button>`
        : s.action === "join" ? `<button type="button" class="btn" data-meeting="join">Join again</button>` : "";
      return `<span class="meetingstrip-text meetingstrip-notice">${esc(s.notice)}</span><span class="meetingstrip-acts">${again}<button type="button" class="btn" data-meeting="dismiss">Dismiss</button></span>`;
    }
    const faces = s.faces.length ? `<span class="meetingstrip-faces" aria-hidden="true">${s.faces.map(p => face(p, "meetstrip")).join("")}</span>` : "";
    const time = s.elapsed ? `<span class="meetingstrip-sep" aria-hidden="true">·</span><span class="meetingstrip-time">${esc(s.elapsed)}</span>` : "";
    const join = s.joinable ? `<button type="button" class="btn meetingstrip-join" data-meeting="join">${ICON.phone}Join</button>`
      : s.full ? `<span class="meetingstrip-why">${esc(s.why)}</span><button type="button" class="btn meetingstrip-join" disabled>Join</button>`
      : `<span class="meetingstrip-why">${esc(s.why)}</span>`;
    return `<span class="meeting-dot on" aria-hidden="true"></span><strong>Meeting in progress</strong><span class="meetingstrip-sep" aria-hidden="true">·</span>`
      + `<span>${people(s.count)}</span>${faces}${time}<span class="meetingstrip-acts">${join}</span>`;
  }
  function paintStrip(s) {
    const shown = !!s && !s.seatedHere;
    show(strip, shown);
    // Hidden, it keeps nothing: no names, no sentence.
    if (!shown) { html(strip, ""); strip.__shape = ""; return; }
    // The clock changes every second: only it is rewritten then.
    const body = stripHtml({ ...s, elapsed: s.elapsed ? "\u0000" : "" });
    if (strip.__shape !== body) { strip.__shape = body; html(strip, stripHtml(s)); }
    const time = strip.querySelector(".meetingstrip-time");
    if (time) put(time, s.elapsed);
    strip.dataset.kind = s.resume ? "resume" : s.notice !== undefined ? "notice" : s.joinable ? "join" : "closed";
  }

  // ---- The sidebar's mark on every loca with a meeting ----
  function paintMarks(marks) {
    const by = new Map(marks.map(mark => [mark.room, mark]));
    for (const item of document.querySelectorAll("#roomList .roomitem")) {
      const room = item.querySelector("[data-room]")?.dataset.room, row = item.querySelector(".rrow");
      if (!room || !row) continue;
      const mark = by.get(room);
      let el = row.querySelector(".meetingmark");
      if (!mark) { el?.remove(); continue; }
      if (!el) {
        el = make("span", { class: "meetingmark" });
        const pres = row.querySelector(".pres");
        if (pres) pres.before(el); else row.append(el);
      }
      const label = `Meeting in progress · ${people(mark.count)}${mark.mine ? " · you are in it" : ""}`;
      attr(el, "title", label); attr(el, "aria-label", label); attr(el, "role", "img");
      el.classList.toggle("mine", mark.mine);
      html(el, `${ICON.phone}<span>${mark.count}</span>`);
    }
  }

  // ---- The panel: the right column, or folded, the pill at the top ----
  // No meeting, no panel in the page: it is made and kept off the page, and
  // put in only while there is a meeting to show.
  function place(p) {
    const folded = !!p && p.folded;
    show(panel, !!p); show(barHost, folded);
    panel.classList.toggle("minimized", folded);
    document.body.classList.toggle("meeting-open", !!p && !folded);
    if (!p) { panel.remove(); html(grid, ""); return; }
    const parent = folded ? barHost : document.body;
    if (panel.parentElement === parent) return;
    const focused = panel.contains(document.activeElement) ? document.activeElement : null;
    parent.appendChild(panel);
    if (focused && focused.getClientRects().length) focused.focus();
  }
  // A tile is made once per person; a change shows by attributes and
  // classes, so a focused button or an open menu in it is never replaced.
  function tile(p) {
    const el = make("div", { class: "meeting-tile", role: "listitem", "data-person": p.id });
    el.innerHTML = `<span class="meeting-facebox"><span class="meeting-avatar"></span>`
      + `<span class="meeting-handmark hidden" title="Hand raised">${ICON.hand}</span><span class="meeting-mutedmark hidden">${ICON.micOff}</span>`
      + `<button type="button" class="meeting-more hidden" data-meeting="menu" aria-haspopup="menu">${ICON.more}</button></span>`
      + `<span class="meeting-name"></span><span class="meeting-badges"></span>`;
    return el;
  }
  function paintTile(el, p) {
    html(el.querySelector(".meeting-avatar"), face(p, "meet"));
    show(el.querySelector(".meeting-handmark"), p.hand);
    const muted = el.querySelector(".meeting-mutedmark");
    show(muted, p.muted);
    attr(muted, "title", p.muted ? (p.mutedBy && !p.you ? `Muted by @${p.mutedBy}` : "Muted") : null);
    const more = el.querySelector(".meeting-more");
    show(more, p.actions.mute || p.actions.evict || p.actions.lower || p.actions.silence);
    more.dataset.arg = p.id;
    attr(more, "aria-expanded", String(menuFor === p.id));
    attr(more, "aria-label", `Actions for @${p.name}`); attr(more, "title", `Actions for @${p.name}`);
    html(el.querySelector(".meeting-name"), p.you ? "<strong>You</strong>" : personRefHtml(p.id, p.name));
    html(el.querySelector(".meeting-badges"), [p.away && "away", p.connecting && "joining…", p.silenced && "silenced for you"].filter(Boolean).map(w => `<span>${w}</span>`).join(""));
    el.classList.toggle("speaking", p.speaking);
    el.classList.toggle("muted", p.muted);
    el.classList.toggle("away", p.away || p.connecting);
    el.classList.toggle("you", p.you);
    attr(el, "aria-label", [p.you ? "You" : `@${p.name}`, p.speaking && "speaking", p.muted && "muted", p.hand && "hand raised", p.away && "away", p.silenced && "silenced for you"].filter(Boolean).join(", "));
  }
  function confirmHtml(question, act) {
    return `<div class="meeting-confirm" role="group" aria-label="${esc(question)}"><p>${esc(question)}</p>`
      + `<button type="button" class="btn danger" data-meeting="confirm">${esc(act)}</button><button type="button" class="btn" data-meeting="cancel">Cancel</button></div>`;
  }
  function menuHtml(p) {
    if (confirming === p.id) return confirmHtml(`Remove @${p.name} until this meeting ends?`, "Remove");
    const item = (action, label, cls = "") => `<button type="button" role="menuitem" class="meeting-menuitem${cls}" data-meeting="${action}" data-arg="${esc(p.id)}">${label}</button>`;
    return `<p class="meeting-menuhead">@${esc(p.name)}</p>`
      + (p.actions.mute ? item("mutePerson", `${ICON.micOff}Mute`) : "")
      + (p.actions.lower ? item("lower", `${ICON.hand}Lower hand`) : "")
      + (p.actions.silence ? item("silence", p.silenced ? `${ICON.sound}Hear again` : `${ICON.soundOff}Silence for me`) : "")
      + (p.actions.evict ? item("evict", `${ICON.x}Remove from meeting`, " danger") : "");
  }
  // Tiles are keyed by person: those who left go first, then each tile is
  // moved only if it is out of seat order, so a stable meeting moves no node
  // (a moved node loses the focus) and a leaver moves nobody after them.
  function paintGrid(p) {
    const ids = new Set(p.people.map(person => person.id));
    for (const el of [...grid.children]) if (!ids.has(el.dataset.person)) el.remove();
    p.people.forEach((person, index) => {
      let el = grid.querySelector(`[data-person="${CSS.escape(person.id)}"]`);
      if (!el) el = tile(person);
      const at = grid.children[index];
      if (at !== el) grid.insertBefore(el, at || null);
      paintTile(el, person);
    });
    // Who muted you: a note under the faces, until you unmute.
    const note = part("meeting-mutednote");
    show(note, !!(p.mutedBy && p.muted));
    html(note, p.mutedBy && p.muted ? `<strong>@${esc(p.mutedBy)} muted you</strong> · Unmute when you are ready` : "");
    // The open menu of one person, beside their face.
    let menu = grid.querySelector(".meeting-personmenu");
    const chosen = p.people.find(person => person.id === menuFor);
    if (confirming && confirming !== "end" && !p.people.some(person => person.id === confirming && person.actions.evict)) confirming = "";
    if (!chosen) { menuFor = ""; menu?.remove(); return; }
    if (!menu) menu = make("div", { class: "meeting-menu meeting-personmenu", role: "menu" });
    // A question asked once more is a group of two buttons, not a menu.
    attr(menu, "role", confirming === chosen.id ? "group" : "menu");
    attr(menu, "aria-label", confirming === chosen.id ? `Remove @${chosen.name}?` : `Actions for @${chosen.name}`);
    // Rewritten only when what it offers changes; the focus stays on the same item.
    const focused = menu.contains(document.activeElement) ? document.activeElement.dataset.meeting : "";
    html(menu, menuHtml(chosen));
    if (focused && !menu.contains(document.activeElement)) menu.querySelector(`[data-meeting="${focused}"]`)?.focus();
    const host = grid.querySelector(`[data-person="${CSS.escape(chosen.id)}"] .meeting-facebox`);
    if (menu.parentElement !== host) host.append(menu);
  }
  function paintKeys(p) {
    const mute = key("mute", p.muted ? "Unmute microphone" : "Mute microphone", p.muted ? ICON.micOff : ICON.mic, { caption: p.muted ? "Unmute" : "Mute", pressedState: p.muted, cls: "meeting-mute" })
      + `<button type="button" class="meeting-micbtn" data-meeting="micmenu" aria-haspopup="menu" aria-expanded="${micMenu}" aria-label="Choose microphone" title="Choose microphone">${ICON.down}</button>`;
    const shape = `${p.seated}|${p.muted}|${p.hand}|${p.heardOff}|${micMenu}`;
    if (keys.__shape !== shape) {
      keys.__shape = shape;
      const focused = keys.contains(document.activeElement) ? document.activeElement.dataset.meeting : "";
      html(keys, `<span class="meeting-mutegroup">${mute}</span>`
        + (p.seated ? key("hand", p.hand ? "Lower your hand" : "Raise hand", ICON.hand, { caption: p.hand ? "Lower hand" : "Raise hand", pressedState: p.hand }) : "")
        + key("hear", p.heardOff ? "Turn their sound on" : "Turn their sound off", p.heardOff ? ICON.soundOff : ICON.sound, { caption: "Their sound", pressedState: p.heardOff })
        + key("leave", "Leave meeting", HANGUP, { cls: "stop", caption: "Leave" })
        + key("show", "Show meeting panel", ICON.down, { cls: "meeting-unfold" }));
      if (focused) keys.querySelector(`[data-meeting="${focused}"]`)?.focus();
    }
    const micmenu = part("meeting-micmenu");
    show(micmenu, micMenu);
    if (micMenu) html(micmenu, `<p class="meeting-menuhead">Microphone</p>` + (p.devices.length ? p.devices.map(d =>
      `<button type="button" role="menuitemradio" aria-checked="${d.chosen}" class="meeting-menuitem" data-meeting="device" data-arg="${esc(d.id)}">${esc(d.label)}${d.chosen ? ICON.check : ""}</button>`).join("")
      : `<p class="meeting-menuempty">No microphone found.</p>`));
    if (confirming === "end" && !p.end) confirming = "";
    const count = p.people.length || 1;
    const question = count === 1 ? "End the meeting?" : count === 2 ? "End the meeting for both of you?" : `End the meeting for all ${count} people?`;
    // Built once while it is asked: a change of the count changes its words, never its buttons (or the focus on Cancel).
    const asked = rank.querySelector(".meeting-confirm");
    if (confirming === "end" && asked) { put(asked.querySelector("p"), question); attr(asked, "aria-label", question); }
    else html(rank, confirming === "end" ? confirmHtml(question, "End meeting")
      : (p.muteAll ? `<button type="button" class="btn" data-meeting="muteAll">Mute everyone</button>` : "")
      + (p.end ? `<button type="button" class="btn danger" data-meeting="end">End meeting for everyone</button>` : ""));
  }
  function paintHands(p) {
    show(hands, p.hands.length > 0);
    html(hands.querySelector("ol"), p.hands.map(h => `<li>${h.you ? "<strong>You</strong>" : personRefHtml(h.id, h.name)}`
      + (h.lower ? ` <button type="button" class="btn meeting-lower" data-meeting="${h.you ? "hand" : "lower"}"${h.you ? "" : ` data-arg="${esc(h.id)}"`} aria-label="${h.you ? "Lower your hand" : `Lower the hand of @${esc(h.name)}`}">Lower</button>` : "") + "</li>").join(""));
  }
  function paintPanel(p) {
    place(p);
    if (!p) { menuFor = ""; micMenu = false; confirming = ""; return; }
    panel.dataset.phase = p.phase;
    html(part("meeting-head").querySelector("h2"), `<strong>Meeting</strong> · # ${esc(p.roomName)}`);
    put(part("meeting-pillname"), p.roomName);
    put(part("meeting-pillcount"), ` · ${p.people.length || 1}`);
    put(part("meeting-pilltime"), p.elapsed);
    part("meeting-dot").classList.toggle("on", p.connected);
    paintGrid(p);
    put(part("meeting-elapsed"), p.elapsed);
    put(part("meeting-status"), p.status);
    show(part("meeting-retry"), !!p.retryNow);
    paintHands(p);
    put(part("meeting-warning"), p.warning);
    const ask = part("meeting-ask");
    show(ask, !!p.asking);
    html(ask, p.asking ? `<p>Still there? ${p.asking === "alone" ? "Nobody else has joined. " : ""}You leave the meeting in a minute unless you answer.</p><button type="button" class="btn primary" data-meeting="still">I'm still here</button>` : "");
    paintKeys(p);
  }

  function paint(model) {
    lastModel = model;
    const s = model.start;
    show(start, s.shown);
    start.disabled = s.disabled;
    attr(start, "title", s.title);
    paintStrip(model.strip);
    paintMarks(model.marks);
    paintPanel(model.panel);
    // Said once, then gone: no sentence with names stays in the page.
    if (model.speech.id !== spoken) {
      spoken = model.speech.id; put(announce, model.speech.text);
      clearTimeout(announceTimer); announceTimer = setTimeout(() => put(announce, ""), 10_000);
    }
  }
  // The line a meeting leaves in its loca ("Meeting · 4 people · 12 min"):
  // the server's words, with the call glyph and the time, and no Call back.
  function lineEl(m) {
    const line = make("div", { class: "sysline meetingline", role: "note" });
    if (m.id) line.dataset.id = m.id;
    line.dataset.ts = String(Number(m.ts || 0));
    line.innerHTML = `${ICON.people}<span>${esc(m.text)}</span>`
      + (m.ts ? `<time class="calltime" datetime="${new Date(Number(m.ts)).toISOString()}" title="${esc(fmtFull(m.ts))}"> · ${esc(fmtMessageTime(m.ts))}</time>` : "");
    return line;
  }
  return { paint, lineEl, onPress: fn => { pressed = fn; } };
})();
