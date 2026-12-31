"use strict";
// The chat feed: drawing a message (Markdown, attachments, call lines, sender
// tags), reactions, pins and scrolling.
const reactionByMessage = new Map();
const locaReactionSet = ["✓", "✦", "!", "♥"];

function reactionKey(messageId, emoji) { return `${messageId}\u0000${emoji}`; }
// The chips a message wears, a dashed "+" after them that opens the same
// picker as the hover "♡ react" (on someone else's message only: one does not
// react to one's own), and a quiet line naming who reacted with each mark.
function reactionHtml(messageId) {
  const shown = locaReactionSet
    .map(emoji => [emoji, reactionByMessage.get(reactionKey(messageId, emoji)) || []])
    .filter(([, actors]) => actors.length);
  const marks = shown.map(([emoji, actors]) => {
    const mine = actors.includes(state.name);
    return `<button type="button" class="reactionchip${mine ? " mine" : ""}" data-react="${messageId}" data-emoji="${emoji}" aria-pressed="${mine}" title="${esc(actors.join(", "))}">${emoji}<span>${actors.length}</span></button>`;
  }).join("");
  const message = msgById.get(Number(messageId));
  const mayReact = !!message && message.sender !== state.name;
  const add = shown.length && mayReact
    ? `<button type="button" class="reactadd" data-reactadd="${messageId}" aria-label="Add a reaction" title="Add a reaction">+</button>`
    : "";
  const who = shown.length
    ? `<span class="reactwho">${shown.map(([emoji, actors]) => `${emoji} ${esc(actors.join(", "))}`).join(" · ")}</span>`
    : "";
  return `<div class="reactions" data-reactions="${messageId}">${marks}${add}${who}</div>`;
}
// Open (or close) a message's reaction picker, closing any other one. The
// hover "♡ react" and the "+" chip both come here.
function toggleReactionPicker(messageId) {
  const panel = document.querySelector(`[data-picker="${Number(messageId)}"]`);
  document.querySelectorAll(".reactionpicker").forEach(p => { if (p !== panel) p.classList.add("hidden"); });
  panel?.classList.toggle("hidden");
}
function renderMessageReactions(messageId) {
  const host = document.querySelector(`[data-reactions="${messageId}"]`);
  if (host) host.outerHTML = reactionHtml(messageId);
}
function applyReactionSummary(reaction) {
  reactionByMessage.set(reactionKey(reaction.message_id, reaction.emoji), reaction.actors || []);
  renderMessageReactions(reaction.message_id);
}
async function fetchReactions() {
  if (!state.room) return;
  const room = state.room;
  const response = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/reactions`, { headers: adminHeaders({}) });
  if (!response.ok || room !== state.room) return;
  reactionByMessage.clear();
  for (const reaction of await response.json()) applyReactionSummary(reaction);
}
async function setReaction(messageId, emoji) {
  const message = msgById.get(Number(messageId));
  if (!message || message.sender === state.name) return;
  const actors = reactionByMessage.get(reactionKey(messageId, emoji)) || [];
  const active = !actors.includes(state.name);
  const response = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/messages/${messageId}/reactions`, {
    method: "POST",
    headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ emoji, active, reactor: state.name, reactor_type: "user" }),
  });
  if (!response.ok) {
    addSys(`reaction failed: ${await response.text()}`);
    return;
  }
  // Render the server-confirmed summary immediately. Previously the UI waited
  // only for the WebSocket echo, so a delayed/missed echo made a successful
  // reaction look as if nothing happened. A later WS frame is idempotent.
  applyReactionSummary(await response.json());
}
// Safe Markdown rendering and the live chat feed.
// Notes are durable shared memory, so Markdown is rendered without trusting
// author-supplied HTML. Only a small, readable subset is supported; every
// other character is escaped before it reaches innerHTML.
function markdownHref(href) {
  return /^(https?:\/\/|mailto:|\/(?!\/)|#)/i.test(String(href));
}

function renderMarkdownInline(text, linkHref = href => (markdownHref(href) ? href : "")) {
  const source = String(text);
  // A link's text holds no `[`, and its address may hold one level of
  // balanced parentheses (`…/wiki/Foo_(bar)`). Each alternative starts with
  // its own character, so a failed search does not backtrack: an unclosed
  // `[` or `](` must not be searched again from every position.
  const pattern = /(`[^`\n]+`|\[[^[\]\n]+\]\((?:[^()\s]|\([^()\s]*\))+\))/g;
  let html = "";
  let cursor = 0;

  // "task #N" opens that task (taskview.js).
  const renderPlain = (plain) => taskRefLinks(esc(plain))
    .replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>")
    .replace(/__([^_\n]+)__/g, "<strong>$1</strong>")
    .replace(/(^|[^\w])\*([^*\n]+)\*/g, "$1<em>$2</em>")
    .replace(/(^|[^\w])_([^_\n]+)_/g, "$1<em>$2</em>");

  for (const match of source.matchAll(pattern)) {
    html += renderPlain(source.slice(cursor, match.index));
    const token = match[0];
    if (token.startsWith("`")) {
      html += `<code class="inline">${esc(token.slice(1, -1))}</code>`;
    } else {
      const link = token.match(/^\[([^\]]+)\]\((.+)\)$/), href = link && linkHref(link[2]);
      if (href) {
        html += `<a href="${esc(href)}" target="_blank" rel="noopener noreferrer">${esc(link[1])}</a>`;
      } else {
        html += renderPlain(token);
      }
    }
    cursor = match.index + token.length;
  }
  return html + renderPlain(source.slice(cursor));
}

function markdownTableCells(line) {
  const trimmed = String(line).trim().replace(/^\|/, "").replace(/\|$/, "");
  return trimmed.includes("|") ? trimmed.split("|").map(cell => cell.trim()) : [];
}

// `breaks`: a line break the writer typed stays a line break, as in a chat;
// without it (Notes, Wiki, Vault) the lines of a paragraph join, as in
// Markdown. `linkHref` turns a link's address into the one to open, or "".
function renderMarkdown(text, { breaks = false, linkHref } = {}) {
  const inline = line => renderMarkdownInline(line, linkHref);
  const lines = String(text || "").replace(/\r\n?/g, "\n").split("\n");
  const html = [];
  let paragraph = [];
  let listType = null, listStart = 1;
  let listItems = [];
  let quote = [];
  let code = null;

  const joined = part => breaks ? part.map(inline).join("<br>") : inline(part.join(" "));
  const flushParagraph = () => {
    if (paragraph.length) html.push(`<p>${joined(paragraph)}</p>`);
    paragraph = [];
  };
  const flushList = () => {
    if (listType) html.push(`<${listType}${listStart === 1 ? "" : ` start="${listStart}"`}${listType === "ol" && listStart + listItems.length > 100 ? ` class="wide"` : ""}>${listItems.map(item => `<li>${joined(item)}</li>`).join("")}</${listType}>`);
    listType = null;
    listItems = [];
  };
  const flushQuote = () => {
    if (quote.length) html.push(`<blockquote>${quote.map(inline).join("<br>")}</blockquote>`);
    quote = [];
  };
  const flushText = () => { flushParagraph(); flushList(); flushQuote(); };

  for (let lineIndex = 0; lineIndex < lines.length; lineIndex += 1) {
    const line = lines[lineIndex];
    if (code !== null) {
      if (/^\s*```\s*$/.test(line)) {
        html.push(`<pre class="code"><code>${esc(code.join("\n"))}</code></pre>`);
        code = null;
      } else {
        code.push(line);
      }
      continue;
    }
    if (/^\s*```(?:[\w.+-]+)?\s*$/.test(line)) {
      flushText();
      code = [];
      continue;
    }
    if (!line.trim()) { flushText(); continue; }

    const headerCells = markdownTableCells(line);
    const dividerCells = markdownTableCells(lines[lineIndex + 1] || "");
    const isTable = headerCells.length > 0
      && dividerCells.length === headerCells.length
      && dividerCells.every(cell => /^:?-{3,}:?$/.test(cell));
    if (isTable) {
      flushText();
      const alignments = dividerCells.map(cell => cell.startsWith(":") && cell.endsWith(":")
        ? "center" : cell.endsWith(":") ? "right" : "left");
      const rows = [];
      lineIndex += 2;
      while (lineIndex < lines.length) {
        const cells = markdownTableCells(lines[lineIndex]);
        if (!cells.length) break;
        rows.push(cells);
        lineIndex += 1;
      }
      lineIndex -= 1;
      const header = headerCells.map((cell, index) => `<th style="text-align:${alignments[index]}">${inline(cell)}</th>`).join("");
      const body = rows.map(cells => `<tr>${headerCells.map((_, index) => `<td style="text-align:${alignments[index]}">${inline(cells[index] || "")}</td>`).join("")}</tr>`).join("");
      html.push(`<div class="tablewrap"><table><thead><tr>${header}</tr></thead><tbody>${body}</tbody></table></div>`);
      continue;
    }

    const heading = line.match(/^\s{0,3}(#{1,3})\s+(.+)$/);
    if (heading) {
      flushText();
      const level = heading[1].length;
      html.push(`<h${level}>${inline(heading[2])}</h${level}>`);
      continue;
    }
    if (/^\s{0,3}([-*_])(?:\s*\1){2,}\s*$/.test(line)) {
      flushText();
      html.push("<hr>");
      continue;
    }
    const quoted = line.match(/^\s{0,3}>\s?(.*)$/);
    if (quoted) {
      flushParagraph(); flushList();
      quote.push(quoted[1]);
      continue;
    }
    const unordered = line.match(/^\s*[-+*]\s+(.+)$/);
    const ordered = line.match(/^\s*(\d{1,9})[.)]\s+(.+)$/);   // the first item's number is the list's
    if (unordered || ordered) {
      flushParagraph(); flushQuote();
      const nextType = unordered ? "ul" : "ol";
      if (listType !== nextType) { flushList(); listStart = ordered ? Number(ordered[1]) : 1; }
      listType = nextType;
      listItems.push([unordered ? unordered[1] : ordered[2]]);
      continue;
    }
    // An indented line goes on with the list item above it.
    if (listType && /^\s/.test(line)) { listItems.at(-1).push(line.trim()); continue; }
    flushList(); flushQuote();
    paragraph.push(line.trim());
  }
  if (code !== null) html.push(`<pre class="code"><code>${esc(code.join("\n"))}</code></pre>`);
  flushText();
  return html.join("");
}

// Chat uses the same deliberately small, safe Markdown subset as Notes, and
// keeps every line break the writer typed. After
// escaping and rendering Markdown, mention styling is applied only to text
// nodes, never inside links or code.
function renderChatMarkdown(text) {
  const template = document.createElement("template");
  template.innerHTML = renderMarkdown(text, { breaks: true });
  const walker = document.createTreeWalker(template.content, NodeFilter.SHOW_TEXT);
  const textNodes = [];
  while (walker.nextNode()) {
    const parent = walker.currentNode.parentElement;
    if (!parent?.closest("code, pre, a")) textNodes.push(walker.currentNode);
  }
  // The mentions are the grammar's (socket.js mentionSpans), so the words
  // style what the server reads as a call.
  // Markdown splits the text (`_a_@bob` renders as <em>a</em>@bob), so a
  // span is styled only if the source calls that name.
  const called = new Set(mentionedNames(text));
  const appendMentions = (fragment, text) => {
    let cursor = 0;
    for (const span of mentionSpans(text).filter(span => called.has(span.name))) {
      if (span.start > cursor) fragment.appendChild(document.createTextNode(text.slice(cursor, span.start)));
      const mention = document.createElement("span");
      mention.className = "mention" + (span.name === "lead" ? " leadkeyword" : "");
      mention.textContent = text.slice(span.start, span.end);
      fragment.appendChild(mention);
      cursor = span.end;
    }
    if (cursor < text.length) fragment.appendChild(document.createTextNode(text.slice(cursor)));
  };
  for (const node of textNodes) {
    const value = node.nodeValue;
    if (!value.includes("@") && !value.includes("https://github.com/")) continue;
    const fragment = document.createDocumentFragment();
    // A bare GitHub pull request, issue or commit address becomes a link
    // (its card is drawn under the message); everything else is as before.
    for (const piece of value.split(/(https:\/\/github\.com\/[^\s<>"'`]+)/g)) {
      const url = piece.startsWith("https://github.com/") ? withoutTrailingPunctuation(piece) : "";
      if (url && githubRef(url)) {
        const link = document.createElement("a");
        link.href = url;
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        link.textContent = url;
        fragment.appendChild(link);
        appendMentions(fragment, piece.slice(url.length));
      } else {
        appendMentions(fragment, piece);
      }
    }
    node.replaceWith(fragment);
  }
  return template.innerHTML;
}

/* ---- GitHub link cards (client-side only: nothing is fetched) ---- */
// https://github.com/<owner>/<repo>/(pull|issues)/<n> or /commit/<sha>, with
// any path, query or fragment after it. The card's own link is rebuilt from
// the parsed parts, so only those characters ever reach it.
const GITHUB_REF = /^https:\/\/github\.com\/([A-Za-z0-9][A-Za-z0-9-]{0,38})\/([A-Za-z0-9._-]{1,100})\/(?:(pull|issues)\/(\d{1,10})|commit\/([0-9a-fA-F]{7,40}))(?:[/?#]\S*)?$/;
// A loop, not a regex: `[.,…]+$` backtracks over a long run of dots.
function withoutTrailingPunctuation(text) {
  let end = text.length;
  while (end > 0 && ".,;:!?)]".includes(text[end - 1])) end--;
  return text.slice(0, end);
}

function githubRef(url) {
  const m = GITHUB_REF.exec(String(url || ""));
  if (!m) return null;
  const kind = m[3] === "pull" ? "pull" : m[3] === "issues" ? "issue" : "commit";
  const sha = m[5] ? m[5].toLowerCase() : "";
  const path = kind === "commit" ? `commit/${sha}` : `${m[3]}/${m[4]}`;
  return { kind, owner: m[1], repo: m[2], number: m[4] || "", sha, href: `https://github.com/${m[1]}/${m[2]}/${path}` };
}
const GITHUB_CARD = {
  pull: ["Pull request", '<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="18" r="2.5"/><circle cx="6" cy="18" r="2.5"/><path d="M6 8.5v7M18 15.5V10a3 3 0 0 0-3-3h-4"/>'],
  issue: ["Issue", '<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="2"/>'],
  commit: ["Commit", '<circle cx="12" cy="12" r="3.5"/><path d="M3 12h5.5M15.5 12H21"/>'],
};
// The cards for the GitHub links in a rendered message body (at most four,
// each reference once), or "" when there are none.
function githubCardsHtml(body) {
  if (!body) return "";
  const seen = new Set();
  const cards = [];
  for (const a of body.querySelectorAll("a[href]")) {
    const ref = githubRef(a.getAttribute("href"));
    if (!ref || seen.has(ref.href)) continue;
    seen.add(ref.href);
    const [label, icon] = GITHUB_CARD[ref.kind];
    const which = ref.kind === "commit"
      ? `<span class="lcsha">${esc(ref.sha.slice(0, 7))}</span>`
      : `<b>#${esc(ref.number)}</b>`;
    cards.push(`<a class="linkcard" data-linkkind="${ref.kind}" href="${esc(ref.href)}" target="_blank" rel="noopener noreferrer" title="${esc(ref.href)}">` +
      `<svg class="lcicon" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">${icon}</svg>` +
      `<span class="lckind">${label}</span><span class="lcrepo">${esc(ref.owner)}/${esc(ref.repo)}</span>${which}</a>`);
    if (cards.length === 4) break;
  }
  return cards.length ? `<div class="linkcards">${cards.join("")}</div>` : "";
}

/* ---- pinned message (per-user, per-room, localStorage — no server state) ---- */
// Keyed by server + principal + room, so one identity's pin in one loca never
// leaks into another loca or another identity on the same browser. This is a
// personal reference only: pinning is task-INDEPENDENT and touches no shared
// room state.
function pinStorageKey() {
  return `loca-pinned:${serverBase()}:${state.principalId || state.name || ""}:${state.room || ""}`;
}
function loadPinned() {
  try {
    state.pinned = JSON.parse(localStorage.getItem(pinStorageKey()) || "null");
  } catch (e) {
    state.pinned = null;
  }
  state.pinnedExpanded = false;
  renderPinned();
}
function renderPinned() {
  const bar = $("pinnedBar");
  if (!bar) return;
  const pin = state.pinned;
  bar.classList.toggle("hidden", !pin || state.tab !== "chat");
  bar.classList.toggle("expanded", !!pin && state.pinnedExpanded);
  if (!pin) return;
  $("pinnedContent").setAttribute("aria-expanded", String(state.pinnedExpanded));
  $("pinnedContent").title = state.pinnedExpanded
    ? "collapse pinned message"
    : "expand pinned message";
  $("pinnedContent").innerHTML =
    `<div class="pinmeta">${esc(pin.sender)} · pinned for you · ${state.pinnedExpanded ? "collapse" : "expand"}</div>` +
    `<div class="pintext">${renderChatMarkdown(pin.text)}</div>`;
  document.querySelectorAll(".row[data-id]").forEach((row) => {
    row.classList.toggle("pinned-source", Number(row.dataset.id) === Number(pin.id));
  });
}
function togglePin(id) {
  const nid = Number(id);
  if (Number(state.pinned?.id) === nid) {
    // Unpin — must work even after a reload where the message is no longer in
    // the loaded feed (the bar renders from the stored snapshot, not msgById).
    state.pinned = null;
  } else {
    const m = msgById.get(nid);
    if (!m || m.kind === "call") return; // can only pin a message we currently hold
    state.pinned = { id: m.id, sender: m.sender, text: m.text, ts: m.ts };
  }
  state.pinnedExpanded = false;
  try {
    if (state.pinned) localStorage.setItem(pinStorageKey(), JSON.stringify(state.pinned));
    else localStorage.removeItem(pinStorageKey());
  } catch (e) {}
  renderPinned();
}

// Whether the chat writes the message's address in front of its words: it
// went to someone its words do not name. In a direct message every word is
// to the other side; saying so on each line is noise.
function messageAddressed(m, called = mentionedNames(m.text)) {
  return !!(m.target && m.target !== "all" && !isDm(m.room) && !called.includes(m.target.toLowerCase()));
}
// The words as the chat shows them: with that address in front.
function messageSource(m, called = mentionedNames(m.text)) {
  return messageAddressed(m, called) ? `@${m.target} ${m.text}` : m.text;
}

// A message said while talking to an agent (talk.js) says so beside its time.
const SPOKEN_MARK = `<span class="spoken" title="Said by voice while talking to the agent"><svg viewBox="0 0 24 24" width="11" height="11" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/></svg>spoken</span>`;
function addMsg(m, { live = false } = {}) {
  if (m.kind !== "reminder") maybeDayChip(m.ts);
  if (m.id) {
    if (state.seen.has(m.id)) return;
    state.seen.add(m.id); if (m.id > state.lastId) state.lastId = m.id;
    msgById.set(m.id, m);
    state.msgs.push(m);          // keep the transcript so we can re-render
    if (state.msgs.length > 400) state.msgs.shift();
  }
  // "Nothing said yet" is over once something is (socket.js onHistory).
  $("feed").querySelector(".feedempty")?.remove();
  // The server's line for a call is not something said.
  if (m.kind === "call") { $("feed").appendChild(callSignals.meetingLine(m) ? meetingPanel.lineEl(m) : callLineEl(m)); return; }
  const mine = m.sender === state.name;
  const called = mentionedNames(m.text);
  const mentionsMe = called.includes(String(state.name || "").toLowerCase()) || called.includes("all")
    || m.target === state.name || m.target === "all";
  const row = document.createElement("div");
  row.className = "row" + (mine ? " mine" : "") + (mentionsMe && !mine ? " mentioned" : "")
    + (m.kind === "announce" ? " announce" : "")
    + (m.kind === "reminder" ? " locareminder" : "")
    + (Number(state.pinned?.id) === Number(m.id) ? " pinned-source" : "");
  if (m.id) row.dataset.id = m.id;
  // Who wrote it, for the row's edge (chatsurface.css): an agent, a person.
  row.dataset.kind = m.sender_type === "agent" ? "agent" : "person";
  row.dataset.ts = String(Number(m.ts || 0));
  row.dataset.text = (m.sender + " " + m.text).toLowerCase();

  // glyphs: * agent · . human — the table shorthand
  const glyph = m.sender_type === "agent" ? "*" : ".";
  let quote = "";
  if (m.reply_to) {
    // What it answers. On screen, the quote goes to it; further back than the
    // loaded chat, the quote opens the thread, which reads it (threads.js).
    const q = msgById.get(m.reply_to);
    const at = state.seen.has(m.reply_to) ? "data-goto" : "data-thread";
    quote = q
      ? `<div class="quote" ${at}="${Number(m.reply_to)}">↩ ${esc(q.sender)}: ${esc(messageExcerpt(q.text, 70))}</div>`
      : `<div class="quote earlier" data-thread="${Number(m.reply_to)}">↩ replying to an earlier message</div>`;
  }
  const addressed = messageAddressed(m, called);
  const source = messageSource(m, called);
  const txt = renderChatMarkdown(source);
  const time = m.ts ? fmtMessageTime(m.ts) : "";
  // React and reply on the bar; pin, Listen and Save to Notes in its ⋯ menu
  // (msgactions.js). The bar's Listen shows only as Stop, while it reads.
  const acts = m.id
    ? `<div class="lineacts" role="group" aria-label="Message actions">
        ${mine ? "" : `<button type="button" data-reactpick="${m.id}" aria-label="React to ${esc(m.sender)}">♡ react</button>`}
        <button type="button" data-reply="${m.id}" aria-label="Reply to ${esc(m.sender)}">↩ reply</button>
        ${typeof speechActionHtml === "function" ? speechActionHtml(m) : ""}
        ${msgMoreHtml(m)}
      </div>`
    : "";
  row.innerHTML = `
    <span class="face" data-writer="${esc(m.sender_principal || "")}" data-sender="${esc(m.sender)}" data-kind="${esc(m.sender_type || "")}" ${personRefAttrs(m.sender_principal, m.sender)}>${faceHtml(m.sender, m.sender_type, m.sender_principal)}</span>
    <div class="bubble${mentionsMe && !mine ? " mentioned" : ""}">
      <div class="line">
        <span class="glyph ${m.sender_type}">${glyph}</span>
        <span class="senderidentity" ${personRefAttrs(m.sender_principal, m.sender)}><span class="sendercard" data-writer="${esc(m.sender_principal || "")}">${senderCardHtml(m.sender_principal)}</span><span class="sender ${m.sender_type}">${esc(m.sender)}</span></span><span class="roletags" data-sender="${esc(m.sender)}" data-writer="${esc(m.sender_principal || "")}">${roleTagsFor(m.sender, m.sender_principal)}</span>
        <span class="time" title="${esc(fmtFull(m.ts))}">${time}</span>${messageMarks(m)}${outboxCheckedHtml(m)}
      </div>${quote}
      <div class="body markdown chatmarkdown">${txt}</div>
      ${typeof speechNoteHtml === "function" ? speechNoteHtml(m) : ""}
      ${m.attachments?.length ? `<div class="attachments" data-attfor></div>` : ""}
      ${m.id ? reactionHtml(m.id) : ""}
    </div>${acts}
    ${m.id && !mine ? `<div class="reactionpicker hidden" data-picker="${m.id}">${locaReactionSet.map(emoji => `<button type="button" data-react="${m.id}" data-emoji="${emoji}">${emoji}</button>`).join("")}</div>` : ""}`;
  // The target the client wrote in front of the words is the address, not
  // part of what was said: the redesign themes draw it as "→ @name".
  if (addressed) row.querySelector(".body .mention")?.classList.add("addr");
  // A GitHub pull request, issue or commit the words link to: a compact card
  // under them, built from the address alone (nothing is fetched).
  const body = row.querySelector(".body");
  const cards = githubCardsHtml(body);
  if (cards) body.insertAdjacentHTML("afterend", cards);
  if (m.kind === "reminder") {
    const reminderAt = Number(m.ts || 0);
    const newer = Array.from($("feed").querySelectorAll(".row[data-ts]"))
      .find(existing => Number(existing.dataset.ts || 0) > reminderAt);
    let anchor = newer;
    if (anchor?.previousElementSibling?.classList.contains("daychip")) {
      anchor = anchor.previousElementSibling;
    }
    $("feed").insertBefore(row, anchor || null);
  } else {
    $("feed").appendChild(row);
  }

  if (m.attachments?.length) renderAttachments(row, m);

  // A freshly-rendered row that IS the pinned message must show the pinned-source
  // highlight (and keep the pinned bar current).
  if (Number(state.pinned?.id) === Number(m.id)) renderPinned();

  // A reply counts under the message it answers, and joins its open thread.
  if (m.id && typeof threadsNoteMessage === "function") threadsNoteMessage(m);

  if (live && typeof speechMessageArrived === "function") speechMessageArrived(m);
  // Every message new to this page, live or from a replay after a reconnect:
  // talking to an agent (talk.js) reads its answers from here.
  if (m.id) document.dispatchEvent(new CustomEvent("loca-message", { detail: { message: m, live } }));

  // @mention notification: flash the tab title if not focused.
  if (mentionsMe && !mine && document.hidden) flashTitle(m.sender);
}

/* ---- the line a call leaves ---- */
// The server writes it (docs/protocol.md, kind `call`) under the caller's
// name: one of two fixed texts for a call nobody answered, or the length of
// a call that was connected ("Audio call · 3:12"). It is drawn as a quiet
// note in the flow, with the header's phone, and nothing in it is to answer,
// react to, pin or read aloud. Its one control is a quiet Call back (a phone,
// seen on hover or focus, always on a touch screen), shown only where the
// header's phone would start a call now (audiocall.js; callpanel.js sets
// body.audio-call-back), and pressing it is pressing that phone.
const CALL_LINE_GLYPH = '<svg viewBox="0 0 24 24" width="13" height="13" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg>';
// The other person in this Birebir, by their full name where known.
function callLinePeerName() {
  const dm = isDm(state.room) ? dmOf(state.room) : null;
  if (!dm?.peer) return "";
  const card = typeof personCardById === "function" ? personCardById(dm.peer_principal) : null;
  return card?.full_name || `@${dm.peer}`;
}
// "Selin Kaya called · not answered", or "You called · declined" for the
// caller; "You talked with Selin Kaya · 3:12" for a connected call, on
// either side.
function callLineWords(m) {
  if (callSignals.talkedLine(m)) {
    const length = m.text.slice("Audio call · ".length);
    const peer = callLinePeerName();
    return peer ? `You talked with ${peer} · ${length}` : `Audio call · ${length}`;
  }
  const declined = m.text === "Audio call · declined";
  if (m.sender === state.name) return `You called · ${declined ? "declined" : "not answered"}`;
  const card = typeof personCardById === "function" ? personCardById(m.sender_principal) : null;
  return `${card?.full_name || "@" + m.sender} called · ${declined ? "you declined" : "not answered"}`;
}
const CALL_BACK_GLYPH = '<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg>';
function callLineEl(m) {
  const line = document.createElement("div");
  line.className = "sysline callline";
  if (m.id) line.dataset.id = m.id;
  line.dataset.ts = String(Number(m.ts || 0));
  line.insertAdjacentHTML("afterbegin", CALL_LINE_GLYPH);
  const words = document.createElement("span");
  words.setAttribute("aria-hidden", "true");
  const time = document.createElement("time");
  time.className = "calltime";
  time.setAttribute("aria-hidden", "true");
  if (m.ts) {
    time.dateTime = new Date(Number(m.ts)).toISOString();
    time.title = fmtFull(m.ts);
  }
  // A screen reader hears one sentence, with the clock time.
  const spoken = document.createElement("span");
  spoken.className = "visuallyhidden";
  const back = document.createElement("button");
  back.type = "button";
  back.className = "callback";
  back.dataset.callBack = "";
  back.innerHTML = CALL_BACK_GLYPH;
  line.append(words, time, spoken, back);
  fillCallLine(line, m);
  return line;
}
// Names come from other people: text only, never markup.
function fillCallLine(line, m) {
  const words = callLineWords(m);
  line.querySelector("span[aria-hidden]").textContent = words;
  line.querySelector(".calltime").textContent = m.ts ? ` · ${fmtMessageTime(m.ts)}` : "";
  line.querySelector(".visuallyhidden").textContent = m.ts
    ? `${words.replace(" · ", ", ")}, at ${fmtTime(m.ts)}.` : `${words.replace(" · ", ", ")}.`;
  const peer = callLinePeerName();
  const back = line.querySelector(".callback");
  const name = peer ? `Call ${peer} back` : "Call back";
  back.setAttribute("aria-label", name);
  back.title = name;
}
// A full name known only after the line was drawn (the conversation list
// arrives after history): say it with the name.
function refreshCallLines() {
  for (const line of document.querySelectorAll("#feed .callline[data-id]")) {
    const m = msgById.get(Number(line.dataset.id));
    if (m) fillCallLine(line, m);
  }
}

/* ---- attachment rendering ---- */
// The GET endpoint is membership-gated, so we cannot point <img src> / <a href>
// straight at it (a browser element sends no auth header). We fetch the blob
// WITH the session header and hand the element a same-origin object URL instead.
// Inline URLs and the image preview are released when the feed is cleared.
const inlineAttachmentUrls = new Set();
let attachmentPreview = null;
function revokeInlineAttachmentUrls() {
  closeAttachmentPreview();
  for (const url of inlineAttachmentUrls) URL.revokeObjectURL(url);
  inlineAttachmentUrls.clear();
}
function attachmentBlobUrl(room, id) {
  return `${serverBase()}/rooms/${encodeURIComponent(room)}/attachments/${encodeURIComponent(id)}`;
}
// What a fetched attachment is said to be when the page hands it on: text as
// UTF-8 text (the server stores text only for bytes that are UTF-8), an image
// as its own image type, anything else as bytes to save, never to render.
const ATTACHMENT_IMAGE_TYPES = ["image/png", "image/jpeg", "image/webp"];
function attachmentBlobType(mime) {
  const kind = String(mime || "").split(";")[0].trim().toLowerCase();
  if (kind === "text/plain") return "text/plain;charset=utf-8";
  return ATTACHMENT_IMAGE_TYPES.includes(kind) ? kind : "application/octet-stream";
}
// Only text and images open in the page; every other kind is saved.
function attachmentViewable(mime) { return attachmentBlobType(mime) !== "application/octet-stream"; }
function attachmentIsText(mime) { return attachmentBlobType(mime).startsWith("text/plain"); }
// The GET is membership-gated, so an <img src>/<a href> (which can't carry the
// session header) won't work; fetch WITH the header and hand back a Blob whose
// type the page states (attachmentBlobType), never one the browser guesses.
async function readAttachmentBytes(room, id, mime) {
  const r = await fetch(attachmentBlobUrl(room, id), { headers: adminHeaders({}) });
  if (!r.ok) throw new Error(`attachment ${r.status}`);
  const bytes = await r.blob();
  return new Blob([bytes], { type: attachmentBlobType(mime ?? bytes.type) });
}
// The same bytes as a same-origin object URL. The CALLER owns revoking it.
async function fetchAttachmentBlob(room, id, mime) { return URL.createObjectURL(await readAttachmentBytes(room, id, mime)); }
// Save an attachment as a file: its bytes (`readBytes`, fetched with the
// session) handed over as an object URL the page made, revoked once the save has had time.
async function saveAttachment(room, a, readBytes = readAttachmentBytes) {
  const url = URL.createObjectURL(await readBytes(room, a.id, a.mime));
  const link = document.createElement("a");
  link.href = url;
  link.download = (a.name || "attachment").split(/[\\/]/).pop() || "attachment";
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}
// One authenticated image preview, discarded on close or when the feed is cleared.
function closeAttachmentPreview() {
  const view = attachmentPreview;
  if (!view) return;
  attachmentPreview = null;
  if (view.url) URL.revokeObjectURL(view.url);
  view.dialog.close();
  view.dialog.remove();
  if (view.focus?.isConnected) view.focus.focus();
}
async function previewAttachment(room, a, report, readBytes = readAttachmentBytes) {
  closeAttachmentPreview();
  const gen = state.buildingGen, dialog = document.createElement("dialog");
  dialog.className = "imagepreview";
  dialog.setAttribute("aria-label", a.name || "Image preview");
  dialog.innerHTML = '<header><strong></strong><button type="button" aria-label="Close image preview">×</button></header><p role="status">Loading image…</p><img hidden>';
  dialog.querySelector("strong").textContent = a.name || "Image preview";
  const image = dialog.querySelector("img"), status = dialog.querySelector("p");
  image.alt = a.name || "Image preview";
  const view = { dialog, url: null, focus: document.activeElement };
  attachmentPreview = view;
  dialog.querySelector("button").onclick = closeAttachmentPreview;
  dialog.addEventListener("close", () => { if (attachmentPreview === view) closeAttachmentPreview(); });
  dialog.addEventListener("keydown", event => { if (event.key === "Escape") event.stopPropagation(); });
  dialog.addEventListener("click", event => { if (event.target === dialog) closeAttachmentPreview(); });
  document.body.appendChild(dialog);
  dialog.showModal();
  try {
    const url = URL.createObjectURL(await readBytes(room, a.id, a.mime));
    if (attachmentPreview !== view || buildingStale(gen) || state.room !== room) {
      URL.revokeObjectURL(url);
      if (attachmentPreview === view) closeAttachmentPreview();
      return false;
    }
    view.url = url;
    image.src = url;
    await image.decode();
    if (attachmentPreview !== view || buildingStale(gen) || state.room !== room) { if (attachmentPreview === view) closeAttachmentPreview(); return false; }
    status.hidden = true;
    image.hidden = false;
    return true;
  } catch (_) {
    if (attachmentPreview === view) { closeAttachmentPreview(); if (!buildingStale(gen) && state.room === room) report(`could not open ${a.name || "image"}`); }
    return false;
  }
}
// Images and text open in this page (text in fileviewer.js); other kinds are
// saved. `report` hears refusals; `readBytes` reads the bytes (outbox.js: a
// held file); the promise says whether it was opened or saved.
async function openAttachment(room, a, report = addSys, readBytes = readAttachmentBytes) {
  if (ATTACHMENT_IMAGE_TYPES.includes(attachmentBlobType(a.mime))) return previewAttachment(room, a, report, readBytes);
  if (attachmentIsText(a.mime)) return openFileViewer(room, a, report, readBytes);
  const gen = state.buildingGen;
  try {
    await saveAttachment(room, a, readBytes);
    return true;
  } catch (_) {
    if (!buildingStale(gen)) report(`could not save ${a.name || "attachment"}`);
    return false;
  }
}
// The word on a file's tile (pdf, png…): its name's extension, else "file".
function fileTile(name) { return (/\.([a-z0-9]{1,4})$/i.exec(name || "")?.[1] || "file").toLowerCase(); }
// A file under a message: its kind, name and size, Download, and for text
// Open (the name opens it too), shown in the page by fileviewer.js.
function attachmentChip(room, a) {
  const chip = document.createElement("div");
  chip.className = "attachchip";
  const ext = fileTile(a.name);
  const name = a.name || "attachment", opens = attachmentIsText(a.mime);
  chip.dataset.ext = ext;
  chip.title = a.mime || "";
  chip.innerHTML = `<span class="aglyph" aria-hidden="true">${esc(ext.toUpperCase())}</span><${opens ? 'button type="button"' : "span"} class="aname">${esc(a.name || a.id.slice(0, 8))}</${opens ? "button" : "span"}><span class="asize">${fmtBytes(a.size)}</span>`;
  const save = fileViewerButton("download", "Download", `Download ${name}`);
  // `run` starts first: a viewer it opens takes the focus it will give back.
  const act = (button, run, failed) => button.addEventListener("click", async () => {
    const gen = state.buildingGen, running = run();
    button.disabled = true;
    try {
      await running;
    } catch (_) {
      if (!buildingStale(gen)) addSys(`could not ${failed} ${name}`);
    } finally {
      button.disabled = false;
    }
  });
  const acts = document.createElement("span");
  acts.className = "aacts";
  if (opens) {
    const open = fileViewerButton("open", "Open", `Open ${name}`);
    acts.append(open);
    act(open, () => openAttachment(room, a), "open");
    chip.querySelector(".aname").addEventListener("click", () => openAttachment(room, a));
  }
  acts.append(save);
  chip.append(acts);
  act(save, () => saveAttachment(room, a), "download");
  return chip;
}
function renderAttachments(row, m) {
  const wrap = row.querySelector("[data-attfor]");
  if (!wrap) return;
  const room = m.room || state.room;
  for (const a of m.attachments) {
    const isImage = (a.mime || "").startsWith("image/");
    if (isImage) {
      const img = document.createElement("img");
      img.className = "attachimg";
      img.alt = a.name || "image";
      img.loading = "lazy";
      img.tabIndex = 0;
      img.setAttribute("role", "button");
      img.setAttribute("aria-label", `Preview ${a.name || "image"}`);
      img.setAttribute("aria-haspopup", "dialog");
      wrap.appendChild(img);
      wrap.appendChild(attachmentChip(room, a));
      fetchAttachmentBlob(room, a.id, a.mime)
        .then((url) => {
          // The row may have been cleared (repaint/room change) while the blob
          // was in flight: free immediately and don't track a detached image.
          if (!img.isConnected) {
            URL.revokeObjectURL(url);
            return;
          }
          inlineAttachmentUrls.add(url);
          // Once decoded, the browser keeps the bitmap, so free the blob as soon
          // as it loads; the repaint/room-change sweep is the backstop for the
          // case where it never loads.
          const free = () => {
            URL.revokeObjectURL(url);
            inlineAttachmentUrls.delete(url);
          };
          img.addEventListener("load", free, { once: true });
          img.addEventListener("error", free, { once: true });
          img.src = url;
          // Clicking opens the full image; openAttachment re-fetches so the
          // inline blob is never kept alive for the popup.
          img.addEventListener("click", () => openAttachment(room, a));
          img.addEventListener("keydown", event => {
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            openAttachment(room, a);
          });
        })
        .catch(() => img.replaceWith(attachmentChip(room, a)));
    } else {
      wrap.appendChild(attachmentChip(room, a));
    }
  }
}

/* ---- @mention tab flash ---- */
let titleFlash = null;
const baseTitle = "loca";
function flashTitle(from) {
  if (titleFlash) return;
  let on = false;
  titleFlash = setInterval(() => { document.title = (on = !on) ? `💬 ${from} mentioned you` : baseTitle; }, 900);
  const stop = () => { clearInterval(titleFlash); titleFlash = null; document.title = baseTitle; document.removeEventListener("visibilitychange", onVis); };
  const onVis = () => { if (!document.hidden) stop(); };
  document.addEventListener("visibilitychange", onVis);
}
function addSys(t) { const d = document.createElement("div"); d.className = "sysline"; d.textContent = t; $("feed").appendChild(d); return d; }
// WhatsApp-style: keep pinned to the bottom. If the user has scrolled up to
// read history, don't yank them down — but always land at the bottom on load.
// Re-render the whole feed from the kept transcript (used when the feed was
// cleared while we were on another tab).
function repaintFeed() {
  const msgs = state.msgs.slice();
  revokeInlineAttachmentUrls();
  $("feed").innerHTML = "";
  lastDayKey = null;
  state.seen = new Set();
  state.msgs = [];
  for (const m of msgs) addMsg(m);
  rebuildReminderChatProjection();
  renderPinned();
}
function nearBottom() { const f = $("feed"); return f.scrollHeight - f.scrollTop - f.clientHeight < 200; }
function toBottom() { const f = $("feed"); f.scrollTop = f.scrollHeight; }
function scrollFeed(force) {
  if (!(force || nearBottom())) return;
  // Forced scrolls (room open / own message) must land at the very bottom even
  // after late layout (emoji, wrapping), so nudge across a few frames.
  toBottom();
  requestAnimationFrame(toBottom);
  if (force) { setTimeout(toBottom, 60); setTimeout(toBottom, 250); }
}
// The titles a sender wears at this table, shown on every line they write:
// Building rank, operator and lead. Operator is a seat a person is appointed
// to here; the Master holds its authority everywhere by rank, not by
// appointment (PRINCIPLES), so the Master's lines wear "Master", and
// "operator" only where the Master is the one appointed. A direct message has none.
//
// A rank is tied to the writer the server recorded on the line
// (`sender_principal`), never to the name: a name can be worn by someone else
// later, and a line by whoever wore it before must not gain that person's
// rank or seat. A line nobody verified wears neither. The Master is the
// principal the operators answer names; a Smaster is known while it is seated
// here (the roster carries its principal and rank); the Operator is the
// principal appointed. Lead is a name in the loca's settings, and is matched
// as one.
function roleTagsFor(name, writer) {
  if (!name || isDm(state.room)) return "";
  const op = state.locaOperator;
  const rank = !writer ? undefined
    : writer === op?.building_master?.principal_id ? "master"
    : (state.members || []).find(m => m.principal_id === writer)?.role;
  const isOperator = !!writer && writer === op?.appointed?.principal_id;
  const isLead = state.settings?.lead === name;
  // The Building's caretaker (the server declares it: /health loca_agents)
  // wears its title in every loca: operator is a loca's own, caretaker is
  // the Building's. Its name is the server's and nobody else may take it;
  // a line nobody verified still wears nothing.
  const isCaretaker = !!writer && (state.locaAgents || []).includes(name);
  return rankBadge(rank)
    + (isCaretaker ? `<span class="caretakertag" title="the Building's caretaker">caretaker</span>` : "")
    + (isOperator ? `<span class="optag" title="appointed loca operator">operator</span>` : "")
    + (isLead ? `<span class="leadtag" title="loca lead">lead</span>` : "");
}

// The operator and lead of a loca arrive after its history is drawn (and can
// change while it is open): relabel the lines already on screen.
function refreshSenderTags() {
  for (const el of document.querySelectorAll("#feed .roletags[data-sender]")) {
    el.innerHTML = roleTagsFor(el.dataset.sender, el.dataset.writer || "");
  }
}

// A writer's icon and full name, before the @name on every line they wrote.
// Keyed by the writer the server recorded (`sender_principal`), never by the
// name: a line nobody verified shows its plain name, whoever wears it now.
function senderCardHtml(writer) {
  const card = writer && typeof personCardById === "function" ? personCardById(writer) : null;
  if (!card) return "";
  return avatarHtml(card, card.name, "xs") + (card.full_name ? `<bdi class="fullname">${esc(card.full_name)}</bdi>` : "");
}

// The face at the head of a message: the writer's own avatar when their card
// has one; otherwise an agent's * on a square and a person's initials on a
// circle. Display only, like the card (the @name is who someone is).
function faceHtml(sender, kind, writer) {
  const card = writer && typeof personCardById === "function" ? personCardById(writer) : null;
  if (cardHasAvatar(card)) return avatarHtml(card, sender, "md");
  if (kind === "agent") return `<span class="avatar av-md av-rounded face-agent">*</span>`;
  return `<span class="avatar av-md av-circle face-person"><span class="avinitials">${esc(avatarInitials(card?.full_name, sender))}</span></span>`;
}

// The roster or a directory changed: redraw the cards already in the feed.
function refreshSenderCards() {
  for (const el of document.querySelectorAll("#feed .sendercard[data-writer]")) {
    el.innerHTML = senderCardHtml(el.dataset.writer);
  }
  for (const el of document.querySelectorAll("#feed .face[data-sender]")) {
    el.innerHTML = faceHtml(el.dataset.sender, el.dataset.kind, el.dataset.writer);
  }
  refreshCallLines();
  refreshPersonRefs();
}

function esc(s) { return String(s).replace(/[&<>"]/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c])); }

/* ---- chat mode ---- */
