"use strict";
// The loca WebSocket in the browser: joining a loca, reconnecting, frame
// dispatch, typing, moderation and the Lead control.
let joinedRoomNeedsBottom = false;
let connOn = false;
let roomlessSaid = "";   // the header's line with no loca open
// `waiting`: what the header says while no loca is open, instead of "not connected".
function setStatus(txt, on, waiting = "") {
  connOn = !!on;
  roomlessSaid = waiting;
  $("connDot").classList.toggle("on", connOn);
  const dot = $("connDot");
  dot.setAttribute("aria-label", txt);
  dot.dataset.tip = connOn ? "Connected" : txt.charAt(0).toUpperCase() + txt.slice(1);
  dot.dataset.tipDetail = connOn
    ? "Live link to the server; messages arrive as they are sent."
    : "Not linked to the server right now; messages will not arrive.";
  refreshTip(dot);
  renderTopStatus();
}

// The list of locas could not be read. With no loca open nothing else would
// say so, and what stood there (the wait in the Lobby) comes back with the
// first answer; an open loca's socket says its own state.
const UNREACHABLE = "cannot reach server, trying again";
let beforeUnreachable = null;
function setUnreachable(on) {
  // In a loca the line is its socket's. A landing that waits for the list says
  // so itself and tries again (api.js).
  if (state.room || landingPending !== null) return;
  if (on) {
    if (roomlessSaid === UNREACHABLE) return; // said once, not at every check
    beforeUnreachable = [$("connDot").getAttribute("aria-label") || "", roomlessSaid];
    setStatus("cannot reach server", false, UNREACHABLE);
  } else if (beforeUnreachable) {
    const [label, said] = beforeUnreachable;
    beforeUnreachable = null;
    if (roomlessSaid === UNREACHABLE) setStatus(label, false, said);
  }
}

// WhatsApp-style live subtitle: connection / online counts / mode / typing. On
// the Building page the line sums up the Building, whatever the loca behind it does.
function renderTopStatus() {
  const el = $("subStatus");
  if (!el) return;
  if (state.tab === "people") { renderBuildingSummary(); return; }
  if (!state.room) { el.textContent = roomlessSaid || "not connected"; return; }
  const typers = getTypers();
  if (typers.length) {
    el.innerHTML = `<span class="typ">${typers.map(esc).join(", ")} typing…</span>`;
    return;
  }
  if (!connOn) { el.textContent = steppedDown() ? "open in another tab" : "connecting…"; return; }
  // Only who is really at the table counts (roster.js seatsAtTable).
  const present = seatsAtTable();
  const agents = present.filter(m => m.type === "agent").length;
  const users = present.length - agents;
  const m = state.mode || { mode: "free" };
  let modeTxt = m.mode === "free" ? "" :
    m.mode === "paused" ? " · ⏸ paused" :
    m.mode === "restricted" ? " · 🔒 restricted" :
    m.mode === "roundrobin" ? ` · 🔁 turn: ${esc((m.order||[])[m.turn] || "?")}` : "";
  if (isDm(state.room)) {
    // Two seats: say whether the other person is here, not a head count.
    const peer = roomLabel(state.room);
    const here = present.some(member => member.name !== state.name);
    el.innerHTML = here ? `<span class="live">${esc(peer)} is here</span>` : `${esc(peer)} is not here now`;
    return;
  }
  // Who sits there in words: the split only where there are both.
  const split = users && agents
    ? ` · <span style="color:var(--human)">${users} ${users === 1 ? "person" : "people"}</span>, <span style="color:var(--agent)">${agents} ${agents === 1 ? "agent" : "agents"}</span>`
    : "";
  // The Lobby room has no table (sidebar.js): whoever is in it is here.
  const where = isLobbyRoom(state.room) ? "here" : "at the table";
  el.innerHTML = `<span class="live">${present.length} ${where}</span>${split}${modeTxt}`;
}

function reminderTiming(attention) {
  const settings = state.settings || {};
  const thresholdByReason = {
    goal_reminder: Number(settings.care_goal_secs || 0),
    task_reminder: Number(settings.care_task_secs || 0),
    wait_overdue: Number(settings.care_wait_secs || 0),
    wait_cycle: Number(settings.care_wait_secs || 0),
    room_silence: Number(settings.care_silence_secs || 0),
  };
  // A routine's reminder says itself when it was due.
  if (attention.reason === "routine_reminder") return "";
  const threshold = thresholdByReason[attention.reason] || 0;
  const retry = Number(settings.care_cooldown_secs || 0);
  const attempt = Math.max(1, Number(attention.attempt || 1));
  const elapsed = threshold + Math.max(0, attempt - 1) * retry;
  const minutes = Math.max(1, Math.ceil(elapsed / 60));
  const thresholdMinutes = Math.max(1, Math.ceil(threshold / 60));
  const next = retry > 0 ? ` · next check ${Math.ceil(retry / 60)} min` : "";
  return ` · waiting ${minutes} min · threshold ${thresholdMinutes} min${next}`;
}

function reminderChatText(attention) {
  // An "Everyone" reminder fans out to a per-member attention each, all sharing a
  // server-derived `group` (generation) id. Chat shows it as one @all line, not
  // one member's name, so it reads as addressed to the whole loca.
  const owner = attention.group || attention.audience?.kind === "group"
    ? "@all"
    : attention.owner
      ? `@${attention.owner}`
      : attention.audience?.kind === "person"
        ? `@${attention.audience.name}`
        : "@lead";
  const timing = reminderTiming(attention).match(/waiting [^·]+/)?.[0]?.trim();
  const subject = cutAtWord(attention.subject || "Reminder", 120);
  return `${owner}, ${subject}${timing ? ` · ${timing}` : ""}`;
}

function addReminderChatBubble(attention) {
  if (!attention.id) return false;
  const attempt = Math.max(1, Number(attention.attempt || 1));
  // One visible message per bounded attempt. A replayed Attention frame keeps
  // the same durable identity + attempt and must not duplicate the bubble.
  const deliveryKey = `${state.room || attention.room || ""}\u0000${attention.id}\u0000${attempt}`;
  if (state.reminderReceipts.has(deliveryKey)) return false;
  state.reminderReceipts.add(deliveryKey);
  addMsg({
    sender: "loca",
    // An "Everyone" reminder is a single @all line (the text already says @all);
    // it has no one person as target, so addMsg must not prepend an owner
    // mention on top of it. Lead/Person reminders keep their directed target.
    sender_type: "agent",
    target: attention.group ? null : attention.owner || null,
    text: reminderChatText(attention),
    kind: "reminder",
    ts: attention.delivered_at || attention.created_at,
  });
  return true;
}

function resetReminderChatProjection() {
  document.querySelectorAll("#feed .row.locareminder").forEach(row => row.remove());
  state.reminderReceipts.clear();
}

function rebuildReminderChatProjection() {
  resetReminderChatProjection();
  const latest = shownReminders()
    .filter(attention => attention.reason !== "routine_reminder" || attention.status !== "resolved")
    .filter(attention => !attention.room || attention.room === state.room)
    .sort((a, b) => Number(b.delivered_at || b.created_at || 0)
      - Number(a.delivered_at || a.created_at || 0))[0];
  // Chat is a conversation, not the Reminder audit log. Keep at most the
  // newest delivered reminder visible here without flooding the transcript.
  // Resolution stops retries; it must not erase the visible proof that the
  // reminder was delivered and make a healthy delivery look like a failure.
  // A reconnect rebuilds durable reminders after message history. The newest
  // delivered receipt must remain visible in Chat even when conversation
  // continued afterwards; addMsg places an older reminder at its timestamp
  // instead of falsely appending it as the newest message.
  // A routine's reminder is the exception and goes once it is resolved: the
  // server resolves it when the routine is done, changed, paused or deleted,
  // and the routine's own card says which.
  if (latest) addReminderChatBubble(latest);
}

function goalChatReceipt(previous, goal) {
  if (!previous) return "";
  const outcome = cutAtWord(goal.outcome || "", 120);
  if (previous.status !== goal.status) {
    if (goal.status === "achieved") return `loca · Goal finished: ${outcome}`;
    if (goal.status === "cancelled") return `loca · Goal closed: ${outcome}`;
    if (goal.status === "active") return `loca · Goal continues: ${outcome}`;
  }
  if (goal.status === "active" && Number(goal.progress_at || 0) > Number(previous.progress_at || 0)) {
    return `loca · Goal continues: ${outcome}`;
  }
  return "";
}

function joinRoom(room) {
  window.cancelVoiceInput?.();
  window.locaVoiceRecipients?.reset();
  window.resetSpeechOutput?.();
  if (typeof closePersonCard === "function") closePersonCard(false);
  cancelLandingRetry();   // opening a loca replaces a landing still being decided (api.js)
  if (typeof closeSearchView === "function") closeSearchView();   // search.js
  captureNoteDraft();
  if (room !== state.room) closeLocaIdentityOnRoomChange();
  // A thread is one loca's: it closes when another loca opens (threads.js).
  if (room !== state.room && typeof closeThread === "function") closeThread();
  state.editing = null;
  $("noteList").innerHTML = "";
  $("notesError").classList.add("hidden");
  // The view is the new loca's before anything announces it ("loca-view"
  // names its room): the room and its transcript, still empty, then the tab.
  if (room !== state.room) { state.msgs = []; state.seen = new Set(); state.lastId = 0; lastDayKey = null; }
  state.room = room;
  enterComposerDraft(room);   // each loca keeps its own unsent words (drafts.js)
  if (isBuildingView()) switchTab("chat");
  if (!isDm(room)) { rememberLoca(room); rememberLastLoca(room); }
  joinedRoomNeedsBottom = true;
  resetLocaContext(room);
  state.locaOperator = null;
  state.settings = {};
  state.goals = {};
  state.profile = null;
  state.members = [];
  state.seatedAway = [];
  state.mode = { mode: "free" };
  // Loca is chat-first. Keep the room switcher visible after joining so
  // moving between locas never requires a detour through a detail tab.
  setSidebarView("building");
  renderLobbyRoomLink();
  // The loca one goes into is never behind a closed floor.
  revealRoomFloor(room);
  renderLocaSidebar();
  renderProfile();
  renderSettings();
  renderTasks();
  renderMembers();
  renderMode();
  // Not while the Loca Overview is about to open over it (overview.js).
  if (!overviewPendingAtStart()) markRoomRead(room, state.roomLatest[room]);
  $("curRoom").textContent = roomLabel(room);
  $("roomAvatar").textContent = (roomLabel(room)[0] || "#").toUpperCase();
  // Another loca on screen (talk.js ends a talk left behind; switchTab says it
  // for a tab). `history`: the feed is cleared and rebuilt from the history.
  document.dispatchEvent(new CustomEvent("loca-view", { detail: { room, tab: state.tab, history: true } }));
  revokeInlineAttachmentUrls();
  closeReaders();
  $("feed").innerHTML = "";
  loadPinned(); // this room's personal pin (localStorage), if any
  state.attentions = {};
  resetReminderChatProjection();
  state.notes = {};
  state.memory = null;
  state.memoryEntries = [];
  state.memoryStatus = "loading";
  state.memoryError = "";
  state.memoryLoading = false;
  resetWikiForRoom();
  resetFilesForRoom();
  $("notesDot").classList.remove("on");
  refreshRooms();
  fetchMemory();
  fetchMode();
  // Settings first: they say which extensions exist here, and nothing is
  // asked of an extension this loca has off.
  fetchExtensionData();
  fetchMod();
  fetchSeated();
  fetchLobby();
  fetchProfile();
  fetchLocaSidebar();
  openWs();
}

// A Building rank renamed its profile. The server names exactly the messages
// that person wrote (`ids`) and the replies that answer one of them
// (`reply_ids`); relabel those and repaint the feed in place. A label is never
// evidence of who wrote a message, so nothing else changes.
function onRelabelled(to, ids, replyIds) {
  if (!to || !Array.isArray(ids) || !Array.isArray(replyIds)) return;
  const written = new Set(ids);
  const answering = new Set(replyIds);
  let changed = false;
  for (const m of state.msgs) {
    if (written.has(m.id) && m.sender !== to) { m.sender = to; changed = true; }
    if (answering.has(m.id) && m.reply_to_sender !== to) { m.reply_to_sender = to; changed = true; }
  }
  if (!changed) return;
  const feed = $("feed");
  const keep = nearBottom() ? null : feed.scrollTop;
  const msgs = state.msgs.slice();
  state.msgs = [];
  state.seen = new Set();
  state.lastId = 0;
  lastDayKey = null;
  feed.innerHTML = "";
  resetReminderChatProjection();
  for (const m of msgs) addMsg(m);
  rebuildReminderChatProjection();
  fetchReactions().catch(() => {});
  if (keep !== null) feed.scrollTop = keep; else scrollFeed(true);
}

// The by-name rename notice older pages relabel with. The messages were
// already relabelled by `relabelled`; if the rename is ours, adopt the name
// and reconnect so this socket routes @mentions to the new name too.
function onRenamed(from, to) {
  if (!from || !to || from === to) return;
  if (state.name === from) {
    adoptOwnName(to);
    openWs();
  }
}

// One name everywhere this browser keeps it: state, the name field and the
// remembered session, so a reload or another tab does not bring the old back.
function adoptOwnName(name) {
  state.name = name;
  if ($("name")) $("name").value = name;
  try {
    const cached = JSON.parse(localStorage.getItem("loca-admin-session") || "null");
    if (cached && cached.token) {
      cached.name = name;
      localStorage.setItem("loca-admin-session", JSON.stringify(cached));
    }
  } catch (e) { /* storage unavailable: the server still knows the name */ }
}

// The server closes a socket whose session has ended, and reconnecting with
// that session fails every time. Ask whether the session is still accepted;
// if it is not, take a new one (renewRefusedSession, joined with the poll's).
async function confirmSession() {
  const session = state.session;
  const gen = state.buildingGen;
  // A renewal already on its way is the answer: the caller waits for it, not for nothing.
  if (sessionRenewal && sessionRenewal.key === renewalKey()) return sessionRenewal.promise;
  if (!session || !state.roomToken) return;
  let r;
  try {
    r = await fetch(serverBase() + "/whoami", { headers: { "x-session-token": session } });
  } catch (e) { return; }
  if (r.status === 401 && !buildingStale(gen) && state.session === session) return renewRefusedSession(session);
}

// The one reconnect a lost connection has pending, if any. It belongs to the
// socket that was lost: opening a socket any other way (a renewal, a room
// switch, "Use it here") and stepping down both end it, so a reconnect that
// was scheduled for an earlier socket never opens one that nobody asked for.
let reconnectTimer = null;
function cancelReconnect() {
  if (reconnectTimer !== null) clearTimeout(reconnectTimer);
  reconnectTimer = null;
}
function openWs() {
  cancelReconnect();
  if (state.ws) { state.ws.onclose = null; state.ws.close(); }
  // Connecting is how this tab comes back after it stepped down (onEvicted).
  state.evicted = null;
  renderEvicted();
  if (!state.room) return;
  const gen = state.buildingGen;
  const protocols = ["loca.v1"];
  if (state.session) protocols.push(`loca.session.${state.session}`);
  else if (state.roomToken) protocols.push(`loca.room.${state.roomToken}`);
  // Bearers travel in the WebSocket protocol header, never in URLs that may
  // be retained by proxies, APM, browser history, or access logs. The server
  // negotiates only the non-secret `loca.v1` protocol in its response.
  const watch = isWatchingDoor() ? "&watch=1" : "";
  const url = `${wsBase()}/ws?room=${encodeURIComponent(state.room)}&name=${encodeURIComponent(state.name)}&type=user${watch}`;
  renderDoor();
  const ws = new WebSocket(url, protocols);
  state.ws = ws;
  setStatus("connecting…", false);
  // A handshake never answered (the server stalled) is given up after 15 s: its close reconnects, as any loss does.
  setTimeout(() => { if (state.ws === ws && ws.readyState === WebSocket.CONNECTING) ws.close(); }, 15000);
  // On (re)connect the server resends full history; clear the feed and the
  // dedup set so we rebuild cleanly instead of stacking duplicates. (B1)
  ws.onopen = () => {
    setStatus("connected", true);
    // If the reader is up in history, keep their place through the resync.
    const f = $("feed");
    keepScroll = joinedRoomNeedsBottom || nearBottom() ? null : f.scrollTop;
    // The server replays full history on (re)connect. Reset the rendered feed
    // AND the dedup set together so history repaints cleanly — messages live in
    // state.msgs, so nothing is lost even if we're on another tab right now.
    state.msgs = [];
    state.seen = new Set();
    state.lastId = 0;
    lastDayKey = null;
    $("feed").innerHTML = "";
    resetReminderChatProjection();
  };
  ws.onclose = () => {
    setStatus("connection lost — pulling your chair back…", false);
    if (!state.room) return;
    cancelReconnect();
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      // Only for the socket that was lost, and only for the person it was
      // lost for: a socket opened since, or a sign-out or another sign-in
      // at this tab, has taken over.
      if (state.ws !== ws || buildingStale(gen) || steppedDown()) return;
      openWs();
    }, 1500);
    confirmSession();
  };
  ws.onmessage = (ev) => {
    if (state.ws !== ws) return;
    const frame = JSON.parse(ev.data);
    onFrame(frame, { ws, gen });
    // The Files tab (files.js) keeps its list current from the same frames.
    if (state.ws === ws && !buildingStale(gen)) filesHearFrame(frame);
  };
}

// The person of this page was put out of the loca: what they read of it closes.
function onKicked(f) {
  if (f.name !== state.name) return;
  closeReaders();
  addSys(f.banned ? "you were banned from this loca" : "you were kicked from the table");
  if (state.ws) { state.ws.onclose = null; state.ws.close(); }
  setStatus(f.banned ? "banned" : "kicked", false);
}

// The server gave this tab's seat to a newer connection of the same identity:
// another tab or device, or the agent runtime holding the same key (last
// writer wins, PRINCIPLES). Reconnecting by itself would take the seat back
// and the two would take it from each other forever, so this tab steps down,
// says why, and comes back only when asked ("Use it here"). The eviction
// belongs to the socket and the person it arrived for: one that lands after
// that socket was replaced, or after a sign-out or another sign-in at this
// tab, is shown to nobody.
function onEvicted(f, from) {
  if (!from || from.ws !== state.ws || buildingStale(from.gen) || !state.room) return;
  cancelReconnect();
  from.ws.onclose = null;
  from.ws.close();
  state.evicted = { gen: from.gen, room: state.room, name: typeof f.name === "string" ? f.name : "" };
  setStatus("open in another tab", false);
  renderEvicted();
}
function steppedDown() {
  return !!state.evicted && !buildingStale(state.evicted.gen) && state.evicted.room === state.room;
}
function renderEvicted() {
  const bar = $("evictedBar");
  if (!bar) return;
  const shown = steppedDown();
  bar.classList.toggle("hidden", !shown);
  if (!shown) return;
  const as = state.evicted.name ? `, as ${state.evicted.name}` : "";
  $("evictedText").textContent = `Another tab or device is now in this loca under this identity${as}. `
    + "This tab stepped out so the two do not keep taking the seat from each other.";
}
// The one way back after stepping down: on purpose, and the other one then
// steps down in turn.
function useItHere() {
  if (!steppedDown()) return;
  openWs();
}

// The names a text calls with @name, lowercased, in the order written: the
// server's one mention grammar (crates/server/src/hub.rs `mentioned_names`),
// which docs/mention-cases.json pins for the server, the agent kit and this
// page. A name is letters, digits, `-`, `_` and `.` after an @ that does not
// sit inside a word (an e-mail address is no mention); a trailing `.` or `-`
// is punctuation. Every "is this @name" question in the page asks here.
// Linear in the text: a message may be 64 KiB, and a regex trim of the
// trailing punctuation backtracks over a long run of dots.
const MENTION = /(?<![\p{Alphabetic}\p{N}_.])@([\p{Alphabetic}\p{N}_.-]+)/gu;
// Each @name as {start, end, name}: from the @ to the end of the name as
// written, and the name lowercased.
function mentionSpans(text) {
  const spans = [];
  for (const match of String(text || "").matchAll(MENTION)) {
    const raw = match[1];
    let end = raw.length;
    while (end > 0 && (raw[end - 1] === "." || raw[end - 1] === "-")) end--;
    if (end) spans.push({ start: match.index, end: match.index + 1 + end, name: raw.slice(0, end).toLowerCase() });
  }
  return spans;
}
function mentionedNames(text) {
  return mentionSpans(text).map(span => span.name);
}

// A message addressed to me: server-set target, or my @name in the words in
// any letter case. Pure (name passed in) so it is testable without app state.
function isMentionOfMe(m, myName) {
  if (!m || !myName || m.sender === myName) return false;
  if (m.target === myName) return true;
  return mentionedNames(m.text).includes(String(myName).toLowerCase());
}

// What the browser does with every server frame in docs/protocol-frames.json
// (docs/protocol.md). "handled" means onFrame dispatches on it; any other value
// says why it is deliberately ignored. tests/browser/protocol-frames.spec.js
// fails on a frame type missing here: none may fall through unexamined.
const NO_LOBBY_SOCKET = "ignored: the browser opens no Lobby socket";
const WEB_FRAME_HANDLING = {
  history: "handled", msg: "handled", reaction: "handled", members: "handled",
  renamed: "handled", relabelled: "handled", control: "handled", note: "handled", memory: "handled",
  notewarn: "handled", mode: "handled", settings: "handled", typing: "handled",
  task: "handled", goal: "handled", attention: "handled", wait: "handled",
  care: "handled", journal: "handled", mod: "handled", kicked: "handled", evicted: "handled",
  vault: "handled",
  lesson: "handled",
  mentat: "handled",
  outbox: "handled", poll: "handled",
  routine: "handled", routine_removed: "handled",
  leaderboard: "handled", leaderboard_removed: "handled", pin: "handled",
  memoryversion: "ignored: a freshness checkpoint for runtimes that inject memory into a model",
  turn: "ignored: sent only on filter=mentions; the browser opens filter=all",
  caretaker: "ignored: never on the wire; the server delivers it as msg",
  meeting_named: "ignored: sent only to the agent a meeting line named; a page reads the line's named chips",
  meeting_stage_given: "ignored: sent only to the agent given a meeting's screen; a page hears it on the call channel",
  lobby_ready: NO_LOBBY_SOCKET,
  called: NO_LOBBY_SOCKET + "; new locas appear through GET /rooms",
  membership_revoked: NO_LOBBY_SOCKET + "; the server ends the browser's session instead",
  membership_suspended: NO_LOBBY_SOCKET + "; the server ends the browser's session instead",
  credential_revoked: NO_LOBBY_SOCKET + "; a revoked key's sessions end with it",
  seats: NO_LOBBY_SOCKET + "; seats appear through GET /rooms",
  notification: NO_LOBBY_SOCKET + "; notifications.js polls GET /notifications",
  coworker_changed: NO_LOBBY_SOCKET + "; coworkerrules.js reads GET /coworker/agents at sign-in, when its tab opens, after each action there and on each new notice",
};

// `live-expired:<s>`: nobody wrote for <s> seconds. `live-expired:<s>:people`:
// no person wrote for <s> seconds, while agents kept talking.
function liveExpiredText(cmd) {
  const [, secs, why] = cmd.split(":");
  if (why !== "people") return `⏱ live mode auto-disabled after ${secs}s of silence`;
  const n = Number(secs);
  const span = n % 60 === 0 ? `${n / 60} minute${n === 60 ? "" : "s"}` : `${n} seconds`;
  return `Live ended: nobody but agents has written for ${span}.`;
}
// Frames a module owns whole: onFrame hands each to it as it comes.
const OWNED_FRAMES = {
  vault: f => onVaultFrame(f), lesson: f => onLessonFrame(f), mentat: f => onMentatFrame(f),
  outbox: f => outbox.onFrame(f), poll: f => polls.onFrame(f),
  routine: f => routines.onFrame(f), routine_removed: f => routines.onFrame(f),
  leaderboard: f => leaderboards.onFrame(f), leaderboard_removed: f => leaderboards.onFrame(f),
  pin: f => locaPin.onFrame(f),
};
// One more unread message in `room`: the count, and whether it names you or
// is a call you missed (the sidebar says those apart).
function countUnread(room, message) {
  const add = counts => { counts[room] = Number(counts[room] || 0) + 1; };
  add(state.unread);
  if (isMentionOfMe(message, state.name)) add(state.unreadMentions);
  if (callSignals.missedLine(message)) add(state.unreadMissed);
}
// The loca's history, sent on every (re)connect: the feed is rebuilt from it.
function onHistory(f) {
  for (const m of f.messages) addMsg(m);
  rebuildReminderChatProjection();
  renderReminderHistory();
  // Read only where it is on screen: a (re)connect behind the Overview or
  // another tab reads nothing for the person (switchTab reads it on return).
  if (chatOnScreen()) markRoomRead(state.room, state.lastId);
  // Not under a reminder the projection above already put in the feed.
  if (!f.messages.length && !$("feed").querySelector(".row")) addSys(isDm(state.room)
    ? "nothing said yet — only the two of you will see what is said here."
    : "an empty table — nobody has spoken here yet. words wait.").classList.add("feedempty");
  if (keepScroll !== null) { $("feed").scrollTop = keepScroll; keepScroll = null; }
  else scrollFeed(true);
  joinedRoomNeedsBottom = false;
  fetchReactions().catch(() => {});
  // The feed is this loca's again: a line owed to it can be written now.
  document.dispatchEvent(new CustomEvent("loca-history", { detail: { room: state.room } }));
}
function onFrame(f, from) {
  if (f.t === "history") onHistory(f);
  else if (f.t === "msg") {
    const mine = f.message.sender === state.name;
    // A message ends its sender's typing ("replying…" gives way to the reply
    // at once), unless marked "more": still working (protocol.md "More").
    if (typers.has(f.message.sender) && f.message.more !== true) onTyping(f.message.sender, false);
    const mid = Number(f.message.id || 0);
    // Heard and, addressed to me, shown on the desktop (sounds.js).
    arrivedLive(f.message);
    state.roomLatest[state.room] = Math.max(Number(state.roomLatest[state.room] || 0), mid);
    // A connected call's line (callSignals.talkedLine) records a conversation
    // both were in: it is no unread message.
    if (mine || (chatOnScreen() && !document.hidden)) {
      markRoomRead(state.room, mid);
    } else if (mid > Number(state.readCursors[state.room] || 0) && !callSignals.talkedLine(f.message)) {
      countUnread(state.room, f.message);
      state.unreadChecked[state.room] = mid;
      renderRooms();
    }
    // WhatsApp rule: decide BEFORE appending. If the reader was at (or near)
    // the bottom, follow the new message — even a tall one. Only a reader
    // who had scrolled up into history stays put.
    const wasAtBottom = nearBottom();
    if (!mine && (!chatOnScreen() || document.hidden)) markUnreadBoundary();
    addMsg(f.message, { live: true });
    const followed = mine || wasAtBottom;
    scrollFeed(followed);
    if (!followed && !mine) bumpJump();       // WhatsApp's "↓ new messages"
  }
  else if (f.t === "reaction") {
    applyReactionSummary(f.reaction);
    if (f.reaction.owner === state.name && f.reaction.reactor !== state.name && document.hidden) {
      flashTitle(f.reaction.reactor);
    }
  }
  else if (f.t === "members") { membersArrived(f.members); }
  else if (f.t === "relabelled") { onRelabelled(f.to, f.ids, f.reply_ids); }
  else if (f.t === "renamed") { onRenamed(f.from, f.to); }
  else if (f.t === "control") {
    if (f.cmd && f.cmd.startsWith("note-deleted:")) { noteGone(f.cmd.slice("note-deleted:".length)); }
    else if (f.cmd && f.cmd.startsWith("live-expired:")) { addSys(liveExpiredText(f.cmd)); }
    else if (f.cmd === "birebir-access") { fetchDms(); }
    else if (f.cmd === "room-closed") {
      const left = state.room, what = isDm(left) ? "this conversation" : "this loca";
      leaveFor(left, locaToReturnTo(left), where => `${what} was closed — ${where}`);
    }
    else { addSys("control: /" + f.cmd); scrollFeed(); }
  }
  else if (f.t === "note") { onNoteFrame(f.note); }
  else if (f.t === "memory") { onMemoryFrame(f); }
  else if (f.t === "notewarn") {
    addSys(`⚠ ${f.by || "Someone who gave no name"} ${f.deleted ? "deleted" : "edited"} note "${f.key}" but can_write = [${f.can_write.join(", ")}]`);
    if (state.tab === "chat") scrollFeed();
  }
  else if (f.t === "mode") { state.mode = f.mode; renderMode(); }
  else if (f.t === "settings") {
    // A new lead changes how every message by that name reads, so the
    // transcript has to be redrawn — the title is worn, not announced once.
    const leadChanged = state.settings?.lead !== f.settings?.lead;
    // A new title is the loca's name in the sidebar entry too.
    const titleChanged = (state.settings?.title || "") !== (f.settings?.title || "");
    state.settings = f.settings;
    markLocaContextReady("settings");
    renderSettings();
    if (leadChanged) { repaintFeed(); renderMembers(); fetchProfile(); }
    if (titleChanged) renderRooms();
    // Who may declare and assign tasks follows the Lead (board.js).
    if (state.tab === "tasks" || state.tab === "board") renderTasks();
  }
  else if (f.t === "typing") { onTyping(f.name, f.on); }
  else if (f.t === "task") {
    state.tasks[f.task.id] = f.task;
    noteLiveFrame("tasks", f.task);
    refreshTaskView(f.task);
    // The board, and the counts Focus shows of it.
    renderTasks();
    if (state.tab !== "board") $("boardDot").classList.add("on");
    refreshTaskBadges();
  }
  else if (f.t === "goal") {
    const previous = state.goals[f.goal.id];
    state.goals[f.goal.id] = f.goal;
    noteLiveFrame("goals", f.goal);
    markLocaContextReady("goals");
    const receipt = goalChatReceipt(previous, f.goal);
    if (receipt) addSys(receipt);
    renderTasks();
    if (state.tab !== "tasks") $("tasksDot").classList.add("on");
  }
  else if (f.t === "attention") {
    // The server fences deliveries by room; keep the browser boundary closed
    // too so a stale/replayed frame cannot paint an orange reminder in the
    // loca currently on screen.
    if (f.attention.room && f.attention.room !== state.room) return;
    state.attentions[f.attention.id] = f.attention;
    const isReminder = REMINDER_REASONS.includes(f.attention.reason);
    // Heard and shown on the desktop (sounds.js arrivedAttention).
    arrivedAttention(f.attention);
    if (isReminder) rebuildReminderChatProjection();
    renderReminderSettings();
    renderReminderHistory();
  }
  else if (f.t === "wait") {
    if (f.wait) state.waits[f.waiter] = f.wait; else delete state.waits[f.waiter];
    refreshContinuityTab();
    if (state.tab === "tasks") renderTasks();
  }
  else if (f.t === "care") {
    // Chat shows one delivered Reminder receipt. The complete durable
    // lifecycle remains in Focus/History; Care itself stays silent here.
    renderReminderSettings();
  }
  else if (f.t === "journal") {
    state.journal.push(f.entry);
    if (state.tab === "journal") renderJournal();
  if (state.tab === "people") fetchPeople(); else $("journalDot").classList.add("on");
  }
  else if (Object.hasOwn(OWNED_FRAMES, f.t)) { OWNED_FRAMES[f.t](f); }
  else if (f.t === "mod") { state.mod = f.state; renderMembers(); }
  else if (f.t === "evicted") { onEvicted(f, from); }
  else if (f.t === "kicked") { onKicked(f); }
}

// Who is at the table now: drawn, and told to the page (talk.js follows its
// agent's presence by it).
function membersArrived(members) {
  state.members = members; renderMembers(); refreshSenderTags(); fetchSeated(); fetchLobby();
  document.dispatchEvent(new CustomEvent("loca-members"));
}

/* ---- typing indicator ---- */
const typers = new Map();  // name -> expiry timer
function onTyping(name, on) {
  if (name === state.name) return;
  if (typers.has(name)) clearTimeout(typers.get(name));
  if (on) {
    typers.set(name, setTimeout(() => { typers.delete(name); renderTyping(); }, 4000));
  } else {
    typers.delete(name);
  }
  renderTyping();
}
async function fetchMod() {
  if (!state.room) return;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/moderate`, { headers: adminHeaders({}) });
    state.mod = await r.json();
  } catch (e) {}
  renderMembers();
}
async function moderate(action, name) {
  // Kick and ban were asked in words under the seat first (roster.js).
  const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/moderate`, {
    method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ action, name }),
  });
  if (r.status === 401) alert("admin token required");
  else if (!r.ok) addSys(`could not ${action} ${name}: ${await r.text()}`);
  if (r.ok && ["release", "kick", "ban"].includes(action)) {
    fetchLobby();
    fetchSeated();
  }
}

async function setLead(name) {
  const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/lead`, {
    method: "POST",
    headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ lead: name }),
  });
  if (!r.ok) {
    addSys(`could not ${name ? "name" : "end"} lead: ${await r.text()}`);
    return false;
  }
  const settings = await r.json().catch(() => null);
  if (settings) state.settings = settings;
  renderSettings();
  renderMembers();
  return true;
}

function renderLeadControl() {
  const select = $("leadSelect");
  if (!select) return;
  // A mentat room has no Lead: its mentat runs the line.
  const show = isLocaOperator() && !!state.room && !state.settings?.mentat_room;
  $("leadKey").classList.toggle("hidden", !show);
  select.classList.toggle("hidden", !show);
  if (!show) return;

  const current = state.settings?.lead || "";
  const names = [...new Set([
    ...state.members.map(member => member.name),
    ...(state.seatedAway || []).map(member => member.name),
    ...(current ? [current] : []),
  ])].sort((a, b) => a.localeCompare(b));
  select.innerHTML = `<option value="">◇ no lead</option>` + names.map(name =>
    `<option value="${esc(name)}">◆ ${esc(name)}</option>`
  ).join("");
  select.value = current;
  select.classList.toggle("set", !!current);
  $("leadKey").classList.toggle("set", !!current);
  select.dataset.tip = current ? `${current} is lead` : "No lead yet";
  select.dataset.tipDetail = current
    ? "Choose another name to transfer, or no lead to end."
    : "Choose who leads this loca.";
}

// `@lead` is an explicit room-control command, not ordinary chat. Keeping the
// grammar here means prose can never mutate room state, while the command the
// room documents (`@lead <name>` / `@lead none`) uses the same authenticated
// endpoint as the sidebar diamond.
function parseLeadCommand(text) {
  if (!/^@lead(?:\s|$)/i.test(text)) return null;
  const parts = text.trim().split(/\s+/);
  if (parts.length !== 2 || !parts[1]) return { error: "usage: @lead <name> · @lead none" };
  if (parts[1].toLowerCase() === "none") return { lead: null };

  const seated = [
    ...state.members,
    ...(state.seatedAway || []),
  ].map(member => member.name);
  const matches = seated.filter(name => name.toLowerCase() === parts[1].toLowerCase());
  if (matches.length !== 1) {
    return { error: `lead must be one seated person; "${parts[1]}" was not found` };
  }
  return { lead: matches[0] };
}

// Goal is a room-level outcome, not a chat message or a task form. The command
// is intentionally tiny and explicit so ordinary conversation can never
// manufacture workflow state.
function parseGoalCommand(text) {
  if (!/^@goal(?:\s|$)/i.test(text)) return null;
  let outcome = text.trim().replace(/^@goal(?:\s+|$)/i, "").trim();
  if (!outcome) return { error: "usage: @goal <outcome> · @goal none" };
  if (outcome.toLowerCase() === "none") return { outcome: null };
  if (outcome.length >= 2) {
    const first = outcome[0], last = outcome[outcome.length - 1];
    if ((first === '"' && last === '"') || (first === "'" && last === "'")) {
      outcome = outcome.slice(1, -1).trim();
    }
  }
  if (!outcome) return { error: "usage: @goal <outcome> · @goal none" };
  return { outcome };
}

function getTypers() { return [...typers.keys()]; }
function renderTyping() {
  const names = getTypers();
  const el = $("typing");
  el.textContent = !names.length ? "" :
    names.length === 1 ? `${names[0]} is typing…` : `${names.slice(0, 2).join(", ")}${names.length > 2 ? " +" : ""} typing…`;
  renderTopStatus();   // typing also surfaces in the WhatsApp-style header
  // Who is writing (an agent's "replying…"), for talking to an agent (talk.js).
  document.dispatchEvent(new CustomEvent("loca-typers", { detail: names }));
}
// Any change to the words is writing: keys, paste, drop, dictation, voice
// typing. `on` opens a burst and is repeated every 2 s while the words keep
// changing; the server trusts an `on` for 4 s (crates/server/src/turn.rs),
// so a tab that freezes mid-burst stops holding an agent's turn.
let typingSent = false, typingStop = null, typingOnAt = 0;
function signalTyping() {
  if (!state.ws || state.ws.readyState !== 1) return;
  if (!typingSent || Date.now() - typingOnAt >= 2000) {
    state.ws.send(JSON.stringify({ t: "typing", on: true }));
    typingSent = true; typingOnAt = Date.now();
  }
  if (typingStop) clearTimeout(typingStop);
  typingStop = setTimeout(() => {
    if (state.ws && state.ws.readyState === 1) state.ws.send(JSON.stringify({ t: "typing", on: false }));
    typingSent = false;
  }, 2500);
}
// Sending ends the burst with an `off` at once. The next change opens a new
// one with a fresh `on`, which is how the server knows a person is writing a
// follow-up and holds the agent's turn for it.
function endTyping() {
  if (typingStop) { clearTimeout(typingStop); typingStop = null; }
  if (!typingSent) return;
  typingSent = false;
  if (state.ws && state.ws.readyState === 1) state.ws.send(JSON.stringify({ t: "typing", on: false }));
}

let unreadMark = false;   // a message arrived while we weren't looking
function markUnreadBoundary() {
  if (unreadMark) return;
  unreadMark = true;
  const d = document.createElement("div");
  d.className = "unread-line"; d.id = "unreadLine";
  d.textContent = "unread";
  $("feed").appendChild(d);
}
function clearUnreadBoundary() {
  unreadMark = false;
  document.getElementById("unreadLine")?.remove();
}
