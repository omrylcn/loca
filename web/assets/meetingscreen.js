"use strict";
// Screen sharing in a Meeting: who shares, this page's own capture, and the seat's two video lines that carry the pictures.
//
// meeting.js hands over what it hears (the roster's sharer, a refusal, a rank's stop) and every connection's
// lines; meetingpanel.js paints the key (view), screenview.js asks the browser for a screen and draws the stage.
// The lines are in the seat's offer from the start with nothing on them, so sharing is a replaceTrack and one
// frame (`meeting_screen`), never a new negotiation. The server says whose screen it is: this page's picture goes
// on its line only once the roster names this person, and comes off the moment it does not.
const locaMeetingScreen = (() => {
  // Below this width the panel lies over the conversation, and over the stage with it (audiocall.css).
  const covered = window.matchMedia("(max-width: 1099px)");
  let out = { send: () => false, warn() {}, say() {}, changed() {}, fold() {} };
  // pc: the seat's connection; to, from: its video transceivers, this person's own screen and the shared one;
  // theirs: what `from` receives; slow: media holds it back, this person's line having no room for it.
  let pc = null, to = null, from = null, theirs = null, slow = false;
  // mine: { track, stream } while this page captures; named: the roster has said it is this person's screen,
  // and told: this page has said so once, whatever connections follow.
  let mine = null, named = false, told = false, picking = false, staged = false;
  // here: the person was in the meeting's own loca when last painted.
  let here = false;
  // sharer: { id, name, me }, as the last roster of the seat's meeting says.
  let sharer = null;

  const whose = () => `@${sharer?.name || "someone"}`;

  // A new connection's lines, before its answer: none from a media process that carries no screen.
  function lines(connection, found, byMid) {
    pc = connection;
    to = found.to ? byMid(found.to.mid) : null; from = found.from ? byMid(found.from.mid) : null;
    if (to) to.direction = "sendonly";
    if (from) { from.direction = "recvonly"; theirs = new MediaStream([from.receiver.track]); }
    put();
  }
  function dropped() { pc = null; to = null; from = null; theirs = null; slow = false; }
  // Up: only now is there surely something to hold to the rate a screen is sent at.
  function connected() { if (mine && pc) screenView.tune(pc); }
  // This page's picture on its line, once the server has said it is the one shared.
  function put() {
    if (!mine || !named || !to) return;
    const { track } = mine, { sender } = to;
    if (sender.track === track) return;
    screenView.put(pc, sender, track).catch(() => {
      if (mine?.track === track && to?.sender === sender) { stop(); out.warn(screenView.FAILED); }
    });
  }
  function letGo() {
    if (!mine) return false;
    mine.track.onended = null; mine.track.stop();
    mine = null; named = told = false;
    if (sharer?.me) sharer = null; // the roster that says so is on its way, and Share works at once
    to?.sender.replaceTrack(null).catch(() => { to = null; }); // refused only by a closed connection
    return true;
  }

  // Straight from the press: the browser opens its chooser only then.
  async function start(seat) {
    if (picking || mine || sharer || !to || !screenView.supported()) return;
    let track = null;
    picking = true; out.changed();
    try { track = await screenView.pick(); } catch { if (seat()) out.warn(screenView.FAILED); }
    picking = false;
    // The chooser can stay open for minutes: the seat may be gone by now, or someone else's screen on.
    if (track && (!seat() || sharer)) { track.stop(); if (seat()) out.warn(`${whose()} started sharing first.`); track = null; }
    if (track) {
      mine = { track, stream: new MediaStream([track]) };
      track.onended = stop; // the browser's own bar, or the shared window closed
      if (!out.send({ t: "meeting_screen", on: true })) { letGo(); out.warn("The meeting service is disconnected. Try again in a moment."); }
    }
    out.changed();
  }
  function stop() {
    if (!letGo()) return;
    out.send({ t: "meeting_screen", on: false });
    out.say("You stopped sharing your screen.");
    out.changed();
  }
  // Seated, or seated again: whether the picture is held is said anew after this. A server that restarted does not
  // know this page shares, so it is asked again.
  function seated() {
    slow = false;
    if (mine) { named = false; out.send({ t: "meeting_screen", on: true }); }
  }

  // The roster's word on whose screen it is: `person` { id, name, me }, or null.
  function roster(person) {
    const before = sharer;
    sharer = person;
    if (person?.me) {
      // A page that was reloaded, or whose capture just ended, shares nothing.
      if (!mine) { sharer = null; out.send({ t: "meeting_screen", on: false }); return; }
      named = true;
      if (!told) {
        told = true; out.say("You are sharing your screen.");
        if (covered.matches) out.fold(); // the pill keeps Stop sharing
      }
      put();
      return;
    }
    // Someone else has it, or nobody although the server had said it was ours: this page's capture ends.
    if (mine && (person || named)) { letGo(); out.warn(person ? `${whose()} started sharing first.` : "Your screen is no longer shared."); }
    if (person && before?.id !== person.id) {
      out.say(`${whose()} is sharing their screen.`);
      if (covered.matches) out.fold();
    } else if (!person && before && !before.me) out.say(`@${before.name} stopped sharing their screen.`);
  }
  function stoppedBy(by) { if (letGo()) out.warn(`@${by} stopped your screen.`); }
  // A refused `meeting_screen` (a refused stop of someone else's says so as any act on a person does).
  function refused(code) {
    const had = letGo();
    if (code === "sharing") out.warn("Someone else started sharing first.");
    else if (had) out.warn("Your screen could not be shared just now. Try again.");
  }
  function over() { letGo(); dropped(); sharer = null; }

  // The server's word that this person's line has no room for the picture now, or has it again.
  function paused(on) { slow = on; }

  // The panel's key: nothing where this page cannot share and does not.
  function view() {
    const other = sharer && !sharer.me;
    return { shown: !!mine || (!!to && screenView.supported()), sharing: !!mine, off: !mine && (!!other || picking),
      label: mine ? "Stop sharing your screen" : "Share screen", caption: mine ? "Stop sharing" : "Share screen",
      title: mine ? "Stop sharing your screen" : other ? `${whose()} is sharing their screen` : "Share your screen, a window or a tab" };
  }
  // In the meeting's own loca the stage stands above the conversation; elsewhere it waits, its picture kept.
  function stage(inLoca) {
    const arrives = inLoca && !here;
    here = inLoca;
    const stream = mine?.stream || (sharer && !sharer.me ? theirs : null);
    if (stream) screenView.show({ stream, whose: sharer?.id, name: whose(), mine: !!mine, onStop: stop, seen: here, paused: slow && !mine });
    else if (staged) screenView.hide();
    staged = !!stream;
    // Back from elsewhere (the pill, the sidebar): the picture is what they come for, the panel one press away.
    if (stream && arrives && covered.matches) { out.fold(); out.changed(); }
  }
  return { wire: hooks => { out = hooks; }, lines, dropped, connected, paused, start, stop, seated, roster, stoppedBy, refused, over, view, stage,
    sharing: () => !!mine, staged: () => staged, sharerId: () => sharer?.id || "" };
})();
