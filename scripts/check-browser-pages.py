#!/usr/bin/env python3
"""Every browser spec closes its pages, waits through the support files and runs on servers of its own.

A spec that opens pages of its own closes them when its tests end.

Playwright closes the `page` it gives a test, not a page or context the test
made with `browser`: that one keeps polling and holding its sockets until the
worker ends, and enough of them starve a later spec. A spec whose
tests take `browser`, and which closes fewer pages than it has tests, must
call closePagesAfterEach(test) (tests/browser/support/pages.js). It counts
calls in the text; it does not follow what a test does.

A spec that waits for `state.authStatus` itself goes on before the page knows
who is signed in; 18 tests fell that way on 2026-12-26. It calls personKnown(),
or sessionOnly() when that moment is what it tests.

A spec takes `test` from tests/browser/support/suite.js, which starts the file's
own servers; meeting-call.spec.js has the call house's (support/callhouse.js) and
meeting-real.spec.js starts everything itself.

A spec that sits out a second or more makes every run longer and still falls on
a slow machine. It moves the page's own clock (tests/browser/support/clock.js);
a wait that must be real says why on its line: `// real: ...`.
"""
import re
import sys
from pathlib import Path

SPECS = Path(__file__).resolve().parent.parent / "tests" / "browser"


PAGE_CLOSE = r"(?:[Pp]age|[Cc]ontext)\w*(?:\(\))?\.close\(\)"
OTHER_CLOSE = r"\b(?:socket|ws|runtime|server)\w*\.close\(\)"


def leaks(text: str) -> bool:
    """Whether a spec with this text can leave pages open behind it."""
    if not re.search(r"\{[^}]*\bbrowser\b[^}]*\}\)?\s*=>", text):
        return False
    if re.search(r"^closePagesAfterEach\(test\);", text, re.M):
        return False
    if re.search(r"^test\.afterEach\([^;]*?" + PAGE_CLOSE, text, re.M | re.S):
        return False
    # Pages carry people's names in the specs (`ada.close()`), so what is not
    # known to be something else counts as one.
    closed = len(re.findall(r"\.close\(\)", text)) - len(re.findall(OTHER_CLOSE, text))
    return closed < len(re.findall(r"^\s*test\(", text, re.M))


def waits_alone(text: str) -> bool:
    """Whether a file with this text waits for the sign-in by itself."""
    return bool(re.search(r"\.poll\([^;]*?state\.authStatus\s*\)[^;]*?\.toBe\([\"']authenticated[\"']\)", text)
                or re.search(r"(?:\.poll|waitForFunction)\([^;]*?state\.authStatus\s*===\s*[\"']authenticated[\"']", text))


# The page's last scripts are held there, before the person can be known.
HOLDS_SCRIPTS = {"task-view.spec.js"}
OWN_STACK = {"meeting-call.spec.js", "meeting-real.spec.js"}


def sits_out(text: str) -> list:
    """The lines that wait a second or more of real time without saying why."""
    # Under a second only as a plain number: an expression or a name says no length.
    waits = re.compile(r"waitForTimeout\((?!\s*\d{1,3}\s*\))"
                       r"|new Promise\([^;\n]*setTimeout\((?:\w+|\(\) *=> *[^,\n]+), *(?!\d{1,3}\b *\)|\w*(?:ms|wait)\b)[\w(]")
    return [n for n, line in enumerate(text.splitlines(), 1) if waits.search(line) and "// real: " not in line]


def own_servers(text: str) -> bool:
    """Whether a spec takes its test, and so its servers, from support/suite.js."""
    return bool(re.search(r"^const \{[^}]*\btest\b[^}]*\} = require\(\"\./support/suite\"\)\(__filename\);", text, re.M)
                and not re.search(r"^[^/\n]*require\([\"']@playwright/test[\"']\)", text, re.M))


def main() -> int:
    assert sits_out("await page.waitForTimeout(5500);") == [1]
    assert sits_out("await new Promise(r => setTimeout(r, 1500));") == [1]
    assert not sits_out("await page.waitForTimeout(300);\nawait page.waitForTimeout(2_100); // real: the server's clock")
    assert sits_out("await page.waitForTimeout(5 * 1000);\nawait page.waitForTimeout(WAIT);") == [1, 2]
    assert sits_out("await new Promise(done => setTimeout(() => done(), 5000));") == [1]
    assert not sits_out("await new Promise(r => setTimeout(r, 100));\nsetTimeout(() => socket.close(), 5000);")
    suite = 'const { test, expect } = require("./support/suite")(__filename);\n'
    assert own_servers(suite)
    assert not own_servers("// " + suite)
    assert not own_servers(suite + 'const { test: other } = require("@playwright/test");\n')
    assert waits_alone('await expect.poll(() => p.evaluate(() => state.authStatus)).toBe("authenticated");')
    assert not waits_alone('await expect.poll(() => p.evaluate(() => state.authStatus)).toBe("unauthenticated");')
    assert waits_alone("await p.waitForFunction(() => state.authStatus === 'authenticated');")
    assert waits_alone('await expect.poll(() => p.evaluate(() => state.authStatus === "authenticated" && !!state.room)).toBe(true);')
    assert leaks('test("a", async ({ browser }) => { await browser.newPage(); });\n')
    assert leaks('test("a", async ({ browser }) => { await pageOf(browser); socket.close(); });\n')
    assert not leaks('test("a", async ({ page }) => {});\n')
    assert not leaks('closePagesAfterEach(test);\ntest("a", async ({ browser }) => { await browser.newPage(); });\n')
    specs = sorted(SPECS.glob("*.spec.js"))
    if not specs:
        print("check-browser-pages: no specs found", file=sys.stderr)
        return 1
    found = [spec.name for spec in specs if leaks(spec.read_text(encoding="utf-8"))]
    for name in found:
        print(f"tests/browser/{name}: opens pages and leaves some open; call closePagesAfterEach(test) "
              "(tests/browser/support/pages.js)", file=sys.stderr)
    helpers = [f for f in sorted((SPECS / "support").glob("*.js")) if f.name != "ready.js"]
    alone = [f.relative_to(SPECS) for f in specs + helpers
             if f.name not in HOLDS_SCRIPTS and waits_alone(f.read_text(encoding="utf-8"))]
    for name in alone:
        print(f"tests/browser/{name}: waits for state.authStatus itself; call personKnown(page) "
              "(tests/browser/support/ready.js)", file=sys.stderr)
    shared = [f.name for f in specs if f.name not in OWN_STACK
              and not own_servers(f.read_text(encoding="utf-8"))]
    for name in shared:
        print(f"tests/browser/{name}: has no servers of its own; take test from "
              'require("./support/suite")(__filename)', file=sys.stderr)
    waiting = [(f.name, line) for f in specs if f.name != "meeting-real.spec.js"
               for line in sits_out(f.read_text(encoding="utf-8"))]
    for name, line in waiting:
        print(f"tests/browser/{name}:{line}: waits a second or more of real time; use pass() or soon() "
              "(tests/browser/support/clock.js)", file=sys.stderr)
    if not found and not alone and not shared and not waiting:
        print(f"check-browser-pages: {len(specs)} spec(s) read, all close their pages, wait through ready.js "
              "and run on their own servers")
    return 1 if found or alone or shared or waiting else 0


if __name__ == "__main__":
    sys.exit(main())
