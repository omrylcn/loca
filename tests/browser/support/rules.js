// The coworker rules of the invite-only server. The Outbox works only while
// they are on. A spec of the Outbox sets its stage while they are off (the
// seats and relations it needs then ask nobody), turns them on, and leaves
// them off, as every other spec expects them.
const { expect } = require("@playwright/test");

const MASTER = { "x-admin-token": "MASTER" };

async function setRules(request, on) {
  const r = await request.put("/building/settings", { headers: MASTER, data: { coworker_rules: on } });
  expect(r.ok(), await r.text()).toBeTruthy();
}

// An agent asks a person to be its coworker: `headers` are the agent's, `name`
// the person's. Nobody is asked while the rules are off, so they are on for
// the ask alone; it still waits then, and is answered with them off.
async function askCoworker(request, headers, name) {
  const settings = await request.get("/building/settings", { headers: MASTER });
  expect(settings.ok(), await settings.text()).toBeTruthy();
  const on = (await settings.json()).coworker_rules === true;
  if (!on) await setRules(request, true);
  const asked = await request.put("/profile/coworker", { headers, data: { name } });
  if (!on) await setRules(request, false);
  return asked;
}

function rulesOffAfterEach(test) {
  test.afterEach(async ({ request }) => { await setRules(request, false); });
}

module.exports = { setRules, askCoworker, rulesOffAfterEach };
