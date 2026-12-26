#!/usr/bin/env python3
"""A browser spec that opens pages of its own closes them when its tests end.

Playwright closes the `page` it gives a test, not a page or context the test
made with `browser`: that one keeps polling and holding its sockets until the
worker ends, and enough of them starve a later spec. A spec whose
tests take `browser`, and which closes fewer pages than it has tests, must
call closePagesAfterEach(test) (tests/browser/support/pages.js). It counts
calls in the text; it does not follow what a test does.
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


def main() -> int:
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
    if not found:
        print(f"check-browser-pages: {len(specs)} spec(s) read, none seen to leave pages open")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
