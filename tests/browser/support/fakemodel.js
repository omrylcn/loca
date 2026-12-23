// A decision model on this machine for the Outbox model's specs: every rule kept, the first broken, or HTTP 500.
//
// It answers any POST under /v1 (`decisions`, `systemone`) with the shape the
// server reads (`answers.<key> = {type: "noul", noul, confidence}`, one per
// question asked): 0.97 for every rule (`kept`), 0.04 for the first
// (`broken`), or HTTP 500 (`500`); `delay` holds each answer that long. The
// server reaches it over loopback, so it needs no key.
const http = require("node:http");

async function startFakeModel() {
  const fake = { mode: "kept", delay: 0, calls: 0, port: 0 };
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", chunk => { body += chunk; });
    req.on("end", () => setTimeout(() => {
      fake.calls += 1;
      if (fake.mode === "500") { res.writeHead(500); res.end("down"); return; }
      let questions = {};
      try { questions = JSON.parse(body).questions || {}; } catch (error) { questions = {}; }
      const answers = {};
      Object.keys(questions).forEach((key, i) => {
        const p = fake.mode === "broken" && i === 0 ? 0.04 : 0.97;
        answers[key] = { type: "noul", noul: p, confidence: p };
      });
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ id: "fake", model: "fake", answers }));
    }, fake.delay));
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  fake.port = server.address().port;
  fake.address = `http://127.0.0.1:${fake.port}/v1`;
  fake.close = () => new Promise(resolve => server.close(resolve));
  return fake;
}

// The Building's Outbox as the specs leave it: off, no model, no rules, free.
const OUTBOX_RESTING = { enabled: false, may_send: false, rules: [], least_policy: "free", new_agent_policy: "free", address: "", model: "" };

module.exports = { startFakeModel, OUTBOX_RESTING };
