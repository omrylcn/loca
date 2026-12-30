"use strict";
// The loca's pin for everyone on the page: its bar above the chat, Pin for everyone in a message's menu, the `pin` frame.
//
// The server keeps one pinned message per loca (`GET/PUT/DELETE
// /rooms/:id/pin`); its Operator, the Master and Smasters change it, and the
// server says who may (`can_manage`). The bar shows it to everyone with the
// loca open, in one line: who wrote it and the first line of its words; a
// click goes to the message (or opens it as a thread when it is further
// back than the loaded chat), and `unpin ×` takes it down for those allowed
// while the loca is open. It sits above the open-poll bar and the person's
// own pin (chat.js), which stays theirs alone. A direct message, My loca and
// the Lobby have none.

const locaPin = (() => {
  const ICON = '<svg viewBox="0 0 24 24" width="15" height="15" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 4h6l-1 6 4 3v2H6v-2l4-3z"/><path d="M12 15v5"/></svg>';
  // `frames` counts the pin frames heard: an answer the server gave before
  // one of them is older than what the page already shows.
  const here = { room: null, pin: null, canManage: false, read: 0, frames: 0, sending: null };

  const path = room => `/rooms/${encodeURIComponent(room)}/pin`;
  // Who may change it here, now: the server's word, and the loca open (a
  // closed loca keeps showing its pin and takes no change).
  const mayChange = () => here.canManage && !state.settings?.archived;
  // Where a pin for everyone can be: a loca with seats of its own.
  const takesPin = room => !!room && !isPrivateParty(room) && room !== LOBBY_ROOM;

  async function load(room) {
    const read = ++here.read, frames = here.frames;
    let answer = null;
    if (takesPin(room)) {
      try {
        const response = await requestJson("GET", path(room));
        answer = response.ok ? await response.json() : null;
      } catch (e) {
        answer = null; // the server is away: what is shown stays, and the next connect reads again
      }
    }
    if (read !== here.read || room !== state.room) return;
    if (here.room !== room || (answer && here.frames === frames)) here.pin = answer?.pin || null;
    if (here.room !== room || answer) here.canManage = !!answer?.can_manage;
    here.room = room;
    draw();
  }

  // `pin` frame: the socket is the loca on screen's.
  function onFrame(f) {
    if (here.room !== state.room) return;
    here.frames++;
    here.pin = f?.pin || null;
    draw();
  }

  function barEl() {
    let el = $("locaPinBar");
    if (!el) {
      el = document.createElement("div");
      el.className = "pinnedbar locapinbar hidden";
      el.id = "locaPinBar";
      el.setAttribute("role", "region");
      el.setAttribute("aria-label", "Pinned for everyone");
    }
    // Above the open-poll bar and the person's own pin, whichever is first.
    const first = $("pollBar") || $("pinnedBar");
    if (el.nextElementSibling !== first) first.before(el);
    return el;
  }

  // The one line that says what is pinned: its first words, else its files.
  function pinnedWords(m) {
    const first = String(m.text || "").split("\n").find(line => line.trim()) || "";
    return messageExcerpt(first, 160) || (m.attachments || []).map(file => file.name).join(", ");
  }

  function draw() {
    const el = barEl();
    const m = here.pin?.message;
    if (!m || state.tab !== "chat" || here.room !== state.room) {
      el.classList.add("hidden");
      el.innerHTML = "";
      return;
    }
    const words = pinnedWords(m);
    const who = here.pin.by ? `Pinned for everyone by ${here.pin.by}` : "Pinned for everyone";
    el.classList.remove("hidden");
    el.innerHTML = `<span class="pinmark locapinmark" title="${esc(who)}">${ICON}</span>` +
      `<button type="button" class="pincontent locapingo" data-loca-pin-go="${Number(m.id)}" ` +
      `title="${esc(who)} · show the message" aria-label="${esc(`${who}. ${m.sender}: ${words}. Show the message`)}">` +
      `<span class="pinmeta"><span class="locapinlabel">Pinned for everyone · </span><span class="locapinwho">${esc(m.sender)}</span></span>` +
      `<span class="pintext">${esc(words)}</span></button>` +
      (mayChange()
        ? `<div class="pinactions"><button type="button" class="locapinunpin" data-loca-unpin title="Unpin for everyone" aria-label="Unpin for everyone">unpin ×</button></div>`
        : "");
  }

  // The ⋯ menu's item, for those the server lets change the pin.
  function menuItemHtml(m) {
    if (!mayChange() || here.room !== state.room || !m.id || m.kind === "call") return "";
    const pinned = Number(here.pin?.message?.id) === Number(m.id);
    const words = pinned ? "Unpin for everyone" : "Pin for everyone";
    return `<button type="button" role="menuitem" tabindex="-1" class="seatmenuitem" data-loca-pin="${Number(m.id)}" ` +
      `data-loca-pinned="${pinned}" aria-label="${esc(`${words}: ${m.sender}'s message`)}">` +
      `<span class="locapinitemicon">${ICON}</span>${words}</button>`;
  }

  // One change at a time in a loca, sent once. Every page hears it from the
  // `pin` frame, this one too: the answer says only what went wrong.
  async function change(method, body) {
    const room = state.room;
    if (here.sending === room) return;
    here.sending = room;
    let wrong = "";
    try {
      const response = await requestJson(method, path(room), body);
      if (!response.ok) wrong = `The pin for everyone did not change: ${(await response.text()).trim() || `HTTP ${response.status}`}.`;
    } catch (e) {
      wrong = "The server did not answer. The pin for everyone may not have changed.";
    }
    if (here.sending === room) here.sending = null;
    if (wrong && room === state.room) addSys(wrong);
  }

  function go(id) {
    switchTab("chat");
    if (document.querySelector(`#feed .row[data-id="${Number(id)}"]`)) gotoMsg(Number(id));
    else openThread(Number(id));
  }

  document.addEventListener("click", event => {
    const item = event.target.closest?.("#msgMenu [data-loca-pin]");
    if (item) {
      const id = Number(item.dataset.locaPin);
      if (item.dataset.locaPinned === "true") change("DELETE");
      else change("PUT", { message_id: id });
      return;
    }
    const bar = event.target.closest?.("#locaPinBar");
    if (!bar) return;
    if (event.target.closest("[data-loca-unpin]")) change("DELETE");
    else if (event.target.closest("[data-loca-pin-go]")) go(bar.querySelector("[data-loca-pin-go]").dataset.locaPinGo);
  });
  // Another loca on screen: nothing of the last one's shows until its pin is
  // read, on its history (every connect, so a change missed while away too).
  document.addEventListener("loca-view", event => {
    if (event.detail?.room !== here.room) {
      here.read++;
      here.room = event.detail?.room || null;
      here.pin = null;
      here.canManage = false;
    }
    draw();
  });
  document.addEventListener("loca-history", event => load(event.detail?.room || state.room));
  document.addEventListener("loca-settings", () => draw());
  document.addEventListener("loca-building-cleared", () => { here.room = null; here.pin = null; here.canManage = false; draw(); });

  return { onFrame, menuItemHtml };
})();
