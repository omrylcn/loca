// Every spec file's own servers: a room-server with a shared Building key
// (the baseURL) and an invite-only one (INVITE_ONLY_URL), started for the file
// with empty data and stopped after it. No file sees what another left, the
// order of the files says nothing, and a file that runs alone meets what it
// meets in the whole suite. After a test falls Playwright starts the file's
// worker again, and with it both servers.
//   const { test, expect } = require("./support/suite")(__filename);
const base = require("@playwright/test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { resetMasterSeats } = require("./master-seats");
const { startServer } = require("./server");

module.exports = file => {
  const spec = path.basename(file, ".spec.js");
  const test = base.test.extend({
    // A worker option of its own value: Playwright gives the file a worker of its own.
    spec: [spec, { scope: "worker", option: true }],
    servers: [async ({ spec }, use) => {
      const dir = fs.mkdtempSync(path.join(os.tmpdir(), "loca-browser-"));
      const stops = [];
      try {
        // Every test of a file sends its notifications within minutes: the
        // default limit (6 in 10 minutes) is a test's own subject elsewhere.
        const many = { NOTIFICATION_RATE_LIMIT: "1000" };
        stops.push(await startServer({ url: process.env.LOCA_TEST_URL, log: spec,
          env: { ...many, DB_PATH: path.join(dir, "loca.sqlite3"), ROOM_TOKEN: "building" } }));
        stops.push(await startServer({ url: process.env.INVITE_ONLY_URL, log: `${spec}-invite-only`,
          env: { ...many, DB_PATH: path.join(dir, "invite-only.sqlite3"), REQUIRE_INVITE: "1" } }));
        const request = await base.request.newContext({ baseURL: process.env.LOCA_TEST_URL });
        await resetMasterSeats(request).finally(() => request.dispose());
        await use();
      } finally {
        const ends = await Promise.allSettled(stops.map(stop => stop()));
        fs.rmSync(dir, { recursive: true, force: true });
        const fell = ends.find(end => end.status === "rejected");
        if (fell) throw fell.reason;
      }
    }, { scope: "worker", auto: true, timeout: 60_000 }],
  });
  return { test, expect: base.expect };
};
