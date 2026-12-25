"use strict";
// The polls of the loca on screen and the open polls this person has not voted in elsewhere: read, voted, opened and closed.
//
// A poll is a message of kind `poll` and a record behind it (docs/protocol.md
// "Polls"). This file holds what the page knows of them and draws nothing:
// pollview.js draws the bar above the chat, the card in place of the poll's
// words, the sidebar's mark and the dialog that opens one. It says what
// changed with a `loca-polls` event.
//
// The loca's polls are read (GET /rooms/{id}/polls) on entering it and on
// every (re)connect; a `poll` frame then carries everyone's counts, but never
// the reader's own ballot: `voted`, `mine` and `added` (this reader added an
// option) stay what the last read, vote, addition or close answered. The open polls not voted in, by loca, are read
// (GET /polls/unvoted) at sign-in, after a vote, on a `poll` frame, and on
// the room list's refresh when any loca's newest message changed (a poll is
// a message, and so is its result line): never on a timer of its own.

const polls = (() => {
  const OPTIONS_MAX = 10;   // protocol::POLL_OPTIONS_MAX
  const fresh = () => ({
    gen: state.buildingGen, room: null, byId: new Map(), drafts: new Map(), notes: new Map(), adding: new Map(), sending: new Set(),
    readAt: 0, unvoted: new Map(), unvotedSig: null, unvotedReading: false, unvotedAgain: false,
  });
  let model = fresh();

  function current() {
    if (model.gen !== state.buildingGen) model = fresh();
    return model;
  }
  function changed(what) {
    document.dispatchEvent(new CustomEvent("loca-polls", { detail: { what } }));
  }
  // Polls live in an ordinary loca, a floor's loca and Care only.
  function hasPolls(room) {
    return !!room && !isPrivateParty(room) && !isLobbyRoom(room);
  }
  function path(room, rest = "") {
    return `/rooms/${encodeURIComponent(room)}/polls${rest}`;
  }

  // A poll is over once closed, or once its time has passed (the server's
  // sweep writes the close within seconds; every read already shows it).
  function isOpen(poll, now = Date.now()) {
    return !poll.closed_at && !(poll.closes_at && Number(poll.closes_at) <= now);
  }
  // A vote or a close is taken only while the poll is open and its loca is
  // too: a closed (read-only) loca keeps its polls as they were, and asks
  // nobody for a vote it would refuse.
  function takesVotes(poll, now = Date.now()) {
    return isOpen(poll, now) && !state.settings?.archived;
  }
  // One reader's view of a poll: the server's PollView, flattened.
  function keep(view) {
    const m = current();
    if (!view || view.room !== m.room) return;
    const { voted, mine, added, ...poll } = view;
    m.byId.set(Number(poll.id), { poll, voted: !!voted, mine: Array.isArray(mine) ? mine.map(Number) : [], added: !!added });
  }

  async function load(room = state.room) {
    const m = current();
    if (room !== m.room || !hasPolls(room)) return;
    m.readAt = Date.now();
    let views = [];
    try {
      const response = await requestJson("GET", path(room));
      if (!response.ok) return;
      views = await response.json();
    } catch (e) {
      return; // the server is away; the next connect reads them again
    }
    if (current() !== m || room !== m.room) return;
    m.byId.clear();
    for (const view of Array.isArray(views) ? views : []) keep(view);
    changed("polls");
  }

  // Another loca on screen: its polls replace this one's.
  function enter(room) {
    const m = current();
    if (m.room === room) return;
    m.room = room;
    m.byId.clear();
    m.drafts.clear();
    m.notes.clear();
    m.adding.clear();
    m.readAt = 0;
    changed("polls");
    load(room);
  }

  // `poll` frame: everyone's counts. The reader's own ballot is kept.
  function onFrame(f) {
    const m = current();
    const poll = f?.poll;
    if (!poll) return;
    if (poll.room === m.room) {
      const had = m.byId.get(Number(poll.id));
      m.byId.set(Number(poll.id), { poll, voted: had?.voted || false, mine: had?.mine || [], added: had?.added || false });
      if (!isOpen(poll)) m.drafts.delete(Number(poll.id));
      changed("poll");
    }
    refreshUnvoted();
  }

  // The server's sentence for a refused request, or a plain one.
  async function refusal(response) {
    const said = (await response.text().catch(() => "")).trim();
    return said || `the server refused it (HTTP ${response.status})`;
  }

  // Replace this reader's ballot (`choices` empty: take it back). Resolves
  // to "" when accepted, else the reason, which is also kept on the poll.
  async function vote(id, choices) {
    const m = current();
    const room = m.room;
    m.notes.delete(Number(id));
    let response;
    try {
      response = await requestJson("POST", path(room, `/${Number(id)}/vote`), { choices: choices.map(Number) });
    } catch (e) {
      response = null;
    }
    if (current() !== m || room !== m.room) return "";
    if (!response?.ok) {
      const why = response ? await refusal(response) : "the server did not answer; your vote may not have been counted. Try again.";
      m.notes.set(Number(id), why);
      changed("note");
      return why;
    }
    keep(await response.json());
    m.drafts.delete(Number(id));
    changed("vote");
    refreshUnvoted();
    return "";
  }

  // Add one option to an open poll (POLL_OPTIONS_MAX in all, one each).
  // Resolves to "" when added, else the server's sentence, kept on the poll.
  // One at a time: a second press while the first is on its way sends nothing.
  async function addOption(id, text) {
    const m = current();
    const room = m.room;
    if (m.sending.has(Number(id))) return "";
    m.sending.add(Number(id));
    m.notes.delete(Number(id));
    changed("adding");
    let response;
    try {
      response = await requestJson("POST", path(room, `/${Number(id)}/options`), { text });
    } catch (e) {
      response = null;
    } finally {
      m.sending.delete(Number(id));
    }
    if (current() !== m || room !== m.room) return "";
    if (!response?.ok) {
      const why = response ? await refusal(response) : "the server did not answer. Look at the poll before trying again: the option may have been added.";
      m.notes.set(Number(id), why);
      changed("note");
      return why;
    }
    keep(await response.json());
    m.adding.delete(Number(id));
    changed("add");
    return "";
  }
  // Whether this reader may still add an option: an open poll with room for
  // one, and none added by them yet. The server decides the rest.
  function mayAdd(entry) {
    return !!entry && takesVotes(entry.poll) && !entry.added && entry.poll.options.length < OPTIONS_MAX;
  }
  // The words typed in a poll's add field, kept across the card's redraws.
  function adding(id) { return current().adding.get(Number(id)) || ""; }
  function sending(id) { return current().sending.has(Number(id)); }
  function setAdding(id, text) { current().adding.set(Number(id), String(text)); }

  async function close(id) {
    const m = current();
    const room = m.room;
    m.notes.delete(Number(id));
    let response;
    try {
      response = await requestJson("POST", path(room, `/${Number(id)}/close`));
    } catch (e) {
      response = null;
    }
    if (current() !== m || room !== m.room) return "";
    if (!response?.ok) {
      m.notes.set(Number(id), response ? await refusal(response) : "the server did not answer; the poll is still open");
      changed("note");
      return m.notes.get(Number(id));
    }
    keep(await response.json());
    changed("close");
    refreshUnvoted();
    return "";
  }

  // Open a poll in `room`, the loca the dialog was opened for. Resolves to ""
  // when opened, else the server's reason (a member who is no Operator or
  // rank: 403). No answer is not a no: the poll may be there.
  async function open(room, asked) {
    const m = current();
    if (room !== m.room) return "you left that loca; open the poll from the loca it is for";
    let response;
    try {
      response = await requestJson("POST", path(room), asked);
    } catch (e) {
      return "the server did not answer. Look in the chat before trying again: the poll may have been opened.";
    }
    if (current() !== m || room !== m.room) return "";
    if (!response.ok) return refusal(response);
    keep(await response.json());
    changed("open");
    return "";
  }

  async function refreshUnvoted() {
    const m = current();
    if (m.unvotedReading) { m.unvotedAgain = true; return; }
    m.unvotedReading = true;
    m.unvotedAgain = false;
    try {
      const response = await requestJson("GET", "/polls/unvoted");
      if (response.ok && current() === m) {
        const locas = await response.json();
        m.unvoted = new Map((Array.isArray(locas) ? locas : [])
          .filter(loca => loca?.room && Array.isArray(loca.polls) && loca.polls.length)
          .map(loca => [loca.room, loca.polls]));
        changed("unvoted");
      }
    } catch (e) {
      return; // the marks stay as they were until the next read
    } finally {
      m.unvotedReading = false;
      if (m.unvotedAgain && current() === m) refreshUnvoted();
    }
  }

  // The room list was read again: read the unvoted polls when any loca's
  // newest message changed since the last read (or there was none yet).
  function roomsRead() {
    if (state.authStatus !== "authenticated" && state.adminOpen !== true) return;
    const m = current();
    const sig = (state.rooms || []).map(rm => `${rm.room}:${Number(rm.last_id || 0)}`).join("|");
    if (sig === m.unvotedSig) return;
    m.unvotedSig = sig;
    refreshUnvoted();
  }

  // The polls of the loca on screen, oldest first; `open`: only those open.
  function here({ open: onlyOpen = false } = {}) {
    const now = Date.now();
    return [...current().byId.values()]
      .filter(entry => !onlyOpen || takesVotes(entry.poll, now))
      .sort((a, b) => Number(a.poll.id) - Number(b.poll.id));
  }
  // Whether `room` holds an open poll this reader has not voted in. The loca
  // on screen answers from its own polls, which a vote changes at once.
  function waitsInLoca(room) {
    const m = current();
    if (room === m.room && m.readAt) return here({ open: true }).some(entry => !entry.voted);
    return (m.unvoted.get(room) || []).some(p => !p.closes_at || Number(p.closes_at) > Date.now());
  }
  function get(id) { return current().byId.get(Number(id)) || null; }
  // The ticks of a several-choice poll not sent yet.
  function draft(id) {
    const entry = get(id);
    return current().drafts.get(Number(id)) || new Set(entry?.mine || []);
  }
  function toggleDraft(id, index) {
    const picked = new Set(draft(id));
    if (picked.has(index)) picked.delete(index); else picked.add(index);
    current().drafts.set(Number(id), picked);
    changed("draft");
  }
  function note(id) { return current().notes.get(Number(id)) || ""; }

  document.addEventListener("loca-view", event => {
    if (event.detail?.history) enter(event.detail.room || null);
  });
  // Every (re)connect: what happened while away. The first one follows the
  // read `enter` started; it is not asked twice.
  document.addEventListener("loca-history", event => {
    const m = current();
    if (event.detail?.room !== m.room) return;
    if (Date.now() - m.readAt > 3000) load(m.room);
  });
  document.addEventListener("loca-rooms", roomsRead);
  document.addEventListener("loca-building-cleared", () => { model = fresh(); changed("polls"); });

  return { onFrame, vote, close, open, addOption, mayAdd, adding, setAdding, sending, here, get, isOpen, takesVotes, waitsInLoca, draft, toggleDraft, note, hasPolls, refreshUnvoted };
})();
