"use strict";
// Health, mentions, search, message delivery, connection, and room lifecycle.
let healthTimer = null;
function startHealthPoll() {
  if (healthTimer) clearInterval(healthTimer);
  healthTimer = setInterval(pollHealth, 5000);
  return pollHealth();
}
async function pollHealth() {
  let h = null;
  try {
    const r = await fetch(serverBase() + "/health");
    h = await r.json();
    state.homeRoom = h.loca_agent_room || state.homeRoom;
    state.locaAgents = h.loca_agents || (h.loca_agent ? [h.loca_agent] : []);
    refreshPeopleRuntime();
    // Dev mode (no ADMIN_TOKEN on the server) means admin controls are open.
    if (state.adminOpen !== h.admin_open) {
      state.adminOpen = h.admin_open;
      if (!h.needs_token) setLocked(false);   // open house (dev): no door
      $("adminbar").classList.toggle("on", isAdmin());
      $("adminToggle").classList.toggle("hidden", !isAdmin());
      $("liveToggle").classList.toggle("hidden", !isAdmin() || !takesLive());
      $("stopBtn").classList.toggle("hidden", !isAdmin());
      syncPeopleButton();
      fetchSeated();   // admin just appeared: seats we could not see before
      fetchLobby();
      renderMembers();
      renderSettings();
    }
    if (state.epoch === null) { state.epoch = h.epoch; return; }
    if (h.epoch !== state.epoch) {
      // A new server build is live. Don't resync stale JS against it —
      // reload the page so the operator ALWAYS runs the current UI.
      // (Guarded so a flapping server can't cause a reload storm.)
      const lastReload = Number(sessionStorage.getItem("loca-reloaded") || 0);
      if (Date.now() - lastReload > 10000) {
        sessionStorage.setItem("loca-reloaded", String(Date.now()));
        addSys("the table was reset — picking up the new build…");
        setTimeout(() => location.reload(), 600);
      } else {
        state.epoch = h.epoch;
        if (state.room) joinRoom(state.room);
      }
    }
    retryOwedRenewal();
    // A /profile the network or the server failed is read again here: the
    // person's principal (and with it the call channel) must not stay
    // unknown, nor their rank, which is dropped with a read that failed later.
    if (state.profileOwed && state.session) fetchProfile();
    if (!document.body.classList.contains("locked")) refreshRooms();
    // Notifications ride the same tick (notifications.js, loaded later).
    if (typeof pollNotifications === "function") pollNotifications();
  } catch (e) {
    // No answer: an open loca's socket says it and retries, behind the door
    // the sign-in page does (state.js); here it is said for the Lobby's wait.
    if (!h && !document.body.classList.contains("locked")) setUnreachable(true);
  }
}

/* ---- @mention autocomplete ---- */
let mentionSel = 0, mentionMatches = [];
function updateMentionPop() {
  const input = $("msg");
  const val = input.value.slice(0, input.selectionStart);
  const m = val.match(/@([\w-]*)$/);            // @ + word right before cursor
  const pop = $("mentionPop");
  if (!m) { pop.classList.add("hidden"); mentionMatches = []; return; }
  const q = m[1].toLowerCase();
  // The loca agent keeps no seat in most locas, but you must always be able
  // to call it — so it's offered here even when it isn't in the roster.
  const names = state.members.map(x => x.name);
  const cands = ["all", ...names.filter(n => n !== state.name)];
  // A private conversation reaches one person: `@all` cannot widen it and
  // nothing in it is carried to the loca agent, so neither is offered.
  if (isDm(state.room)) {
    const peer = dmOf(state.room)?.peer;
    cands.splice(0, cands.length, ...(peer && peer !== state.name ? [peer] : []));
  }
  for (const agent of isDm(state.room) ? [] : state.locaAgents) {
    if (agent !== state.name && !names.includes(agent) && !cands.includes(agent)) {
      cands.push(agent);
    }
  }
  // A full name is never an address: the completion inserts the @name,
  // and a full name only helps find it (any of its words, accents aside).
  const fold = text => String(text).normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const byFullName = n => q && fold(personCardFor(n)?.full_name || "").split(" ").some(w => w.startsWith(fold(q)));
  mentionMatches = cands.filter(n => n.toLowerCase().startsWith(q) || byFullName(n)).slice(0, 6);
  if (!mentionMatches.length) { pop.classList.add("hidden"); return; }
  mentionSel = 0;
  pop.innerHTML = mentionMatches.map((n, i) => {
    const mem = state.members.find(x => x.name === n);
    const tag = n === "all" ? "everyone"
      : (mem ? mem.type : (state.locaAgents.includes(n) ? "loca agent" : ""));
    const full = personCardFor(n)?.full_name;
    return `<div data-i="${i}" class="${i === 0 ? "sel" : ""}"><b>@${esc(n)}</b>${full ? ` <bdi class="fullname">${esc(full)}</bdi>` : ""}<span class="mtag">${tag}</span></div>`;
  }).join("");
  pop.classList.remove("hidden");
}
function pickMention(name) {
  const input = $("msg");
  const start = input.selectionStart;
  const before = input.value.slice(0, start).replace(/@[\w-]*$/, "@" + name + " ");
  const after = input.value.slice(start);
  input.value = before + after;
  input.selectionStart = input.selectionEnd = before.length;
  $("mentionPop").classList.add("hidden");
  input.focus();
}

/* ---- reply ---- */
function startReply(id) {
  const m = msgById.get(Number(id));
  // The server's line for an unanswered call is nothing to answer.
  if (!m || m.kind === "call") return;
  showReply(id, `↩ replying to ${m.sender}: ${messageExcerpt(m.text, 60)}`);
  $("msg").focus();
}
function showReply(id, words) {
  state.replyTo = Number(id);
  $("replyText").textContent = words;
  $("replybar").classList.remove("hidden");
  renderAddressLine();
}
function clearReply() {
  state.replyTo = null;
  $("replybar").classList.add("hidden");
  renderAddressLine();
}
function gotoMsg(id) {
  const el = document.querySelector(`.row[data-id="${id}"]`);
  if (el) { el.scrollIntoView({ block: "center" }); el.querySelector(".bubble").classList.add("flash"); setTimeout(() => el.querySelector(".bubble")?.classList.remove("flash"), 1000); }
}

/* ---- rooms create ---- */
// `+` opens the create screen (extensions.js): the name typed here carries
// over, and the loca is created there with the extensions ticked.
function createRoom() {
  openCreateLoca($("newRoomName").value.trim(), floorForNewLoca());
}

let sendInFlight = false;
// An ambiguous network failure does not mean the server rejected the word:
// the POST may have landed and only its response may have been lost. Keep the
// operation id with the restored draft so Enter retries the SAME operation
// instead of creating a duplicate with a fresh UUID.
// The message that did not surely go out from a loca, per box (`failedKey`):
// { payload, replyText, left }. Sent again untouched it is the same operation,
// also after a visit to another loca (`left`). Once its words were changed or
// cleared, the next one is a new message, even in the same words: under the
// old id the server would answer with the old one and post nothing.
const failedSends = new Map();
const failedKey = (room, box) => `${box ? "thread" : "composer"}:${room}`;
function forgetChangedSend(room, box, text) {
  const failed = failedSends.get(failedKey(room, box));
  if (failed && failed.payload.text !== text.trim()) failedSends.delete(failedKey(room, box));
}
function setSendInFlight(on) {
  sendInFlight = on;
  $("sendBtn").disabled = on;
  // A thread's reply box sends the same way, one message at a time.
  if ($("threadSend")) $("threadSend").disabled = on;
  $("sendBtn").textContent = on ? "sending…" : "send";
  $("composer").classList.toggle("sending", on);
}
// `newOperation`: the server refused this operation id for good (409), so the
// same words sent again must go out as a new operation. The draft, its target
// and its reply link come back as usual; only the operation id is not kept.
// `box`: the words came from a thread's reply box (threads.js) and go back
// there; its reply link is the thread's, so the composer's is left alone.
function restoreSendDraft(room, payload, error, { newOperation = false, box = null, replyText = "" } = {}) {
  const failed = newOperation ? null : { payload: { ...payload }, replyText, left: false };
  const keep = whole => { if (failed && whole) failedSends.set(failedKey(room, box), failed); else failedSends.delete(failedKey(room, box)); };
  if (state.room !== room) {
    // The words are back when that loca opens.
    if (!box) keep(addDraft(room, payload.text) === payload.text);
    alert(`${room}: ${error}`);
    return;
  }
  const input = box?.input || $("msg");
  // The words put back are that message's: no later recipient change edits
  // its mentions (voicerecipients.js).
  if (!box) window.locaVoiceRecipients?.forgetDraft();
  const typedWhileSending = input.value.trim();
  if (typedWhileSending) {
    input.value = `${payload.text}\n${input.value}`;
    // The combined text is a new utterance, so it must not inherit the old
    // operation id.
    keep(false);
  } else {
    input.value = payload.text;
    if (!box) {
      $("target").value = payload.target || "";
      if (payload.reply_to) startReply(payload.reply_to);
    }
    keep(true);
  }
  if (!box) saveComposerDraft();
  autoGrow();
  addSys(error);
  input.focus();
}
function sameFailedSend(room, box, { text, replyTo, target, files }) {
  const failed = failedSends.get(failedKey(room, box));
  const p = failed?.payload;
  // The target select was drawn again for each loca on the way.
  return p?.text === text && (p.reply_to ?? null) === (replyTo ?? null) && String(p.attachments || "") === String(files)
    && ((p.target ?? null) === (target ?? null) || (failed.left && !target)) ? p : null;
}
// Back in a loca whose message did not surely go out, its words in the box:
// what it answered comes back with them.
function returnToFailedSend(room) {
  const failed = failedSends.get(failedKey(room, null));
  if (!failed) return;
  failed.left = true;
  if (failed.payload.reply_to != null && $("msg").value.trim() === failed.payload.text) showReply(failed.payload.reply_to, failed.replyText);
}
// The session each message request went out with: a 401 is about that one,
// not about whichever session the page holds when the answer arrives.
const messageSentWith = new WeakMap();
function postMessageRequest(room, payload) {
  const headers = adminHeaders({ "content-type": "application/json" });
  return fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/messages`, {
    method: "POST", headers, body: JSON.stringify(payload),
  }).then(response => {
    messageSentWith.set(response, headers["x-session-token"] || null);
    return response;
  });
}
// The retry is the writer's own, like the message. postMessageRequest takes
// its credentials from whoever is signed in when it runs, so a retry made
// after the writer left would post their message under the next person's
// session. The generation is checked before every request and after every
// wait; overtaken, this throws the AbortError a cancelled request gives and
// sends nothing.
function overtakenSend() {
  return new DOMException("the writer signed out before this was sent", "AbortError");
}
async function postMessageWithSafeRetry(room, payload, gen = state.buildingGen) {
  if (buildingStale(gen)) throw overtakenSend();
  try {
    const first = await postMessageRequest(room, payload);
    if (buildingStale(gen)) throw overtakenSend();
    // Reverse proxies can lose the upstream response after the server has
    // committed. One retry is safe because it carries the same op_id.
    if (![502, 503, 504].includes(first.status)) return first;
  } catch (e) {
    if (buildingStale(gen)) throw overtakenSend();
    // A broken connection is equally ambiguous: retry the same operation once.
  }
  await new Promise(resolve => setTimeout(resolve, 350));
  if (buildingStale(gen)) throw overtakenSend();
  return postMessageRequest(room, payload);
}
// The stored message, or null when the answer cannot be read.
async function acceptPostedMessage(response, room, gen = state.buildingGen) {
  const posted = await response.json().catch(() => null);
  if (!posted?.id || buildingStale(gen)) return null;
  state.roomLatest[room] = Math.max(Number(state.roomLatest[room] || 0), Number(posted.id));
  // The POST response is the acknowledgement. Render it immediately instead
  // of making the writer wait for a delayed WS echo. addMsg's id set makes the
  // later echo harmless.
  if (state.room === room) onFrame({ t: "msg", message: posted });
  return posted;
}

/* ---- attachments (composer) ---- */
// For a larger file the server is asked first what it takes.
const ATTACH_SURE_BYTES = 1024 * 1024;
const ATTACH_MAX_COUNT = 4;

function fmtBytes(n) {
  if (n == null) return "";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  if (n < 1024 ** 3) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / 1024 ** 3).toFixed(1)} GB`;
}

// Upload one file to the current room's attachment store; returns the stored
// ref {id, sha256, name, mime, size} or null. The server sniffs+validates the
// type, so a wrong-typed or oversize file is rejected here (not on send).
async function uploadAttachment(file, room, say) {
  if (!state.room) return null;
  // A header value cannot carry "ş", "ğ" or "ı" (fetch refuses to send it), so
  // the name travels percent-encoded and the server decodes it.
  const headers = adminHeaders({ "x-filename": encodeURIComponent(file.name || "attachment") });
  // Let the browser's Blob type ride as content-type; the server matches it to
  // the sniff. An empty type means "no claim" and the server sniffs freely.
  const r = await fetch(
    `${serverBase()}/rooms/${encodeURIComponent(room)}/attachments`,
    { method: "POST", headers, body: file },
  );
  if (!r.ok) {
    say(`attach failed (${r.status}): ${(await r.text()).slice(0, 120)}`);
    return null;
  }
  return await r.json();
}

// The largest file this server takes now: the Master's number, or the server's
// own. No limit when it does not say: then the upload's own answer decides.
async function attachmentLimit(room) {
  const r = await requestJson("GET", `/rooms/${encodeURIComponent(room)}/attachments?limit=1`);
  const { max_bytes } = r.ok ? await r.json() : {};
  return max_bytes || Infinity;
}

// Stage a list of chosen files: validate count/size client-side, upload each,
// and add the returned refs to the pending strip. Duplicate ids are ignored.
async function stageAttachments(files) {
  if (!state.room) { addSys("join a loca before attaching a file"); return; }
  if (isWatchingDoor()) { addSys("you are watching from the door — take a seat to attach a file"); return; }
  // The files are their chooser's: once that person has signed out, the rest
  // are not uploaded and none lands in the next person's composer.
  const gen = state.buildingGen;
  const room = state.room;   // and this loca's, wherever they go meanwhile
  const say = text => addSys(room === state.room ? text : `# ${roomLabel(room)}: ${text}`);
  for (const file of files) {
    if (buildingStale(gen)) return;
    if (draftFilesOf(room).length >= ATTACH_MAX_COUNT) {
      say(`at most ${ATTACH_MAX_COUNT} attachments per message`);
      break;
    }
    let line = null;
    try {
      if (file.size > ATTACH_SURE_BYTES) {
        const most = await attachmentLimit(room);
        if (buildingStale(gen)) return;
        if (file.size > most) {
          say(`"${file.name}" is ${fmtBytes(file.size)}; this server takes files up to ${fmtBytes(most)}`);
          continue;
        }
        line = say(`Uploading "${file.name}" (${fmtBytes(file.size)})…`);
      }
      const ref = await uploadAttachment(file, room, say);
      if (buildingStale(gen)) return;
      if (ref) stageDraftFile(room, ref);
    } catch {
      if (buildingStale(gen)) return;
      say(`could not upload "${file.name}". Check the connection and try again.`);
    } finally {
      line?.remove();
    }
  }
}

function removePendingAttachment(id) {
  state.pendingAttachments = state.pendingAttachments.filter(a => a.id !== id);
  renderAttachStrip();
}

function setPendingAttachments(files) {
  state.pendingAttachments = files;
  renderAttachStrip();
}
function clearPendingAttachments() { setPendingAttachments([]); }

// Draw the staged-file chips above the composer (name + size + remove).
function renderAttachStrip() {
  const strip = $("attachStrip");
  if (!strip) return;
  strip.innerHTML = "";
  if (!state.pendingAttachments.length) { strip.classList.add("hidden"); return; }
  strip.classList.remove("hidden");
  for (const a of state.pendingAttachments) {
    const chip = document.createElement("span");
    chip.className = "pendingchip";
    const isImage = (a.mime || "").startsWith("image/");
    chip.innerHTML =
      `<span class="pglyph">${isImage ? "🖼" : "📎"}</span>` +
      `<span class="pname">${esc(a.name || a.id.slice(0, 8))}</span>` +
      `<span class="psize">${fmtBytes(a.size)}</span>`;
    const x = document.createElement("button");
    x.type = "button";
    x.className = "premove";
    x.setAttribute("aria-label", `Remove ${a.name || "attachment"}`);
    x.textContent = "✕";
    x.addEventListener("click", () => removePendingAttachment(a.id));
    chip.appendChild(x);
    strip.appendChild(chip);
  }
}

// The composer's Send and Enter.
async function send() { return sendFrom(null); }
// One send path for every place words are written. `box` is null for the
// composer; a thread's reply box (threads.js) passes { input, replyTo }: its
// own words, answering the thread's first message, with no target and none
// of the composer's staged files.
async function sendFrom(box) {
  if (!box) {
    window.cancelVoiceInput?.();
    // The voice recipients changed under the draft since it was written
    // (readyToSend in voicerecipients.js, which first takes back a prefix
    // standing in front of a command): the person reviews it before it goes.
    if (window.locaVoiceRecipients && !window.locaVoiceRecipients.readyToSend()) {
      addSys("Recipients changed. Review the draft, then send again.");
      return;
    }
  }
  const input = box?.input || $("msg"); const text = input.value.trim();
  const hasAttachments = !box && state.pendingAttachments.length > 0;
  if ((!text && !hasAttachments) || !state.room || sendInFlight) return;
  const mentatTurn = !!state.settings?.mentat_room && typeof mentatTurnIsMine === "function" && mentatTurnIsMine();
  if (isWatchingDoor() && !mentatTurn) {
    addSys(state.settings?.mentat_room
      ? "a mentat room: ask in the line, and write when your turn comes"
      : "you are watching from the door — take a seat to speak");
    return;
  }
  const from = state.room;   // a command may answer after its writer went elsewhere
  const leadCommand = parseLeadCommand(text);
  if (leadCommand) {
    if (!isAdmin()) {
      addSys("only the loca operator can name or end the lead");
      return;
    }
    if (leadCommand.error) {
      addSys(leadCommand.error);
      return;
    }
    setSendInFlight(true);
    const gen = state.buildingGen;
    try {
      // The composer may be the next person's by the time this answers.
      if (await setLead(leadCommand.lead) && !buildingStale(gen)) {
        dropSentDraft(from, input, text);
        if (!box && state.room === from) window.locaVoiceRecipients?.forgetDraft();
      }
    } catch (e) {
      if (!buildingStale(gen)) addSys("could not change lead — connection failed");
    } finally {
      setSendInFlight(false);
    }
    return;
  }
  const goalCommand = parseGoalCommand(text);
  if (goalCommand) {
    if (!isLocaOperator()) {
      addSys("only a loca operator can set or remove the room goal");
      return;
    }
    if (goalCommand.error) {
      addSys(goalCommand.error);
      return;
    }
    setSendInFlight(true);
    const gen = state.buildingGen;
    try {
      if (await applyGoalCommand(goalCommand.outcome) && !buildingStale(gen)) {
        dropSentDraft(from, input, text);
        if (!box && state.room === from) window.locaVoiceRecipients?.forgetDraft();
      }
    } catch (e) {
      if (!buildingStale(gen)) addSys("could not change the room goal — connection failed");
    } finally {
      setSendInFlight(false);
    }
    return;
  }
  // A message that is nothing but a mention wakes everybody to say nothing.
  // Easy to send by accident: the first Enter picks the name from the
  // autocomplete, the second fires before you have typed the sentence.
  if (/^@[\w-]+$/.test(text) && !hasAttachments) {
    addSys(`"${text}" on its own — write what you want to say, then send`);
    return;
  }
  const room = state.room;
  const replyTo = box ? box.replyTo : state.replyTo;
  const target = box ? null : ($("target").value || null);
  // Where the list is not drawn (the redesign), a target exists only for the
  // one send it was restored for: it never sticks to the next message.
  if (!box && target && !$("target").offsetParent) $("target").value = "";
  const files = hasAttachments ? state.pendingAttachments.map(a => a.id) : [];
  const again = sameFailedSend(room, box, { text, replyTo, target, files });
  const opId = again ? again.op_id
    : (globalThis.crypto?.randomUUID?.()
      || `web-${Date.now()}-${Math.random().toString(16).slice(2)}`);
  const payload = {
    sender: state.name, sender_type: "user", target: again ? again.target : target, text,
    reply_to: replyTo, op_id: opId,
  };
  if (hasAttachments) {
    payload.attachments = files;
  }
  failedSends.delete(failedKey(room, box));
  const replyText = replyTo == null ? "" : $("replyText").textContent;
  // Give immediate feedback and make repeated Enter presses harmless while
  // this exact operation is unresolved. The stable op_id below also makes the
  // one authorized retry idempotent at the server.
  input.value = "";
  autoGrow();
  if (!box) { window.locaVoiceRecipients?.forgetDraft(); clearReply(); endTyping(); saveComposerDraft(); }
  setSendInFlight(true);
  // This message is its writer's. Once that person has signed out, nothing
  // here goes on for whoever sits down next: it is not sent again under their
  // session, and it is not put back into their composer. Checked after every
  // wait, because the sign-out can fall inside any of them.
  const gen = state.buildingGen;
  const restore = (error, options = {}) => restoreSendDraft(room, payload, error, { ...options, box, replyText });
  try {
    const sent = await deliverPost(room, payload, gen, restore);
    // The attachments waiting now may be the next person's.
    if (sent.posted && !box && !buildingStale(gen)) dropSentFiles(room, payload.attachments);
  } finally {
    setSendInFlight(false);
  }
}

// Connecting = applying the identity inputs + joining a room. Room clicks and
// the connect button share this, so joining always uses what's typed in the
// sidebar (no more "joined as the default name before pressing connect").
// The page connects while its later scripts are still on their way. What
// draws with them waits here: a function not yet loaded would throw, and a
// profile whose drawing threw is taken as one the server did not give.
function pageScriptsLoaded() {
  if (document.readyState !== "loading") return Promise.resolve();
  return new Promise(resolve => document.addEventListener("DOMContentLoaded", resolve, { once: true }));
}

async function doConnect(room, door = null) {
  setMobileSidebar(false);
  if (hostWithoutServer()) { showHostWithoutServer(); return; }
  // A connect is the latest word on who is here. An automatic retry still
  // waiting from an earlier failed start would re-read the remembered seat
  // and could put that identity back over this one.
  if (typeof authRetryTimer !== "undefined" && authRetryTimer) { clearTimeout(authRetryTimer); authRetryTimer = null; }
  const typedName = $("name").value.trim();
  const nextName = typedName || "operator";
  const nextPairing = $("pairingCode").value.trim();
  const nextRoomToken = $("roomToken").value.trim();
  const identityChanged = nextName !== state.name
    || nextRoomToken !== state.roomToken
    || (!!nextPairing && nextPairing !== state.pairing)
    || (!!state.server && serverBase() !== state.server);
  if (identityChanged) {
    // Someone else, or another server, over a live session: nothing of the
    // last one's Building stays, and its answers still out are dropped.
    // The generation moves on in every case, so a session still being taken
    // or renewed for the last identity is answered into nothing. (Its status
    // reads "unknown" while that is out, so the status cannot decide this.)
    // Only the first connect of a page load skips the clearing itself: it
    // runs before the Building scripts below this one have loaded, and there
    // is nothing of anyone's to clear yet.
    if (document.readyState === "loading") moveBuildingOn();
    else clearBuildingData();
    resetRoomPreferenceIdentity();
    state.profile = null;
  }
  // Exchanging a credential (below) drops the session this page holds:
  // takeSessionFor starts by forgetting it. Dropped, nobody holds it, unless
  // it is the Master session this browser keeps, so it is ended at the server
  // it came from, taken here before state.server is overwritten.
  if (state.session && (nextRoomToken || nextPairing) && !storedAdminSession(state.session)) {
    endUnheldSession(state.server || serverBase(), state.session);
  }
  state.name = nextName;
  state.pairing = nextPairing;
  state.roomToken = nextRoomToken;
  state.server = serverBase();
  // A private server binds identity to a session; the browser must take one
  // too, or the WS handshake is refused and you sit at a table you can't
  // speak at. Cheap and harmless when the server doesn't require it.
  // Overtaken by a sign-out or another sign-in while the session was being
  // taken: this connect was for someone who is no longer here, and the rest
  // of it (the seat, the room, the remembered identity) is not theirs to set.
  const gen = state.buildingGen;
  if (!(await takeSession(door)) || buildingStale(gen)) return;
  if (state.authStatus === "unknown") {
    showAuthUnavailable();
    return;
  }
  document.body.classList.remove("auth-pending");
  // A reload with a remembered seat comes here while the page still loads:
  // the door and the loca are both drawn by scripts after this one.
  await pageScriptsLoaded();
  if (buildingStale(gen)) return;
  // The server refused the key itself (a reload with a remembered key that
  // was ended since, or a key typed wrong): the door, saying so. Going on
  // would wait for a loca list that key can never read.
  if (state.authStatus === "unauthenticated" && state.roomToken && !state.pairing) {
    lockRefusedSession();
    return;
  }
  // Signed in: the key is kept from here on, not only once the locas and the
  // profile came, or a page reloaded meanwhile asks for it again.
  if (state.authStatus === "authenticated") keepSeat(keptRoom());
  // A Smaster's key names it; the name typed at sign-in is the name it
  // wants to be called. Apply it as a profile rename before taking a seat,
  // so it is the name the table sees. Empty keeps the current name.
  let renameRefused = "";
  if (state.entryPath === "smaster" && state.adminSession && typedName && typedName !== state.name) {
    renameRefused = await applyChosenName(typedName);
    if (buildingStale(gen)) return;
  }
  expectOverviewAtStart(gen);
  startHealthPoll();
  $("adminbar").classList.toggle("on", isAdmin());
  $("adminToggle").classList.toggle("hidden", !isAdmin());
  $("liveToggle").classList.toggle("hidden", !isAdmin() || !takesLive());
  syncPeopleButton();
  $("adminNote").textContent = isAdmin() ? "Admin access · changes apply only to this loca." : "";
  refreshRooms();
  await land(gen, room || state.room || state.homeRoom);
  if (buildingStale(gen)) return;
  // /stop is a control broadcast — the server drops it without admin
  // authority, so only show the button when it would actually work.
  $("stopBtn").classList.toggle("hidden", !isAdmin());
  $("connectBtn").className = ""; $("connectBtn").textContent = "retake your seat";
  // Put the sign-in form away and show the account menu instead, so the
  // room list and ONLINE panel get the sidebar space.
  setConnOpen(false);
  await fetchProfile();
  if (buildingStale(gen)) return;
  if (renameRefused) showRenameRefusal(typedName, renameRefused);
  showDoorNote();
  // The Lobby room is not remembered (rememberLastLoca): a reload there
  // lands like a first sign-in, in a seat once one is given.
  keepSeat((isLobbyRoom(state.room) ? null : state.room) || landingPending);
  // The seat is taken and (if the browser allowed it) remembered. A join
  // request that handed this key over waits for exactly this before it
  // tells the server the key arrived (joinrequest.js).
  document.dispatchEvent(new CustomEvent("loca:seat-taken", { detail: { gen } }));
}
$("connectBtn").onclick = () => doorSignIn();

// Remember the seat: an auto-reloaded page retakes it without a click. The
// one-use master pairing code is deliberately NOT stored. After a reload the
// master takes the next code from the server terminal; the root key remains
// in the building's .env throughout. Returns whether this browser keeps it.
function keepSeat(room) {
  const seat = { name: state.name || "operator", roomToken: state.roomToken, room };
  try { localStorage.setItem("loca-seat", JSON.stringify(seat)); return true; }
  catch (e) { return false; }
}
// The loca kept with this person's seat: the same key says whose it is, also
// after a rename; a seat without one (a Master's session) goes by its name.
function keptRoom() {
  try {
    const seat = JSON.parse(localStorage.getItem("loca-seat") || "null");
    if (!seat || (seat.roomToken || "") !== (state.roomToken || "")) return null;
    return (state.roomToken || seat.name === state.name) && seat.room || null;
  } catch (e) { return null; }
}

// Where a connect lands. The loca asked for (the remembered seat: the last
// loca this person was in, rememberLastLoca; else Care, which is the ranks'
// own) when this person may enter it and it is open; else Care if they may
// enter it; else the first open loca it has a seat in; else none: it is in
// the Lobby. GET /rooms lists exactly the locas this person may enter, by the
// same door decision as the socket; My loca is confirmed by the
// authenticated profile, and its row in /rooms (Home's count) is never a
// loca to land in.
// A member is never sent to knock at a
// door that will not open (Care is the ranks' and caretakers' only: PRINCIPLES
// "Care"). A closed loca is kept, read-only, and nobody is sent back into it
// while another is open.
//
// If the list cannot be read (the request fails, the server answers an error,
// or the answer is not a list) the page does not know which doors open for
// this person. One door is known without the list: Care opens for every rank.
// Any other loca is not known to open, for a rank either (a Smaster outside a
// group is refused at that group's locas; a private pair's loca opens for its
// two people only), so the answer is `undefined`: no door is tried, and
// land() reads the list again.
async function landingRoom(wanted) {
  await ensureMyLoca();
  if (isMyLoca(wanted)) return wanted;
  let rooms;
  try {
    const r = await fetch(serverBase() + "/rooms", { headers: adminHeaders({}) });
    rooms = r.ok ? await r.json() : null;
  } catch (e) { rooms = null; }
  if (!Array.isArray(rooms)) return isAdmin() && isRankHome(wanted) ? wanted : undefined;
  const open = room => rooms.some(rm => rm.room === room && !rm.archived);
  if (open(wanted)) return wanted;
  if (open(state.homeRoom)) return state.homeRoom;
  // Not a conversation and not my loca (listed for Home's count): Home opens it.
  const locas = rooms.filter(rm => !isPrivateParty(rm.room) && !isLobbyRoom(rm.room));
  const first = orderedSidebarRooms(locas.filter(rm => !rm.archived))[0]
    || orderedSidebarRooms(locas)[0] || locas[0];
  if (first) return first.room;
  // No seat yet: the Lobby room, where everyone lands first (PRINCIPLES
  // "Lobby"); without it (an older server) the Lobby wait.
  return open(LOBBY_ROOM) ? LOBBY_ROOM : null;
}

// The loca a reload, a restart or the next sign-in goes back to is the last
// one this person was in: for everyone (a member, a Smaster, the Master) and
// everywhere (the browser and the desktop, where the seat lives in the OS
// keychain). Only the room of the seat this page remembers for this key
// changes, never who it is; with no remembered seat nothing is written.
// landingRoom still decides whether it may be entered: one released or closed
// since is not used, and the connect that lands elsewhere writes that room
// over it; while the list cannot be read it is kept (landingPending). A
// direct message is a conversation, not a loca to land in: being in one leaves the
// last loca remembered.
function rememberLastLoca(room) {
  // The Lobby room is where one waits, not a loca to come back to.
  if (!room || isDm(room) || isLobbyRoom(room)) return;
  try {
    const seat = JSON.parse(localStorage.getItem("loca-seat") || "null");
    if (!seat || typeof seat !== "object" || seat.room === room) return;
    if ((seat.roomToken || "") !== (state.roomToken || "")) return;
    seat.room = room;
    localStorage.setItem("loca-seat", JSON.stringify(seat));
  } catch (e) { /* storage unavailable: the next load lands as before */ }
}

// Take the landing: a loca, the Lobby, or, when the list of locas could not be
// read, wait and read it again (2 s, then doubling to 30 s) without opening a
// socket. The wait ends when the list is read, when the person opens a loca
// itself, or when the Building moves on (sign-out, another sign-in).
//
// A landing is a decision made for the person, so a later decision replaces
// it: every land() and every joinRoom() (socket.js) moves landingSeq on, and
// an answer that comes back for an earlier one is dropped. Without that, a
// list that answers late would move the person out of the loca it has just
// opened itself.
const LANDING_RETRY_MS = 2000, LANDING_RETRY_MAX_MS = 30000;
let landingTimer = null;
let landingPending = null;   // the loca asked for while the list is unread
let landingSeq = 0;
function cancelLandingRetry() {
  landingSeq++;
  if (landingTimer !== null) clearTimeout(landingTimer);
  landingTimer = null;
  landingPending = null;
}
async function land(gen, wanted, attempt = 0) {
  cancelLandingRetry();
  const seq = landingSeq;
  const landing = await landingRoom(wanted);
  if (buildingStale(gen) || seq !== landingSeq) return;
  takeLanding(gen, wanted, landing, attempt);
}
function takeLanding(gen, wanted, landing, attempt = 0) {
  if (landing) { joinRoom(landing); return; }
  if (landing === null) { showLobbyWait(); return; }
  showLobbyWait(
    "the list of your locas could not be read, so no loca is opened yet — trying again.",
    "could not read your locas — trying again", "no loca open");
  landingPending = wanted;
  const delay = Math.min(LANDING_RETRY_MAX_MS, LANDING_RETRY_MS * 2 ** Math.min(attempt, 8));
  landingTimer = setTimeout(() => {
    landingTimer = null;
    // The person is no longer here, or opened a loca itself (which cancels
    // this timer; the check is for a room set any other way): nothing to land.
    if (buildingStale(gen) || state.room !== null) { landingPending = null; return; }
    land(gen, wanted, attempt + 1);
  }, delay);
}

// The one loca this person was last in (not a private conversation), so that
// leaving a private conversation returns there. It belongs to whoever is
// signed in now: a sign-out or another sign-in starts without it.
let lastLoca = null;   // { gen, room }
function rememberLoca(room) { lastLoca = { gen: state.buildingGen, room }; }
function locaToReturnTo(left) {
  const room = lastLoca && !buildingStale(lastLoca.gen) ? lastLoca.room : null;
  return room && room !== left ? room : state.homeRoom;
}

// Leaving the loca on screen without having picked where to go: it was sealed
// (room-closed), or a private conversation was closed here. Where to go is
// the sign-in decision (landingRoom), never Care by default: a member may not
// enter Care and would wait at a door that never opens. Who is here has not
// changed, so the session is kept: this is not doConnect, which takes a new
// one. `say(where)`, when given, is shown first with a moment to read it.
// It is a landing decision like land(): one made after it (another landing,
// or the person opening a loca, joinRoom) replaces it, and it then moves
// nobody.
async function leaveFor(left, wanted, say) {
  const gen = state.buildingGen;
  cancelLandingRetry();
  const seq = landingSeq;
  const landing = await landingRoom(wanted);
  const replaced = () => buildingStale(gen) || seq !== landingSeq || state.room !== left;
  if (replaced()) return;
  const go = () => {
    if (replaced()) return;
    cancelLandingRetry();
    takeLanding(gen, wanted, landing);
  };
  if (!say) { go(); return; }
  addSys(say(landing ? `moving you to ${roomLabel(landing)}`
    : landing === null ? "moving you to the Lobby"
    : "the list of your locas could not be read, so no loca is opened yet"));
  setTimeout(go, 800);
}

// A member no loca has seated waits in the Lobby (PRINCIPLES: admit → Lobby →
// invite/call → private loca). The Lobby is not a loca: it has no chat and
// the browser opens no socket for it, so there is nothing to connect to. Say
// so, instead of "connecting…" to a loca that will never let it in. A call
// lists its loca in the sidebar on the next room refresh. The same view, with
// its own words, shows while the list of locas could not be read (land()).
function showLobbyWait(
  words = "you are in the Lobby, waiting to be called — no loca has a seat for you yet. When someone calls you in, the loca appears in the list.",
  status = "in the Lobby — waiting to be called",
  title = "Lobby",
) {
  cancelReconnect();
  if (state.ws) { state.ws.onclose = null; state.ws.close(); state.ws = null; }
  state.room = null;
  // The wait is said in the chat, as a loca's landing is (joinRoom).
  if (state.tab === "home") switchTab("chat");
  state.members = [];
  setSidebarView("building");
  renderLocaSidebar();
  renderMembers();
  if (!isBuildingView()) $("curRoom").textContent = title;
  $("roomAvatar").textContent = title === "Lobby" ? "L" : "…";
  revokeInlineAttachmentUrls();
  closeReaders();
  state.msgs = []; state.seen = new Set(); state.lastId = 0; lastDayKey = null;
  $("feed").innerHTML = "";
  addSys(words);
  setStatus(status, false, status.replace(/^in the Lobby — /, ""));
}

// Close/reopen a room (archive): read-only but everything is kept. Reversible,
// and a room must be closed before it can be deleted.
async function archiveRoom(room, on) {
  if (on && !confirm(`Close "${locaName(room)}"? It becomes read-only — history and notes are kept, and you can reopen it.`)) return;
  const error = await putLocaSettings(room, { archived: on });
  if (error) alert(error);
}

/// Change a loca's settings, whichever loca is open. "" when saved (the list
/// and the open loca are read again), else the sentence to show.
async function putLocaSettings(room, body) {
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/settings`, {
      method: "PUT", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify(body),
    });
    if (!r.ok) return (await r.text()).trim() || `the server answered ${r.status}`;
  } catch {
    return "the server could not be reached. Nothing was changed.";
  }
  if (room === state.room) fetchSettings();
  await refreshRooms();
  return "";
}

// Seal a room for good. Guarded: only archived rooms, and you must type the
// room name. The loca never reopens; its history stays as an audit record.
async function deleteRoom(room) {
  const typed = prompt(`PERMANENTLY SEAL "${room}"?\n\nThe loca closes forever and cannot be reopened. Messages, notes, tasks and journal stay in the record.\nType the room name to confirm:`);
  if (typed !== room) { if (typed !== null) alert("Name didn't match — nothing sealed."); return; }
  const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}`, {
    method: "DELETE", headers: adminHeaders({}),
  });
  if (r.status === 401) { alert("admin token required"); return; }
  if (r.status === 409) { alert("Close (🔒) the room first, then delete it."); return; }
  if (state.room === room) leaveFor(room, state.homeRoom);
  refreshRooms();
}
