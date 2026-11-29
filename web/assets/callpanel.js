"use strict";
// The audio call panel's look (web/index.html #audioCallPanel): paint() puts
// on the page what audiocall.js describe() says, and nothing here knows how a
// call works. It is the only code that touches the panel: where it stands
// (the right column, or the strip above the chat), what it shows, and where
// focus goes after a press. audiocall.css draws both forms from the panel's
// data-stage and classes. A design pass changes this file, the markup and
// audiocall.css.
const callPanel = (() => {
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
    const { word } = callSignals.meter(history.at(-1));
    if (meter.getAttribute("aria-valuetext") !== word) {
      meter.setAttribute("aria-valuetext", word);
      meter.setAttribute("aria-valuenow", String({ silent: 0, quiet: 30, sound: 100 }[word]));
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
    shown(panel, model.shown);
    shown(host, model.shown && model.minimized);
    panel.classList.toggle("minimized", model.minimized);
    document.body.classList.toggle("audio-call-open", model.shown && !model.minimized);
    const parent = model.minimized ? host : document.body;
    if (panel.parentElement === parent) return;
    const focused = panel.contains(document.activeElement) ? document.activeElement : null;
    parent.appendChild(panel);
    if (visible(focused)) focused.focus();
  }

  function paint(model) {
    const launch = $("audioCallBtn");
    launch.classList.toggle("hidden", !model.launch.shown);
    launch.disabled = model.launch.disabled;
    launch.classList.toggle("on", model.launch.on);
    attr(launch, "aria-label", model.launch.name);
    attr(launch, "title", model.launch.title);
    const panel = $("audioCallPanel");
    attr(panel, "data-stage", model.stage);
    panel.classList.toggle("asking", model.asking);

    // The two faces. Bars only while connected and for a side whose level
    // the browser reports (null: unknown); muted, your bars give way to the
    // word.
    const { me, them, levels } = model;
    const mine = levels && Array.isArray(levels.mine) ? levels.mine : null;
    const theirs = levels && Array.isArray(levels.theirs) ? levels.theirs : null;
    paintFace($("audioCallMine"), me, mine);
    paintFace($("audioCallTheirs"), them, theirs);
    $("audioCallMine").classList.toggle("muted", model.muted);
    shown($("audioCallMuted"), model.muted);
    const handle = them.name ? `@${them.name}` : "";
    const fullName = them.card?.full_name || "";
    put($("audioCallFullName"), fullName);
    shown($("audioCallFullName"), !!fullName);
    put($("audioCallPeer"), handle);
    $("audioCallPeer").classList.toggle("alone", !fullName);
    put($("audioCallStripPeer"), handle || "Audio call");
    for (const [id, history] of [["audioCallMineBars", mine], ["audioCallTheirsBars", theirs], ["audioCallStripBars", theirs]]) {
      shown($(id), !!history);
      if (history) paintBars($(id), history);
    }
    const theirSound = handle ? `${handle}'s sound` : "Their sound";
    attr($("audioCallTheirsBars"), "aria-label", theirSound);
    attr($("audioCallStripBars"), "aria-label", theirSound);

    $("audioCallDot").classList.toggle("on", model.live);
    put($("audioCallStatus"), model.status);
    put($("audioCallElapsed"), model.elapsed ? `· ${model.elapsed}` : "");
    // A live region that is always there, empty when all is well: only its
    // text changes, so a new sentence is announced.
    put($("audioCallWarning"), model.warnings.join(" "));

    shown($("audioCallStill"), model.asking);
    shown($("audioCallPlay"), model.play);
    shown($("audioCallDismiss"), model.dismiss);
    shown($("audioCallAsks"), model.asking || model.play || model.dismiss);
    shown($("audioCallAccept"), model.accept);
    $("audioCallAccept").disabled = !model.acceptable;
    shown($("audioCallReject"), model.reject);
    shown($("audioCallEnd"), model.end);
    $("audioCallEnd").disabled = !model.endable;
    const mute = $("audioCallMute");
    shown(mute, model.mute);
    const muteLabel = model.muted ? "Unmute microphone" : "Mute microphone";
    attr(mute, "aria-label", muteLabel);
    attr(mute, "title", muteLabel);
    attr(mute, "aria-pressed", String(model.muted));

    // What is wrong stays in view; the rest is one click away.
    put($("audioCallSupport"), model.support);
    put($("audioCallDirect"), model.relay ? "" : model.connectivity);
    put($("audioCallConnectivity"), model.relay ? model.connectivity : "");
    place(panel, model);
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
  return { paint, focus };
})();
