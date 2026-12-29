"use strict";
// UI event wiring and application bootstrap.
function setEntryPath(path) {
  state.entryPath = path;
  const master = path === "master";
  $("masterEntry").classList.toggle("hidden", !master);
  $("memberEntry").classList.toggle("hidden", master);
  $("humanJoinRequest").classList.toggle("hidden", path !== "human");
  // The form says which way in it is drawn for (page-entry.css).
  $("connBox").dataset.entry = path;
  // Static words only; the gold "Master?" is the board's (Sign in, Loca).
  $("masterEntryButton").innerHTML = master
    ? "Back to sign-in with an invite or key"
    : '<span class="entrygold">Master?</span> Sign in with a pairing code';
  $("masterEntryButton").setAttribute("aria-expanded", String(master));
  $("connectBtn").textContent = master ? "sign in as Master" : path === "smaster" ? "sign in as Smaster" : "sign in as Human";
  $("name").placeholder = path === "smaster" ? "your display name — leave empty to keep it" : "your username, if you are new here";
  $("entryHint").textContent = path === "smaster"
    ? "Use the personal credential issued by Master; it proves who you are. A name typed here becomes your display name."
    : "Only someone new needs a username: a key you were given already knows who you are.";
  if (master) { $("roomToken").value = ""; state.roomToken = ""; }
  else { $("pairingCode").value = ""; state.pairing = ""; }
}
$("masterEntryButton").onclick = () => setEntryPath(state.entryPath === "master" ? $("entryKind").value : "master");
$("entryKind").onchange = () => setEntryPath($("entryKind").value);
setEntryPath("human");
// The sign-in form is shown while nobody is signed in and put away once
// someone is: there is no control that brings it back over a live session.
// Signing in as someone else, or to another server, starts with Sign out.
function setConnOpen(open) {
  $("connBox").style.display = open ? "" : "none";
}
// Signing out does not reload the page, so whatever the Building panes fetched
// would stay readable by the next person at this tab. Drop it: the state, and
// the panes back to the empty markup they load with. That takes #keyIssued (a
// just-issued key in clear text, carried across re-renders in keys.js) and
// #bbWitness (a direct message the Master read as a called-in witness) with them.
// The generation moves on here too: whatever was asked for before this point
// is answered into nothing. This is the one way out of a session: sign-out,
// a session the server ended (401), a revoked own key, and a new identity or
// server typed in over a live one all come through here.
function clearBuildingData() {
  if (typeof closePersonCard === "function") closePersonCard(false);
  // A key shown once is the signed-out person's: it leaves with them.
  forgetShownKeys();
  // Feature scripts loaded after this one drop what they hold of the last
  // person when they hear this. An event, not a call: the page is locked
  // during its first load, before those scripts exist.
  document.dispatchEvent(new CustomEvent("loca-building-cleared"));
  moveBuildingOn();
  closeLocaPanel();   // a loca's identity on screen, or a new one half typed
  state.keyLedger = []; state.keyLedgerError = false;
  state.people = []; state.ranks = []; state.bans = {};
  state.joinRequests = null; state.joinRequestsError = false; state.admissionStock = null; state.keyClaims = [];
  state.dmOverview = []; state.dms = []; state.lobby = [];
  state.groups = []; state.groupsLoaded = false; state.profilesList = null; state.groupMove = null;
  state.buildingTab = "people";
  state.evicted = null; renderEvicted();   // a seat taken from the last person
  for (const pane of ["peopleList", "groupsPane", "keyLedger", "dmOverview", "buildingSettings"]) $(pane).innerHTML = "";
  if (typeof clearHome === "function") clearHome();   // home.js loads after this file
  syncBuildingTabs();
  renderLobby();
  renderDmList();
  renderLocaSidebar();   // no loca now: This Loca and its group-move dialog empty
  notifReset();
  state.notif.inflight = false;   // a poll still out belongs to the last person
  hideNotifToast();
  for (const id of ["notifPanel", "notifToast"]) { if ($(id)) $(id).innerHTML = ""; }
  renderNotifBell();
}
// The words of the last loca or private conversation are that person's: none
// stay in the page, in the feed or in memory, for whoever sits here next.
// Called on every way a person's time at this page ends for good: sign-out, a
// session the server refuses with no key to renew it (lockRefusedSession), and
// revoking the key behind one's own session. A session that renews keeps its
// conversation: that path never comes here.
function clearPersonWords() {
  window.locaAudioCall?.reset();
  window.cancelVoiceInput?.();
  window.locaVoiceRecipients?.reset();
  window.resetSpeechOutput?.();
  revokeInlineAttachmentUrls();
  closeReaders();
  state.msgs = []; state.seen = new Set(); state.lastId = 0; lastDayKey = null;
  $("feed").innerHTML = "";
  resetFilesForRoom();   // the Files tab's names and previews (files.js)
  renderDmBar();
}
// Signing out is materially different from releasing one loca. Ask
// explicitly; an accidental click must not end the browser session. It ends
// this browser's session only: the membership and the key stay, and the key
// signs the person in again. The button lives in the account menu, which
// profile.js redraws, so its clicks are taken here at #whoami.
$("whoami").addEventListener("click", (event) => {
  if (event.target.closest("#leaveBtn")) $("leaveConfirm")?.classList.remove("hidden");
  else if (event.target.closest("#leaveNo")) $("leaveConfirm")?.classList.add("hidden");
  else if (event.target.closest("#leaveYes")) signOutHere();
  else if (event.target.closest("#leaveBuildingBtn")) $("leaveBuildingConfirm")?.classList.remove("hidden");
  else if (event.target.closest("#leaveBuildingNo")) $("leaveBuildingConfirm")?.classList.add("hidden");
  else if (event.target.closest("#leaveBuildingYes")) leaveBuilding();
});
$("whoami").addEventListener("input", (event) => {
  if (event.target.id !== "leaveBuildingWord") return;
  $("leaveBuildingYes").disabled = event.target.value.trim().toLowerCase() !== "leave";
});

// Leave the Building (POST /membership/leave): the membership ends on the
// server first; only then is this browser signed out, saying what happened.
// A refusal (a loca invite cannot leave; the Master cannot) is shown where
// the question was, and nothing changes.
async function leaveBuilding() {
  const error = $("leaveBuildingError");
  error?.classList.add("hidden");
  let response;
  try {
    response = await fetch(`${serverBase()}/membership/leave`, {
      method: "POST",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ confirm: "leave" }),
    });
  } catch (e) { response = null; }
  if (!response || !response.ok) {
    const said = response ? await response.text().catch(() => "") : "";
    if (error) {
      error.textContent = said || "could not reach the server — you are still a member";
      error.classList.remove("hidden");
    }
    return;
  }
  await signOutHere();
  $("doorline").innerHTML = "you left the building.<br>to come back, the Master must admit you again.";
}
async function signOutHere() {
  window.locaAudioCall?.reset();
  window.cancelVoiceInput?.();
  window.locaVoiceRecipients?.reset();
  window.resetSpeechOutput?.();
  if (typeof closePersonCard === "function") closePersonCard(false);
  $("leaveConfirm")?.classList.add("hidden");
  const master = state.profile?.building_role === "master";
  try { localStorage.removeItem("loca-seat"); } catch (e) {}
  forgetComposerDrafts();
  try {
    localStorage.removeItem("loca-admin-session");
    sessionStorage.removeItem("loca-admin-session");
  } catch (e) {}
  if (state.ws) { state.ws.onclose = null; state.ws.close(); state.ws = null; }
  // Leave locally first, then tell the server: nothing asked for while the
  // DELETE is out still rides the old session. The session and the server it
  // came from are taken before anything is cleared.
  const session = state.session;
  const server = state.server || serverBase();
  state.session = null; state.roomToken = ""; state.pairing = ""; state.adminSession = false; state.sessionExpires = null; state.room = null;
  state.authStatus = "unauthenticated";
  resetRoomPreferenceIdentity();
  state.profile = null;
  $("roomToken").value = ""; $("pairingCode").value = "";
  // The sign-in form again says what it signs in as, not "retake your seat".
  setEntryPath(state.entryPath === "master" ? "master" : $("entryKind").value);
  setLocked(true);
  $("doorline").innerHTML = master
    ? (isLocaHostPage() ? `you signed out.<br>${HOST_SIGN_IN}` : "you signed out.<br>a fresh pairing code signs you in again.")
    : "you signed out.<br>your key signs you in again.";
  clearBuildingData();
  clearPersonWords();
  // Sent so that the next person's sign-in cannot cancel it; local logout
  // still completes if the server is unavailable.
  endUnheldSession(server, session);
}
$("applyMode").onclick = applyMode;
function closeProperties() {
  $("adminbar").classList.remove("open");
  $("adminToggle").classList.remove("on");
  $("adminToggle").setAttribute("aria-expanded", "false");
}
$("adminToggle").onclick = () => {
  const open = $("adminbar").classList.toggle("open");
  $("adminToggle").classList.toggle("on", open);
  $("adminToggle").setAttribute("aria-expanded", String(open));
  if (open) resetModeDraft();
};
// A dialog opened from the sheet (the extension manager, from Pages in this
// loca) lies over it: working in it does not close the sheet.
function extDialogOpen() {
  return !!document.querySelector(".extoverlay:not(.hidden)");
}
document.addEventListener("pointerdown", (event) => {
  if (!$("adminbar").classList.contains("open")) return;
  if ($("adminbar").contains(event.target) || $("adminToggle").contains(event.target)) return;
  if (event.target.closest?.(".extoverlay")) return;
  closeProperties();
});
document.querySelectorAll("#adminbar details.propertygroup").forEach(group => {
  group.addEventListener("toggle", () => {
    if (!group.open) return;
    document.querySelectorAll("#adminbar details.propertygroup").forEach(other => {
      if (other !== group) other.open = false;
    });
  });
});
// The menu opens on Your Locas; This Loca is the header's Info.
$("sideToggle").onclick = () => {
  const open = !document.body.classList.contains("sidebar-open");
  if (open) setSidebarView("building");
  setMobileSidebar(open);
};
$("sideBackdrop").onclick = () => setMobileSidebar(false);
// Captured, so it runs before a dialog's own Escape closes it: Escape over a
// dialog closes the dialog only, and the sheet under it stays.
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape") return;
  setMobileSidebar(false);
  if (!extDialogOpen()) closeProperties();
}, true);
$("closeLocaBtn").onclick = () => archiveRoom(state.room, true);
$("reopenLocaBtn").onclick = () => archiveRoom(state.room, false);
$("sealLocaBtn").onclick = () => deleteRoom(state.room);
$("applySettings").onclick = applySettings;
$("liveToggle").onclick = toggleLive;
$("liveSwitch").onclick = toggleLive;
$("peopleList").onclick = async (e) => {
  const dm = e.target.closest("[data-dm]");
  if (dm) { openDm(dm.dataset.dm); return; }
  // One admission action, transport-safe: a network failure surfaces a notice
  // and re-enables the button instead of an unhandled rejection + stuck button.
  const jrAction = async (btn, url, opts, failMsg, okMsg) => {
    btn.disabled = true;
    const gen = state.buildingGen;
    let note = null, ok = false;
    try {
      const r = await fetch(url, opts);
      ok = r.ok;
      note = ok ? (okMsg || "done") : (await r.text().catch(() => failMsg)) || failMsg;
    } catch (_) {
      note = `${failMsg} — network error, try again`;
    }
    if (buildingStale(gen)) return;   // signed out meanwhile: not the next person's note
    // Re-enable the ORIGINAL button on ANY failure BEFORE the reload, so a
    // server error stays retryable even when the list refresh below ALSO fails
    // (server-error + list-refresh-error must never leave a stuck button). On
    // success the button stays disabled — the reload removes its row anyway.
    if (!ok) btn.disabled = false;
    // Reload first, then say what came of it: the list on screen is then the
    // one the note speaks of. Guard the reload so the note is still shown if
    // the refresh throws.
    try { await fetchPeople(); } catch (_) {}
    if (note && !buildingStale(gen)) noteJoinRequest(note);
  };
  // Join-request admissions, handled right here in the main app (not the desk).
  const approve = e.target.closest("[data-jr-approve]");
  if (approve) {
    const who = approve.closest(".jrrow")?.querySelector(".jrwho b")?.textContent || "request";
    // An agent's coworker, when the Master chose one in the row.
    const { coworker, dropped } = jrCoworkerChosen(approve.dataset.jrApprove);
    await jrAction(approve,
      `${serverBase()}/join-requests/${encodeURIComponent(approve.dataset.jrApprove)}/approve`,
      coworker
        ? { method: "POST", headers: adminHeaders({ "content-type": "application/json" }), body: JSON.stringify({ coworker }) }
        : { method: "POST", headers: adminHeaders({}) }, "could not approve",
      dropped ? `${who} approved — now in the Lobby, with no coworker: the one chosen can no longer be one`
        : `${who} approved — now in the Lobby`);
    return;
  }
  const deny = e.target.closest("[data-jr-deny]");
  if (deny) {
    const who = deny.closest(".jrrow")?.querySelector(".jrwho b")?.textContent || "request";
    await jrAction(deny,
      `${serverBase()}/join-requests/${encodeURIComponent(deny.dataset.jrDeny)}/deny`,
      { method: "POST", headers: adminHeaders({}) }, "could not deny",
      `${who} denied`);
    return;
  }
  const mint = e.target.closest("[data-jr-mint]");
  if (mint) {
    const n = Number(mint.dataset.jrMint) || 5;
    await jrAction(mint, `${serverBase()}/admission-stock`,
      { method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
        body: JSON.stringify({ count: n }) }, "could not mint",
      `${n} admission rights created`);
    return;
  }
  const suspension = e.target.closest("[data-suspend-member]");
  if (suspension) {
    if (state.profile?.building_role !== "master") return;
    const suspended = suspension.dataset.suspended === "1";
    const name = suspension.dataset.memberName;
    if (!window.confirm(suspended
      ? `Suspend ${name}? All current sessions and loca invitations will end. The identity and history will be kept.`
      : `Resume ${name}? They must sign in again and receive new loca invitations. Old sessions will not reopen.`)) return;
    suspension.disabled = true;
    const gen = state.buildingGen;
    try {
      const response = await fetch(`${serverBase()}/members/${encodeURIComponent(suspension.dataset.suspendMember)}/suspension`, {
        method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
        body: JSON.stringify({ suspended }),
      });
      if (!response.ok) throw new Error("Membership state could not be saved. Refresh and try again.");
      await fetchPeople();
    } catch (error) { if (!buildingStale(gen)) window.alert(error.message); }
    finally { suspension.disabled = false; }
    return;
  }
  const revoke = e.target.closest("[data-revoke-member]");
  if (revoke) {
    if (state.profile?.building_role !== "master") return;
    const name = revoke.dataset.memberName;
    if (!window.confirm(`Revoke ${name}'s Building membership? Access to all locas will end. This does not stop the agent's local process or delete conversation history.`)) return;
    revoke.disabled = true;
    const gen = state.buildingGen;
    try {
      const response = await fetch(`${serverBase()}/members/${encodeURIComponent(revoke.dataset.revokeMember)}`, {
        method: "DELETE", headers: adminHeaders({}),
      });
      if (!response.ok) throw new Error("Membership could not be revoked. Refresh and try again.");
      await fetchPeople();
    } catch (error) {
      if (!buildingStale(gen)) window.alert(error.message);
    } finally {
      revoke.disabled = false;
    }
    return;
  }
  const b = e.target.closest("[data-unban]");
  if (!b) return;
  await fetch(`${serverBase()}/rooms/${encodeURIComponent(b.dataset.room)}/moderate`, {
    method: "POST", headers: adminHeaders({ "content-type": "application/json" }),
    body: JSON.stringify({ action: "unban", name: b.dataset.unban }),
  });
  fetchPeople();
};
$("callBtn").onclick = () => openCallDialog();
$("tabTasks").onclick = () => switchTab("tasks");
$("tabBoard").onclick = () => switchTab("board");
$("tabJournal").onclick = () => switchTab("journal");
$("tabPeople").onclick = () => switchTab("people");
$("tkCreate").onclick = async () => {
  const title = $("tkTitle").value.trim();
  if (!title) return;
  if (await createTask(title, null, $("tkAssign").value || null)) {
    $("tkTitle").value = ""; $("tkAssign").value = "";
  }
};
$("saveReminders").onclick = applyReminderSettings;
function chooseReminderRecipient(kind) {
  $("reminderRecipientKind").value = kind;
  const person = kind === "person";
  $("reminderLeadChoice").classList.toggle("selected", !person);
  $("reminderPersonChoice").classList.toggle("selected", person);
  $("reminderAllChoice").classList.toggle("selected", kind === "all");
  $("reminderLeadChoice").classList.toggle("selected", kind === "lead");
  $("reminderLeadChoice").setAttribute("aria-checked", String(kind === "lead"));
  $("reminderPersonChoice").setAttribute("aria-checked", String(person));
  $("reminderAllChoice").setAttribute("aria-checked", String(kind === "all"));
  $("reminderPerson").classList.toggle("hidden", !person);
  $("reminderPerson").disabled = !person;
  const status = $("reminderSaveState");
  status.className = "remindersavestate";
  status.textContent = "Unsaved changes";
}
$("reminderLeadChoice").onclick = () => chooseReminderRecipient("lead");
$("reminderPersonChoice").onclick = () => chooseReminderRecipient("person");
$("reminderAllChoice").onclick = () => chooseReminderRecipient("all");
$("reminderPerson").onchange = () => {
  const status = $("reminderSaveState");
  status.className = "remindersavestate";
  status.textContent = "Unsaved changes";
};
for (const [checkId, inputId] of REMINDER_RULES) {
  $(checkId).onchange = () => {
    $(inputId).disabled = !$(checkId).checked;
    const status = $("reminderSaveState");
    status.className = "remindersavestate";
    status.textContent = "Unsaved changes";
  };
  $(inputId).oninput = () => {
    const status = $("reminderSaveState");
    status.className = "remindersavestate";
    status.textContent = "Unsaved changes";
  };
}
$("reminderHistoryList").addEventListener("click", async (e) => {
  const button = e.target.closest("[data-reminder-resolve]");
  if (!button) return;
  button.disabled = true;
  await attentionAct("resolve", button.dataset.reminderResolve);
});
$("goalCard").addEventListener("click", (e) => {
  const b = e.target.closest("[data-gact]");
  if (!b) return;
  if (b.dataset.gact === "edit") {
    const goal = state.goals[Number(b.dataset.gid)];
    if (!goal) return;
    switchTab("chat");
    $("msg").value = `@goal "${goal.outcome.replaceAll('"', '\\"')}"`;
    autoGrow();
    $("msg").focus();
    return;
  }
  goalAct(b.dataset.gact, Number(b.dataset.gid));
});
$("goalPanelCard").addEventListener("click", (e) => {
  if (!e.target.closest("[data-goal-prefill]")) return;
  const goal = currentGoal();
  switchTab("chat");
  $("msg").value = goal ? `@goal "${goal.outcome.replaceAll('"', '\\"')}"` : "@goal ";
  autoGrow();
  $("msg").focus();
});
$("waitList").addEventListener("click", (e) => {
  const b = e.target.closest("[data-clearwait]");
  if (b) clearWait(b.dataset.clearwait);
});
$("taskList").addEventListener("click", (e) => {
  const g = e.target.closest("[data-goto]");
  if (g) { e.preventDefault(); switchTab("chat"); gotoMsg(g.dataset.goto); return; }
  const b = e.target.closest("[data-tact]");
  if (b) taskAct(b.dataset.tact, Number(b.dataset.tid), b);
});
$("feed").addEventListener("click", (e) => {
  // The hover "♡ react" and the "+" after the chips open the same picker.
  const picker = e.target.closest("[data-reactpick], [data-reactadd]");
  if (picker) {
    toggleReactionPicker(picker.dataset.reactpick || picker.dataset.reactadd);
    return;
  }
  const reaction = e.target.closest("[data-react][data-emoji]");
  if (reaction) {
    const gen = state.buildingGen;
    setReaction(Number(reaction.dataset.react), reaction.dataset.emoji)
      .catch(() => { if (!buildingStale(gen)) addSys("reaction failed — connection error"); });
    reaction.closest(".reactionpicker")?.classList.add("hidden");
    return;
  }
});
$("onlineList").addEventListener("click", (e) => {
  const dm = e.target.closest("[data-dm]");
  if (dm) { openDm(dm.dataset.dm); return; }
  const b = e.target.closest("[data-mod]");
  if (b) moderate(b.dataset.mod, b.dataset.n);
});
$("sendBtn").onclick = send;
// Attachments: the 📎 button opens the file picker; a file dragged onto the
// feed or the composer, or pasted (Ctrl+V) into the message box, is staged the
// same way. Chosen files upload immediately and appear as staged chips.
$("attachBtn").addEventListener("click", () => $("attachInput").click());
$("attachInput").addEventListener("change", async (e) => {
  const files = Array.from(e.target.files || []);
  e.target.value = "";  // allow re-picking the same file
  if (files.length) await stageAttachments(files);
});
(function wireDropZone() {
  const zone = $("feed");
  if (!zone) return;
  const stop = (e) => { e.preventDefault(); e.stopPropagation(); };
  ["dragenter", "dragover"].forEach((ev) =>
    zone.addEventListener(ev, (e) => { stop(e); zone.classList.add("dropping"); }));
  ["dragleave", "drop"].forEach((ev) =>
    zone.addEventListener(ev, (e) => { stop(e); zone.classList.remove("dropping"); }));
  zone.addEventListener("drop", async (e) => {
    const files = Array.from(e.dataTransfer?.files || []);
    if (files.length) await stageAttachments(files);
  });
})();
// The composer takes over only a drag that carries files: dragged text still
// drops into the message box as text.
(function wireComposerDrop() {
  const zone = $("composer");
  if (!zone) return;
  const carriesFiles = (e) => Array.from(e.dataTransfer?.types || []).includes("Files");
  ["dragenter", "dragover"].forEach((ev) =>
    zone.addEventListener(ev, (e) => {
      if (!carriesFiles(e)) return;
      e.preventDefault();
      zone.classList.add("dropping");
    }));
  zone.addEventListener("dragleave", (e) => {
    if (!zone.contains(e.relatedTarget)) zone.classList.remove("dropping");
  });
  zone.addEventListener("drop", async (e) => {
    zone.classList.remove("dropping");
    if (!carriesFiles(e)) return;
    e.preventDefault();
    const files = Array.from(e.dataTransfer.files || []);
    if (files.length) await stageAttachments(files);
  });
})();
// Ctrl+V of a file (a screenshot, a copied image or file) stages it; a paste
// of text alone is left to the browser.
$("msg").addEventListener("paste", async (e) => {
  const files = Array.from(e.clipboardData?.files || []);
  if (!files.length) return;
  e.preventDefault();
  await stageAttachments(files);
});
$("leadSelect").addEventListener("change", async (e) => {
  const before = state.settings?.lead || "";
  const next = e.target.value || null;
  e.target.disabled = true;
  const gen = state.buildingGen;
  try {
    if (!(await setLead(next))) e.target.value = before;
  } catch (err) {
    e.target.value = before;
    if (!buildingStale(gen)) addSys("could not change lead — connection failed");
  } finally {
    e.target.disabled = false;
  }
});
$("msg").addEventListener("keydown", (e) => {
  const popOpen = !$("mentionPop").classList.contains("hidden") && mentionMatches.length;
  if (popOpen && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
    e.preventDefault();
    mentionSel = (mentionSel + (e.key === "ArrowDown" ? 1 : -1) + mentionMatches.length) % mentionMatches.length;
    [...$("mentionPop").children].forEach((c, i) => c.classList.toggle("sel", i === mentionSel));
    return;
  }
  if (popOpen && ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab")) { e.preventDefault(); pickMention(mentionMatches[mentionSel]); return; }
  if (popOpen && e.key === "Escape") { $("mentionPop").classList.add("hidden"); return; }
  if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); send(); return; }
});
// grow with the text, up to the max-height set in CSS
function autoGrow() {
  const t = $("msg");
  t.style.height = "auto";
  t.style.height = Math.min(t.scrollHeight, window.innerHeight * 0.4) + "px";
  // The words changed (typed, sent or put back): say again who they reach.
  if (typeof renderAddressLine === "function") renderAddressLine();
}
$("msg").addEventListener("input", autoGrow);
$("msg").addEventListener("input", signalTyping);
$("msg").addEventListener("input", updateMentionPop);
$("mentionPop").addEventListener("click", (e) => {
  const d = e.target.closest("[data-i]");
  if (d) pickMention(mentionMatches[+d.dataset.i]);
});
$("replyCancel").onclick = clearReply;
$("jumpBtn").onclick = () => { scrollFeed(true); clearJump(); };
$("feed").addEventListener("scroll", () => { if (nearBottom()) clearJump(); });
$("newRoomBtn").onclick = createRoom;
$("lobbyRoomLink").onclick = () => joinRoom(LOBBY_ROOM);
$("newRoomName").addEventListener("keydown", (e) => { if (e.key === "Enter") createRoom(); });
$("feed").addEventListener("click", (e) => {
  const t = e.target.closest("[data-reply],[data-goto],[data-pin]");
  if (!t) return;
  if (t.dataset.reply) startReply(t.dataset.reply);
  else if (t.dataset.pin) togglePin(t.dataset.pin);
  else if (t.dataset.goto) gotoMsg(t.dataset.goto);
});
// Pinned-message bar controls (personal pin; see chat.js).
$("unpinBtn").onclick = () => { if (state.pinned) togglePin(state.pinned.id); };
$("pinnedContent").onclick = () => {
  if (!state.pinned?.id) return;
  state.pinnedExpanded = !state.pinnedExpanded;
  renderPinned();
};
$("pinJumpBtn").onclick = () => {
  if (state.pinned?.id) { switchTab("chat"); gotoMsg(state.pinned.id); }
};
$("seatToggle").onclick = () => setSeat(isWatchingDoor());
// Another tab of this browser sat down or stepped out of the shown loca:
// follow it, so this tab neither speaks from the door nor stays seated alone.
window.addEventListener("storage", (e) => {
  if ([SEATED_ROOMS_KEY, DOOR_ROOMS_KEY].includes(e.key)) followSeatsHere();
});
$("doorTakeSeat").onclick = () => setSeat(true);
$("evictedUse").onclick = () => useItHere();
$("stopBtn").onclick = () => { if (state.ws && state.ws.readyState === 1) state.ws.send(JSON.stringify({ t: "control", cmd: "stop" })); };

// tabs
$("tabChat").onclick = () => switchTab("chat");
$("tabNotes").onclick = () => switchTab("notes");
$("tabWiki").onclick = () => switchTab("wiki");
$("tabVault").onclick = () => switchTab("vault");
$("vaultSave").onclick = saveVault;
$("vaultText").oninput = () => { $("vaultText").dataset.dirty = "1"; };
$("wikiRefresh").onclick = fetchWiki;
$("wikiEditor").onchange = configureWiki;
$("wikiSettingsToggle").onclick = () => toggleWikiSettings();
$("wikiSettingsClose").onclick = () => toggleWikiSettings(false);

// notes create + edit (event delegation on the list)
$("nnCreate").onclick = createNote;
$("nnYou").textContent = state.name;
$("name").addEventListener("input", () => { $("nnYou").textContent = $("name").value.trim() || "operator"; });
$("noteList").addEventListener("click", (e) => {
  const t = e.target;
  if (t.dataset.edit) { editNote(t.dataset.edit); }
  else if (t.dataset.cancel) { cancelNoteEdit(); }
  else if (t.dataset.save) { saveNote(t.dataset.save); }
  else if (t.dataset.del) { deleteNote(t.dataset.del); }
  else if (t.dataset.hist) { toggleHistory(t.dataset.hist); }
  else if (t.dataset.read) { openNoteReader(t.dataset.read); }
  else if (t.dataset.goneMove) { moveGoneDraft(t.dataset.goneMove); }
  else if (t.dataset.goneDrop) { dropGoneDraft(t.dataset.goneDrop); }
});

// The room remembers: past versions of a note, newest first.
async function toggleHistory(key) {
  const box = document.getElementById("nhist-" + key);
  if (!box) return;
  if (!box.classList.contains("hidden")) { box.classList.add("hidden"); return; }
  box.innerHTML = `<div class="hmeta">loading…</div>`;
  box.classList.remove("hidden");
  const gen = state.buildingGen, room = state.room, context = state.locaContext, id = state.notes[key]?.id;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes/${encodeURIComponent(key)}/history`, { headers: adminHeaders({}) });
    // Deleted elsewhere, and this page missed it: the card goes and says so.
    if (r.status === 404) {
      if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteGone(key, id, true);
      return;
    }
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    const revs = await r.json();
    box.innerHTML = revs.length
      ? revs.map(v => `<div class="hrow"><div class="hmeta">rev ${v.rev} · ${esc(v.updated_by)} · ${fmtFull(v.updated_at)}</div><div class="hbody markdown">${renderMarkdown(v.body)}</div></div>`).join("")
      : `<div class="hmeta">no earlier versions</div>`;
  } catch (e) { if (!buildingStale(gen)) box.innerHTML = `<div class="hmeta">history failed</div>`; }
}

async function deleteNote(key) {
  if (!confirm(`Delete note "${key}"?`)) return;
  const room = state.room;
  const context = state.locaContext;
  const gen = state.buildingGen;
  const own = JSON.stringify([room, key]), id = state.notes[key]?.id, said = $("notesError");
  ownNoteDeletes.add(own);
  said.classList.add("hidden");
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/notes/${encodeURIComponent(key)}`, {
      method: "DELETE", headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ by: state.name, id }),
    });
    if (state.room !== room || state.locaContext !== context) return;
    // Already deleted by someone else (404): what this Delete asked for holds.
    // 409: read-only, or another note is there now, which the list then shows.
    if (!r.ok && r.status !== 404) {
      const why = await r.text() || `HTTP ${r.status}`;
      if (r.status === 409) await fetchNotes();
      // The list may have said where one's words for the gone note are: that stays.
      if (said.classList.contains("hidden") || said.dataset.read) throw new Error(why);
      return;
    }
    noteGone(key, id);
  } catch (error) { if (state.room === room && state.locaContext === context && !buildingStale(gen)) noteWriteError(error); }
  finally { ownNoteDeletes.delete(own); }
}

document.addEventListener("visibilitychange", () => {
  if (!document.hidden) {
    if (chatOnScreen()) markRoomRead(state.room, state.lastId);
    setTimeout(clearUnreadBoundary, 4000);
  }
});

// Identity has a real third state. While it is unknown, neither the room nor
// the login door may claim an authentication verdict.
document.body.classList.add("auth-pending");
// Do not flash connection settings while restoring a saved browser identity.
setConnOpen(false);
// Default server = where this page is served from. A host that wraps this UI
// (e.g. the desktop shell) can inject window.__LOCA_DEFAULT_SERVER__ at
// document-start to point the first connect at a different server; in a plain
// browser that global is undefined and this falls back to the page origin.
$("server").value = window.__LOCA_DEFAULT_SERVER__ || location.origin;
// Before anyone signs in, a changed address is asked at once: the page says
// whether it answers (state.js refreshRooms), without a reload. A signed-in
// page keeps the server it signed in to until its person signs out.
$("server").addEventListener("change", () => {
  if (window.__LOCA_LOCK_SERVER__ === true || state.authStatus !== "unauthenticated") return;
  refreshRooms();
});
let authRetryTimer = null;
// A held session that cannot be checked is kept and retried: a server that is
// down is not a sign-out. But the address may be the wrong one (the server
// moved), and the sign-in page with its server field stays hidden while the
// session is held. So the line names the address and offers the way out:
// sign out here and enter another one. The session belongs to the server it
// came from and is never sent to the new address. Loca Host has only its own
// server, so it has no other address to offer.
function showAuthUnavailable() {
  document.body.classList.add("auth-pending");
  const line = $("doorline");
  const words = `connection unavailable at ${serverBase()} — keeping your session and retrying…`;
  // Each retry says it again; the button stays the same element, so a click
  // or keyboard focus on it is not lost to the next retry.
  const kept = $("authOtherServer");
  if (kept && kept.parentNode === line && line.firstChild?.nodeType === Node.TEXT_NODE) {
    line.firstChild.textContent = words;
  } else {
    line.textContent = words;
    if (window.__LOCA_LOCK_SERVER__ !== true) {
      const other = document.createElement("button");
      other.type = "button";
      other.id = "authOtherServer";
      other.textContent = "sign out and use another server";
      other.addEventListener("click", useAnotherServer);
      line.append(document.createElement("br"), other);
    }
  }
  if (authRetryTimer) clearTimeout(authRetryTimer);
  authRetryTimer = setTimeout(bootstrapIdentity, 2000);
}
async function useAnotherServer() {
  if (authRetryTimer) { clearTimeout(authRetryTimer); authRetryTimer = null; }
  await signOutHere();
  document.body.classList.remove("auth-pending");
  showServerUnreachable();
  $("server").focus();
}

async function bootstrapIdentity() {
  let seat = null;
  try { seat = JSON.parse(localStorage.getItem("loca-seat") || "null"); } catch (e) {}
  if (seat?.name) {
    $("name").value = seat.name;
    $("roomToken").value = seat.roomToken || "";
    await doConnect(seat.room || state.homeRoom);
    return;
  }
  if (!(await takeSession())) return;   // overtaken: someone signed in meanwhile
  const gen = state.buildingGen;
  await pageScriptsLoaded();
  if (buildingStale(gen)) return;
  if (state.authStatus === "unknown") {
    showAuthUnavailable();
    return;
  }
  document.body.classList.remove("auth-pending");
  if (state.authStatus !== "authenticated") {
    setConnOpen(true);
    // Nobody is signed in: the door says how to sign in now, not only once
    // the first loca read is refused (that answer can be set aside when the
    // page moves on meanwhile, and the line then never changed).
    if ($("doorline").innerHTML === INITIAL_DOORLINE && !window.__LOCA_SIGNIN_NOTICE__) {
      $("doorline").innerHTML = signedOutDoorline(false);
    }
  }
  // A restored session knows its name, not yet its principal, and what is
  // personal (the hidden and pinned sidebar, one's own appearance) is kept by
  // principal. Learn it now: otherwise everything one has hidden is listed,
  // in the default look, until a loca is entered.
  else {
    expectOverviewAtStart(gen);
    await fetchProfile();
    // What a door sign-in starts (api.js doConnect): the Building's facts
    // (its caretakers, a new build to reload into), the loca list kept fresh
    // and an owed renewal retried. A page restored from a stored session
    // never passes the door, and went without all of it.
    await startHealthPoll();
    // A door sign-in loads a rank's seats at loca:seat-taken (seats.js); they
    // need Care's id, which the first /health above gave.
    loadRankSeats();
  }
  await refreshRooms();
  // The page's start, as a door sign-in's (overview.js).
  if (state.authStatus === "authenticated") showOverviewAtStart(gen);
}
// A Loca Host whose own server did not start has nothing to sign in to: the
// page says so and talks to nobody (state.js hostWithoutServer); the Host's
// error box (#hostProvisionError) names the cause.
function showHostWithoutServer() {
  document.body.classList.remove("auth-pending");
  state.authStatus = "unauthenticated";
  setLocked(true);
  $("doorline").textContent = "Loca Host could not start its own server, so there is nothing to connect to. Restart Loca Host.";
}
if (hostWithoutServer()) showHostWithoutServer();
else bootstrapIdentity();
