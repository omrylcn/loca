// The door asks for an e-mail beside a key typed by hand (doorkey.js). A
// test that signs someone in by hand types the address this gives for the
// key: one address per key, so the person a key names keeps one address
// across the suite's sign-ins, and no two keys share one.
const crypto = require("node:crypto");

function doorEmail(key) {
  return `k${crypto.createHash("sha256").update(String(key)).digest("hex").slice(0, 16)}@example.test`;
}

module.exports = { doorEmail };
