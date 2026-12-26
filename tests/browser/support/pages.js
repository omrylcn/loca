// Every page a test opens is closed when the test ends, passed or not. A page
// left open keeps polling and holding its sockets through the rest of the
// shard: on 2026-12-26 seventeen of them starved a later test's page until its
// click timed out. (Playwright closes its own `page`, not a context a test
// made with `browser`.) scripts/check-browser-pages.py asks for this.
function closePagesAfterEach(test) {
  test.afterEach(async ({ browser }) => {
    await Promise.all(browser.contexts().map(context => context.close()));
  });
}

module.exports = { closePagesAfterEach };
