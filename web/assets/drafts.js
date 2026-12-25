"use strict";
// An unsent message stays with the loca it was written in: saved as typed, back when that loca opens, gone once sent or on sign-out.
//
// The composer is one box for every loca. `composerDraft` says which loca it
// is filled for, under which key, and the words this tab last read or wrote
// there: a tab writes only what it changed, so a second tab on the same loca
// neither deletes nor brings back the first one's words. The words rest in
// this browser (localStorage) under the server, the person and the loca.
// Until /profile says who the person is they wait in this tab (`draftsHeld`),
// and `draftPersonKnown` puts them where they belong; words the browser would
// not store wait there too. Files chosen and not sent wait in this tab with
// their loca; a reply link waits only for a message whose send failed
// (api.js `failedSends`). When a person leaves the page by whatever way
// (`loca-building-cleared`), the box empties; their drafts stay under their
// own key, and signing out deletes them too.

const DRAFT_PREFIX = "loca-draft:";
const DRAFTS_KEPT = 50;                          // newest first
const DRAFT_DAYS_MS = 30 * 24 * 60 * 60 * 1000;  // and none older than this
let composerDraft = null;        // { room, key, kept }; key "" while the person is unknown
let draftsHeld = new Map();      // room -> { text, nameless }: words not in localStorage; `nameless`: their writer was not known yet
let draftFiles = new Map();      // room -> files chosen there and not sent
let draftStorageSaid = false;    // the browser's refusal is logged once

function draftKey(room) {
  if (!state.principalId) return "";
  // The Host's own server takes a new port at every start (state.js).
  const place = window.__LOCA_LOCK_SERVER__ === true ? "host" : serverBase();
  return `${DRAFT_PREFIX}${place}:${state.principalId}:${room}`;
}

/// `what(localStorage)`, or null where this browser refuses it.
function draftStorage(what) {
  try { return what(localStorage); } catch (e) {
    if (!draftStorageSaid) console.warn("loca: this browser does not store drafts", e);
    draftStorageSaid = true;
    return null;
  }
}

function storedDraft(key) {
  const stored = key && draftStorage(store => JSON.parse(store.getItem(key) || "null"));
  return typeof stored?.text === "string" ? stored.text : "";
}

function readDraft(room) { return draftsHeld.get(room)?.text ?? storedDraft(draftKey(room)); }

function writeDraft(room, text, key = draftKey(room)) {
  const done = key && draftStorage(store => {
    // Removed first: where the new words do not fit, the old ones must not
    // come back as if they were current.
    store.removeItem(key);
    if (text.trim()) store.setItem(key, JSON.stringify({ text, at: Date.now() }));
    return true;
  });
  if (done) draftsHeld.delete(room); else draftsHeld.set(room, { text, nameless: !key });
}

function pruneDrafts() {
  draftStorage(store => {
    const at = key => { try { return Number(JSON.parse(store.getItem(key)).at) || 0; } catch (e) { return 0; } };
    Object.keys(store).filter(key => key.startsWith(DRAFT_PREFIX)).map(key => ({ key, at: at(key) }))
      .sort((a, b) => b.at - a.at)
      .filter((draft, i) => i >= DRAFTS_KEPT || Date.now() - draft.at > DRAFT_DAYS_MS)
      .forEach(draft => store.removeItem(draft.key));
  });
}

function joinDrafts(first, second) {
  if (!first.trim() || first === second) return second;
  return second.trim() ? `${first}\n${second}` : first;
}

function fillComposer(text) {
  if ($("msg").value === text) return;
  $("msg").value = text;
  autoGrow();
}

/// The composer's words now are its loca's draft; an empty box leaves none.
function saveComposerDraft() {
  if (!composerDraft) return;
  const text = $("msg").value;
  if (text === composerDraft.kept) return;
  composerDraft.kept = text;
  forgetChangedSend(composerDraft.room, null, text);
  writeDraft(composerDraft.room, text, composerDraft.key);
}

/// The composer is `room`'s from here on: the loca left keeps its words and
/// its files, and `room`'s own come back.
function enterComposerDraft(room) {
  draftPersonKnown();
  if (composerDraft?.room === room) return;
  if (composerDraft) {
    saveComposerDraft();
    draftFiles.set(composerDraft.room, state.pendingAttachments);
    clearReply();
  }
  pruneDrafts();
  composerDraft = { room, key: draftKey(room), kept: readDraft(room) };
  fillComposer(composerDraft.kept);
  setPendingAttachments(draftFiles.get(room) || []);
  draftFiles.delete(room);
  returnToFailedSend(room);
}

/// The person is known now (/profile answered): what they typed before that
/// joins the drafts they had.
function draftPersonKnown() {
  if (!state.principalId) return;
  if (composerDraft?.key === "") {
    draftsHeld.delete(composerDraft.room);
    composerDraft.key = draftKey(composerDraft.room);
    composerDraft.kept = storedDraft(composerDraft.key);
    fillComposer(joinDrafts(composerDraft.kept, $("msg").value));
    saveComposerDraft();
  }
  for (const [room, held] of [...draftsHeld]) {
    if (held.nameless) writeDraft(room, joinDrafts(storedDraft(draftKey(room)), held.text));
  }
}

/// Words that go before the draft of a loca not on screen (a send that failed
/// after its writer went elsewhere). The draft as it is now.
function addDraft(room, text) {
  // The Lobby wait shows no loca, and the box is still the last one's.
  const boxed = composerDraft?.room === room;
  const joined = joinDrafts(text, boxed ? $("msg").value : readDraft(room));
  if (boxed) { fillComposer(joined); saveComposerDraft(); } else writeDraft(room, joined);
  return joined;
}

/// A command (`@goal`, `@lead`) sent from `room` was carried out: its words
/// go, wherever they are now; anything typed since stays.
function dropSentDraft(room, input, text) {
  if (input !== $("msg") || composerDraft?.room === room) {
    if (input.value.trim() === text) { input.value = ""; autoGrow(); saveComposerDraft(); }
  } else if (readDraft(room).trim() === text) writeDraft(room, "");
}

/// The files chosen in `room` and not sent, on screen or not.
function draftFilesOf(room) { return state.room === room ? state.pendingAttachments : draftFiles.get(room) || []; }
function setDraftFiles(room, files) {
  if (state.room === room) setPendingAttachments(files); else draftFiles.set(room, files);
}
function stageDraftFile(room, ref) {
  const files = draftFilesOf(room);
  if (!files.some(file => file.id === ref.id)) setDraftFiles(room, [...files, ref]);
}
/// The files that went out with a message wait no longer.
function dropSentFiles(room, ids = []) { setDraftFiles(room, draftFilesOf(room).filter(file => !ids.includes(file.id))); }

/// Signing out leaves no one's words in this browser.
function forgetComposerDrafts() {
  composerDraft = null;
  draftStorage(store => Object.keys(store).filter(key => key.startsWith(DRAFT_PREFIX)).forEach(key => store.removeItem(key)));
}

$("msg").addEventListener("input", saveComposerDraft);
// Words put in the box without typing (a name completed, a goal to edit).
window.addEventListener("pagehide", saveComposerDraft);
// The person is gone: their last words are theirs, the box is the next one's.
document.addEventListener("loca-building-cleared", () => {
  saveComposerDraft();
  composerDraft = null;
  draftsHeld = new Map();
  draftFiles = new Map();
  failedSends.clear();
  $("msg").value = "";
  clearPendingAttachments();
  clearReply();
});
