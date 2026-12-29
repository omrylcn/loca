// A room-server of this tree's build, started for a test on a port of its own.
// For suite.js and a spec that needs one more. It is up when this child has
// bound its port, never when somebody else's server answers there, and one
// that ended by itself is said.
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const BIN = process.env.LOCA_SERVER_BIN || path.join(__dirname, "../../../target/debug/room-server");
const LOGS = process.env.LOCA_SERVER_LOG_DIR || path.join(__dirname, "../../../test-results/servers");

// `log`: the file its output goes to (every session it ends, and why), so a red
// run explains itself. `env` over the defaults: DB_PATH is the caller's.
async function startServer({ url, log, env }) {
  fs.mkdirSync(LOGS, { recursive: true });
  const file = path.join(LOGS, `server-${log}.log`), out = fs.openSync(file, "a");
  const mark = fs.mkdtempSync(path.join(os.tmpdir(), "loca-bound-")), bound = path.join(mark, "port");
  const child = spawn(BIN, [], { stdio: ["ignore", out, out], env: { ...process.env, NO_COLOR: "1",
    PORT: new URL(url).port, BIND_ADDR: "127.0.0.1", ADMIN_TOKEN: "MASTER", REQUIRE_SESSIONS: "1", LEGACY_WS_QUERY_AUTH: "0", ROOM_TOKEN: "",
    BOUND_PORT_FILE: bound, ...env } });
  fs.closeSync(out);
  const gone = new Promise(resolve => { child.once("exit", resolve); child.once("error", resolve); });
  const ended = () => child.pid === undefined || child.exitCode !== null || child.signalCode !== null;
  const until = Date.now() + 30_000;
  try {
    while (!fs.existsSync(bound) || !(await fetch(`${url}/health`).then(r => r.ok, () => false))) {
      if (ended() || Date.now() > until) {
        child.kill("SIGKILL");
        throw new Error(`${BIN} did not start on ${url} (is the port taken?); see ${file}`);
      }
      await new Promise(resolve => setTimeout(resolve, 20));
    }
  } finally {
    fs.rmSync(mark, { recursive: true, force: true });
  }
  let stopped = false;
  return async function stop() {
    if (stopped) return;
    stopped = true;
    if (ended()) throw new Error(`the server on ${url} ended by itself (${child.exitCode ?? child.signalCode}); see ${file}`);
    child.kill("SIGKILL");
    await gone;
  };
}

module.exports = { startServer };
