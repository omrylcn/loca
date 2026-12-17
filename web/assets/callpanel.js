"use strict";
// The audio call panel's look (#audioCallPanel): paint() shows what
// audiocall.js describe() says and knows nothing of how a call works. It is
// the only code that touches the panel: where it stands
// (the right column, or the pill at the top right of every screen), what it
// shows, and where focus goes after a press. audiocall.css draws both forms
// from the panel's data-stage and classes. A design pass changes this file,
// the markup and audiocall.css. The traces under the faces are drawn every
// frame (trace(), callwave.js draws); everything else when the model changes.
const callPanel = (() => {
  // Talking to an agent (talk.js) uses the same panel: its words box, the note
  // under your face and the dots on the agent's are built once, here, and
  // shown only while the model carries `talk`.
  $("audioCallWarning").insertAdjacentHTML("afterend", `<div class="talk-box hidden" id="talkBox">`
    + `<p class="talk-words" id="talkWords"></p><p class="talk-hint" id="talkHint"></p>`
    + `<button type="button" class="btn primary hidden" id="talkAct"></button><p class="talk-info" id="talkInfo"></p></div>`);
  $("audioCallMuted").insertAdjacentHTML("afterend", `<span class="talk-note hidden" id="talkMine"></span>`);
  $("audioCallTheirsMuted").insertAdjacentHTML("afterend",
    `<span class="talk-dots hidden" id="talkWorking" aria-hidden="true"><i></i><i></i><i></i></span>`);
  // Text and values are written only when they change: the levels are read
  // ten times a second, and a status line rewritten each time would be read
  // out again.
  function put(element, value) { if (element.textContent !== value) element.textContent = value; }
  function attr(element, name, value) { if (element.getAttribute(name) !== value) element.setAttribute(name, value); }
  function prop(element, name, value) { if (element.style.getPropertyValue(name) !== value) element.style.setProperty(name, value); }
  function shown(element, on) { element.classList.toggle("hidden", !on); }

  const visible = element => !!element && element.getClientRects().length > 0;

  // Five bars, one per reading, newest on the right; a reading the browser
  // did not report leaves a gap. A screen reader is told a word for the
  // newest, and only when the word changes.
  function paintBars(meter, history) {
    const heights = callSignals.bars(history);
    meter.querySelectorAll("i").forEach((bar, i) => {
      bar.classList.toggle("unknown", heights[i] === null);
      prop(bar, "--h", (heights[i] ?? 0).toFixed(2));
    });
    paintWord(meter, history);
  }
  // The word a meter (bars or trace) gives a screen reader, for the newest
  // level; muted, the microphone's meter says so.
  function paintWord(meter, history) {
    const { word } = history ? callSignals.meter(history.at(-1)) : { word: "muted" };
    if (meter.getAttribute("aria-valuetext") !== word) {
      meter.setAttribute("aria-valuetext", word);
      meter.setAttribute("aria-valuenow", String({ silent: 0, muted: 0, quiet: 30, sound: 100 }[word]));
    }
  }
  // A face: the person's own avatar (avatar.js), redrawn only when the card
  // changes, and a ring as wide as that side's newest level; none when it
  // is unknown.
  const drawn = new Map();
  function paintFace(tile, person, history) {
    const face = tile.querySelector(".audio-call-face");
    const html = avatarHtml(person.card, person.name || "?", "call");
    if (drawn.get(face) !== html) { face.innerHTML = html; drawn.set(face, html); }
    prop(face, "--ring", `${(history && callSignals.ring(history.at(-1))) || 0}px`);
  }

  // The right column, or minimized, the strip above the chat. Moving the
  // panel would drop the focus inside it to the page: it is put back.
  function place(panel, model) {
    const host = $("audioCallBarHost");
    if (panel.classList.contains("hidden") === model.shown) recheck();
    shown(panel, model.shown);
    shown(host, model.shown && model.minimized);
    panel.classList.toggle("minimized", model.minimized);
    document.body.classList.toggle("audio-call-open", model.shown && !model.minimized);
    const parent = model.minimized ? host : document.body;
    if (panel.parentElement === parent) return;
    recheck();
    const focused = panel.contains(document.activeElement) ? document.activeElement : null;
    parent.appendChild(panel);
    if (visible(focused)) focused.focus();
  }

  function paint(model) {
    const launch = $("audioCallBtn");
    launch.classList.toggle("hidden", !model.launch.shown);
    launch.disabled = model.launch.disabled;
    launch.classList.toggle("on", model.launch.on);
    // While a call rings, either way, the header's phone pulses with the face.
    launch.classList.toggle("ringing", model.launch.on && (model.stage === "calling" || model.stage === "incoming"));
    attr(launch, "aria-label", model.launch.name);
    attr(launch, "title", model.launch.title);
    const panel = $("audioCallPanel");
    attr(panel, "data-stage", model.stage);
    attr($("audioCallLink"), "data-way", model.way);
    panel.classList.toggle("asking", model.asking);

    // The two faces. A meter only while connected and for a side whose
    // level is measured or reported (null: unknown): the live trace, or with
    // reduced motion the five bars. Muted, your meter gives way to the
    // muted mark: a flat line would read as silence.
    const { me, them, levels } = model;
    const mine = levels && Array.isArray(levels.mine) ? levels.mine : null;
    const theirs = levels && Array.isArray(levels.theirs) ? levels.theirs : null;
    const wave = model.meter === "wave";
    paintFace($("audioCallMine"), me, mine);
    paintFace($("audioCallTheirs"), them, theirs);
    $("audioCallMine").classList.toggle("muted", model.muted);
    shown($("audioCallMuted"), model.muted);
    $("audioCallTheirs").classList.toggle("muted", model.theirsMuted);
    shown($("audioCallTheirsMuted"), model.theirsMuted);
    const handle = them.name ? `@${them.name}` : "";
    const fullName = them.card?.full_name || "";
    put($("audioCallFullName"), fullName);
    shown($("audioCallFullName"), !!fullName);
    put($("audioCallPeer"), handle);
    // Their @name opens their card (personref.js), as anywhere a name shows.
    setPersonRef($("audioCallPeer"), them.id, them.name);
    $("audioCallPeer").classList.toggle("alone", !fullName);
    // The pill names them as people know them: the full name, else @name.
    put($("audioCallStripPeer"), fullName || handle || "Audio call");
    for (const [id, history] of [["audioCallMineBars", mine], ["audioCallTheirsBars", theirs], ["audioCallStripBars", theirs]]) {
      shown($(id), !wave && !!history);
      if (!wave && history) paintBars($(id), history);
    }
    for (const [id, history] of [["audioCallMineWave", mine], ["audioCallTheirsWave", theirs], ["audioCallStripWave", theirs]]) {
      shown($(id), wave && !!history);
      if (wave && history) paintWord($(id), history);
    }
    const theirSound = handle ? `${handle}'s sound` : "Their sound";
    for (const id of ["audioCallTheirsBars", "audioCallStripBars", "audioCallTheirsWave", "audioCallStripWave"]) attr($(id), "aria-label", theirSound);
    // The call lines' Call back (chat.js) shows only where a call can start.
    document.body.classList.toggle("audio-call-back", !!model.callBack);

    $("audioCallDot").classList.toggle("on", model.live);
    put($("audioCallStatus"), model.status);
    // The time alone: large on its own line in the panel, after a "·" in the
    // pill (audiocall.css).
    put($("audioCallElapsed"), model.elapsed);
    // A live region that is always there, empty when all is well: only its
    // text changes, so a new sentence is announced.
    put($("audioCallWarning"), model.warnings.join(" "));

    shown($("audioCallStill"), model.asking);
    shown($("audioCallPlay"), model.play);
    shown($("audioCallDismiss"), model.dismiss);
    // An ended call is closed with its ✕; there is nothing to fold away.
    shown($("audioCallMinimize"), !model.dismiss && !model.talk);
    shown($("audioCallAsks"), model.asking || model.play);
    shown($("audioCallAccept"), model.accept);
    $("audioCallAccept").disabled = !model.acceptable;
    // Accept and Decline, or for a page that reloaded mid-call Rejoin and Leave.
    const { accept = "Accept", acceptName = "Accept audio call", reject = "Decline" } = model.words;
    attr($("audioCallAccept"), "aria-label", acceptName);
    attr($("audioCallAccept"), "title", acceptName);
    put($("audioCallAccept").querySelector(".audio-call-caption"), accept);
    attr($("audioCallReject"), "aria-label", reject);
    attr($("audioCallReject"), "title", reject);
    put($("audioCallReject").querySelector(".audio-call-caption"), reject);
    shown($("audioCallReject"), model.reject);
    shown($("audioCallEnd"), model.end);
    $("audioCallEnd").disabled = !model.endable;
    const mute = $("audioCallMute");
    shown(mute, model.mute);
    const muteLabel = model.muted ? "Unmute microphone" : "Mute microphone";
    attr(mute, "aria-label", muteLabel);
    attr(mute, "title", muteLabel);
    attr(mute, "aria-pressed", String(model.muted));
    put($("audioCallMuteCaption"), model.muted ? "Unmute" : "Mute");
    const hear = $("audioCallHear");
    shown(hear, model.hear);
    const hearLabel = model.words.hear;
    attr(hear, "aria-label", hearLabel);
    attr(hear, "title", hearLabel);
    attr(hear, "aria-pressed", String(model.theirsOff));
    // An ended call's Call again (Call back, when they had called you).
    const again = $("audioCallAgain");
    shown(again, !!model.again);
    if (model.again) {
      again.disabled = model.again.disabled;
      attr(again, "aria-label", model.again.name);
      attr(again, "title", model.again.title);
      put($("audioCallAgainCaption"), model.again.name);
    }

    // The panel's own words: its name, End's and your muted mark's.
    put($("audioCallTitle"), model.words.title);
    put($("audioCallMuted").lastChild, model.words.muted);
    attr($("audioCallEnd"), "aria-label", model.words.end);
    attr($("audioCallEnd"), "title", model.words.end);
    paintTalk(model.talk);
    // What is wrong stays in view; the rest is one click away.
    put($("audioCallSupport"), model.support);
    put($("audioCallDirect"), model.relay ? "" : model.connectivity);
    put($("audioCallConnectivity"), model.relay ? model.connectivity : "");
    place(panel, model);
  }

  // Talking to an agent: the words (settled, still heard, sent, the answer
  // and the sentence read now), the hint, the one press, the info line; the
  // note under your face and the dots on the agent's while it works.
  // Words are rewritten only when they change.
  let talkWords = "";
  function paintTalk(talk) {
    shown($("talkBox"), !!talk);
    shown($("talkMine"), !!talk?.mine);
    shown($("talkWorking"), !!talk?.working);
    if (!talk) { talkWords = ""; return; }
    // An empty box is where the words will come while listening; paused,
    // waiting or reading with nothing to show, it is a bare bar: hidden.
    shown($("talkWords"), talk.words.length > 0 || ["starting", "listening"].includes(talk.state));
    const words = JSON.stringify(talk.words);
    if (words !== talkWords) {
      talkWords = words;
      $("talkWords").innerHTML = talk.words.map(w => `<span class="talk-${w.kind}">${esc(w.text)}</span>`).join("");
    }
    put($("talkHint"), talk.hint);
    put($("talkInfo"), talk.info);
    put($("talkMine"), talk.mine);
    const act = $("talkAct");
    shown(act, !!talk.act);
    if (talk.act) { put(act, talk.act.label); act.disabled = talk.act.disabled; }
  }

  // After a press the focus goes where the next press is, never to the page;
  // it is not taken from somewhere else the person has gone meanwhile.
  //   folded    the button that undoes it
  //   accepted  the microphone, or End call until the microphone is open
  //   left      the message box, or else the header's phone: never Accept,
  //             and the phone only when there is nothing to type in, as a
  //             held Enter would start another call
  function focus(after) {
    const panel = $("audioCallPanel");
    const active = document.activeElement;
    if (active && active !== document.body && !panel.contains(active)) return;
    const usable = element => visible(element) && !element.disabled && !element.readOnly;
    const targets = { folded: ["audioCallRestore", "audioCallMinimize"], accepted: ["audioCallMute", "audioCallEnd"], left: ["msg", "audioCallBtn"] }[after] || [];
    const target = targets.map(id => $(id)).find(usable);
    if (target) target.focus();
  }
  // Every frame while the trace can be seen: each visible trace drawn from
  // its levels (callwave.js); your own lies flat while muted.
  function trace({ mine, theirs, muted }) {
    for (const [id, levels, quiet] of [["audioCallMineWave", mine, muted], ["audioCallTheirsWave", theirs, false], ["audioCallStripWave", theirs, false]]) {
      const canvas = $(id);
      if (visible(canvas)) callWave.draw(canvas, levels, quiet);
    }
  }

  // Whether the person holds the panel: a pointer over it, or the focus in
  // it. An ended attempt waits while they do (audiocall.js lingerTick).
  // A panel that hides or moves (into the pill, back) under a resting
  // pointer gets no pointerleave: where it stands then, it is asked again,
  // once the paint that moved it is over.
  let recheck = () => {};
  function onHold(listener) {
    const panel = $("audioCallPanel");
    let pointer = false, focused = false;
    const tell = () => listener(pointer || focused);
    panel.addEventListener("pointerenter", () => { pointer = true; tell(); });
    panel.addEventListener("pointerleave", () => { pointer = false; tell(); });
    panel.addEventListener("focusin", () => { focused = true; tell(); });
    panel.addEventListener("focusout", event => { if (!panel.contains(event.relatedTarget)) { focused = false; tell(); } });
    // Where the pointer last was, to ask whether the panel is under it now.
    let at = null;
    for (const type of ["pointermove", "pointerdown"]) document.addEventListener(type, event => { at = [event.clientX, event.clientY]; }, { capture: true, passive: true });
    recheck = () => queueMicrotask(() => {
      const box = visible(panel) ? panel.getBoundingClientRect() : null;
      pointer = !!box && !!at && at[0] >= box.left && at[0] < box.right && at[1] >= box.top && at[1] < box.bottom;
      focused = !!box && panel.contains(document.activeElement);
      tell();
    });
  }
  return { paint, focus, trace, onHold };
})();
