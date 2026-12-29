const { defineConfig } = require("@playwright/test");
// Each worker has a thousand ports of its own; every spec file's servers start
// on them (tests/browser/support/suite.js), as do the ones a spec starts for
// itself. Playwright reads this file again in each worker, with its number set.
const port = Number(process.env.PLAYWRIGHT_PORT || "18787") + 1000 * Number(process.env.TEST_PARALLEL_INDEX || "0");
process.env.LOCA_TEST_PORT = String(port);
process.env.LOCA_TEST_URL = `http://127.0.0.1:${port}`;
// Invite-only (no shared Building key): the coworker rules and My loca.
process.env.INVITE_ONLY_URL = `http://127.0.0.1:${port + 1}`;

module.exports = defineConfig({
  testDir: "tests/browser",
  timeout: 30_000,
  // An expectation waits up to 10 s for the page to reach what it checks.
  // The default 5 s was too tight under the parallel gate and a loaded CI
  // runner: lines written after the first server round trip (the door's
  // sign-in line) arrived after it. The tests still wait for the real state.
  expect: { timeout: 10_000 },
  workers: 1,
  globalSetup: require.resolve("./tests/browser/support/global-setup.js"),
  use: {
    baseURL: process.env.LOCA_TEST_URL,
    launchOptions: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
      ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH }
      : {},
    // A failed test keeps its steps, their times and the requests; no pictures
    // and no copies of the page. Those were recorded for every test and thrown
    // away for each that passed: a full run was about a third longer for them
    // and wrote 4 GB. To look at a page: `npx playwright test <spec> --trace on`.
    trace: { mode: "retain-on-failure", screenshots: false, snapshots: false, sources: false },
    // The Loca Overview shows at start unless "Show at start" is off
    // (web/assets/overview.js). Every spec but the Overview's own starts with
    // it off, so a sign-in lands where it would without the welcome screen.
    // The last port is the server email-notice.spec.js starts for itself.
    storageState: { cookies: [], origins: [port, port + 1, port + 103].map(p => ({
      origin: `http://127.0.0.1:${p}`, localStorage: [{ name: "loca-overview-start", value: "off" }],
    })) },
  },
});
