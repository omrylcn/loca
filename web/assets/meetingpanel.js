"use strict";
// The Meeting's look: the strip, the panel or its pill, Start, the sidebar mark, starts elsewhere, the end line, the transcript.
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
    // Two people at a table: "people" alone reads as the members.
    table: svg('<g fill="currentColor" stroke="none"><circle cx="6" cy="5.5" r="2.7"/><circle cx="18" cy="5.5" r="2.7"/></g><path d="M2.5 14v-.5A3.5 3.5 0 0 1 6 10a3.5 3.5 0 0 1 3.2 2M21.5 14v-.5A3.5 3.5 0 0 0 18 10a3.5 3.5 0 0 0-3.2 2M2 16.5h20M6 16.5V21M18 16.5V21"/>'),
    people: svg('<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87M16 3.13a4 4 0 0 1 0 7.75"/>'),
    mic: svg('<path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/>'),
    micOff: svg('<line x1="2" y1="2" x2="22" y2="22"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12M15 9.34V5a3 3 0 0 0-5.94-.6"/><path d="M17 16.95A7 7 0 0 1 5 12v-2m14 0v2a7 7 0 0 1-.11 1.23"/><line x1="12" y1="19" x2="12" y2="22"/>'),
    hand: svg('<path d="M18 11V6a2 2 0 0 0-4 0v5M14 10V4a2 2 0 0 0-4 0v6M10 10.5V6a2 2 0 0 0-4 0v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/>'),
    sound: svg('<path d="M11 5 6 9H2v6h4l5 4V5z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>'),
    soundOff: svg('<path d="M11 5 6 9H2v6h4l5 4V5z"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/>'),
    up: svg('<path d="m18 15-6-6-6 6"/>'), down: svg('<path d="m6 9 6 6 6-6"/>'),
    more: svg('<circle cx="5" cy="12" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/>'),
    screen: svg('<rect x="2" y="4" width="20" height="13" rx="2"/><path d="M8 21h8M12 17v4M12 14V8M9 10.5 12 7.5l3 3"/>'),
    screenOff: svg('<rect x="2" y="4" width="20" height="13" rx="2"/><path d="M8 21h8M12 17v4M9.5 8l5 5M14.5 8l-5 5"/>'),
    check: svg('<path d="M20 6 9 17l-5-5"/>'), x: svg('<path d="M18 6 6 18M6 6l12 12"/>'), plus: svg('<path d="M12 5v14M5 12h14"/>'),
    pencil: svg('<path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z"/>'),
  };
  const HANGUP = ICON.phone.replace("<svg", '<svg class="hangup"');
  let pressed = () => {};
  // confirming: "end", or the id of the person whose removal is asked once more.
  let menuFor = "", micMenu = false, confirming = "", spoken = 0, lastModel = null, announceTimer = null;
  // The agents' menus: Add agent's, and the id of the agent whose "…" is open.
  let addMenu = false, agentMenuFor = "";
  // The transcript's: the line whose removal is asked once more, the end line whose Summarize picker is open.
  let strikeFor = 0, summaryFor = 0;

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
  const agentsWord = n => `${n} ${n === 1 ? "agent" : "agents"}`;
  const key = (action, label, icon, { cls = "", caption = label, title = label, pressedState = null, arg = "", off = false } = {}) =>
    `<button type="button" class="meeting-key${cls ? ` ${cls}` : ""}" data-meeting="${action}"${arg ? ` data-arg="${esc(arg)}"` : ""}`
    + ` aria-label="${esc(label)}" title="${esc(title)}"${pressedState === null ? "" : ` aria-pressed="${pressedState}"`}${off ? ` aria-disabled="true"` : ""}>`
    + `<span class="meeting-disc">${icon}</span><span class="meeting-caption" aria-hidden="true">${esc(caption)}</span></button>`;
  const face = (p, size) => `<span class="meeting-face">${avatarHtml(p.card, p.name || "?", size)}</span>`;

  // ---- The elements, made once ----
  const strip = make("section", { id: "meetingStrip", class: "meetingstrip hidden", "aria-label": "Meeting in this loca" });
  document.querySelector(".main > .top").after(strip);
  const start = make("button", { id: "meetingStartBtn", class: "iconbtn hidden", type: "button", "data-meeting": "join", "aria-label": "Start meeting" },
    ICON.table);
  $("audioCallBtn").before(start);
  const barHost = make("div", { id: "meetingBarHost", class: "hidden" });
  document.querySelector(".main").prepend(barHost);
  const panel = make("aside", { id: "meetingPanel", class: "hidden", "aria-labelledby": "meetingTitle" });
  panel.innerHTML = `<div class="meeting-head"><h2 id="meetingTitle"></h2>${key("minimize", "Minimize meeting panel", ICON.up, { cls: "meeting-fold" })}</div>`
    + `<p class="meeting-line meeting-pillline" data-meeting="show"><span class="meeting-dot" aria-hidden="true"></span><span class="meeting-pillname"></span><span class="meeting-pillcount"></span><span class="meeting-pilltime"></span>`
    + `<span class="meeting-pillvoice hidden"><span class="meeting-pillsays"></span><button type="button" class="btn meeting-voicestop" data-meeting="voiceStop">Stop</button></span></p>`
    + `<div class="meeting-middle"><section class="meeting-transcript hidden" aria-label="Transcript"></section>`
    + `<div class="meeting-tabs hidden" role="tablist" aria-label="Meeting"><button type="button" role="tab" id="meetingTabPeople" aria-controls="meetingPeople" data-meeting="textTab" data-arg="people">People</button>`
    + `<button type="button" role="tab" id="meetingTabText" aria-controls="meetingText" data-meeting="textTab" data-arg="text">Text</button></div>`
    + `<div class="meeting-people" id="meetingPeople" role="tabpanel" aria-labelledby="meetingTabPeople">`
    + `<div class="meeting-grid" role="list" aria-label="People in the meeting"></div><p class="meeting-mutednote hidden" role="note"></p>`
    + `<section class="meeting-call hidden" aria-label="Call someone"><button type="button" class="btn meeting-callkey" data-meeting="callMenu" aria-expanded="false">${ICON.phone}Call someone</button>`
    + `<input type="search" class="meeting-callfind hidden" placeholder="Find a person" aria-label="Find a person" autocomplete="off" /><p class="meeting-callwarn" role="status"></p>`
    + `<ul class="meeting-calllist"></ul><p class="meeting-callnote"></p></section>`
    + `<section class="meeting-agents hidden" aria-labelledby="meetingAgentsTitle"><div class="meeting-agentshead"><h3 id="meetingAgentsTitle">Agents</h3>`
    + `<button type="button" class="btn meeting-addagent" data-meeting="agentMenu" aria-haspopup="menu" aria-expanded="false">${ICON.plus}Add agent</button></div>`
    + `<label class="meeting-hear hidden"><input type="checkbox" role="switch" data-meeting="voiceHear" /> Hear agents</label><p class="meeting-voicenote hidden"></p>`
    + `<div class="meeting-menu meeting-addmenu hidden" role="menu" aria-label="Add agent"></div><p class="meeting-agentwarn" role="status"></p><ul class="meeting-agentlist"></ul></section></div>`
    + `<div class="meeting-text hidden" id="meetingText" role="tabpanel" aria-labelledby="meetingTabText"><ol class="meeting-textlist" aria-label="What was said"></ol><p class="meeting-textempty"></p></div></div>`
    + `<p class="meeting-elapsed"></p><p class="meeting-status"></p>`
    + `<p class="meeting-retry hidden"><button type="button" class="btn" data-meeting="retryNow">Try now</button></p>`
    + `<div class="meeting-hands hidden"><h3>Raised hands</h3><ol></ol></div>`
    + `<p class="meeting-warning" role="status"></p><div class="meeting-ask hidden"></div>`
    + `<div class="meeting-keys"></div><div class="meeting-menu meeting-micmenu hidden" role="menu" aria-label="Microphone"></div>`
    + `<div class="meeting-rank"></div>`
    + `<div class="meeting-foot"><details class="meeting-details"><summary>Call information</summary>`
    + `<p>Up to 12 people seated at this loca, with sound. People may bring in up to 3 agents seated here; agents hear no sound and answer in writing; your own browser reads the answer aloud. The loca shows the meeting, and whoever wants joins<span class="meeting-aboutcall hidden">; a person in it may call another in</span>.</p>`
    + `<p>Your voice, and a screen you share, go through this Building's media service, which passes them on to the others in the meeting. A shared screen is never kept, and no agent sees it. An agent someone gives the screen shows text on it, seen by everyone in the meeting and never kept. Sound is never kept. If someone turns on the transcript, speech is turned into text by a speech service the Building's operator runs, kept 30 days for everyone in this loca (the Master and Smasters read it as they read messages, and backups hold it until they roll over), and anyone can pause it or leave themselves out. Agents in the meeting keep what they read of it. A question you Ask an agent is written by your browser's speech service and posted only when you press. Whoever runs this Building's server could change that.</p>`
    + `<p>The microphone is asked for only when you join. While an agent's answer is read from your loudspeaker your microphone may wait, so the others do not hear it twice; it is sent again as soon as you talk. Mute and Their sound act at once; a person muted by an Operator or a rank can unmute themselves.</p>`
    + `</details></div>`;
  const part = cls => panel.querySelector(`.${cls}`);
  const grid = part("meeting-grid"), keys = part("meeting-keys"), rank = part("meeting-rank"), hands = part("meeting-hands");
  const announce = make("p", { id: "meetingAnnounce", class: "meeting-sronly", role: "status", "aria-live": "polite" });
  document.body.append(announce);
  // Meetings started in other locas where one sits (meetingstart.js), in the page's flow between the header and the
  // strip, so a notice covers no control. Read out as they come: the empty region stays, or a reader misses the first.
  const starts = make("div", { id: "meetingStarts", class: "meetingstarts", role: "status", "aria-live": "polite", "aria-label": "Meetings started" });
  strip.before(starts);
  // Where the focus was before it came to a notice: it goes back there when the last one goes.
  let startsFrom = null;
  starts.addEventListener("focusin", event => { if (!starts.contains(event.relatedTarget)) startsFrom = event.relatedTarget; });
  // An ended meeting's text, read-only, in the right column; put in the page only while it is open.
  const textView = make("aside", { id: "meetingTextView", class: "hidden", "aria-labelledby": "meetingTextTitle" });
  textView.innerHTML = `<div class="meeting-head"><h2 id="meetingTextTitle"></h2>${key("textViewClose", "Close the transcript", ICON.x, { cls: "meeting-fold" })}</div>`
    + `<p class="meeting-viewmeta"></p><p class="meeting-viewkeep"></p><ol class="meeting-textlist" aria-label="What was said"></ol><p class="meeting-textempty"></p>`;
  let viewFrom = "";

  // ---- Presses, by name, back to the model ----
  document.addEventListener("click", event => {
    const target = event.target.closest("[data-meeting]");
    if (!target || target.disabled || target.getAttribute("aria-disabled") === "true") return;
    const name = target.dataset.meeting, arg = target.dataset.arg || "";
    if (name === "menu") { menuFor = menuFor === arg ? "" : arg; micMenu = false; confirming = ""; repaint(); focusMenu(); return; }
    if (name === "micmenu") { micMenu = !micMenu; menuFor = ""; if (micMenu) pressed("devices"); repaint(); focusMenu(); return; }
    if (name === "agentMenu" || name === "agentMore") { const open = name === "agentMenu" ? !addMenu : agentMenuFor !== arg; addMenu = name === "agentMenu" && open; agentMenuFor = name === "agentMore" && open ? arg : ""; menuFor = ""; micMenu = false; repaint(); focusMenu(); return; }
    // End for everyone and Remove are asked once more, here; only the second press goes to the model.
    if (name === "end" || name === "evict") { confirming = name === "end" ? "end" : arg; repaint(); panel.querySelector(".meeting-confirm [data-meeting=cancel]")?.focus(); return; }
    if (name === "confirm") { const what = confirming; confirming = ""; menuFor = ""; if (what === "end") pressed("end"); else if (what) pressed("evict", what); repaint(); return; }
    if (name === "cancel") { cancelConfirm(); return; }
    // Strike is asked once more beside the line; Summarize's picker opens under its end line.
    if (name === "strikeAsk" || name === "strikeCancel") { strikeFor = name === "strikeAsk" ? Number(arg) : 0; repaint(); panel.querySelector(strikeFor ? ".meeting-strikeask [data-meeting=strikeCancel]" : ".meeting-textlist [data-meeting=strikeAsk]")?.focus(); return; }
    if (name === "summaryMenu") { summaryFor = summaryFor === Number(arg) ? 0 : Number(arg); repaint(); document.querySelector(".meetingline-picker:not(.hidden) [role=menuitem]")?.focus(); return; }
    if (name === "strike") strikeFor = 0;
    if (name === "summarize") { const back = summaryFor; summaryFor = 0; pressed(name, arg); document.querySelector(`#feed .meetingline[data-meeting="${back}"] .meetingline-sum`)?.focus(); return; }
    if (name === "textView") viewFrom = arg;
    if (name === "textViewClose") { pressed(name, arg); document.querySelector(`#feed .meetingline[data-meeting="${CSS.escape(viewFrom)}"] [data-meeting=textView]`)?.focus(); return; }
    // A press inside the pill's line (not one of its keys) opens the panel.
    if (name === "show" && event.target.closest("button") && event.target.closest("button") !== target) return;
    const wasMenu = !!target.closest(".meeting-menu"), agentMenu = !!target.closest(".meeting-agents");
    menuFor = ""; micMenu = false; addMenu = false; agentMenuFor = "";
    pressed(name, arg);
    if (wasMenu) (agentMenu ? panel.querySelector(".meeting-addagent") : keys.querySelector('[data-meeting="mute"]'))?.focus();
  });
  function cancelConfirm() {
    const what = confirming;
    confirming = ""; menuFor = "";
    repaint();
    panel.querySelector(what === "end" ? '[data-meeting="end"]' : `[data-meeting="menu"][data-arg="${CSS.escape(what)}"]`)?.focus();
  }
  document.addEventListener("keydown", event => {
    const field = event.target.closest?.(".meeting-askfield");
    if (field && event.key === "Enter" && !event.shiftKey && !event.isComposing) { event.preventDefault(); pressed("askSend"); return; }
    // People | Text: the arrow keys move between the two tabs, as a tab list does.
    if (["ArrowLeft", "ArrowRight"].includes(event.key) && event.target.closest?.(".meeting-tabs [role=tab]")) {
      event.preventDefault(); const other = [...panel.querySelectorAll(".meeting-tabs [role=tab]")].find(tab => tab !== event.target);
      other?.click(); other?.focus(); return;
    }
    if (event.key === "Escape" && summaryFor && event.target.closest?.(".meetingline")) { event.preventDefault(); const back = summaryFor; summaryFor = 0; repaint(); document.querySelector(`#feed .meetingline[data-meeting="${back}"] .meetingline-sum`)?.focus(); return; }
    if (event.key === "Escape" && textView.contains(document.activeElement)) { event.preventDefault(); textView.querySelector("[data-meeting=textViewClose]").click(); return; }
    if (event.key === "Escape" && strikeFor && event.target.closest?.(".meeting-strikeask")) { event.preventDefault(); panel.querySelector(".meeting-strikeask [data-meeting=strikeCancel]").click(); return; }
    if (event.key === "Escape" && event.target.closest?.(".meetingstart")) { event.preventDefault(); pressed("startDismiss", event.target.closest(".meetingstart").dataset.room); return; }
    if (event.key !== "Escape" || !panel.contains(document.activeElement)) return;
    if (confirming) { event.preventDefault(); cancelConfirm(); return; }
    if (document.activeElement.closest(".meeting-askbox")) { event.preventDefault(); const id = document.activeElement.closest("[data-agent]").dataset.agent; pressed("askCancel"); panel.querySelector(`[data-meeting="ask"][data-arg="${CSS.escape(id)}"]`)?.focus(); return; }
    if (lastModel?.panel?.calls.open && document.activeElement.closest(".meeting-call")) { event.preventDefault(); pressed("callClose"); part("meeting-callkey").focus(); return; }
    if (addMenu || agentMenuFor) { const back = addMenu ? ".meeting-addagent" : `[data-meeting="agentMore"][data-arg="${CSS.escape(agentMenuFor)}"]`; addMenu = false; agentMenuFor = ""; repaint(); panel.querySelector(back)?.focus(); return; }
    if (menuFor || micMenu) { const back = micMenu ? '[data-meeting="micmenu"]' : `[data-meeting="menu"][data-arg="${CSS.escape(menuFor)}"]`; menuFor = ""; micMenu = false; repaint(); panel.querySelector(back)?.focus(); return; }
    if (!panel.classList.contains("minimized")) { event.preventDefault(); pressed("minimize"); barHost.querySelector('[data-meeting="show"]')?.focus(); }
  });
  document.addEventListener("input", event => {
    if (event.target.classList?.contains("meeting-askfield")) pressed("askText", event.target.value);
    if (event.target.classList?.contains("meeting-callfind")) pressed("callFind", event.target.value);
  });
  // The whole menu in view, not only its first item: the people's part of the panel scrolls.
  function focusMenu() {
    const menu = panel.querySelector(".meeting-menu:not(.hidden)");
    menu?.querySelector("[role=menuitem], [role=menuitemradio]")?.focus();
    menu?.scrollIntoView({ block: "nearest" });
  }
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
      + `<span>${people(s.count)}</span>${s.agents ? `<span class="meetingstrip-sep" aria-hidden="true">·</span><span>${agentsWord(s.agents)}</span>` : ""}${s.transcript ? `<span class="meetingstrip-sep" aria-hidden="true">·</span><span class="meetingstrip-tx">Transcript on</span>` : ""}${faces}${time}<span class="meetingstrip-acts">${join}</span>`;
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
      html(el, `<span class="meeting-dot on" aria-hidden="true"></span>${ICON.phone}<span>${mark.count}</span>`);
    }
  }

  // ---- A meeting started in another loca: one notice a loca, newest on top ----
  function startHtml(s) {
    return `<span class="meeting-dot on" aria-hidden="true"></span><span class="meetingstart-text"><strong>Meeting started</strong> in <b>${esc(s.name)}</b></span>`
      + `<span class="meetingstart-acts"><button type="button" class="btn meetingstrip-join" data-meeting="startJoin" data-arg="${esc(s.room)}" aria-label="Join the meeting in ${esc(s.name)}">${ICON.phone}Join</button>`
      + `<button type="button" class="iconbtn meetingstart-x" data-meeting="startDismiss" data-arg="${esc(s.room)}" aria-label="Dismiss" title="Dismiss">${ICON.x}</button></span>`;
  }
  function paintStarts(list) {
    if (list.length === starts.children.length && list.every((s, i) => starts.children[i].dataset.room === s.room)) return;
    const want = new Set(list.map(s => s.room)), feed = $("feed");
    const was = { at: feed.scrollTop, top: feed.getBoundingClientRect().top };
    let lostFocus = false;
    for (const el of [...starts.children]) {
      if (want.has(el.dataset.room)) continue;
      lostFocus = lostFocus || el.contains(document.activeElement);
      el.remove();
    }
    list.forEach((s, i) => {
      let el = [...starts.children].find(child => child.dataset.room === s.room);
      if (!el) { el = make("div", { class: "meetingstart", "data-room": s.room }); html(el, startHtml(s)); }
      if (starts.children[i] !== el) starts.insertBefore(el, starts.children[i] || null);
    });
    // The feed gave or got a row's height at its top: what is read stays where it is.
    feed.scrollTop = was.at + feed.getBoundingClientRect().top - was.top;
    // A notice that goes hands the focus it had to the next one, or back to where it came from.
    if (!lostFocus) return;
    const from = startsFrom, back = [starts.querySelector(".meetingstart-x"), from, document.querySelector(".main .tab.active"), $("sideToggle")];
    back.find(el => el?.isConnected && el.getClientRects().length && !el.disabled)?.focus({ preventScroll: true });
    startsFrom = from;   // the step to the next notice came from nowhere: the one that had the focus is gone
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
    show(more, p.actions.mute || p.actions.stopScreen || p.actions.evict || p.actions.lower || p.actions.silence);
    more.dataset.arg = p.id;
    attr(more, "aria-expanded", String(menuFor === p.id));
    attr(more, "aria-label", `Actions for @${p.name}`); attr(more, "title", `Actions for @${p.name}`);
    html(el.querySelector(".meeting-name"), p.you ? "<strong>You</strong>" : personRefHtml(p.id, p.name));
    html(el.querySelector(".meeting-badges"), [p.sharing && "sharing screen", p.away && "away", p.connecting && "joining…", p.silenced && "silenced for you", p.out && "not transcribed"].filter(Boolean).map(w => `<span>${w}</span>`).join(""));
    el.classList.toggle("speaking", p.speaking);
    el.classList.toggle("muted", p.muted);
    el.classList.toggle("away", p.away || p.connecting);
    el.classList.toggle("you", p.you);
    attr(el, "aria-label", [p.you ? "You" : `@${p.name}`, p.speaking && "speaking", p.muted && "muted", p.hand && "hand raised", p.sharing && "sharing their screen", p.away && "away", p.silenced && "silenced for you", p.out && "not transcribed"].filter(Boolean).join(", "));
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
      + (p.actions.stopScreen ? item("stopScreen", `${ICON.screenOff}Stop their screen`) : "")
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
      paintTile(el, { ...person, out: !!p.text?.leftOut.includes(person.id) });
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
  // ---- Call someone: the key, the list to search, and each call's state (meetingcall.js) ----
  // Rows are keyed by person and their one button is kept, so the focus
  // stays on it as Call becomes Cancel.
  function callRow(p) {
    const el = make("li", { class: "meeting-callrow", "data-call": p.id });
    el.innerHTML = `<span class="meeting-callface"></span><span class="meeting-callwho"><span class="meeting-callname"></span><span class="meeting-callseat hidden">seated here</span></span>`
      + `<span class="meeting-callstate" role="status"></span><button type="button" class="btn meeting-callbtn"></button>`;
    return el;
  }
  function paintCallRow(el, p) {
    html(el.querySelector(".meeting-callface"), avatarHtml(p.card, p.name || "?", "agent"));
    html(el.querySelector(".meeting-callname"), personRefHtml(p.id, p.name, `@${esc(p.name)}`));
    show(el.querySelector(".meeting-callseat"), p.seated);
    put(el.querySelector(".meeting-callstate"), p.state);
    el.classList.toggle("going", p.going);
    const button = el.querySelector(".meeting-callbtn");
    show(button, !p.going || p.stop);
    put(button, p.going ? "Cancel" : "Call");
    attr(button, "aria-label", p.going ? `Cancel the call to @${p.name}` : `Call @${p.name}`);
    button.dataset.meeting = p.going ? "callStop" : "callPerson"; button.dataset.arg = p.id;
  }
  function paintCalls(c) {
    const box = part("meeting-call"), list = part("meeting-calllist"), field = part("meeting-callfind"), callKey = part("meeting-callkey");
    show(box, c.shown); show(part("meeting-aboutcall"), c.shown);
    if (!c.shown) { list.replaceChildren(); field.value = ""; return; }
    attr(callKey, "aria-expanded", String(c.open));
    const opened = c.open && field.classList.contains("hidden");
    show(field, c.open);
    if (field.value !== c.query) field.value = c.query;
    const focused = list.contains(document.activeElement);
    const ids = new Set(c.rows.map(p => p.id));
    for (const el of [...list.children]) if (!ids.has(el.dataset.call)) el.remove();
    c.rows.forEach((p, index) => {
      const el = [...list.children].find(row => row.dataset.call === p.id) || callRow(p);
      if (list.children[index] !== el) list.insertBefore(el, list.children[index] || null);
      paintCallRow(el, p);
    });
    put(part("meeting-callwarn"), c.warning);
    put(part("meeting-callnote"), c.note);
    // The person who pressed Call joined, or their button went: the focus stays in this part.
    const lost = focused && (!list.contains(document.activeElement) || !document.activeElement.getClientRects().length);
    if (opened) { field.focus(); box.scrollIntoView({ block: "nearest" }); } else if (lost) (c.open ? field : callKey).focus();
  }
  // ---- The agents in the meeting: a row each, its Ask box and its answer card ----
  // Rows are keyed by agent, as tiles are; the Ask box is built again only
  // when its form changes, so the words being typed and the focus stay.
  function agentRow(a) {
    const el = make("li", { class: "meeting-agent", "data-agent": a.id });
    el.innerHTML = `<div class="meeting-agentrow"><span class="meeting-agentface"></span><span class="meeting-agentwho"><span class="meeting-agentname"></span>`
      + `<span class="meeting-agentstate"></span><span class="meeting-agentreads hidden">reads the transcript</span></span><button type="button" class="btn meeting-askbtn" data-meeting="ask">${ICON.mic}Ask</button>`
      + `<button type="button" class="meeting-agentmore" data-meeting="agentMore" aria-haspopup="menu">${ICON.more}</button></div>`
      + `<p class="meeting-agentstage hidden"><span></span><button type="button" class="btn"></button></p>`
      + `<p class="meeting-agentvoice hidden"><span></span><span class="meeting-voicekeys"></span></p><p class="meeting-agenthold"></p>`
      + `<div class="meeting-menu meeting-agentmenu hidden" role="menu"></div><div class="meeting-askbox hidden"></div><div class="meeting-answer hidden"></div>`;
    return el;
  }
  function paintAsk(box, ask) {
    show(box, !!ask);
    if (!ask) { html(box, ""); box.__shape = ""; return; }
    const shape = `${ask.agent}|${ask.typed}`;
    if (box.__shape !== shape) {
      box.__shape = shape;
      const id = `meetingAsk-${ask.agent.replace(/[^\w-]/g, "")}`;
      html(box, `<p class="meeting-askstatus" role="status"></p><p class="meeting-asknotice hidden"></p>`
        + (ask.typed ? `<label class="meeting-sronly" for="${id}">Type to @${esc(ask.name)}</label><textarea id="${id}" class="meeting-askfield" rows="2" placeholder="Type to @${esc(ask.name)}"></textarea>`
          : `<p class="meeting-askwords"></p>`)
        + `<p class="meeting-askerror hidden" role="alert"></p><p class="meeting-askacts"><button type="button" class="btn primary" data-meeting="askSend">Send</button>`
        + `<button type="button" class="btn" data-meeting="askCancel">Cancel</button></p>`);
      const field = box.querySelector(".meeting-askfield");
      if (field) { field.value = ask.text; field.focus(); field.setSelectionRange(field.value.length, field.value.length); }
      else box.querySelector('[data-meeting="askSend"]').focus();
    }
    put(box.querySelector(".meeting-askstatus"), ask.status);
    const notice = box.querySelector(".meeting-asknotice");
    show(notice, !!ask.notice); put(notice, ask.notice);
    const words = box.querySelector(".meeting-askwords");
    if (words) put(words, ask.words);
    const error = box.querySelector(".meeting-askerror");
    show(error, !!ask.error); put(error, ask.error);
    for (const button of box.querySelectorAll("button")) button.disabled = ask.busy;
    const field = box.querySelector(".meeting-askfield");
    if (field) field.disabled = ask.busy;
  }
  // A held answer (the Outbox) or one not sent shows its sentence, never words, and no way into the chat.
  function paintAnswer(el, answer) {
    show(el, !!answer);
    el.classList.toggle("held", !!answer?.held);
    if (answer?.held) { html(el, `<p class="meeting-answerhead"><strong>@${esc(answer.name)}</strong></p><p class="meeting-answertext">${esc(answer.text)}</p>`); return; }
    html(el, answer ? `<p class="meeting-answerhead"><strong>@${esc(answer.name)}</strong>`
      + (answer.ts ? `<time datetime="${new Date(answer.ts).toISOString()}" title="${esc(fmtFull(answer.ts))}">${esc(fmtMessageTime(answer.ts))}</time>` : "")
      + `</p>${answer.checked?.checked_by ? `<p class="meeting-answerchecked">${outboxCheckedHtml(answer.checked)}</p>` : ""}<p class="meeting-answertext">${esc(answer.text)}</p><button type="button" class="btn" data-meeting="openAnswer" data-arg="${answer.id}">Open in chat</button>` : "");
  }
  // The meeting's screen on an agent's row (meetingstage.js): one button, so the focus stays on it through a change.
  function paintStage(el, stage) {
    show(el, !!stage);
    if (!stage) return;
    const [has, button] = el.children;
    put(has, stage.mine ? "Has the screen" : "");
    put(button, stage.mine ? "Take the screen back" : "Give the screen");
    attr(button, "data-meeting", stage.mine ? "stageTake" : "stageGive");
    attr(button, "title", stage.title);
    button.disabled = stage.off;
  }
  // Its answer read aloud (meetingvoice.js): what is read is not announced, or a screen reader would talk over it.
  // A button is kept while the row has a key of its id, whatever it says and whichever part it is about: a press that began lands.
  function paintVoiceKeys(el, box, keys) {
    const focused = box.contains(document.activeElement) ? document.activeElement : null;
    const kept = new Map([...box.children].map(b => [b.dataset.key, b]));
    const now = keys.map(k => {
      const b = kept.get(k.id) || make("button", { type: "button", class: "btn meeting-voicestop", "data-key": k.id, "data-meeting": k.press });
      put(b, k.label); attr(b, "data-arg", String(k.arg)); attr(b, "aria-label", k.title);
      return b;
    });
    if (now.length === box.children.length && now.every((b, at) => b === box.children[at])) return;
    box.replaceChildren(...now);
    // The key that was pressed is gone. The row takes the focus and says what became of it; never the key that would undo it.
    if (!focused) return;
    if (now.includes(focused)) focused.focus();
    else { attr(el, "tabindex", "-1"); el.focus(); }
  }
  function paintVoice(el, voice) {
    const box = el.querySelector(".meeting-agentvoice"), [text, keys] = box.children, hand = !!voice?.hand;
    show(box, !!voice);
    box.classList.toggle("on", !!voice?.on);
    box.classList.toggle("hand", hand);
    html(text, hand ? `<strong>Hand raised</strong> · ${esc(voice.text)}${voice.more ? ` <em>· ${voice.more} more after it</em>` : ""}` : esc(voice?.text || ""));
    paintVoiceKeys(el, keys, voice?.keys || []);
    put(el.querySelector(".meeting-agenthold"), voice?.hold || "");
  }
  // Hear agents and the note on online voices, over the rows; the pill says who speaks in place of the loca's name.
  function paintVoices(v) {
    const hear = part("meeting-hear"), note = part("meeting-voicenote");
    show(hear, !!v?.shown);
    hear.firstElementChild.checked = !!v?.on;
    show(note, !!v?.notice); put(note, v?.notice || "");
    const pill = part("meeting-pillvoice");
    show(pill, !!v?.pill);
    part("meeting-pillline").classList.toggle("speaks", !!v?.pill);
    if (!v?.pill) return;
    put(pill.firstElementChild, `@${v.pill.name} is speaking${v.pill.held ? " · your microphone waits" : ""}`);
    pill.lastElementChild.dataset.arg = v.pill.message;
    attr(pill.lastElementChild, "aria-label", `Stop @${v.pill.name} speaking`);
  }
  function paintAgentRow(el, a, ask, reads) {
    paintVoice(el, a.voice);
    const stage = el.querySelector(".meeting-agentstage");
    stage.lastChild.dataset.arg = a.id;
    paintStage(stage, a.stage);
    html(el.querySelector(".meeting-agentface"), faceHtml(a.name, "agent", a.id) + (a.voice?.hand ? `<span class="meeting-handmark" title="Hand raised">${ICON.hand}</span>` : ""));
    show(el.querySelector(".meeting-agentreads"), reads);
    html(el.querySelector(".meeting-agentname"), personRefHtml(a.id, a.name, `@${esc(a.name)}`));
    // Its voice line says more than "away", "ready" or "replying…" could, and one that speaks is not away. A hand may be up for an hour: it hides nothing.
    const state = a.voice && !a.voice.hand && ["away", "ready", "replying…"].includes(a.state) ? "" : a.state;
    put(el.querySelector(".meeting-agentstate"), state);
    const askBtn = el.querySelector(".meeting-askbtn");
    askBtn.dataset.arg = a.id;
    askBtn.disabled = !a.seated;
    attr(askBtn, "aria-pressed", String(a.asking));
    attr(askBtn, "aria-label", a.asking ? `Send to @${a.name}` : `Ask @${a.name}`);
    const more = el.querySelector(".meeting-agentmore");
    show(more, a.seated);
    more.dataset.arg = a.id;
    attr(more, "aria-expanded", String(agentMenuFor === a.id));
    attr(more, "aria-label", `Actions for @${a.name}`); attr(more, "title", `Actions for @${a.name}`);
    const menu = el.querySelector(".meeting-agentmenu");
    show(menu, agentMenuFor === a.id);
    attr(menu, "aria-label", `Actions for @${a.name}`);
    html(menu, agentMenuFor === a.id ? `<p class="meeting-menuhead">@${esc(a.name)}</p><button type="button" role="menuitem" class="meeting-menuitem danger" data-meeting="agentRemove" data-arg="${esc(a.id)}">${ICON.x}Remove from meeting</button>` : "");
    paintAsk(el.querySelector(".meeting-askbox"), a.asking ? ask : null);
    paintAnswer(el.querySelector(".meeting-answer"), a.asking ? null : a.answer);
    attr(el, "aria-label", `@${a.name}, ${[state, a.voice?.hand && "hand raised", a.voice?.text].filter(Boolean).join(", ")}${reads ? ", reads the transcript" : ""}`);
  }
  function paintAgents(t, reads) {
    paintVoices(t?.voice);
    const box = part("meeting-agents");
    show(box, !!t?.shown);
    if (!t?.shown) { addMenu = false; agentMenuFor = ""; html(part("meeting-agentlist"), ""); return; }
    const add = part("meeting-addagent");
    show(add, t.add);
    if (!t.add) addMenu = false;
    attr(add, "aria-expanded", String(addMenu));
    const menu = part("meeting-addmenu");
    show(menu, addMenu);
    html(menu, addMenu ? `<p class="meeting-menuhead">Agents seated in this loca</p>` + t.menu.map(a =>
      `<button type="button" role="menuitem" class="meeting-menuitem meeting-addable" data-meeting="agentAdd" data-arg="${esc(a.id)}"${a.eligible ? "" : ` aria-disabled="true"`}>`
      + `<span class="meeting-agentface">${faceHtml(a.name, "agent", a.id)}</span>@${esc(a.name)}</button>`).join("") : "");
    put(part("meeting-agentwarn"), t.warning);
    const list = part("meeting-agentlist");
    const ids = new Set(t.rows.map(a => a.id));
    if (agentMenuFor && !ids.has(agentMenuFor)) agentMenuFor = "";
    for (const el of [...list.children]) if (!ids.has(el.dataset.agent)) el.remove();
    t.rows.forEach((a, index) => {
      let el = list.querySelector(`[data-agent="${CSS.escape(a.id)}"]`);
      if (!el) el = agentRow(a);
      if (list.children[index] !== el) list.insertBefore(el, list.children[index] || null);
      paintAgentRow(el, a, t.ask, reads);
    });
  }
  // ---- The transcript (meetingtext.js decides): its banner, People | Text, the lines ----
  // A box rewritten keeps the focus on the button at the same place in it.
  function keepFocus(box, write) {
    const buttons = () => [...box.querySelectorAll("button")];
    const at = buttons().indexOf(document.activeElement);
    write();
    if (at >= 0 && !box.contains(document.activeElement)) (buttons()[at] || buttons()[0])?.focus();
  }
  function bannerHtml(b, warning) {
    const warn = warning ? `<p class="meeting-txwarn" role="alert">${esc(warning)}</p>` : "";
    if (!b) return warn;
    // A pending act (asked, not confirmed yet) is shown and cannot be pressed again.
    const acts = b.acts.length ? `<p class="meeting-txacts">${b.acts.map(a => `<button type="button" class="btn" data-meeting="${a.press}" data-arg="${a.arg}"${a.pending ? " disabled" : ""}>${esc(a.label)}</button>`).join("")}</p>` : "";
    if (b.kind === "off") return `<span class="meeting-txicon">${ICON.pencil}</span><p class="meeting-txhead"><strong>${esc(b.title)}</strong><span>${esc(b.by)}</span></p>${acts}${warn}`;
    return `<p class="meeting-txhead" role="status"><strong>${esc(b.title)}</strong>${b.by ? ` · ${esc(b.by)}` : ""}</p>`
      + (b.note ? `<p class="meeting-txnote">${esc(b.note)}</p>` : "") + `<p class="meeting-txbody">${esc(b.body)}</p>${acts}${warn}`;
  }
  function lineHtml(l) {
    const time = `<time${l.iso ? ` datetime="${l.iso}"` : ""}>${esc(l.at)}</time>`;
    if (l.kind !== "said") return `${time}<p>${esc(l.text)}</p>`;
    if (l.struck) return `${time}<p><strong>${esc(l.name)}</strong> <em>removed by speaker</em></p>`;
    // A line that woke an agent says so, for everyone to see.
    const chips = l.named.map(n => ` <span class="meeting-named" title="This line called @${esc(n)}">→ @${esc(n)}</span>`).join("");
    const strike = !l.strike ? "" : strikeFor === l.id
      ? `<span class="meeting-strikeask" role="group" aria-label="Remove these words?"><span>Remove these words from the transcript? Agents that already read them, and summaries, keep their copy.</span>`
        + `<button type="button" class="btn danger" data-meeting="strike" data-arg="${l.id}">Remove</button><button type="button" class="btn" data-meeting="strikeCancel">Cancel</button></span>`
      : `<button type="button" class="meeting-strike" data-meeting="strikeAsk" data-arg="${l.id}" aria-label="Remove your words of ${esc(l.at)}" title="Remove your words">${ICON.x}</button>`;
    return `${time}<p><strong>${esc(l.name)}</strong> ${esc(l.text)}${chips}</p>${strike}`;
  }
  // Lines are keyed by id and kept in their order; a line is rewritten only when it changes.
  function paintLines(list, lines) {
    const ids = new Set(lines.map(l => String(l.id)));
    for (const el of [...list.children]) if (!ids.has(el.dataset.line)) el.remove();
    lines.forEach((l, index) => {
      let el = list.querySelector(`[data-line="${l.id}"]`);
      if (!el) el = make("li", { "data-line": String(l.id) });
      if (list.children[index] !== el) list.insertBefore(el, list.children[index] || null);
      const cls = `meeting-tline ${l.kind}${l.struck ? " struck" : ""}`, body = lineHtml(l);
      if (el.className !== cls) el.className = cls;
      if (el.__html !== body) keepFocus(el, () => html(el, body));
    });
  }
  function paintTranscript(t) {
    const banner = part("meeting-transcript"), middle = part("meeting-middle");
    show(banner, !!t?.banner || !!t?.warning);
    banner.dataset.state = t?.banner?.kind || "";
    keepFocus(banner, () => html(banner, bannerHtml(t?.banner, t?.warning)));
    const tabs = part("meeting-tabs"), text = t?.tab === "text";
    show(tabs, !!t?.tabs);
    for (const button of tabs.querySelectorAll("[role=tab]")) {
      const on = (button.dataset.arg === "text") === text;
      attr(button, "aria-selected", String(on)); attr(button, "tabindex", on ? "0" : "-1");
    }
    const box = part("meeting-text"), list = box.querySelector(".meeting-textlist");
    const was = !box.classList.contains("hidden");
    // The newest line stays in view while the person reads at the end.
    const atEnd = middle.scrollHeight - middle.scrollTop - middle.clientHeight < 32;
    show(part("meeting-people"), !text); show(box, text);
    if (strikeFor && !t?.lines.some(l => l.id === strikeFor && l.strike)) strikeFor = 0;
    paintLines(list, text ? t.lines : []);
    const empty = box.querySelector(".meeting-textempty");
    put(empty, text ? t.empty : ""); show(empty, text && !!t.empty);
    if (text && (atEnd || !was)) middle.scrollTop = middle.scrollHeight;
  }
  // ---- The end line of a meeting that had a transcript: Text, Summarize, and the summary under it ----
  function paintEndLine(line, tr) {
    const started = Number(line.dataset.meeting);
    const sum = line.querySelector(".meetingline-sum");
    show(sum, tr.agents.length > 0);
    attr(sum, "aria-expanded", String(summaryFor === started));
    const picker = line.querySelector(".meetingline-picker"), open = summaryFor === started && tr.agents.length > 0;
    show(picker, open);
    html(picker, open ? `<p class="meeting-menuhead">Who writes the summary?</p>` + tr.agents.map(a =>
      `<button type="button" role="menuitem" class="meeting-menuitem" data-meeting="summarize" data-arg="${started} ${esc(a.name)}">`
      + `<span class="meeting-agentface">${faceHtml(a.name, "agent", a.id)}</span>@${esc(a.name)}${a.away ? `<span class="meeting-menunote">away</span>` : ""}</button>`).join("") : "");
    const s = tr.summaries[started], box = line.querySelector(".meetingline-summary");
    show(box, !!s);
    html(box, !s ? "" : s.state === "done" ? `Summary by @${esc(s.agent)} · <button type="button" class="meetingline-btn" data-meeting="openSummary" data-arg="${s.id}">Open</button>`
      : s.state === "held" ? `Summary by @${esc(s.agent)} · waiting for @${esc(s.approver)}` : s.state === "error" ? esc(s.error) : `Asked @${esc(s.agent)} to summarize…`);
  }
  function paintEndLines(tr) {
    const lines = [...document.querySelectorAll("#feed .meetingline[data-meeting]")];
    if (summaryFor && !lines.some(line => Number(line.dataset.meeting) === summaryFor)) summaryFor = 0;
    for (const line of lines) paintEndLine(line, tr);
  }
  function paintView(v) {
    const was = !!textView.parentElement;
    show(textView, !!v);
    document.body.classList.toggle("meeting-textview-open", !!v);
    const list = textView.querySelector(".meeting-textlist");
    if (!v) { textView.remove(); html(list, ""); return; }
    if (!was) document.body.append(textView);
    html(textView.querySelector("h2"), `<strong>Transcript</strong> · # ${esc(v.room)}`);
    put(textView.querySelector(".meeting-viewmeta"), v.meta);
    put(textView.querySelector(".meeting-viewkeep"), v.keep);
    paintLines(list, v.lines);
    const empty = textView.querySelector(".meeting-textempty");
    put(empty, v.empty); show(empty, !!v.empty);
    if (!was) textView.querySelector("[data-meeting=textViewClose]").focus();
  }
  function paintKeys(p) {
    const mute = key("mute", p.muted ? "Unmute microphone" : "Mute microphone", p.muted ? ICON.micOff : ICON.mic, { caption: p.muted ? "Unmute" : "Mute", pressedState: p.muted, cls: "meeting-mute" })
      + `<button type="button" class="meeting-micbtn" data-meeting="micmenu" aria-haspopup="menu" aria-expanded="${micMenu}" aria-label="Choose microphone" title="Choose microphone">${ICON.down}</button>`;
    const s = p.screen, shape = `${p.seated}|${p.muted}|${p.hand}|${p.heardOff}|${micMenu}|${s.shown}|${s.sharing}|${s.off}|${s.title}`;
    if (keys.__shape !== shape) {
      keys.__shape = shape;
      const focused = keys.contains(document.activeElement) ? document.activeElement.dataset.meeting : "";
      html(keys, `<span class="meeting-mutegroup">${mute}</span>`
        + (p.seated ? key("hand", p.hand ? "Lower your hand" : "Raise hand", ICON.hand, { caption: p.hand ? "Lower hand" : "Raise hand", pressedState: p.hand }) : "")
        + key("hear", p.heardOff ? "Turn their sound on" : "Turn their sound off", p.heardOff ? ICON.soundOff : ICON.sound, { caption: "Their sound", pressedState: p.heardOff })
        + (s.shown ? key("share", s.label, s.sharing ? ICON.screenOff : ICON.screen, { caption: s.caption, title: s.title, pressedState: s.sharing, off: s.off, cls: "meeting-share" }) : "")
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
    if (!p) { menuFor = ""; micMenu = false; confirming = ""; addMenu = false; agentMenuFor = ""; strikeFor = 0; return; }
    panel.dataset.phase = p.phase;
    html(part("meeting-head").querySelector("h2"), `<strong>Meeting</strong> · # ${esc(p.roomName)}`);
    put(part("meeting-pillname"), p.roomName);
    put(part("meeting-pillcount"), ` · ${p.people.length || 1}`);
    put(part("meeting-pilltime"), p.elapsed);
    part("meeting-dot").classList.toggle("on", p.connected);
    paintGrid(p);
    paintCalls(p.calls);
    paintAgents(p.table, !!p.text?.reads);
    paintTranscript(p.text);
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
    paintStarts(model.starts);
    paintPanel(model.panel);
    paintEndLines(model.transcript);
    paintView(model.transcript.view);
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
    // A meeting that had a transcript: its key (`meeting`), Text to read it, and Summarize.
    const started = Number(m.meeting) || 0;
    line.innerHTML = `${ICON.people}<span>${esc(m.text)}</span>`
      + (started ? `<span class="meetingline-acts"><span aria-hidden="true">·</span><button type="button" class="meetingline-btn" data-meeting="textView" data-arg="${started}">Text</button>`
        + `<button type="button" class="meetingline-btn meetingline-sum hidden" data-meeting="summaryMenu" data-arg="${started}" aria-haspopup="menu" aria-expanded="false">Summarize</button></span>` : "")
      + (m.ts ? `<time class="calltime" datetime="${new Date(Number(m.ts)).toISOString()}" title="${esc(fmtFull(m.ts))}"> · ${esc(fmtMessageTime(m.ts))}</time>` : "")
      + (started ? `<div class="meetingline-summary hidden"></div><div class="meeting-menu meetingline-picker hidden" role="menu" aria-label="Who writes the summary?"></div>` : "");
    if (started) { line.dataset.meeting = String(started); if (lastModel) paintEndLine(line, lastModel.transcript); }
    return line;
  }
  return { paint, lineEl, onPress: fn => { pressed = fn; } };
})();
