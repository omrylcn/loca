"use strict";
// The browser's speech recogniser behind one interface: a run, the words it settles and hears, its errors.
// Voice typing (voice.js) and talking to an agent (talk.js) use it.
// Nothing is captured or sent by Loca: the browser may use its own online
// speech service, which each user of a run discloses before first use.
//
// open(handlers) starts nothing: it builds one run in the language chosen
// for voice typing, with interim results. `handlers`: start(), result({
// finals, interim }) once per browser event (each settled phrase once, as
// trimmed non-empty words, and the words heard but not settled), error(code),
// end(). The run's start(), stop() and abort() are the recogniser's own;
// `graceful` says whether this browser's stop() settles what it was still
// hearing (where it has none, a stop is an abort).
const locaRecognizer = (() => {
  const Recognition = window.SpeechRecognition || window.webkitSpeechRecognition;
  // What the browser said, as a sentence a person can act on.
  const ERRORS = {
    "not-allowed": "Microphone or speech permission was denied. Allow it in browser settings to retry, or type your message.",
    "service-not-allowed": "The browser's speech service is not allowed. You can still type your message.",
    "audio-capture": "No microphone is available. Connect one or type your message.",
    "no-speech": "No speech was detected. Start again when ready.",
    "network": "The browser's speech service could not connect. Try again or type your message.",
    "language-not-supported": "The selected speech language is unavailable. Choose another language or type your message.",
  };
  // The language voice typing listens in: its own setting, else the browser's.
  function language() {
    return $("voiceLanguage")?.value || navigator.language || "en-US";
  }
  function open(handlers) {
    const recognition = new Recognition();
    recognition.lang = language();
    recognition.continuous = true;
    recognition.interimResults = true;
    const settled = new Set();
    recognition.onstart = () => handlers.start?.();
    recognition.onresult = event => {
      const finals = [];
      let interim = "";
      for (let i = event.resultIndex; i < event.results.length; i++) {
        const result = event.results[i];
        if (!result.isFinal) { interim += String(result[0]?.transcript || ""); continue; }
        if (settled.has(i)) continue;
        settled.add(i);
        const words = String(result[0]?.transcript || "").trim();
        if (words) finals.push(words);
      }
      handlers.result?.({ finals, interim: interim.trim() });
    };
    recognition.onerror = event => handlers.error?.(event.error);
    recognition.onend = () => handlers.end?.();
    return {
      graceful: typeof recognition.stop === "function",
      start: () => recognition.start(),
      stop: () => recognition.stop(),
      // An abort that throws has nothing left to stop.
      abort: () => { try { recognition.abort(); } catch {} },
    };
  }
  return {
    secure: !!window.isSecureContext,
    present: !!Recognition,
    language,
    open,
    errorText: code => ERRORS[code] || "",
  };
})();
