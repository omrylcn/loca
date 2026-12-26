"use strict";
// The sounds of an audio call (docs/using-loca.md "Audio calls in a
// Birebir"): a table of tones and one player. audiocall.js names a tone; this
// plays it through sounds.js's audio context, at the volume of the person's
// Sounds settings, and not at all when they turned Loca's sounds off. Tests
// read window.__soundLog when they put one there. And how a ringing call is
// noticed beyond the panel (follow, ask, seenOrLeft): audiocall.js hands it
// the call on every render. A call nobody hears is a missed call: while it
// rings both sides hear it, the callee a ring and the caller a quieter
// ringback, and the tab's title says who is calling until the ringing ends.
const callTones = (() => {
  // A note: [start s, frequency Hz, length s, gain]. A bell note strikes in
  // 5 ms and dies away exponentially; each carries a partial an octave up,
  // a fifth as loud and dying twice as fast, which is what makes a sine
  // sound like a bell. Other tones fade in and out over `fade` seconds.
  const bell = notes => notes.flatMap(([at, freq]) => [[at, freq, 0.9, 0.45], [at, freq * 2, 0.45, 0.09]]);
  const TONES = {
    // The person called: E minor rising, E5 G5 B5 E6, 0.18 s apart, every
    // 3 s (measured from the reference ring the owner chose).
    // A call is meant to be noticed: its tones play at twice the level of a
    // message sound (which is set for something heard many times an hour).
    ring: { volume: 2, bell: true, notes: bell([[0, 659.25], [0.18, 783.99], [0.36, 987.77], [0.54, 1318.51]]) },
    // The caller: one long tone, a second and a half in every three. 450 Hz
    // alone is close to silent on a laptop's speakers, so it carries a
    // partial an octave up that small speakers do play.
    ringback: { volume: 1.5, fade: 0.03, notes: [[0, 450, 1.5, 0.5], [0, 900, 1.5, 0.2]] },
    // Once on each side: rising when the call connects, falling when it ends.
    connected: { volume: 1, fade: 0.01, notes: [[0, 660, 0.09, 0.6], [0.1, 880, 0.09, 0.6]] },
    ended: { volume: 1, fade: 0.01, notes: [[0, 660, 0.11, 0.6], [0.12, 440, 0.11, 0.6]] },
    // The caller, when the call could not ring at all (nobody there, or
    // they are in another call): three short beeps, so pressing Call is
    // never answered by silence.
    // A meeting started in a loca of the person's: the connected pair, once,
    // softer than a message sound. A start rings nobody (meeting.js decides when).
    meeting: { volume: 0.6, fade: 0.02, notes: [[0, 660, 0.12, 0.5], [0.14, 880, 0.16, 0.5]] },
    // A meeting's transcript turned on (or resumed): three rising notes, unlike any other, for everyone seated (meetingtext.js).
    transcript: { volume: 0.8, fade: 0.01, notes: [[0, 784, 0.1, 0.5], [0.13, 988, 0.1, 0.5], [0.26, 1319, 0.18, 0.5]] },
    unreachable: { volume: 1.5, fade: 0.02, notes: [0, 0.4, 0.8].flatMap(at => [[at, 480, 0.25, 0.5], [at, 960, 0.25, 0.2]]) },
  };

  // A ring asks for an answer (an incoming call, "Still there?" of a call or a Meeting): it brings the page out
  // from under a shared screen in full size, once.
  function play(name) {
    if (name === "ring") screenView.makeRoom();
    sound(name);
  }
  function sound(name) {
    const tone = TONES[name];
    if (!tone) return;
    if (Array.isArray(window.__soundLog)) window.__soundLog.push({ kind: name, at: Date.now() });
    if (typeof soundAudio !== "function" || soundPrefs.sound !== "on") return;
    const context = soundAudio();
    if (!context) return;
    try {
      const out = context.createGain();
      out.gain.value = (SOUND_VOLUME_GAIN[soundPrefs.sound_volume] || SOUND_VOLUME_GAIN.medium) * tone.volume;
      out.connect(context.destination);
      const start = context.currentTime + 0.01;
      let last = 0;
      for (const [at, freq, length, gain] of tone.notes) {
        const osc = context.createOscillator(), env = context.createGain();
        const from = start + at, end = from + length;
        osc.type = "sine"; osc.frequency.value = freq;
        env.gain.setValueAtTime(0, from);
        if (tone.bell) {
          env.gain.linearRampToValueAtTime(gain, from + 0.005);
          env.gain.exponentialRampToValueAtTime(gain / 60, end);
          env.gain.linearRampToValueAtTime(0, end + 0.02); // to silence without a click
        } else {
          env.gain.linearRampToValueAtTime(gain, from + tone.fade);
          env.gain.setValueAtTime(gain, end - tone.fade);
          env.gain.linearRampToValueAtTime(0, end);
        }
        osc.connect(env).connect(out);
        osc.start(from); osc.stop(end + 0.03);
        last = Math.max(last, at + length);
      }
      setTimeout(() => { try { out.disconnect(); } catch {} }, (last + 0.2) * 1000);
    } catch {}
  }

  let ringTimer = null, ringKind = "";
  // A tab in the background, or not focused, rings unseen and often unheard
  // (no sound before the tab was used, none with Loca's sounds off): the
  // system announces the call too, when the person's Desktop notifications
  // are on (sounds.js `showDesktop`, which decides it). One notification per
  // call, tagged with it so the person's other tabs replace rather than stack
  // it; it names the caller and nothing else, and goes when the ringing ends,
  // however it ends.
  let notice = null;
  function announce(call) {
    const id = call?.phase === "incoming" ? call.id : null;
    if (notice && notice.id !== id) { try { notice.shown.close(); } catch {} notice = null; }
    if (!id || notice) return;
    const shown = showDesktop(`@${call.peer?.name || "someone"} is calling`,
      { body: call.about || "Loca audio call", tag: `loca-call-${id}`, requireInteraction: true });
    if (!shown) return;
    shown.onclick = () => { try { window.focus(); } catch {} shown.close(); };
    notice = { id, shown };
  }
  // With the switch on and the browser not asked yet (its permission was
  // reset, or Loca Desktop), the permission is asked for only at a call
  // gesture (start or accept), never on load, and after the microphone: a
  // browser shows one prompt at a time, and the microphone's must not wait
  // behind it while the call rings. The call never waits for the answer.
  function ask() {
    if (!desktopSwitchedOn() || !("Notification" in window) || Notification.permission !== "default") return;
    try { Promise.resolve(Notification.requestPermission()).catch(() => {}); } catch {}
  }
  function follow(call) {
    announce(call);
    const kind = call?.phase === "incoming" ? "ring" : call?.phase === "ringing" ? "ringback" : "";
    if (kind === ringKind) return;
    clearInterval(ringTimer); ringTimer = null;
    if (ringKind === "ring") document.title = "loca";
    ringKind = kind;
    if (!kind) return;
    play(kind);
    ringTimer = setInterval(() => sound(kind), 3000);
    if (kind === "ring") document.title = `📞 @${call.peer?.name || "someone"} is calling`;
  }
  // A ring that began in view is announced when the tab is left; coming back
  // to the tab, where the incoming panel is, takes the notification away
  // (it comes again only if the tab is left again while it rings).
  function seenOrLeft(call) {
    if (!desktopInFront()) { announce(call); return; }
    if (notice) { try { notice.shown.close(); } catch {} notice = null; }
  }
  return { play, follow, ask, seenOrLeft };
})();
