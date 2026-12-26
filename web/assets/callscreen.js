"use strict";
// Screen sharing in a Birebir call: who shares, and the call's own connection carrying the picture.
// audiocall.js hands over each connection it makes (line), its signals and its end; callpanel.js paints the
// button and the words (model), screenview.js asks the browser for a screen and draws the stage.
//
// The first offer already has a video line with nothing on it, so sharing is a replaceTrack and one small
// frame (`screen`), never a second negotiation in mid-call. Only a page that knows sharing answers that
// line both ways (sendrecv): with an older page on the other side the call is sound only, as it was.
const callScreen = (() => {
  // Below this width the call panel lies over the conversation, and over the stage with it (audiocall.css).
  const covered = window.matchMedia("(max-width: 1099px)");
  let out = { send: () => false, changed() {}, fold() {} };
  // call: whose connection (peer) `line`, its video transceiver, is of, once made; up: that connection carries sound.
  let call = null, peer = null, line = null, up = false;
  // mine: { track, stream } while this side shares, told: the other side knows; theirs: the stream shown here.
  let mine = null, told = false, theirs = null, picking = false, note = "";
  // staged: the stage holds this call's picture; here: the person is on the call's own screen.
  let staged = false, here = true;

  const who = () => `@${call?.peer?.name || "them"}`;
  const theirsFirst = () => `${who()} started sharing first.`;
  const both = () => up && line?.currentDirection === "sendrecv";

  // The connection's video line: made with the offer, or found in the one received, before its answer.
  function lineOf(forCall, pc, offering) {
    call = forCall; peer = pc; up = told = false;
    try {
      line = offering ? pc.addTransceiver("video", { direction: "sendrecv" })
        : pc.getTransceivers().find(t => t.receiver.track.kind === "video") || null;
      if (line) line.direction = "sendrecv";
    } catch { line = null; } // the call goes on with sound alone
  }
  function connected() { up = true; share(); }
  // Every new connection is told again: what the last one showed ended with it.
  function share() {
    if (!mine || told || !both()) return;
    const { track } = mine;
    told = out.send({ t: "screen", call_id: call.id, on: true });
    if (!told) return; // the channel is closing, and over() follows
    screenView.put(peer, line.sender, track).catch(() => {
      if (mine?.track === track) { stop(); note = screenView.FAILED; out.changed(); }
    });
  }
  async function start() {
    if (picking || mine || theirs || !both()) return;
    const asked = call;
    let track = null;
    picking = true; note = ""; out.changed();
    try { track = await screenView.pick(); } catch { if (call === asked) note = screenView.FAILED; }
    picking = false;
    // The chooser can stay open for minutes: the call may be over by now, or their screen on.
    if (track && (call !== asked || theirs)) { track.stop(); track = null; }
    if (track) {
      mine = { track, stream: new MediaStream([track]) };
      track.onended = stop; // the browser's own bar, or the shared window closed
      if (covered.matches) out.fold(); // their own picture is what they look for now; the pill keeps Stop sharing
      share();
    }
    out.changed();
  }
  function letGo() {
    if (!mine) return false;
    mine.track.onended = null; mine.track.stop();
    mine = null; told = false;
    line?.sender.replaceTrack(null).catch(() => { line = null; }); // refused only by a closed connection
    return true;
  }
  function stop() {
    if (!letGo()) return;
    if (call?.id) out.send({ t: "screen", call_id: call.id, on: false });
    out.changed();
  }
  // Their word (peer_screen). Theirs on while mine is: the server took theirs first and refuses mine.
  function theirsIs(on) {
    if (on && letGo()) note = theirsFirst();
    else note = "";
    const before = theirs;
    theirs = on && line ? new MediaStream([line.receiver.track]) : null;
    // Folded where the panel would lie over the stage, and where the person is elsewhere in Loca: a press on
    // the pill brings the picture into view (audiocall.js returnToCall, by unseen and covers).
    if (theirs && !before && (covered.matches || !here)) out.fold();
    out.changed();
  }
  // An error of this call while sharing: the server did not take it.
  function refused(frame) {
    if (!mine || frame.call_id !== call?.id || !["screen_taken", "invalid_state"].includes(frame.code)) return;
    letGo();
    note = frame.code === "screen_taken" ? theirsFirst() : "Your screen could not be shared just now. Try again.";
    out.changed();
  }
  // The connection is gone, the call is not: their picture went with it; mine waits for the next connection.
  function lost() { peer = line = null; up = told = false; theirs = null; }
  function over() { letGo(); lost(); call = null; note = ""; }

  // What the panel shows of it: nothing before the call has connected.
  function model(current) {
    if (!current?.connectedAt || current !== call) return null;
    const title = mine ? "Stop sharing your screen" : theirs ? `${who()} is sharing their screen`
      : !up ? "The call is connecting…" : !both() ? `${who()}'s page cannot show a screen yet: ask them to reload it`
        : "Share your screen, a window or a tab";
    return { shown: !!mine || screenView.supported(), sharing: !!mine, disabled: !mine && (!!theirs || picking || !both()), title,
      name: mine ? title : "Share screen", caption: mine ? "Stop sharing" : "Share screen",
      text: mine ? (up ? "Sharing your screen" : `Your screen is shared again when ${who()} is back`) : theirs ? `${who()} is sharing their screen` : "",
      notes: note ? [note] : [] };
  }
  // On the call's own screen the stage stands above the conversation; elsewhere it waits, its picture kept.
  function stage(onCallScreen) {
    here = onCallScreen;
    const stream = mine?.stream || theirs;
    if (stream) screenView.show({ stream, name: who(), mine: !!mine, onStop: stop, seen: here });
    else if (staged) screenView.hide();
    staged = !!stream;
  }
  // A screen is on, theirs or one's own, and not what the person sees: they are elsewhere, or something lies over the stage.
  const unseen = () => !!(mine || theirs) && !screenView.inView();
  function wire(hooks) {
    out = hooks;
    const button = $("audioCallShare");
    button.addEventListener("click", () => {
      if (!mine) { start(); return; }
      stop();
      // The pill's Stop sharing goes once pressed: the focus goes to the key beside it.
      if (!button.getClientRects().length) callPanel.focus("folded");
    });
  }
  return { wire, line: lineOf, connected, theirsIs, refused, lost, over, model, stage, unseen, covers: () => covered.matches };
})();
