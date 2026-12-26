"use strict";
// Speech text (docs/using-loca.md "Talking in a room"): the pure functions
// between a chat message and a voice. Nothing here touches a speaker, the
// DOM or the network, so each one is checked with plain values:
//   speechPlainText  what of a message is read aloud, and what is left out
//   speechLang       which language a message is written in
//   speechSentences  the pieces a long text is spoken in
// Reading aloud is a layer over chat: these never change what is stored.

// The few words a reader hears in place of what is not read.
const SPEECH_WORDS = {
  tr: { code: "kod bloğu, sohbette", link: "bağlantı", more: "Devamı sohbette." },
  en: { code: "code block, in chat", link: "link", more: "More in chat." },
};
const SPEECH_MAX_CHARS = 600;
// About ten seconds of speech: a browser's online voice can go silent some
// fifteen seconds into one utterance.
const SPEECH_SENTENCE_MAX = 160;

// A word with one of these letters counts for Turkish (ö, ü and ç are other
// languages' too, so a letter is a vote, not a verdict), as does one of the
// commonest Turkish words; the commonest English words count for English.
const SPEECH_TR_LETTERS = /[çğıöşü]/;
const SPEECH_TR_WORDS = new Set(("bir bu şu ve ile için ama da de mi mı mu mü değil var yok ne nasıl neden evet hayır " +
  "tamam olarak gibi daha çok en ben sen biz siz o onlar bunu şunu burada şimdi sonra önce lütfen merhaba selam " +
  "oldu olur yapıldı bitti hazır bakar bak durum").split(" "));
const SPEECH_EN_WORDS = new Set(("the a an and or but is are was were be been to of in on at for with from by this that " +
  "these those it its i you we they he she not no yes do does did can could will would should have has had what " +
  "how why when where please done ready here now then").split(" "));

/// "tr", "en" or "" (cannot tell): the language `text` is written in, by
/// which of the two has more of its words in it. A Turkish name in an English
/// sentence does not make the sentence Turkish.
function speechLang(text) {
  // Lower-cased the Turkish way an English "I" would become "ı" and vote
  // for Turkish: "If I can", "CI", "API".
  const words = String(text || "").slice(0, 4000).replace(/I/g, "i").toLocaleLowerCase("tr").match(/[a-zçğıöşü']+/g) || [];
  let tr = 0, en = 0;
  for (const word of words) {
    if (SPEECH_TR_WORDS.has(word) || SPEECH_TR_LETTERS.test(word)) tr += 1;
    else if (SPEECH_EN_WORDS.has(word)) en += 1;
  }
  if (tr === en) return "";
  return tr > en ? "tr" : "en";
}

// Stands for "a code block was here" until the language is known.
const SPEECH_CODE_MARK = "\u0001";

// The prose lines of a message. Fenced code (``` or ~~~, of any length, also
// left open), indented code, table rows and quotations are not prose: a code
// block leaves one line saying so, the others leave nothing. A table row is
// a line that begins with a pipe, or one that stands with a `---|---` line:
// a sentence that merely has pipes in it ("a | b | c") is prose.
function speechProseLines(source) {
  const all = source.split("\n");
  const separator = line => /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)+\|?\s*$/.test(line);
  const piped = line => line.replace(/`[^`\n]*`/g, "").includes("|");
  const table = new Set();
  all.forEach((line, at) => {
    if (!separator(line)) return;
    table.add(at);
    if (at > 0 && piped(all[at - 1])) table.add(at - 1);
    for (let row = at + 1; row < all.length && all[row].trim() && piped(all[row]); row += 1) table.add(row);
  });
  const lines = [];
  // inList: under a list item, where an indented line continues the item.
  let fence = null, blank = true, inCode = false, inList = false, at = -1;
  for (const line of all) {
    at += 1;
    const mark = line.match(/^\s*(`{3,}|~{3,})(.*)$/);
    if (fence) {
      if (mark && mark[1][0] === fence[0] && mark[1].length >= fence.length && !mark[2].trim()) fence = null;
      continue;
    }
    if (mark) {
      lines.push(`${SPEECH_CODE_MARK}.`);
      // A fence opened and closed on one line is a whole block.
      if (!mark[2].includes(mark[1])) fence = mark[1];
      blank = false; inCode = false;
      continue;
    }
    if (!line.trim()) { blank = true; inCode = false; lines.push(""); continue; }
    const indented = /^(\t| {4,})\S/.test(line);
    if (indented && !inList && (blank || inCode)) {
      if (!inCode) lines.push(`${SPEECH_CODE_MARK}.`);
      inCode = true;
      continue;
    }
    if (/^\s*([-*+]|\d+[.)])\s+/.test(line)) inList = true;
    else if (!indented) inList = false;
    blank = false; inCode = false;
    if (/^\s*>/.test(line) || /^\s*\|/.test(line) || table.has(at)) continue;
    lines.push(line);
  }
  return lines;
}

/// What of a chat message is read aloud. Code blocks are named, not read;
/// tables and quotations are left out; a bare link is called a link and a
/// named one read by its name; marks, tags and emoji are dropped; and a long
/// message stops at a sentence end near `max` characters with "more in
/// chat". Returns {text, lang, detected, truncated}: `detected` is "" when
/// the language could not be told, and `lang` is then only the language of
/// the few words this function adds; with `bare` it adds none, and code and
/// links leave nothing.
/// The punctuation that ends a link's text and is read, not part of it.
/// A loop: `[.,…]+$` backtracks over a long run. Kept here, not shared with
/// chat.js `withoutTrailingPunctuation`, because this file stays
/// self-contained (pure, tested without the rest of the page).
function speechLinkTail(url) {
  let end = url.length;
  while (end > 0 && ".,;:!?)]".includes(url[end - 1])) end--;
  return url.slice(end);
}

function speechPlainText(markdown, options = {}) {
  const max = options.max || SPEECH_MAX_CHARS;
  const whole = String(markdown || "").split(SPEECH_CODE_MARK).join(" ");
  // Nothing past a few times the limit can be spoken, and the passes below
  // must not be handed a whole 64 KB message.
  const source = whole.slice(0, max * 4 + 1000);
  let truncated = source.length < whole.length;
  const prose = speechProseLines(source);
  const detected = options.lang || speechLang(prose.join(" "));
  const lang = detected || "en";
  const words = options.bare ? { code: "", link: "", more: "" } : SPEECH_WORDS[lang] || SPEECH_WORDS.en;
  let text = prose.join("\n")
    .split(SPEECH_CODE_MARK).join(words.code)
    .replace(/!\[[^\]\n]*\]\([^)\n]*\)/g, " ")
    .replace(/\[([^\]\n]+)\]\([^)\n]*\)/g, "$1")
    .replace(/(?:https?:\/\/|www\.)[^\s<>]+/g, url => ` ${words.link}${speechLinkTail(url)} `)
    // Tags a message may really carry; "Option<T>" is not one.
    .replace(/<\/?(?:a|b|blockquote|br|code|details|div|em|h[1-6]|hr|i|img|kbd|li|ol|p|pre|script|span|strong|style|sub|summary|sup|table|tbody|td|th|thead|tr|u|ul)(?:\s[^<>\n]{0,200})?\/?>/gi, " ")
    .replace(/`([^`\n]*)`/g, "$1")
    .replace(/^\s{0,3}#{1,6}\s+/gm, "")
    .replace(/^\s*([-*+]|\d+[.)])\s+/gm, "")
    .replace(/(\*\*|~~|\*)(?=\S)([^\n]*?\S)\1/g, "$2")
    // An underscore marks emphasis only around a word, never inside one.
    .replace(/(?<![\p{L}\p{N}])(__|_)(?=\S)([^\n]*?\S)\1(?![\p{L}\p{N}])/gu, "$2")
    .replace(/(^|\s)@([\p{L}\p{N}][\p{L}\p{N}._-]*)/gu, "$1$2")
    .replace(/[\p{Extended_Pictographic}\u{FE0F}\u{200D}]/gu, " ")
    .replace(/\s*\n+\s*/g, ". ")
    .replace(/\s+/g, " ")
    .replace(/\s+([.,;:!?)])/g, "$1")
    .replace(/(\.\s*){2,}/g, ". ")
    .replace(/([!?:;,])\s*\./g, "$1")
    .replace(/^[\s.]+(?!\S)|^\.\s+/, "")
    .trim();
  if (text.length > max) {
    const head = text.slice(0, max);
    const stop = Math.max(head.lastIndexOf(". "), head.lastIndexOf("? "), head.lastIndexOf("! "));
    text = stop > max / 2 ? head.slice(0, stop + 1) : head.replace(/\s+\S*$/, "") + "…";
    truncated = true;
  }
  if (truncated) text = `${text} ${words.more}`.trim();
  return { text, lang, detected, truncated };
}

/// The pieces a text is spoken in: whole sentences, as many as fit in `max`
/// characters each (every piece is a separate request to the voice, so
/// fewer is smoother), and a sentence longer than that cut at a comma or a
/// space. A sentence ends at its mark only where a space or the end follows,
/// so "0.25.0" and "notes.md" stay whole. `each`: a piece for every sentence,
/// where the voice should begin as early as it can.
function speechSentences(text, max = SPEECH_SENTENCE_MAX, each = false) {
  const sentences = [];
  for (const sentence of String(text || "").match(/\S[\s\S]*?(?:[.!?…]+(?=\s|$)|$)/g) || []) {
    let rest = sentence.trim();
    while (rest.length > max) {
      const head = rest.slice(0, max);
      const cut = Math.max(head.lastIndexOf(", "), head.lastIndexOf(" "));
      const at = cut > max / 2 ? cut + 1 : max;
      sentences.push(rest.slice(0, at).trim());
      rest = rest.slice(at).trim();
    }
    if (rest) sentences.push(rest);
  }
  const pieces = [];
  for (const sentence of sentences) {
    const last = pieces.length - 1;
    if (!each && last >= 0 && pieces[last].length + 1 + sentence.length <= max) pieces[last] += " " + sentence;
    else pieces.push(sentence);
  }
  return pieces;
}
