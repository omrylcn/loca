// Markdown links in chat and in Notes, Wiki and Vault (one renderMarkdown):
// an address may hold one level of balanced parentheses, the address
// whitelist and escaping stay as they are, and finding links takes linear
// time on the worst text a 64 KiB message can hold.
const { test, expect } = require("./support/suite")(__filename);

test.beforeEach(async ({ page }) => { await page.goto("/"); });

// [text, href] of each link, and the visible text, of rendered Markdown.
async function rendered(page, render, source) {
  return page.evaluate(([render, source]) => {
    const box = document.createElement("div");
    box.innerHTML = render === "chat" ? renderChatMarkdown(source) : renderMarkdown(source);
    return {
      links: [...box.querySelectorAll("a")].map((a) => [a.textContent, a.getAttribute("href")]),
      text: box.textContent.trim(),
    };
  }, [render, source]);
}

for (const render of ["chat", "notes"]) {
  test(`${render}: addresses with parentheses, punctuation after a link, brackets and images`, async ({ page }) => {
    expect(await rendered(page, render, "[Foo](https://en.wikipedia.org/wiki/Foo_(bar))")).toEqual({
      links: [["Foo", "https://en.wikipedia.org/wiki/Foo_(bar)"]], text: "Foo",
    });
    expect(await rendered(page, render, "[search](https://example.com/s?q=(y)&n=1)")).toEqual({
      links: [["search", "https://example.com/s?q=(y)&n=1"]], text: "search",
    });
    expect(await rendered(page, render, "(see [docs](https://example.com/a)).")).toEqual({
      links: [["docs", "https://example.com/a"]], text: "(see docs).",
    });
    // As CommonMark reads it: the link is the innermost bracket.
    expect(await rendered(page, render, "[a[b](https://example.com/u)")).toEqual({
      links: [["b", "https://example.com/u"]], text: "[ab",
    });
    // No images in a message: the mark stays and the link is a link.
    expect(await rendered(page, render, "![chart](https://example.com/c.png)")).toEqual({
      links: [["chart", "https://example.com/c.png"]], text: "!chart",
    });
    // The whitelist holds with parentheses too.
    expect(await rendered(page, render, "[x](javascript:alert(1))")).toEqual({
      links: [], text: "[x](javascript:alert(1))",
    });
    expect(await rendered(page, render, '[q](https://example.com/"onmouseover="x)')).toEqual({
      links: [["q", 'https://example.com/"onmouseover="x']], text: "q",
    });
  });
}

test("links are found in linear time, nested and unbalanced parentheses too", async ({ page }) => {
  const took = await page.evaluate(() => {
    const n = 64 * 1024;
    const inputs = {
      openBrackets: "[".repeat(n),
      linkOpeners: "[a](".repeat(n / 4),
      openParens: "[a](" + "(".repeat(n),
      unclosedGroups: "[a](" + "(x".repeat(n / 2),
      closedGroups: "[a](x" + "(y)".repeat(n / 3) + "(",
      nested: "[a](" + "((x)".repeat(n / 4),
      emptyGroups: "[a](" + "()".repeat(n / 2),
      manyLinks: "[a](b(c)) ".repeat(n / 10),
    };
    const result = {};
    for (const [label, text] of Object.entries(inputs)) {
      const start = performance.now();
      renderMarkdown(text);
      result[label] = Math.round(performance.now() - start);
    }
    return result;
  });
  console.log(JSON.stringify(took));
  for (const [label, ms] of Object.entries(took)) expect(ms, label).toBeLessThan(400);
});
