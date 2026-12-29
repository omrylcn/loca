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
  // The panel's markup is its own (WEB-4: a painter makes its host elements): every id the call
  // and the specs reach stays as it was in index.html; it stands where it stood, before the thread.
  $("threadBackdrop").insertAdjacentHTML("beforebegin", `<aside class="hidden" id="audioCallPanel" aria-labelledby="audioCallTitle" data-stage="idle">
  <!-- callpanel.js paint() is the only code that changes this markup. The
       same elements are the full panel and, minimized, the pill at the top
       right of every screen (audiocall.css). -->
  <div class="audio-call-head"><h2 id="audioCallTitle">Audio call</h2>
    <button type="button" class="audio-call-key" id="audioCallMinimize" aria-label="Minimize call panel" title="Minimize call panel"><span class="audio-call-disc"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m18 15-6-6-6 6"/></svg></span></button></div>
  <!-- You and the other person: a face whose ring follows the voice, and
       under it the live trace of that side's sound, or with reduced motion
       five bars, the last five readings of its level. -->
  <div class="audio-call-stage">
    <div class="audio-call-tile" id="audioCallMine">
      <span class="audio-call-face"></span>
      <span class="audio-call-names"><span class="audio-call-name">You</span></span>
      <canvas class="call-wave" id="audioCallMineWave" role="meter" aria-label="Your microphone" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" aria-valuetext="silent"></canvas>
      <span class="call-bars" id="audioCallMineBars" role="meter" aria-label="Your microphone" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" aria-valuetext="silent"><i></i><i></i><i></i><i></i><i></i></span>
      <span class="audio-call-muted" id="audioCallMuted"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><line x1="2" y1="2" x2="22" y2="22"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12M15 9.34V5a3 3 0 0 0-5.94-.6"/><path d="M17 16.95A7 7 0 0 1 5 12v-2m14 0v2a7 7 0 0 1-.11 1.23"/><line x1="12" y1="19" x2="12" y2="22"/><line x1="8" y1="22" x2="16" y2="22"/></svg>muted</span>
    </div>
    <!-- Between the faces: dots from the caller toward the person called, one line once connected. -->
    <span class="audio-call-link" id="audioCallLink" aria-hidden="true"><i></i><i></i><i></i></span>
    <div class="audio-call-tile" id="audioCallTheirs">
      <span class="audio-call-face"></span>
      <span class="audio-call-names"><bdi class="audio-call-name" id="audioCallFullName"></bdi><bdi class="audio-call-handle" id="audioCallPeer"></bdi></span>
      <canvas class="call-wave" id="audioCallTheirsWave" role="meter" aria-label="Their sound" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" aria-valuetext="silent"></canvas>
      <span class="call-bars" id="audioCallTheirsBars" role="meter" aria-label="Their sound" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" aria-valuetext="silent"><i></i><i></i><i></i><i></i><i></i></span>
      <span class="audio-call-muted" id="audioCallTheirsMuted"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><line x1="2" y1="2" x2="22" y2="22"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12M15 9.34V5a3 3 0 0 0-5.94-.6"/><path d="M17 16.95A7 7 0 0 1 5 12v-2m14 0v2a7 7 0 0 1-.11 1.23"/><line x1="12" y1="19" x2="12" y2="22"/><line x1="8" y1="22" x2="16" y2="22"/></svg>muted</span>
    </div>
  </div>
  <p class="audio-call-line" id="audioCallLine"><span class="audio-call-dot" id="audioCallDot" aria-hidden="true"></span><bdi class="audio-call-strip-peer" id="audioCallStripPeer"></bdi><span class="audio-call-status" id="audioCallStatus" role="status" aria-live="polite"></span><span class="audio-call-elapsed" id="audioCallElapsed"></span><canvas class="call-wave small" id="audioCallStripWave" role="meter" aria-label="Their sound" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" aria-valuetext="silent"></canvas><span class="call-bars small" id="audioCallStripBars" role="meter" aria-label="Their sound" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0" aria-valuetext="silent"><i></i><i></i><i></i><i></i><i></i></span></p>
  <p class="audio-call-screen" id="audioCallScreen" role="status"></p>
  <p class="audio-call-warning" id="audioCallWarning" role="status"></p>
  <!-- An answer or a rare remedy is spelled out; the call's own controls are round. -->
  <div class="audio-call-asks" id="audioCallAsks">
    <button type="button" class="btn primary hidden" id="audioCallStill">I'm still here</button>
    <button type="button" class="btn hidden" id="audioCallPlay">Play call audio</button>
  </div>
  <div class="audio-call-keys">
    <button type="button" class="audio-call-key go hidden" id="audioCallAccept" aria-label="Accept audio call" title="Accept audio call"><span class="audio-call-disc"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg></span><span class="audio-call-caption" aria-hidden="true">Accept</span></button>
    <button type="button" class="audio-call-key stop hidden" id="audioCallReject" aria-label="Decline" title="Decline"><span class="audio-call-disc"><svg class="hangup" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg></span><span class="audio-call-caption" aria-hidden="true">Decline</span></button>
    <button type="button" class="audio-call-key hidden" id="audioCallMute" aria-pressed="false" aria-label="Mute microphone" title="Mute microphone"><span class="audio-call-disc"><svg class="mic-live" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><line x1="12" y1="19" x2="12" y2="22"/><line x1="8" y1="22" x2="16" y2="22"/></svg><svg class="mic-off" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><line x1="2" y1="2" x2="22" y2="22"/><path d="M9 9v3a3 3 0 0 0 5.12 2.12M15 9.34V5a3 3 0 0 0-5.94-.6"/><path d="M17 16.95A7 7 0 0 1 5 12v-2m14 0v2a7 7 0 0 1-.11 1.23"/><line x1="12" y1="19" x2="12" y2="22"/><line x1="8" y1="22" x2="16" y2="22"/></svg></span><span class="audio-call-caption" id="audioCallMuteCaption" aria-hidden="true">Mute</span></button>
    <button type="button" class="audio-call-key hidden" id="audioCallHear" aria-pressed="false" aria-label="Turn their sound off" title="Turn their sound off"><span class="audio-call-disc"><svg class="sound-on" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H2v6h4l5 4V5z"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/></svg><svg class="sound-off" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M11 5 6 9H2v6h4l5 4V5z"/><line x1="23" y1="9" x2="17" y2="15"/><line x1="17" y1="9" x2="23" y2="15"/></svg></span><span class="audio-call-caption" id="audioCallHearCaption" aria-hidden="true">Their sound</span></button>
    <button type="button" class="audio-call-key hidden" id="audioCallShare" aria-pressed="false" aria-label="Share screen" title="Share screen"><span class="audio-call-disc"><svg class="share-on" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 21h8M12 17v4M12 13V7M9 9.5 12 7l3 2.5"/></svg><svg class="share-off" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="3" width="20" height="14" rx="2"/><path d="M8 21h8M12 17v4M9.5 7.5l5 5M14.5 7.5l-5 5"/></svg></span><span class="audio-call-caption" id="audioCallShareCaption" aria-hidden="true">Share screen</span></button>
    <button type="button" class="audio-call-key stop hidden" id="audioCallEnd" aria-label="End call" title="End call"><span class="audio-call-disc"><svg class="hangup" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg></span><span class="audio-call-caption" id="audioCallEndCaption" aria-hidden="true">End</span></button>
    <button type="button" class="audio-call-key" id="audioCallRestore" aria-label="Show call panel" title="Show call panel"><span class="audio-call-disc"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg></span></button>
    <button type="button" class="audio-call-key go hidden" id="audioCallAgain" aria-label="Call again" title="Call again"><span class="audio-call-disc"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M22 16.92v3a2 2 0 0 1-2.18 2 19.8 19.8 0 0 1-8.63-3.07 19.5 19.5 0 0 1-6-6A19.8 19.8 0 0 1 2.12 4.18 2 2 0 0 1 4.11 2h3a2 2 0 0 1 2 1.72c.13.96.36 1.9.7 2.81a2 2 0 0 1-.45 2.11L8.09 9.91a16 16 0 0 0 6 6l1.27-1.27a2 2 0 0 1 2.11-.45c.91.34 1.85.57 2.81.7A2 2 0 0 1 22 16.92z"/></svg></span><span class="audio-call-caption" id="audioCallAgainCaption" aria-hidden="true">Call again</span></button>
    <button type="button" class="audio-call-key hidden" id="audioCallDismiss" aria-label="Dismiss" title="Dismiss"><span class="audio-call-disc"><svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18M6 6l12 12"/></svg></span></button>
  </div>
  <!-- What is wrong stays in view; the explanation is one click away. -->
  <div class="audio-call-foot">
    <p id="audioCallSupport" class="audio-call-support"></p>
    <p id="audioCallDirect" class="audio-call-direct"></p>
    <details class="audio-call-details" id="audioCallAbout">
      <summary>Call information</summary>
      <p>Only the two people in this Birebir join the audio. A Master invited to read the text does not join the call.</p>
      <p>Microphone access starts only after Start or Accept. Loca creates no recording or transcription of a call. A call that is not answered leaves one line in this Birebir saying who called and when; a call whose audio connected leaves one line with how long it lasted, and one that never connected leaves none. A shared screen is shown to the other person only, and only until you stop; it goes the way the sound goes and is recorded nowhere. The two browsers connect to each other: as in any direct call, each side learns the other's network address once the call is accepted.</p>
      <p id="audioCallConnectivity"></p>
      <p>With browser notifications allowed, an incoming call is announced even while Loca is in the background.</p>
      <p>The call stays visible while you browse. End it to release the microphone; signing out or leaving the page also ends it. A call nobody is on ends by itself: after ten minutes without a sound from either side, and every two hours, it asks "Still there?" and ends a minute later if nobody answers.</p>
    </details>
  </div>
</aside>`);
  // Its two places are its own: the row at the top of the main column that
  // holds the pill, and the call's sound, which plays from the panel.
  $("audioCallPanel").insertAdjacentHTML("beforeend", `<audio class="hidden" id="audioCallRemote" autoplay playsinline></audio>`);
  // The row goes first in the main column, after a Meeting's pill row (meetingpanel.js loads earlier) as it always did.
  const barHost = Object.assign(document.createElement("div"), { id: "audioCallBarHost", className: "hidden" });
  if ($("meetingBarHost")) $("meetingBarHost").after(barHost); else document.querySelector(".main").prepend(barHost);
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
    // The pill names them as people know them: the full name, else @name. A
    // call into a Meeting names the caller in its own line.
    put($("audioCallStripPeer"), model.about === false ? "" : fullName || handle || "Audio call");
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
    attr($("audioCallAccept"), "title", model.words.acceptTitle || acceptName);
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
    paintShare(model.screen);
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
    // Call information speaks of a call between two: a call into a Meeting has none (meetingcall.js).
    shown($("audioCallAbout"), model.about !== false);
    put($("audioCallDirect"), model.relay ? "" : model.connectivity);
    put($("audioCallConnectivity"), model.relay ? model.connectivity : "");
    place(panel, model);
  }

  // Share screen, Stop sharing, or whose screen is on; what is shared, in words, in the panel and the pill.
  function paintShare(screen) {
    const share = $("audioCallShare");
    shown(share, !!screen?.shown);
    put($("audioCallScreen"), screen?.text || "");
    if (!screen) return;
    share.disabled = screen.disabled;
    attr(share, "aria-pressed", String(screen.sharing));
    attr(share, "aria-label", screen.name);
    attr(share, "title", screen.title);
    put($("audioCallShareCaption"), screen.caption);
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
    // Each move also says whether it is over the panel: the panel opens under
    // the pointer that pressed Call, and one that is gone before the browser
    // has drawn it never entered, so no pointerleave comes.
    let at = null;
    for (const type of ["pointermove", "pointerdown"]) document.addEventListener(type, event => {
      at = [event.clientX, event.clientY];
      const over = panel.contains(event.target);
      if (over !== pointer) { pointer = over; tell(); }
    }, { capture: true, passive: true });
    // Gone from the page: a mouse out of the window, or a finger lifted, which
    // leaves before its click opens the panel where it stood.
    document.documentElement.addEventListener("pointerleave", () => { at = null; pointer = false; tell(); });
    recheck = () => queueMicrotask(() => {
      const box = visible(panel) ? panel.getBoundingClientRect() : null;
      pointer = !!box && !!at && at[0] >= box.left && at[0] < box.right && at[1] >= box.top && at[1] < box.bottom;
      focused = !!box && panel.contains(document.activeElement);
      tell();
    });
  }
  return { paint, focus, trace, onHold };
})();
