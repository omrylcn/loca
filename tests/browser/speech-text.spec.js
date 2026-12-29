const { test, expect } = require("./support/suite")(__filename);

// speech-text.js is pure: these check values, with no voice and no microphone.
test.beforeEach(async ({ page }) => { await page.goto("/"); });

test("what is read aloud leaves out code, tables and quotations and names a link", async ({ page }) => {
  const spoken = await page.evaluate(() => speechPlainText([
    "## Durum", "Kapı **yeşil**, `cargo test` geçti.", "", "```rust", "fn main() {}", "```", "",
    "| a | b |", "|---|---|", "> alıntı", "- bir", "- iki",
    "@omnelo-dev bak: https://example.com/x?y=1 ve [notlar](https://example.com/n) 🙂",
  ].join("\n")));
  expect(spoken).toEqual({
    text: "Durum. Kapı yeşil, cargo test geçti. kod bloğu, sohbette. bir. iki. omnelo-dev bak: bağlantı ve notlar",
    lang: "tr", detected: "tr", truncated: false,
  });
  // An unclosed code fence hides everything after it, never reads it.
  expect(await page.evaluate(() => speechPlainText("Run this:\n```\nrm -rf /").text)).toBe("Run this: code block, in chat.");
  // Every way a message carries code or markup, and what is heard of it.
  expect(await page.evaluate(() => [
    "Önce:\n~~~\nrm -rf /\n~~~\nok",
    "Run:\n\n    cargo test --all\n\nthen say so",
    "A\n````\n```\nlet secret=1\n```\n````\nB",
    "See <b>this</b> now",
    "Results\na | b | c\n---|---|---\n1 | 2 | 3\nDone here.",
    "Docs (see https://example.com/a). Next sentence. Also www.example.com/x/y, ok",
    "file_a and file_b, _really_ and __very__ *much* **so** ~~gone~~",
    "- one\n    - nested item\n- two",
    "Run `cat x | grep y | wc -l` to count the lines. Then send it.",
    "Choose red | green | blue",
    "1. Build.\n\n    Then run the gate.\n\n2. Push.",
    "Return Option<T> and <b>bold</b>",
    "| x | y |\n|---|---|\n| 1 | 2 |\nafter",
  ].map(text => speechPlainText(text).text))).toEqual([
    "Önce: kod bloğu, sohbette. ok",
    "Run: code block, in chat. then say so",
    "A. code block, in chat. B",
    "See this now",
    "Results. Done here.",
    "Docs (see link). Next sentence. Also link, ok",
    "file_a and file_b, really and very much so gone",
    "one. nested item. two",
    "Run cat x | grep y | wc -l to count the lines. Then send it.",
    "Choose red | green | blue",
    "Build. Then run the gate. Push.",
    "Return Option<T> and bold",
    "after",
  ]);
  // A message far past the limit is cut before it is worked on.
  const started = Date.now();
  const huge = await page.evaluate(() => speechPlainText("_a ".repeat(21000), { max: 2000 }));
  expect(huge.truncated).toBe(true);
  expect(huge.text.endsWith("More in chat.")).toBe(true);
  expect(Date.now() - started).toBeLessThan(1500);
});

test("a message's language is told from its letters and commonest words, or not at all", async ({ page }) => {
  expect(await page.evaluate(() => [
    "Sürüm hazır", "tamam bitti", "The gate is green", "ok", "v0.25.0", "",
    // A Turkish name, or a letter Turkish shares with German, is one vote.
    "Ömer, the gate is green and the release is done.", "The über build für tests is done",
    // An English capital I is not a Turkish dotless one.
    "If I can", "Fixed the CI, API and UI",
  ].map(text => speechLang(text)))).toEqual(["tr", "tr", "en", "", "", "", "en", "en", "en", "en"]);
  // Code does not decide the language of the prose around it.
  expect(await page.evaluate(() => speechPlainText("Bitti.\n```\nthe and of to in is are was\n```").detected)).toBe("tr");
  expect(await page.evaluate(() => speechPlainText("release 12").detected)).toBe("");
});

test("a long message stops at a sentence end and says where the rest is; it is spoken in pieces of whole sentences", async ({ page }) => {
  const result = await page.evaluate(() => {
    const long = Array.from({ length: 60 }, (_, i) => `Sentence number ${i + 1} is here.`).join(" ");
    const cut = speechPlainText(long, { max: 300 });
    return { cut, pieces: speechSentences("Loca 0.25.0 is out! See docs/notes.md? Evet… Son.", 25),
      whole: speechSentences("Loca 0.25.0 is out! See docs/notes.md? Evet… Son."),
      bounded: speechSentences("word ".repeat(400)).every(piece => piece.length <= 160),
      none: speechSentences("") };
  });
  expect(result.cut.truncated).toBe(true);
  expect(result.cut.text.length).toBeLessThanOrEqual(300 + " More in chat.".length);
  expect(result.cut.text).toMatch(/is here\. More in chat\.$/);
  expect(result.pieces).toEqual(["Loca 0.25.0 is out!", "See docs/notes.md? Evet…", "Son."]);
  expect(result.whole).toEqual(["Loca 0.25.0 is out! See docs/notes.md? Evet… Son."]);
  expect(result.bounded).toBe(true);
  expect(result.none).toEqual([]);
});

// A link is read as "link" and its trailing punctuation kept. The trim is a
// loop: a regex trim backtracks over a long run. speechPlainText caps its
// input at a few times its limit, so this is tested on the trim itself.
test("a link's trailing punctuation is found in linear time", async ({ page }) => {
  const result = await page.evaluate(() => {
    const url = "https://example.com/" + ".".repeat(64 * 1024) + "x";
    const start = performance.now();
    const tail = speechLinkTail(url);
    return { ms: performance.now() - start, tail, short: speechLinkTail("https://example.com/a)."), spoken: speechPlainText("See https://example.com/a). Next").text };
  });
  expect(result.ms).toBeLessThan(100);
  expect(result.tail).toBe("");
  expect(result.short).toBe(").");
  expect(result.spoken).toBe("See link). Next");
});
