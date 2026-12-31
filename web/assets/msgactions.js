"use strict";
// A message's ⋯ menu (docs/using-loca.md "Message actions"). The bar keeps
// react and reply; the rest is here: pin or unpin (for oneself, and for
// everyone where allowed: locapin.js), Listen or Stop on an
// agent's message (speech.js), Save to Notes, and Copy text (messagecopy.js).
// The menu is built when it opens, from what applies at that moment, and is
// put inside the message's row: the feed's own handlers answer its items as
// they answered the bar's buttons (app.js pins, speech.js reads, messagecopy.js
// copies). It looks like the roster's seat
// menu (roster.css) and is fixed to the screen, so opening it moves neither
// the message nor the feed. One menu is open at a time.

let msgMenuTrigger = null;   // the ⋯ button whose menu is open

function msgMoreHtml(m) {
  return m.id
    ? `<button type="button" class="msgmore" data-msg-more="${Number(m.id)}" aria-haspopup="menu" aria-expanded="false" aria-label="More actions for ${esc(m.sender)}'s message" title="More actions">⋯</button>`
    : "";
}

function msgMenuEl() {
  let menu = $("msgMenu");
  if (!menu) {
    menu = document.createElement("div");
    menu.id = "msgMenu";
    menu.className = "seatmenu msgmenu";
    menu.setAttribute("role", "menu");
  }
  return menu;
}

// Why a note cannot be written from `m` here now, or "" when it can: Notes
// on in this loca (a direct message always has them), its notes not
// read-only (notes.js), and words to save. The menu offers Save to Notes
// only then; a press that comes after the answer changed says why.
function messageNoteRefusal(m) {
  if (!extensionOn("notes")) return "Notes are off in this loca, so the message was not saved.";
  if (notesReadOnly()) return messageNotesReadOnly();
  if (!String(m.text || "").trim()) return "This message has no words to save.";
  return "";
}
const messageNoteWritable = m => !messageNoteRefusal(m);

function msgMenuItemsHtml(m) {
  const id = Number(m.id);
  const pinned = Number(state.pinned?.id) === id;
  const pin = `<button type="button" role="menuitem" tabindex="-1" class="seatmenuitem" data-pin="${id}" aria-label="${pinned ? `Unpin ${esc(m.sender)}'s message` : `Pin ${esc(m.sender)}'s message for yourself`}">⌖ ${pinned ? "Unpin" : "Pin"}</button>`;
  const saving = messageNoteSaves.has(JSON.stringify([state.room, id]));
  const note = messageNoteWritable(m)
    ? `<button type="button" role="menuitem" tabindex="-1" class="seatmenuitem" data-save-note="${id}"${saving ? ` aria-disabled="true"` : ""}>✎ ${saving ? "Saving to Notes…" : "Save to Notes"}</button>`
    : "";
  return pin + locaPin.menuItemHtml(m) + speechMenuItemHtml(m) + note + messageCopyItemHtml(m);
}

const msgMenuItems = () => [...msgMenuEl().querySelectorAll("[role='menuitem']")];

// Below its button, its right edge on the button's; above it when the feed
// has no room below (the composer is not covered), and never off the screen.
function placeMsgMenu() {
  const menu = msgMenuEl();
  const r = msgMenuTrigger.getBoundingClientRect();
  const feed = $("feed").getBoundingClientRect();
  const w = menu.offsetWidth, h = menu.offsetHeight;
  const left = Math.max(8, Math.min(r.right - w, window.innerWidth - w - 8));
  const floor = Math.min(window.innerHeight, feed.bottom) - 4;
  let top = r.bottom + 4;
  const up = top + h > floor;
  if (up) top = Math.max(8, r.top - 4 - h);
  menu.style.left = `${Math.round(left)}px`;
  menu.style.top = `${Math.round(top)}px`;
  menu.classList.toggle("up", up);
}

function openMsgMenu(trigger, { last = false } = {}) {
  const m = msgById.get(Number(trigger.dataset.msgMore));
  const row = trigger.closest(".row");
  if (!m || !row) return;
  const menu = msgMenuEl();
  menu.innerHTML = msgMenuItemsHtml(m);
  menu.setAttribute("aria-label", `Actions for ${m.sender}'s message`);
  row.appendChild(menu);
  row.classList.add("menuopen");
  msgMenuTrigger = trigger;
  trigger.setAttribute("aria-expanded", "true");
  trigger.setAttribute("aria-controls", "msgMenu");
  placeMsgMenu();
  const items = msgMenuItems();
  (last ? items[items.length - 1] : items[0])?.focus({ preventScroll: true });
}

function closeMsgMenu(returnFocus = false) {
  const trigger = msgMenuTrigger;
  if (!trigger) return;
  msgMenuTrigger = null;
  msgMenuEl().remove();
  trigger.closest(".row")?.classList.remove("menuopen");
  trigger.setAttribute("aria-expanded", "false");
  trigger.removeAttribute("aria-controls");
  if (returnFocus && trigger.isConnected) trigger.focus({ preventScroll: true });
}

/* ---- Save to Notes ---- */
// A note from a message, as the chat shows it: titled by its first words in
// plain text; its body a line naming who wrote it and when, the message it
// answers, the words with the address they were sent to, and the names of
// its attachments. Its key is the message's (message-<id>), so saving the
// same message again finds the note this action made; a key someone gave a
// note of their own is passed over, and a second copy is made only by
// asking for one. The server keeps keys unique, so two tabs saving at once
// still make one note.
const MESSAGE_NOTE_TITLE_MAX = 60;   // in characters as seen
const messageNoteSaves = new Set();  // [room, id] being saved now

// The text cut into the characters a person sees: an emoji or an accented
// letter is one, never half of one.
function seenCharacters(text) {
  if (typeof Intl !== "undefined" && Intl.Segmenter) {
    return Array.from(new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(text), part => part.segment);
  }
  return Array.from(text);
}

// Words cut at the end of one, with an ellipsis, where they are longer than
// `max` characters as seen. `partial`: they came cut, so the last piece may be
// half a word and goes too. A no-break space holds two words together here.
function cutAtWord(words, max, partial = false) {
  const seen = seenCharacters(words);
  if (seen.length <= max && !partial) return words.replace(/\u00a0/g, " ");
  const head = seen.slice(0, max + 1).join("");
  const space = head.lastIndexOf(" ");
  const cut = space > max / 3 ? head.slice(0, space) : seen.slice(0, max).join("");
  return cut.replace(/\u00a0/g, " ").replace(/[\s.,;:!?–-]+$/, "") + "…";
}

// Markdown text as words in one line: what the chat draws (renderMarkdown says
// what is a mark), a numbered item held to its number, and none of the marks
// the chat leaves as typed.
function plainWords(text) {
  const drawn = document.createElement("template");
  drawn.innerHTML = renderMarkdown(String(text || "").replace(/^\s*#{4,6}\s+/gm, "").replace(/~~|!(?=\[[^[\]\n]*\]\()/g, ""))
    .replace(/<(?=\/?(?:p|li|h[1-3]|t[hdr]|pre|hr|br|blockquote)\b)/g, " <");
  for (const list of drawn.content.querySelectorAll("ol")) [...list.children].forEach((item, at) => item.prepend(`${list.start + at}.\u00a0`));
  return drawn.content.textContent.replace(/[^\S\u00a0]+/g, " ").trim();
}

// One line of a poll as words (pollview.js): the marks inside it go, and a
// "-", "#", ">" or number it begins with stays, for there it is meant.
function inlineWords(text) {
  const drawn = document.createElement("template");
  drawn.innerHTML = renderMarkdownInline(text);
  return drawn.content.textContent;
}

// The one line that stands for a message elsewhere: the quote above a reply
// (chat.js, threads.js), the reply bar (api.js), a loca's last words on its
// card (home.js). `partial`: the text came cut, so a mark may be left open.
function messageExcerpt(text, max, partial = false) {
  // Far more than a line shows, marks and addresses counted; not a long message.
  const source = String(text || "").slice(0, 2000);
  const words = plainWords(source) || source.trim();
  return cutAtWord(partial ? words.replace(/\[([^\]]*)(\]\([^)]*)?$/, "$1").replace(/`+|\*\*+/g, "") : words, max, partial);
}

function messageNoteTitle(m) {
  const said = String(m.text || "").replace(/```[\s\S]*?(```|$)/g, " ").replace(/<\/?[a-z][^>]*>/gi, " ");
  return cutAtWord(plainWords(said), MESSAGE_NOTE_TITLE_MAX) || `Message from ${m.sender}`;
}

// The note is stored text that others read later, wherever they are: the
// time is written in one fixed form in UTC, not in the saver's language or
// time zone, so it reads the same to everyone and the line that holds it
// can be recognised again (messageNoteIsFrom).
const MESSAGE_NOTE_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
function messageNoteWhen(ts) {
  const d = new Date(Number(ts) || Date.now());
  const two = n => String(n).padStart(2, "0");
  return `${d.getUTCDate()} ${MESSAGE_NOTE_MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}, ${two(d.getUTCHours())}:${two(d.getUTCMinutes())} UTC`;
}

function messageNoteFirstLine(m) {
  return `From @${m.sender} · ${messageNoteWhen(m.ts)}`;
}

// A file's name as one line of literal text in the note: line breaks and
// control characters become spaces, and it stands in a code span, where
// Markdown means nothing (a backtick in it would end the span: it becomes ').
function messageNoteFileName(name) {
  const plain = String(name || "file").replace(/[\u0000-\u001f\u007f\u2028\u2029]+/g, " ").replace(/`/g, "'").trim();
  return `\`${plain || "file"}\``;
}

function messageNoteBody(m) {
  const answered = m.reply_to ? msgById.get(Number(m.reply_to)) : null;
  const sender = answered?.sender || m.reply_to_sender;
  const reply = !m.reply_to ? [] : [sender ? `In reply to @${sender}` : "In reply to an earlier message"];
  const files = (m.attachments || []).map(a => `- ${messageNoteFileName(a.name)} (attachment)`);
  return [
    [messageNoteFirstLine(m), ...reply].join("\n"),
    messageSource(m),
    ...(files.length ? [["Attachments:", ...files].join("\n")] : []),
  ].join("\n\n");
}

// A note this action made from `m` and nobody changed since: its body is
// what saving the message would write now.
function messageNoteIsFrom(note, m) {
  return String(note?.body || "") === messageNoteBody(m);
}
// A note this action made, from this message or another, edited or not:
// its first line has the form above. A note someone keyed by hand has not.
const MESSAGE_NOTE_FIRST_LINE = /^From @\S+ · \d{1,2} [A-Z][a-z]{2} \d{4}, \d\d:\d\d UTC$/;
function messageNoteMadeHere(note) {
  return MESSAGE_NOTE_FIRST_LINE.test(String(note?.body || "").split("\n")[0]);
}

// A closed loca, or a read-only conversation: its notes are read-only too.
function messageNotesReadOnly() {
  return isDm(state.room)
    ? "This conversation is read-only and so are its notes, so the message was not saved."
    : "This loca is closed and its notes are read-only, so the message was not saved.";
}

// The sentence a refused or failed save shows, by the server's answer. The
// server's own words are not shown: they are for programs.
function messageNoteFailure(status, text) {
  if (status === 403 && /extension is off/.test(text)) return "Notes are off in this loca, so the message was not saved.";
  if (status === 401 || status === 403) return `You may not write notes in ${notesPlace()}, so the message was not saved.`;
  if (status === 409) return messageNotesReadOnly();
  if (status === 413) return "This message is too long for a note, so it was not saved.";
  if (status >= 500) return "The server could not save the note. Nothing was saved; try again.";
  return "The server did not accept this note, so nothing was saved.";
}

// The line under the message that says what became of the save.
function messageNoteLine(id) {
  const row = document.querySelector(`#feed .row[data-id="${Number(id)}"]`);
  const bubble = row?.querySelector(".bubble");
  if (!bubble) return null;
  let line = bubble.querySelector(".notesaved");
  if (!line) {
    line = document.createElement("div");
    line.className = "notesaved";
    line.setAttribute("role", "status");
    line.setAttribute("aria-live", "polite");
    bubble.insertBefore(line, bubble.querySelector(":scope > .attachments, :scope > .reactions"));
  }
  return line;
}

function showMessageNote(id, words, { key = "", again = false, failed = false } = {}) {
  const line = messageNoteLine(id);
  if (!line) return;
  line.classList.toggle("failed", failed);
  line.replaceChildren(document.createTextNode(words));
  const action = (label, data, value) => {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset[data] = value;
    button.textContent = label;
    line.append(" ", button);
  };
  if (key) action("Open note", "openNote", key);
  if (again) action("Save another copy", "saveNoteAgain", String(id));
}

async function saveMessageNote(id, { copy = false } = {}) {
  const m = msgById.get(Number(id));
  if (!m) return;
  const refusal = messageNoteRefusal(m);
  if (refusal) { showMessageNote(m.id, refusal, { failed: true }); return; }
  const room = state.room, context = state.locaContext, gen = state.buildingGen;
  // One save of a message at a time: a second press while the first is on
  // its way does nothing.
  const flight = JSON.stringify([room, Number(m.id)]);
  if (messageNoteSaves.has(flight)) return;
  messageNoteSaves.add(flight);
  const title = messageNoteTitle(m);
  const base = `message-${Number(m.id)}`;
  const note = { title, body: messageNoteBody(m), by: state.name, by_type: "user", can_write: [] };
  const stale = () => state.room !== room || state.locaContext !== context || buildingStale(gen);
  showMessageNote(m.id, "Saving to Notes…");
  try {
    await fetchNotes();   // the notes as they are now, to know whose each key is
    if (stale()) return;
    // The notes under this message's keys (message-<id>, message-<id>-N):
    // one still as this action wrote it is the one already there; one this
    // action wrote and someone changed since is the person's to choose
    // about, and nothing is saved yet. Other notes under them are passed over.
    const ours = Object.values(state.notes)
      .filter(held => held.key === base || new RegExp(`^${base}-\\d+$`).test(held.key));
    const same = copy ? null : ours.find(held => messageNoteIsFrom(held, m));
    if (same) {
      showMessageNote(m.id, `Already in Notes as “${same.title || same.key}”.`, { key: same.key, again: true });
      return;
    }
    const changed = copy ? null : ours.find(held => messageNoteMadeHere(held));
    if (changed) {
      showMessageNote(m.id, "A note from this message exists (changed since).", { key: changed.key, again: true });
      return;
    }
    // The next free key; a key taken meanwhile is looked at again (another
    // tab may have saved this very message).
    let n = copy ? 2 : 1;
    for (let tries = 0; tries < 100; tries++) {
      const key = n === 1 ? base : `${base}-${n}`;
      const held = state.notes[key];
      if (held) {
        if (!copy && messageNoteIsFrom(held, m)) {
          showMessageNote(m.id, `Already in Notes as “${held.title || key}”.`, { key, again: true });
          return;
        }
        n++;
        continue;
      }
      const r = await postNote(room, { ...note, key });
      if (stale()) return;
      if (r.ok) {
        onNoteFrame(await r.json());
        showMessageNote(m.id, `Saved to Notes as “${title}”.`, { key });
        return;
      }
      const text = (await r.text()).trim();
      if (stale()) return;
      if (r.status === 409 && /exists/.test(text)) {
        await fetchNotes();
        if (stale()) return;
        if (!state.notes[key]) n++;   // gone again, or unreadable: not this key
        continue;
      }
      showMessageNote(m.id, messageNoteFailure(r.status, text), { failed: true });
      return;
    }
    showMessageNote(m.id, "Too many notes already hold this message's key; nothing was saved.", { failed: true });
  } catch (error) {
    if (!stale()) showMessageNote(m.id, "Could not reach the server, so nothing was saved. Try again.", { failed: true });
  } finally {
    messageNoteSaves.delete(flight);
  }
}

// The Notes tab, with this note in view.
async function openMessageNote(key) {
  if (!state.notes[key]) await fetchNotes();
  switchTab("notes");
  renderNotes(key);
  const card = [...document.querySelectorAll("#noteList .notecard")]
    .find(el => el.querySelector(".nkey")?.textContent === key);
  if (!card) return;
  card.tabIndex = -1;
  card.scrollIntoView({ block: "center" });
  card.focus({ preventScroll: true });
}

/* ---- wiring ---- */
$("feed").addEventListener("click", (event) => {
  const more = event.target.closest("[data-msg-more]");
  if (more) {
    const same = msgMenuTrigger === more;
    closeMsgMenu();
    if (!same) openMsgMenu(more);
    return;
  }
  const item = event.target.closest("#msgMenu [role='menuitem']");
  if (item) {
    // Pin (app.js), Listen (speech.js) and Copy text (messagecopy.js)
    // have answered already. A save
    // already on its way ignores the press (saveMessageNote).
    if (item.dataset.saveNote) saveMessageNote(item.dataset.saveNote);
    closeMsgMenu(true);
    return;
  }
  const open = event.target.closest(".notesaved [data-open-note]");
  if (open) { openMessageNote(open.dataset.openNote); return; }
  const again = event.target.closest(".notesaved [data-save-note-again]");
  if (again) saveMessageNote(again.dataset.saveNoteAgain, { copy: true });
});

$("feed").addEventListener("keydown", (event) => {
  const more = event.target.closest("[data-msg-more]");
  if (more && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
    event.preventDefault();
    closeMsgMenu();
    openMsgMenu(more, { last: event.key === "ArrowUp" });
    return;
  }
  if (!event.target.closest("#msgMenu")) return;
  const items = msgMenuItems();
  const at = items.indexOf(document.activeElement);
  if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeMsgMenu(true); }
  else if (event.key === "ArrowDown") { event.preventDefault(); items[(at + 1) % items.length]?.focus(); }
  else if (event.key === "ArrowUp") { event.preventDefault(); items[(at - 1 + items.length) % items.length]?.focus(); }
  else if (event.key === "Home") { event.preventDefault(); items[0]?.focus(); }
  else if (event.key === "End") { event.preventDefault(); items[items.length - 1]?.focus(); }
  // Tab leaves from the ⋯ button, as if the menu had not been opened.
  else if (event.key === "Tab") closeMsgMenu(true);
});

document.addEventListener("pointerdown", (event) => {
  if (!msgMenuTrigger || event.target.closest?.("#msgMenu, [data-msg-more]")) return;
  closeMsgMenu();
});
// The feed scrolls under the fixed menu: it follows its message, and closes
// once the message has left the feed's view.
$("feed").addEventListener("scroll", () => {
  if (!msgMenuTrigger) return;
  const r = msgMenuTrigger.getBoundingClientRect(), feed = $("feed").getBoundingClientRect();
  if (!msgMenuTrigger.isConnected || r.bottom < feed.top || r.top > feed.bottom) closeMsgMenu();
  else placeMsgMenu();
});
window.addEventListener("resize", () => closeMsgMenu());
// The feed drawn again under an open menu (another loca, a repaint, a
// rename): the menu goes with its message. Focus that was in it goes to the
// message's ⋯ if the message is drawn again, else to the message box, or,
// where one may not write (at the door, a closed loca), to the feed.
new MutationObserver(() => {
  const trigger = msgMenuTrigger;
  if (!trigger || trigger.isConnected) return;
  const lost = !document.activeElement || document.activeElement === document.body || msgMenuEl().contains(document.activeElement);
  closeMsgMenu();
  if (!lost) return;
  const again = $("feed").querySelector(`[data-msg-more="${Number(trigger.dataset.msgMore)}"]`);
  const box = $("msg");
  if (again) again.focus({ preventScroll: true });
  else if (box && !box.disabled && box.getClientRects().length) box.focus({ preventScroll: true });
  else {
    if (!$("feed").hasAttribute("tabindex")) $("feed").tabIndex = -1;
    $("feed").focus({ preventScroll: true });
  }
}).observe($("feed"), { childList: true });
