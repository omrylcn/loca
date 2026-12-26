"use strict";
// Copy text in a message's ⋯ menu: the message's words as written, Markdown and all, go to the clipboard and its bar says Copied.
// The item is built by msgactions.js with the rest of the menu; copyText
// (clipboard.js) falls back to a hidden textarea where the page has no
// secure context (a Building on plain http at a LAN address). This file is
// loaded before msgactions.js, so its click is answered while the menu is
// still open and the focus then goes back to ⋯ as for every other item.

const MESSAGE_COPY_ICON = `<svg class="msgcopyicon" viewBox="0 0 24 24" width="11" height="11" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/></svg>`;
const MESSAGE_COPIED_MS = 1800;   // how long the bar says Copied

// The menu's item, for a message with words; a message of files only has none.
function messageCopyItemHtml(m) {
  if (!String(m.text || "").trim()) return "";
  return `<button type="button" role="menuitem" tabindex="-1" class="seatmenuitem" data-copy-msg="${Number(m.id)}" aria-label="Copy the text of ${esc(m.sender)}'s message">${MESSAGE_COPY_ICON}Copy text</button>`;
}

const messageRow = id => document.querySelector(`#feed .row[data-id="${Number(id)}"]`);

// The words exactly as sent (m.text): not the HTML the chat draws, and not
// the address the chat writes in front of them. When no copy is possible,
// copyText selects the drawn words so Ctrl+C copies them.
async function copyMessageText(id) {
  const m = msgById.get(Number(id));
  if (!m) return;
  const ok = await copyText(String(m.text || ""), messageRow(id)?.querySelector(".body"));
  showMessageCopied(id, ok);
}

// A short word under the message's bar, kept in view while it shows.
function showMessageCopied(id, ok) {
  const row = messageRow(id);
  const bar = row?.querySelector(":scope > .lineacts");
  if (!bar) return;
  let tip = bar.querySelector(".copiedtip");
  if (!tip) {
    tip = document.createElement("span");
    tip.className = "copiedtip";
    tip.setAttribute("role", "status");
    bar.appendChild(tip);
  }
  tip.textContent = ok ? "Copied" : "Selected — press Ctrl+C";
  tip.classList.toggle("failed", !ok);
  row.classList.add("copied");
  clearTimeout(Number(tip.dataset.timer));
  tip.dataset.timer = String(setTimeout(() => {
    tip.remove();
    row.classList.remove("copied");
  }, MESSAGE_COPIED_MS));
}

$("feed").addEventListener("click", (event) => {
  const item = event.target.closest("#msgMenu [data-copy-msg]");
  if (item) copyMessageText(item.dataset.copyMsg);
});
