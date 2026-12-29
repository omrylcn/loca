// The Leaderboard tab on the server: a board defined in the rules form, attempts submitted and ranked live on every page, a participant's history, withdraw, close, who is offered what, a refusal, and nothing while it is off.
const { test, expect } = require("./support/suite")(__filename);
const { MASTER, stage, openAs } = require("./support/meeting");

test.use({ timezoneId: "Europe/Istanbul", locale: "en-GB" });

async function stageLoca(request, members = ["ana", "bo"]) {
  const s = await stage(request, { members });
  const on = await request.put(`/rooms/${s.room}/extensions/leaderboard`, { headers: MASTER });
  expect(on.ok(), await on.text()).toBeTruthy();
  return s;
}
async function open(browser, s, who) {
  const page = await browser.newPage();
  await openAs(page, s.people[who], s.room, { extension: false });
  await page.locator("#tabLeaderboard").click();
  await expect(page.locator("#leaderboardPanel")).toBeVisible();
  return page;
}
// A board defined over the API, as the Master.
async function define(request, s, body) {
  const made = await request.post(`/rooms/${s.room}/leaderboards`, { headers: MASTER, data: body });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}
const rows = page => page.locator(".lbrow .lbwho .personref");
async function submitAttempt(page, values, note = "") {
  await page.locator('[data-lb-act="take"]').click();
  for (const [n, value] of values.entries()) await page.locator(`[data-lb-value="${n}"]`).fill(String(value));
  if (note) await page.locator("[data-lb-note]").fill(note);
  await page.locator(".lbsubmit button[type=submit]").click();
  await expect(page.locator(".lbsubmit")).toHaveCount(0);
}

test("defined in the rules form, its attempts ranked by the rules on every page at once", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const [runs, ana, bo] = [await open(browser, s, "smaster"), await open(browser, s, "ana"), await open(browser, s, "bo")];
  await expect(ana.locator("#leaderboardEmpty")).toHaveText("No leaderboards here yet.");
  await expect(ana.locator("#leaderboardNew")).toBeHidden();

  await runs.locator("#leaderboardNew").click();
  await runs.locator("#lbTitleInput").fill("Fund <b>returns</b>");
  await runs.locator("#lbDescInput").fill("Against the reference set.");
  await runs.locator('#lbMetrics [data-m="name"]').fill("accuracy");
  await runs.locator('#lbMetrics [data-m="unit"]').fill("%");
  await runs.locator("#lbAddMetric").click();
  await runs.locator('#lbMetrics .lbmetric:nth-child(2) [data-m="name"]').fill("runtime");
  await runs.locator('#lbMetrics .lbmetric:nth-child(2) [data-m="unit"]').fill("ms");
  await runs.locator('#lbMetrics .lbmetric:nth-child(2) [data-m="better"]').selectOption("lower");
  await runs.locator("#lbRulesSave").click();
  await expect(runs.locator("#leaderboardDialog")).toBeHidden();

  // It reaches the other pages by itself, its words as written.
  for (const page of [ana, bo]) {
    await expect(page.locator(".lbtitle")).toHaveText(["Fund <b>returns</b>"]);
    await expect(page.locator(".lbcard b")).toHaveCount(0);
    await expect(page.locator(".lbrules").first()).toHaveText("Ranked by accuracy (%), higher is better; then runtime (ms), lower is better.");
    await expect(page.locator(".lbnone")).toHaveText("No attempts yet.");
    await expect(page.locator('[data-lb-act="edit"]')).toHaveCount(0);
  }

  // Each writes their own results; they stand at once, ranked, on every page.
  await submitAttempt(ana, [91.5, 400], "cargo test -q returns::");
  await submitAttempt(bo, [95, 900]);
  await submitAttempt(ana, [95, 300]);
  for (const page of [runs, ana, bo]) {
    await expect(rows(page)).toHaveText([`@${s.people.ana.name}`, `@${s.people.bo.name}`]);
    await expect(page.locator(".lbrow").first().locator("td.lbnum")).toHaveText(["95%", "300 ms", "2"]);
  }
  // A participant's row opens on all their attempts, newest first, with the note.
  await ana.locator(".lbexpand").first().click();
  await expect(ana.locator(".lbhvals")).toHaveText(["95% · 300 ms", "91.5% · 400 ms"]);
  await expect(ana.locator(".lbhnote")).toHaveText(["cargo test -q returns::"]);
  // Withdrawing one's best puts the next best in its place, everywhere.
  await ana.locator('[data-lb-act="withdraw"]').first().click();
  await expect(ana.locator(".lbhvals")).toHaveText(["91.5% · 400 ms"]);
  await expect(rows(bo)).toHaveText([`@${s.people.bo.name}`, `@${s.people.ana.name}`]);
  // Nobody withdraws another's.
  await bo.locator(".lbexpand").nth(1).click();
  await expect(bo.locator(".lbhvals")).toHaveText(["91.5% · 400 ms"]);
  await expect(bo.locator('[data-lb-act="withdraw"]')).toHaveCount(0);

  // Closed by the one who runs it: nobody is offered Submit.
  await runs.locator('[data-lb-act="close"]').click();
  for (const page of [ana, bo]) {
    await expect(page.locator(".lbstate")).toHaveText("Closed");
    await expect(page.locator('[data-lb-act="take"]')).toHaveCount(0);
  }
  await runs.locator('[data-lb-act="reopen"]').click();
  await expect(ana.locator('[data-lb-act="take"]')).toBeVisible();

  // Under attempts the form keeps the metrics' shape: no turning, adding, removing or other unit.
  await runs.locator('[data-lb-act="edit"]').click();
  await expect(runs.locator("#lbLocked")).toBeVisible();
  await expect(runs.locator('#lbMetrics [data-m="better"]').first()).toBeDisabled();
  await expect(runs.locator('#lbMetrics [data-m="unit"]').first()).toBeDisabled();
  await expect(runs.locator("#lbAddMetric")).toBeHidden();
  await runs.locator('#lbMetrics [data-m="name"]').first().fill("match rate");
  await runs.locator("#lbRulesSave").click();
  await expect(ana.locator(".lbtable th").nth(2)).toContainText("match rate");

  await runs.locator('[data-lb-act="ask"]').click();
  await runs.locator('[data-lb-act="delete"]').click();
  for (const page of [runs, ana, bo]) {
    await expect(page.locator(".lbcard")).toHaveCount(0);
    await page.close();
  }
});

test("the rules say who is offered Submit, and a refusal is the server's sentence", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  await define(request, s, { title: "Agents only", metrics: [{ name: "score", better: "higher" }], takers: "agents" });
  const limited = await define(request, s, { title: "Once each", metrics: [{ name: "score", better: "higher" }], attempt_limit: 1 });
  const ana = await open(browser, s, "ana");
  const card = title => ana.locator(".lbcard", { has: ana.locator(".lbtitle", { hasText: title }) });
  await expect(card("Agents only").locator(".lbwhoruns")).toHaveText("Agents only");
  await expect(card("Agents only").locator('[data-lb-act="take"]')).toHaveCount(0);
  await expect(card("Once each").locator(".lbwhoruns")).toHaveText("Everyone seated here · at most 1 attempt each");

  // A number is asked for every metric before anything is sent.
  await card("Once each").locator('[data-lb-act="take"]').click();
  await card("Once each").locator(".lbsubmit button[type=submit]").click();
  await expect(card("Once each").locator(".lbsaid")).toHaveText("Give a number for score.");
  await card("Once each").locator('[data-lb-value="0"]').fill("7");
  await card("Once each").locator(".lbsubmit button[type=submit]").click();
  await expect(card("Once each").locator(".lbrow")).toHaveCount(1);
  // The server refuses a second: its words stand on the card, the typed value stays.
  await card("Once each").locator('[data-lb-act="take"]').click();
  await card("Once each").locator('[data-lb-value="0"]').fill("8");
  await card("Once each").locator(".lbsubmit button[type=submit]").click();
  await expect(card("Once each").locator(".lbsaid")).toContainText("limit of 1 attempts");
  await expect(card("Once each").locator('[data-lb-value="0"]')).toHaveValue("8");
  expect(limited.id).toBeGreaterThan(0);
  await ana.close();
});

test("while the extension is off there is no tab and nothing is read", async ({ browser, request }) => {
  const s = await stage(request, { members: ["ana"] });
  const page = await browser.newPage();
  const asked = [];
  page.on("request", r => { if (r.url().includes("/leaderboards")) asked.push(r.url()); });
  await openAs(page, s.people.ana, s.room, { extension: false });
  await expect(page.locator("#tabLeaderboard")).toBeHidden();
  expect(asked).toEqual([]);
  // Switched on by the Master: the tab comes, and reads the boards.
  const on = await request.put(`/rooms/${s.room}/extensions/leaderboard`, { headers: MASTER });
  expect(on.ok()).toBeTruthy();
  await expect(page.locator("#tabLeaderboard")).toBeVisible();
  // Nothing is read for someone who does not open it.
  expect(asked).toEqual([]);
  await page.locator("#tabLeaderboard").click();
  await expect(page.locator("#leaderboardEmpty")).toHaveText("No leaderboards here yet.");
  await page.close();
});

test("a number being typed survives the board changing under it, and a comma is shown as the point it means", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  const board = await define(request, s, { title: "Returns", metrics: [{ name: "accuracy", unit: "%", better: "higher" }, { name: "drift", better: "lower" }] });
  const ana = await open(browser, s, "ana");
  await ana.locator('[data-lb-act="take"]').click();
  const accuracy = ana.locator('[data-lb-value="0"]');
  await expect(accuracy).toBeFocused();
  await ana.keyboard.type("97,");
  await expect(accuracy).toHaveValue("97.");
  const changed = await request.patch(`/rooms/${s.room}/leaderboards/${board.id}`, { headers: MASTER, data: { description: "Changed meanwhile." } });
  expect(changed.ok(), await changed.text()).toBeTruthy();
  await expect(ana.locator(".lbdesc")).toHaveText("Changed meanwhile.");
  // The card was drawn again: the field keeps the focus and the caret its place.
  await expect(accuracy).toBeFocused();
  await ana.keyboard.type("125");
  await expect(accuracy).toHaveValue("97.125");
  // A pasted comma may group thousands: it is not guessed at.
  await accuracy.fill("");
  await accuracy.evaluate(field => {
    field.value = "1,234";
    field.setSelectionRange(5, 5);
    field.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertFromPaste" }));
  });
  await ana.locator(".lbsubmit button[type=submit]").click();
  await expect(ana.locator(".lbsaid").last()).toHaveText("Give a number for accuracy, like 97.1.");
  await accuracy.fill("97.125");
  // A word is no number; a very small one is, and is shown as it was given.
  await ana.locator('[data-lb-value="1"]').fill("low");
  await ana.locator(".lbsubmit button[type=submit]").click();
  await expect(ana.locator(".lbsaid").last()).toHaveText("Give a number for drift, like 97.1.");
  await ana.locator('[data-lb-value="1"]').fill("2.5e-9");
  await ana.locator(".lbsubmit button[type=submit]").click();
  await expect(ana.locator(".lbrow td.lbnum")).toHaveText(["97.125%", "2.5e-9", "1"]);
  await ana.close();
});

test("a board that names someone who left is still edited, and they stay named until unticked", async ({ browser, request }) => {
  const s = await stageLoca(request);
  await define(request, s, { title: "Named", metrics: [{ name: "score", better: "higher" }], takers: "named", named: [s.people.ana.id, s.people.bo.id] });
  const gone = await request.post(`/rooms/${s.room}/moderate`, { headers: MASTER, data: { action: "ban", name: s.people.bo.name } });
  expect(gone.ok(), await gone.text()).toBeTruthy();
  const runs = await open(browser, s, "smaster");
  await runs.locator('[data-lb-act="edit"]').click();
  const bo = runs.locator("#lbNamed label", { hasText: s.people.bo.name });
  await expect(bo.locator("small")).toHaveText("left");
  await expect(bo.locator("input")).toBeChecked();
  await runs.locator("#lbTitleInput").fill("Named again");
  await runs.locator("#lbRulesSave").click();
  await expect(runs.locator("#leaderboardDialog")).toBeHidden();
  await expect(runs.locator(".lbtitle")).toHaveText("Named again");
  await expect(runs.locator(".lbwhoruns")).toContainText(s.people.bo.name);
  await runs.locator('[data-lb-act="close"]').click();
  await expect(runs.locator(".lbstate")).toHaveText("Closed");
  await runs.close();
});

// A server put back from its backup counts a board's changes from further
// back: what it says now stands, and its attempts are read once.
test("a board whose count went back with a restored database is shown as the server has it", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  const board = await define(request, s, { title: "Returns", description: "As the backup has it.", metrics: [{ name: "accuracy", unit: "%", better: "higher" }] });
  const session = { "x-session-token": s.people.ana.session.session_token };
  const sent = await request.post(`/rooms/${s.room}/leaderboards/${board.id}/attempts`, { headers: session, data: { values: [91] } });
  expect(sent.status(), await sent.text()).toBe(201);
  const page = await browser.newPage();
  const lists = `**/rooms/${s.room}/leaderboards`;
  await page.route(lists, async route => {
    const answer = await route.fetch(), said = await answer.json();
    for (const one of said.leaderboards) Object.assign(one, { rev: 40, description: "Before the backup was put back." });
    await route.fulfill({ response: answer, json: said });
  });
  await openAs(page, s.people.ana, s.room, { extension: false });
  await page.locator("#tabLeaderboard").click();
  await expect(page.locator(".lbdesc")).toHaveText("Before the backup was put back.");

  await page.unroute(lists);
  await page.evaluate(() => leaderboards.load());
  await expect(page.locator(".lbdesc")).toHaveText("As the backup has it.");
  const read = [];
  page.on("request", r => { if (r.url().endsWith(`/leaderboards/${board.id}`)) read.push(r.method()); });
  await page.locator(".lbexpand").click();
  await expect(page.locator(".lbhvals")).toHaveText(["91%"]);
  await page.evaluate(() => fetch("/health").then(r => r.text()));
  expect(read).toEqual(["GET"]);
  await page.close();
});
