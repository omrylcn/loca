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

function rulesOffAfterEach(test) {
  test.afterEach(async ({ request }) => { await setRules(request, false); });
}

module.exports = { setRules, rulesOffAfterEach };
