"use strict";
// A meeting that starts in another loca where one has a seat: the notice on the page, the desktop's, its Join, and Profile → Meetings.
//
// meeting.js hands it every `meetings` list (listed) and asks what to show
// (view); meetingpanel.js paints that (#meetingStarts) and sends Join and
// Dismiss back through meeting.js by name. Only a start is told: never a
// meeting already running when the channel opened or when a seat is given,
// never one this person is known to be in, never one in a loca watched from
// the door, never the loca on screen (its strip says it). A start rings
// nobody (PRINCIPLES "Meetings"): no sound here, nothing takes focus, and a notice
// goes when its meeting ends, when it is dismissed and when its loca is
// opened. The switch is kept on this device, as Desktop notifications are:
// the profile's preferences hold sounds. Where the Building offers no
// meetings, nothing here shows, the switch's section included.
const locaMeetingStart = (() => {
  // FRESH: how old a meeting may be, by this device's clock, and still be told as a start.
  // SEAT_WAIT: how long Join waits for the loca to seat this person.
  const KEY = "loca-meeting-starts", MAX = 3, FRESH = 2 * 60e3, SEAT_WAIT = 15e3;
  // room → { room, desktop }, oldest first.
  const shown = new Map();
  // What the meeting's model lends (wire): join(room, { called }), offered(), runs(room), say(room, text, action), render().
  let model = null;
  // The Join under way: its loca is open and has not seated this person yet.
  let going = null;
  // The loca socket whose `members` frame came: the server sends it once the seat is taken.
  let seatedSocket = null;
  let available = false;

  function wanted() {
    try { return localStorage.getItem(KEY) !== "off"; } catch (error) { return true; }
  }
  // At the table: a person's locas are those the server lists to them; a
  // Master or Smaster, who may see every loca, sits only where they sat down.
  const seatedAt = room => state.adminSession !== true || seatedInLists(room);
  const onScreen = room => room === state.room && !isBuildingView();

  function drop(room) {
    const entry = shown.get(room);
    if (!entry) return;
    shown.delete(room);
    entry.desktop?.close();
  }
  function letGo() { if (going) clearTimeout(going.timer); going = null; }
  function clear() { letGo(); for (const room of [...shown.keys()]) drop(room); }
  // The loca, in front: from Home or People back to the chat first.
  function open(room) {
    drop(room);
    if (isBuildingView()) switchTab("chat");
    if (room !== state.room) joinRoom(room);
  }
  // While Loca is not the window in front (sounds.js showDesktop decides, by
  // the person's switch and the browser's permission): the loca's name only.
  function desktop(room) {
    const note = showDesktop(`Meeting started in ${locaName(room)}`, { body: "Loca", tag: `loca-meeting-${room}` });
    if (note) note.onclick = () => { window.focus(); note.close(); open(room); };
    return note;
  }

  // ---- Join: the loca first, then its meeting --------------------------------
  // The server takes a meeting's join only from someone the loca has seated,
  // and the seat is its socket's: Join opens the loca, waits for that, and
  // joins then. Another loca opened meanwhile is a change of mind.
  // `called`: a call into its meeting was accepted (meetingcall.js); the server
  // says whether it still runs, as this person's list may not name it yet, and
  // a rank watching from the door takes the seat, as Take a seat does.
  function join(room, called = false) {
    letGo();
    open(room);
    if (room !== state.room) return;
    if (called && isWatchingDoor()) setSeat(true);
    going = { room, called, timer: setTimeout(() => stop("Loca did not give you your seat here in time. Try again."), SEAT_WAIT) };
    arrived();
  }
  function stop(text, action = "join") {
    const { room } = going;
    letGo();
    model.say(room, text, action);
  }
  function seatedHere() {
    return !!state.ws && state.ws === seatedSocket && state.ws.readyState === 1 && !isWatchingDoor()
      && (state.members || []).some(m => (m.principal_id ? m.principal_id === state.principalId : m.name === state.name));
  }
  function arrived() {
    if (!going) return;
    if (going.room !== state.room) { letGo(); return; }
    if (!seatedHere()) return;
    // A press on Join never starts a meeting: one that ended meanwhile is said to have.
    if (!model.offered()) { stop("The meeting service is not connected. Try again."); return; }
    const { room, called } = going;
    if (!called && !model.runs(room)) { stop("The meeting ended.", ""); return; }
    letGo();
    model.join(room, { called });
  }
  document.addEventListener("loca-members", () => { seatedSocket = state.ws; arrived(); });
  document.addEventListener("loca-view", () => { if (going && going.room !== state.room) letGo(); });

  // `list`: the meetings now, { room, started_at }. `before`: when each of the
  // last list started, by loca, or null for the first list on a channel (what
  // already runs is no start). `imIn`: whether this person is known to be in a
  // loca's meeting. A loca new in the list whose meeting is older than FRESH
  // is a seat given while it runs, not a start.
  function listed(list, before, imIn) {
    for (const room of [...shown.keys()]) if (!list.some(entry => entry.room === room)) drop(room);
    if (!before || !wanted()) return;
    for (const { room, started_at: at } of list) {
      if (before.has(room) ? before.get(room) >= at : at && Date.now() - at > FRESH) continue;
      if (imIn(room) || onScreen(room) || !seatedAt(room)) continue;
      drop(room);
      shown.set(room, { room, desktop: desktop(room) });
    }
    while (shown.size > MAX) drop(shown.keys().next().value);
  }

  // What the painter shows, newest first, while the Building offers meetings
  // (`offers`). A notice whose loca came on screen or whose meeting this
  // person is in has done its work and goes.
  function view(offers, imIn) {
    if (available !== offers) { available = offers; showSection(); }
    if (!wanted()) for (const room of [...shown.keys()]) drop(room);
    for (const room of [...shown.keys()]) if (imIn(room) || onScreen(room)) drop(room);
    return offers ? [...shown.keys()].reverse().map(room => ({ room, name: locaName(room) })) : [];
  }

  // ---- Profile → Meetings --------------------------------------------------
  const hiddenNow = () => (available ? "" : " hidden");   // the section's and its link's attribute
  function showSection() {
    for (const el of document.querySelectorAll('#profileSecMeetings, [data-profile-jump="profileSecMeetings"]')) el.hidden = !available;
  }
  function sectionHtml() {
    return `<section class="psec soundsec" id="profileSecMeetings"${hiddenNow()} aria-labelledby="profileSecMeetings-h">` +
      `<h3 class="psechead" id="profileSecMeetings-h">Meetings</h3>` +
      `<div class="soundrow"><input type="checkbox" role="switch" class="soundswitch" id="meetingStartsSwitch" data-meeting-starts` +
        `${wanted() ? " checked" : ""} aria-describedby="meetingStartsHint" />` +
      `<span class="soundtext"><label for="meetingStartsSwitch">Show when a meeting starts</label>` +
        `<small id="meetingStartsHint">A notice when a meeting starts in another loca where you have a seat, ` +
        `and on the desktop while Loca is in the background if Desktop notifications are on. In this browser.</small></span></div>` +
      `<div class="appearancestatus soundstatus" id="meetingStartsStatus" role="status"></div></section>`;
  }
  $("whoami").addEventListener("change", event => {
    const input = event.target.closest?.("input[data-meeting-starts]");
    if (!input) return;
    let status = "";
    try { localStorage.setItem(KEY, input.checked ? "on" : "off"); } catch (error) { status = "Not kept: this browser keeps no settings for Loca."; }
    if ($("meetingStartsStatus")) $("meetingStartsStatus").textContent = status;
    model.render();
  });

  return { wire: lent => { model = lent; }, listed, view, drop, join, clear, sectionHtml, sectionHidden: hiddenNow };
})();
