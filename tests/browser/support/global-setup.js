// Before the first spec: the server the specs start (support/suite.js) is the
// one of this tree. LOCA_SERVER_BIN names a built one instead.
const { execFileSync } = require("node:child_process");
const path = require("node:path");

module.exports = async function globalSetup() {
  if (process.env.LOCA_SERVER_BIN) return;
  execFileSync("cargo", ["build", "--quiet", "-p", "server"], { cwd: path.join(__dirname, "../../.."), stdio: "inherit" });
};
