"use strict";
// A shared screen on the page: asking the browser for one, and the stage above the conversation that shows it.
// A Birebir call (callscreen.js) and a Meeting use the same stage; each decides who shares and sends the
// picture itself, this file only asks and draws (screenview.css).
//   supported  this browser can share (phones cannot; watching works everywhere)
//   pick       the browser's own chooser: a video track, null when the person cancels, an error when it could not
//   put        a picked track on a connection's sender, sent as every shared screen is (tune)
//   tune       holds a connection to how it sends: again wherever it has just connected
//   show       the stage: { stream, whose, name, mine, onStop, seen, paused }; called again with the same stream and
//              the same person (whose, an id) it only updates; content, an element, stands there instead of a stream
//              (an agent's view, meetingstage.js), and everyone has the stop button; seen false keeps it, with its last picture, out of
//              view (the person is elsewhere in Loca); paused says the picture stands still because this person's
//              line is slow
//   inView     whether the stage's picture is what the person sees, with nothing lying over it
//   makeRoom   leaves full screen: a ring or a question needs an answer it would hide (calltones.js)
//   hide       takes the stage away
//   FAILED     what a share that could not be made says
const screenView = (() => {
  const FAILED = "Your screen could not be shared. Check that the browser and the system allow it.";
  // Text stays sharp well below this rate, and in a Meeting everyone's line carries it once. The voices go first.
  const SENT = { video: { maxBitrate: 2_500_000, maxFramerate: 15, priority: "very-low" }, audio: { priority: "high" } };
  // A window full of text: sharp rather than smooth, and light enough for a call beside it.
  const WANTED = { video: { width: { max: 1920 }, height: { max: 1080 }, frameRate: { max: 15 } }, audio: false, surfaceSwitching: "include" };
  const icon = path => `<svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${path}</svg>`;
  const LARGER = icon('<path d="M8 3H3v5M16 3h5v5M8 21H3v-5M16 21h5v-5"/>');
  const SMALLER = icon('<path d="M3 8h5V3M21 8h-5V3M3 16h5v5M21 16h-5v5"/>');
  const SCREEN = icon('<rect x="2" y="4" width="20" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>');
  let stage = null, shown = null;

  const supported = () => !!window.isSecureContext && !!navigator.mediaDevices?.getDisplayMedia;
  // Called straight from the press: a browser opens its chooser only then.
  async function pick() {
    let stream;
    try { stream = await navigator.mediaDevices.getDisplayMedia(WANTED); } catch (error) {
      // Cancel and "the system does not allow it" (macOS) have one name; the words tell them apart.
      if (error?.name === "NotAllowedError" && !/system/i.test(error.message || "")) return null;
      throw error;
    }
    const [track] = stream.getVideoTracks();
    // Never the tab's sound, even where a browser adds it.
    for (const other of stream.getTracks()) if (other !== track) other.stop();
    if (!track) return null;
    track.contentHint = "detail";
    return track;
  }

  async function put(pc, sender, track) {
    await sender.replaceTrack(track);
    tune(pc);
  }
  // Refused, the screen is shared all the same, by the browser's own estimate of the network. A connection that is
  // still being answered can have nothing to hold yet (no encodings), so whoever shares calls this once it is up.
  function tune(pc) {
    for (const sender of pc.getSenders()) {
      const how = SENT[sender.track?.kind], wanted = how && sender.getParameters();
      if (!wanted?.encodings?.length) continue;
      for (const encoding of wanted.encodings) Object.assign(encoding, how);
      sender.setParameters(wanted).catch(error => console.warn("screen sharing: the browser kept its own sending settings", error));
    }
  }

  // Before the conversation, under whatever stands at the top of the loca.
  function build() {
    stage = Object.assign(document.createElement("section"), { id: "screenStage", className: "screenstage" });
    stage.setAttribute("aria-label", "Shared screen");
    stage.innerHTML = `<div class="screenstage-picture"><video id="screenStageVideo" muted autoplay playsinline></video>`
      + `<p class="screenstage-wait">Waiting for the picture…</p><p class="screenstage-paused" id="screenStagePaused" role="status"></p></div>`
      + `<div class="screenstage-bar"><span class="screenstage-mark">${SCREEN}</span><p class="screenstage-who" id="screenStageWho" role="status"></p>`
      + `<button type="button" class="btn screenstage-full" id="screenStageFull"></button>`
      + `<button type="button" class="btn screenstage-stop" id="screenStageStop">Stop sharing</button></div>`;
    $("pinnedBar").before(stage);
    const video = $("screenStageVideo");
    video.muted = true; // the attribute alone does not mute an element made by script
    for (const kind of ["loadeddata", "resize"]) video.addEventListener(kind, () => {
      if (!stage || !video.videoWidth) return;
      stage.classList.add("arrived");
      stage.style.setProperty("--shape", `${video.videoWidth} / ${video.videoHeight}`);
    });
    video.addEventListener("dblclick", enlarge);
    $("screenStageFull").addEventListener("click", enlarge);
    $("screenStageStop").addEventListener("click", () => shown?.onStop?.());
  }
  const enlarged = () => !!stage && document.fullscreenElement === stage;
  function enlarge() {
    if (!stage || shown?.mine) return;
    const refused = () => stage?.classList.add("nofull"); // the browser allows no full screen here: the button goes
    if (enlarged()) document.exitFullscreen().catch(refused);
    else if (stage.requestFullscreen) stage.requestFullscreen().catch(refused);
    else if (shown.stream && $("screenStageVideo").webkitEnterFullscreen) $("screenStageVideo").webkitEnterFullscreen(); // iPhone: the video alone
    else refused();
  }
  function makeRoom() {
    const video = $("screenStageVideo");
    if (enlarged()) document.exitFullscreen().catch(error => console.warn("screen sharing: full screen stayed", error));
    else if (video?.webkitDisplayingFullscreen) video.webkitExitFullscreen(); // iPhone: the video alone
  }
  function label() {
    const button = stage && $("screenStageFull");
    if (!button) return;
    const words = enlarged() ? "Exit full screen" : "Full screen";
    button.innerHTML = `${enlarged() ? SMALLER : LARGER}<span>${words}</span>`;
  }
  document.addEventListener("fullscreenchange", label);

  // The words of the stop button, and an agent's view in the picture's place.
  function fill(content) {
    const video = $("screenStageVideo"), old = stage.querySelector(".agentview");
    stage.classList.toggle("view", !!content);
    const words = content ? "Take the screen back" : "Stop sharing", button = $("screenStageStop");
    if (button.textContent !== words) button.textContent = words;
    if (old === content) return;
    old?.remove();
    stage.classList.remove("nofull");
    if (content) { video.srcObject = null; video.after(content); }
  }
  function show({ stream = null, content = null, whose = "", name = "", mine = false, onStop = null, seen = true, paused = false }) {
    if (!stage) build();
    const before = shown;
    shown = { stream, whose, name, mine, onStop };
    fill(content);
    stage.classList.toggle("hidden", !seen);
    stage.classList.toggle("paused", paused);
    const still = $("screenStagePaused"), why = paused ? "Paused: your connection is slow" : "";
    if (still.textContent !== why) still.textContent = why;
    if (before?.name !== name || before?.mine !== mine) {
      stage.classList.toggle("mine", mine);
      const who = $("screenStageWho");
      if (mine) who.textContent = "You are sharing your screen";
      else {
        const person = Object.assign(document.createElement("bdi"), { textContent: name || "Someone" });
        who.replaceChildren(person, "'s screen");
      }
      label();
    }
    // A Meeting's screens all come on one line: the last person's picture never stands under the next one's name
    // (one who only changed their name keeps theirs).
    if (content || (before?.stream === stream && (mine || before.whose === whose))) return;
    const video = $("screenStageVideo");
    stage.classList.remove("arrived");
    video.srcObject = null;
    video.srcObject = stream;
    // Muted, it may always play; where the browser still wants a press, its own play button is there for one.
    Promise.resolve(video.play()).catch(error => { video.controls = error?.name === "NotAllowedError"; });
  }
  function inView() {
    const box = stage?.getBoundingClientRect();
    return !!box?.width && stage.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
  }
  function hide() {
    if (!stage) return;
    const old = stage, focused = old.contains(document.activeElement);
    if (enlarged()) document.exitFullscreen().catch(() => old.classList.add("nofull"));
    stage = null; shown = null;
    old.querySelector("video").srcObject = null;
    old.remove();
    // To the message box, but not where that opens a keyboard over the conversation.
    if (focused && $("msg").getClientRects().length && !matchMedia("(pointer: coarse)").matches) $("msg").focus();
  }
  return { supported, pick, put, tune, show, inView, makeRoom, hide, FAILED };
})();
