// The page reads mentions with the server's grammar. docs/mention-cases.json
// pins it for the server (crates/server/src/hub.rs `mentioned_names`), the
// agent kit (skill/agent-room/listen_addressing.py) and the page
// (web/assets/socket.js `mentionSpans`), so none of the three can change it
// alone.
const fs = require("node:fs");
const path = require("node:path");
const { test, expect } = require("./support/suite")(__filename);

const ROOT = path.join(__dirname, "..", "..");
const CASES = JSON.parse(fs.readFileSync(path.join(ROOT, "docs/mention-cases.json"), "utf8")).cases;

test("the page reads the shared mention cases as the server does", async ({ page }) => {
  await page.goto("/");
  const names = await page.evaluate((cases) => cases.map((c) => mentionedNames(c.text)), CASES);
  expect(names).toEqual(CASES.map((c) => c.names));
});

// Unread mention counts, the desktop notification and the mention sound all
// ask isMentionOfMe; it must call bob only by his whole name.
test("a message calls me by my whole name in any letter case, or by its target", async ({ page }) => {
  await page.goto("/");
  const calls = await page.evaluate(() => {
    const call = (text, more = {}) => isMentionOfMe({ sender: "ayse", text, ...more }, "bob");
    return {
      longerName: call("@bobby can you look?"),
      dashedName: call("@bob-x is someone else"),
      email: call("write to bob@example.com"),
      exact: call("@bob can you look?"),
      otherCase: call("ok @Bob."),
      inBrackets: call("(@bob) your turn"),
      target: call("no name in the words", { target: "bob" }),
      own: isMentionOfMe({ sender: "bob", text: "@bob note to self" }, "bob"),
    };
  });
  expect(calls).toEqual({
    longerName: false, dashedName: false, email: false,
    exact: true, otherCase: true, inBrackets: true, target: true,
    own: false,
  });
});

// A message may be 64 KiB, and every live message is read here three or four
// times. Each worst run must take linear time: a trailing-punctuation trim
// that backtracked took seconds per call and froze every viewer's tab.
test("the longest runs of @, letters, dots and dashes are read in linear time", async ({ page }) => {
  await page.goto("/");
  const times = await page.evaluate(() => {
    const n = 64 * 1024;
    const inputs = {
      dotsInName: "@a" + ".".repeat(n) + "b",
      dashesInName: "@a" + "-".repeat(n) + "b",
      trailingDots: "@a" + ".".repeat(n),
      trailingDashes: "@a" + "-".repeat(n),
      dotsAndDashes: "@a" + ".-".repeat(n / 2) + "b",
      onlyPunctuation: "@" + ".-".repeat(n / 2),
      ats: "@".repeat(n),
      letters: "@" + "a".repeat(n),
      lettersBeforeAt: "a".repeat(n) + "@bob",
      manyMentions: "@a ".repeat(n / 3),
      emailLike: "a@".repeat(n / 2),
      dotAt: ".@".repeat(n / 2),
      atDot: "@.".repeat(n / 2),
      punctuationRun: "see https://github.com/a/b/pull/1 " + "!".repeat(n) + "x",
      // Markdown links in the same text: an unclosed `[` or `](` must not
      // be searched from every position.
      brackets: "[".repeat(n),
      imageBrackets: "![".repeat(n / 2),
      linkOpeners: "[a](".repeat(n / 4),
    };
    const timed = (read) => {
      const took = {};
      for (const [label, text] of Object.entries(inputs)) {
        const start = performance.now();
        read(text);
        took[label] = Math.round(performance.now() - start);
      }
      return took;
    };
    return {
      mentionedNames: timed((text) => mentionedNames(text)),
      isMentionOfMe: timed((text) => isMentionOfMe({ sender: "ayse", text }, "bob")),
      renderChatMarkdown: timed((text) => renderChatMarkdown(text)),
    };
  });
  console.log(JSON.stringify(times));
  // A backtracking run took seconds. renderChatMarkdown also builds a DOM
  // node per mention (about 50 ms for 21,000 of them), so it gets more room.
  const bound = { mentionedNames: 100, isMentionOfMe: 100, renderChatMarkdown: 400 };
  for (const [reader, took] of Object.entries(times)) {
    for (const [label, ms] of Object.entries(took)) expect(ms, `${reader} on ${label}`).toBeLessThan(bound[reader]);
  }
});

// The @name styling inside a message is the same grammar: an e-mail address
// is no mention, a dotted name is styled whole, a trailing `.` is not.
test("message text styles exactly the mentions the grammar reads", async ({ page }) => {
  await page.goto("/");
  const styled = await page.evaluate(() => {
    const box = document.createElement("div");
    box.innerHTML = renderChatMarkdown("mail bob@example.com, ask @ops.bot. and @Ayşe, then (@Lead)");
    return [...box.querySelectorAll(".mention")].map((el) => [el.textContent, el.classList.contains("leadkeyword")]);
  });
  expect(styled).toEqual([["@ops.bot", false], ["@Ayşe", false], ["@Lead", true]]);
  // Emphasis splits the text the page styles; the server reads the source,
  // where `_a_@bob` is inside a word and `**x**@bob` is not.
  const marked = await page.evaluate(() => ["_a_@bob", "**x**@bob"].map((source) => {
    const box = document.createElement("div");
    box.innerHTML = renderChatMarkdown(source);
    return [...box.querySelectorAll(".mention")].map((el) => el.textContent);
  }));
  expect(marked).toEqual([[], ["@bob"]]);
});
