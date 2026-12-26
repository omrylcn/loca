const { defineConfig } = require("@playwright/test");
const port = process.env.PLAYWRIGHT_PORT || "18787";
// A second server, invite-only (no shared Building key), for the specs of
// what only an invite-only door allows: the coworker rules
// (tests/browser/coworker-rules.spec.js reads INVITE_ONLY_URL).
const inviteOnlyPort = String(Number(port) + 1);
process.env.INVITE_ONLY_URL = `http://127.0.0.1:${inviteOnlyPort}`;
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), "loca-browser-"));
// Each server's own output (every session it ends, and why) is kept in
// server-<port>.log beside the test results, so a red run explains itself.
// LOCA_SERVER_LOG_DIR moves it (the gate points it at its log folder).
const serverLogDir = process.env.LOCA_SERVER_LOG_DIR || path.join(__dirname, "test-results");
const serve = (port, env) => `mkdir -p '${serverLogDir}' && exec env NO_COLOR=1 PORT=${port} ${env.join(" ")}`
  + ` cargo run --quiet -p server > '${path.join(serverLogDir, `server-${port}.log`)}' 2>&1`;

module.exports = defineConfig({
  testDir: "tests/browser",
  timeout: 30_000,
  // An expectation waits up to 10 s for the page to reach what it checks.
  // The default 5 s was too tight under the parallel gate and a loaded CI
  // runner: lines written after the first server round trip (the door's
  // sign-in line) arrived after it. The tests still wait for the real state.
  expect: { timeout: 10_000 },
  workers: 1,
  // The Master's seats are kept on the server, shared by every spec.
  globalSetup: require.resolve("./tests/browser/support/global-setup.js"),
  use: {
    baseURL: `http://127.0.0.1:${port}`,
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
    // The last two ports are the servers a spec starts for itself
    // (unheld-session.spec.js, email-notice.spec.js).
    storageState: { cookies: [], origins: [port, inviteOnlyPort, Number(port) + 101, Number(port) + 103].map(p => ({
      origin: `http://127.0.0.1:${p}`, localStorage: [{ name: "loca-overview-start", value: "off" }],
    })) },
  },
  webServer: [{
    command: serve(port, [
      "BIND_ADDR=127.0.0.1",
      "ADMIN_TOKEN=MASTER",
      `DB_PATH=${path.join(dataDir, "loca.sqlite3")}`,
      "ROOM_TOKEN=building",
      "REQUIRE_SESSIONS=1",
      "LEGACY_WS_QUERY_AUTH=0",
      // One server for the whole suite: its notification senders must not
      // meet the default six-per-10-minutes limit (the 429 test fulfils it).
      "NOTIFICATION_RATE_LIMIT=1000",
    ]),
    url: `http://127.0.0.1:${port}/health`,
    reuseExistingServer: false,
    timeout: 120_000,
  }, {
    command: serve(inviteOnlyPort, [
      "BIND_ADDR=127.0.0.1",
      "ADMIN_TOKEN=MASTER",
      `DB_PATH=${path.join(dataDir, "invite-only.sqlite3")}`,
      "REQUIRE_INVITE=1",
      "REQUIRE_SESSIONS=1",
      "NOTIFICATION_RATE_LIMIT=1000",
    ]),
    url: `http://127.0.0.1:${inviteOnlyPort}/health`,
    reuseExistingServer: false,
    timeout: 120_000,
  }],
});
