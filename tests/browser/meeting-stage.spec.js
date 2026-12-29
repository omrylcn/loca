// An agent's view on the Meeting's stage in the page: giving the screen, what the agent shows and how it is drawn, taking it back, and never beside a person's shared screen.
//
// The audio channel is the test's (support/meeting.js fakeChannel): it answers meeting_stage_give with the frames
// the server sends (docs/protocol.md "Meetings"); crates/server/tests/ws/meeting_stage.rs holds the server to them.
const { test, expect } = require("./support/suite")(__filename);
const { stage, openAs, fakeChannel, fakeMedia, roster, joinAndConnect } = require("./support/meeting");

const KEREM = ["kerem", "p-kerem", 2];
const BOT = { principal_id: "p-rapor", name: "rapor", added_by: "kerem" }, OTHER = { principal_id: "p-test", name: "test-kosucu", added_by: "kerem" };
let pageErrors = [], outside = [];
test.beforeEach(({ page }) => {
  pageErrors = []; outside = [];
  page.on("pageerror", error => pageErrors.push(error.message));
  page.on("request", request => { if (/example\.invalid/.test(request.url())) outside.push(request.url()); });
  page.on("dialog", dialog => { pageErrors.push(`dialog: ${dialog.message()}`); dialog.dismiss(); });
});
test.afterEach(() => expect([pageErrors, outside]).toEqual([[], []]));

async function seated(page, request, { features = ["meeting", "meeting_screen", "meeting_stage"], agents = [BOT, OTHER], on = null } = {}) {
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  const signal = await fakeChannel(page, me, { features });
  await openAs(page, me, s.room);
  const people = [[me.name, me.id, 1], KEREM];
  let rev = 1;
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now() - 60_000, full: false }] });
  await joinAndConnect(page, signal, s.room, { people, rev, screen: true });
  const list = (who = agents, screen = "") => signal.send({ ...roster(s.room, ++rev, people, { screen }), agents: who });
  // The server's whole word on the stage: an agent with what it shows, or nobody.
  const has = (view = null, agent = BOT, by = "kerem") => signal.send({ t: "meeting_stage", room: s.room, agent: agent.principal_id, name: agent.name, by, ...(view ? { view } : {}) });
  const over = by => signal.send({ t: "meeting_stage", room: s.room, ...(by ? { by } : {}) });
  list();
  if (on) has(on);
  return { ...s, me, signal, list, has, over };
}
const row = (page, agent = BOT) => page.locator(`#meetingPanel .meeting-agent[data-agent="${agent.principal_id}"]`);
const give = (page, agent) => row(page, agent).getByRole("button", { name: "Give the screen" });
const picture = page => page.locator("#screenStage");
const view = page => picture(page).locator(".agentview");
const said = page => page.locator("#meetingAnnounce");

test("Give the screen on an agent's row asks the server, and the agent's view stands on the stage under its name", async ({ page, request }) => {
  const s = await seated(page, request);
  await expect(give(page)).toBeEnabled();
  await expect(picture(page)).toHaveCount(0);
  await give(page).click();
  await expect.poll(() => s.signal.sent("meeting_stage_give")).toEqual([{ t: "meeting_stage_give", room: s.room, agent: BOT.principal_id }]);
  // Nothing changes before the server says so.
  await expect(picture(page)).toHaveCount(0);
  s.has(null, BOT, s.me.name);
  await expect(said(page)).toHaveText("@rapor has the screen.");
  await expect(view(page)).toHaveText("Waiting for @rapor to show something…");
  await expect(page.locator("#screenStageWho")).toHaveText("@rapor's screen");
  await expect(row(page).locator(".meeting-agentstage")).toContainText("Has the screen");
  await expect(give(page, OTHER)).toBeDisabled();
  await expect(give(page, OTHER)).toHaveAttribute("title", "@rapor has the screen");

  s.has({ kind: "markdown", title: "Release plan", body: "# Steps\n\n- **build**\n- test\n" });
  await expect(view(page).locator(".agentview-title")).toHaveText("Release plan");
  await expect(view(page).locator(".markdown li")).toHaveText(["build", "test"]);
  await expect(page.locator("#screenStageFull")).toBeVisible();
  await expect(picture(page).locator("video")).toBeHidden();
  // The next view replaces it whole.
  s.has({ kind: "text", title: "Output", body: "a  b\n\tc" });
  await expect(view(page).locator("pre")).toHaveText("a  b\n\tc", { useInnerText: false });
  await expect(view(page).locator(".markdown")).toHaveCount(0);

  // Elsewhere in Loca the view waits out of sight; it is there again on the way back.
  await page.evaluate(() => joinRoom("lobby"));
  await expect(picture(page)).toBeHidden();
  await page.evaluate(r => joinRoom(r), s.room);
  await expect(view(page)).toBeVisible();
});

test("anyone in the meeting takes the screen back, from the stage or the agent's row", async ({ page, request }) => {
  const s = await seated(page, request, { on: { kind: "text", title: "Log", body: "one" } });
  await page.locator("#screenStageStop").click();
  await expect.poll(() => s.signal.sent("meeting_stage_take")).toEqual([{ t: "meeting_stage_take", room: s.room }]);
  await expect(view(page)).toBeVisible();
  s.over(s.me.name);
  await expect(picture(page)).toHaveCount(0);
  await expect(said(page)).toHaveText("@rapor no longer has the screen.");
  await expect(give(page)).toBeEnabled();
  s.has(null, OTHER);
  await row(page, OTHER).getByRole("button", { name: "Take the screen back" }).click();
  await expect.poll(() => s.signal.sent("meeting_stage_take").length).toBe(2);
  // The agent gave it up itself, or left: nobody is named, and the stage goes the same way.
  s.over();
  await expect(picture(page)).toHaveCount(0);
});

test("a diff and a table are drawn as what they are", async ({ page, request }) => {
  const s = await seated(page, request);
  s.has({ kind: "diff", title: "Fix the limit", body: "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n same\n-let a = 1;\n-let b = 2;\n+let a = 2;\n" });
  await expect(view(page).locator(".agentview-line.file")).toHaveText(/diff --git a\/x b\/x\s+--- a\/x\s+\+\+\+ b\/x/);
  await expect(view(page).locator(".agentview-line.hunk")).toHaveText("@@ -1,3 +1,3 @@");
  // Its columns line up whatever font the person reads Loca in.
  expect(await view(page).locator("pre").evaluate(el => getComputedStyle(el).fontFamily)).toContain("monospace");
  await expect(view(page).locator(".agentview-line.del")).toHaveText(/-let a = 1;\s+-let b = 2;/);
  await expect(view(page).locator(".agentview-line.add")).toHaveText("+let a = 2;");
  // A removed line that starts with "-- " is a removed line; only a pair of names is a file.
  s.has({ kind: "diff", title: "Query", body: "--- a/q.sql\n+++ b/q.sql\n@@ -1,3 +1,2 @@\n-- old note\n--- older note\n+++ new\n select 1;\n@@ -9 +8 @@\n-x\n+y\n--- a/r\n+++ b/r\n" });
  await expect(view(page).locator(".agentview-line.file")).toHaveText([/--- a\/q\.sql\s+\+\+\+ b\/q\.sql/, /--- a\/r\s+\+\+\+ b\/r/]);
  await expect(view(page).locator(".agentview-line.del")).toHaveText([/-- old note\s+--- older note/, "-x"]);
  await expect(view(page).locator(".agentview-line.add")).toHaveText(["+++ new", "+y"]);
  s.has({ kind: "diff", title: "Loose", body: "--- a note\n-gone" });
  await expect(view(page).locator(".agentview-line.file")).toHaveCount(0);
  // The title's limit counts characters, as the server does.
  s.has({ kind: "text", title: "🚀".repeat(120), body: "x" });
  await expect(view(page).locator(".agentview-title")).toHaveText("🚀".repeat(120));
  s.has({ kind: "table", title: "Tests", body: "Suite\tPassed\nserver\t214\nweb\t96\textra" });
  await expect(view(page).locator("th")).toHaveText(["Suite", "Passed", ""]);
  await expect(view(page).locator("tbody tr").nth(1).locator("td")).toHaveText(["web", "96", "extra"]);
  // A Markdown table is read too; a long one says what it leaves out.
  s.has({ kind: "table", title: "Tests", body: "| Suite | Passed |\n|---|---|\n| kit | 41 |" });
  await expect(view(page).locator("tbody td")).toHaveText(["kit", "41"]);
  s.has({ kind: "table", title: "Long", body: ["n", ...Array.from({ length: 1002 }, (_, i) => i)].join("\n") });
  await expect(view(page).locator("tbody tr")).toHaveCount(1000);
  await expect(view(page).locator(".agentview-more")).toHaveText("2 more rows are not shown.");
});

test("a hostile view is text: no markup, no script, no remote picture, no address that runs", async ({ page, request }) => {
  const s = await seated(page, request);
  const evil = "<img src=x onerror=\"window.hit=1\"><script>window.hit=1</script><iframe src=\"https://example.invalid/f\"></iframe>\n"
    + "![p](https://example.invalid/p.png) [run](javascript:window.hit=1) <b>bold</b>\n"
    + "```\n</code></pre><img src=\"https://example.invalid/q.png\">\n```\n| <i>a</i> | b |\n|---|---|\n| <img src=https://example.invalid/r.png> | c |";
  for (const kind of ["text", "markdown", "diff", "table"]) {
    s.has({ kind, title: `<img src=x onerror="window.hit=1"> ${kind}`, body: evil });
    await expect(view(page).locator(".agentview-title")).toHaveText(`<img src=x onerror="window.hit=1"> ${kind}`);
    await expect(view(page)).toContainText("<img src=x onerror=");
    await expect(view(page).locator("img, script, iframe, b, i, [onerror], [src], a[href^='javascript']")).toHaveCount(0);
  }
  // A kind this page does not know, or a view that is not text, is not drawn.
  s.has({ kind: "html", title: "No", body: "<b>x</b>" });
  await expect(view(page)).toHaveText("Waiting for @rapor to show something…");
  s.has({ kind: "text", title: "No", body: { toString: "x" } });
  await expect(view(page)).toHaveText("Waiting for @rapor to show something…");
  // A frame about another loca's meeting changes nothing here.
  s.signal.send({ t: "meeting_stage", room: "elsewhere", agent: "p-x", name: "x", by: "y" });
  s.has({ kind: "text", title: "Here", body: "ok" });
  await expect(view(page)).toContainText("ok");
  await expect(page.locator("#screenStageWho")).toHaveText("@rapor's screen");
  expect(await page.evaluate(() => window.hit)).toBeUndefined();
});

test("a person's shared screen and an agent's view never stand together", async ({ page, request }) => {
  const s = await seated(page, request, { on: { kind: "text", title: "Log", body: "one" } });
  await expect(view(page)).toBeVisible();
  // Kerem shares: the agent's view ends, then the roster names him.
  s.over("kerem");
  s.list([BOT, OTHER], "p-kerem");
  await expect(page.locator("#screenStageWho")).toHaveText("@kerem's screen");
  await expect(view(page)).toHaveCount(0);
  await expect(picture(page).locator("video")).toBeVisible();
  await expect(page.locator("#screenStageStop")).toBeHidden();
  await expect(give(page)).toBeDisabled();
  await expect(give(page)).toHaveAttribute("title", "Someone is sharing their screen");
  s.list();
  await expect(picture(page)).toHaveCount(0);
  await expect(give(page)).toBeEnabled();
  // This person's own share over an agent's view: their line, with their stop.
  s.has({ kind: "text", title: "Log", body: "two" });
  await expect(view(page)).toBeVisible();
  await page.locator('#meetingPanel [data-meeting="share"]').click();
  await expect.poll(() => s.signal.sent("meeting_screen").map(f => f.on)).toEqual([true]);
  s.over(s.me.name);
  s.list([BOT, OTHER], s.me.id);
  await expect(page.locator("#screenStageWho")).toHaveText("You are sharing your screen");
  await expect(page.locator("#screenStageStop")).toHaveText("Stop sharing");
  await expect(view(page)).toHaveCount(0);
  await page.locator("#screenStageStop").click();
  await expect(picture(page)).toHaveCount(0);
});

test("a refusal says why in the agents' block, and the seat stays", async ({ page, request }) => {
  const s = await seated(page, request);
  for (const [code, words] of [["held", "This agent's messages wait for approval, so it cannot show its screen."], ["away", "That agent is not connected now."],
    ["sharing", "Someone else has the screen now."], ["rate", "Wait a moment, then try again."], ["unavailable", "The meeting refused that."]]) {
    s.signal.send({ t: "meeting_error", room: s.room, for: "meeting_stage_give", code });
    await expect(page.locator("#meetingPanel .meeting-agentwarn")).toHaveText(words);
  }
  s.signal.send({ t: "meeting_error", room: s.room, for: "meeting_stage_take", code: "not_seated" });
  await expect(page.locator("#meetingPanel .meeting-agentwarn")).toHaveText("You are not in this meeting.");
  await expect(page.locator("#meetingPanel")).toBeVisible();
  expect(s.signal.sent("meeting_leave")).toEqual([]);
});

test("a page that comes back shows the view the server says again, and none it does not", async ({ page, request }) => {
  const s = await seated(page, request, { on: { kind: "text", title: "Log", body: "one" } });
  const back = async frames => {
    s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now() - 60_000, full: false }] });
    const joins = s.signal.sent("meeting_join").length;
    await s.signal.connections.at(-1).close({ code: 1012 });
    await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 20_000 }).toBeGreaterThan(joins);
    s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
    frames();
    s.list();
  };
  await back(() => s.has({ kind: "text", title: "Log", body: "two" }));
  await expect(view(page)).toContainText("two");
  await back(() => {});
  await expect(picture(page)).toHaveCount(0);
  // The seat gone, the view goes too.
  s.has({ kind: "text", title: "Log", body: "three" });
  await expect(view(page)).toBeVisible();
  s.signal.send({ t: "meeting_left", room: s.room, reason: "ended", by: "kerem" });
  await expect(picture(page)).toHaveCount(0);
});

test("the same view shown again keeps the place the person is reading, and another starts at its top", async ({ page, request }) => {
  const s = await seated(page, request);
  const lines = n => Array.from({ length: n }, (_, i) => `line ${i}`).join("\n");
  s.has({ kind: "text", title: "Log", body: lines(300) });
  await expect(view(page)).toContainText("line 299");
  // A long view is scrolled inside its place, to its last line.
  const inside = await view(page).evaluate(el => [el.scrollHeight - el.clientHeight, el.parentElement.clientHeight - el.offsetHeight]);
  expect(inside[0]).toBeGreaterThan(900);
  expect(inside[1]).toBe(0);
  await view(page).evaluate(el => { el.scrollTop = 900; });
  s.has({ kind: "text", title: "Log", body: lines(301) });
  await expect(view(page)).toContainText("line 300");
  expect(await view(page).evaluate(el => el.scrollTop)).toBe(900);
  s.has({ kind: "text", title: "Other", body: lines(300) });
  await expect(view(page)).toContainText("Other");
  expect(await view(page).evaluate(el => el.scrollTop)).toBe(0);
});

test("nothing of it shows where the server gives no agent the screen, or the loca turned Meeting off", async ({ page, request }) => {
  await seated(page, request, { features: ["meeting", "meeting_screen"] });
  await expect(row(page)).toBeVisible();
  await expect(give(page)).toHaveCount(0);
  await expect(row(page).locator(".meeting-agentstage")).toBeHidden();
});

test("Meeting turned off in the loca takes the button away while the meeting goes on", async ({ page, request }) => {
  await seated(page, request);
  await expect(give(page)).toBeVisible();
  await page.evaluate(() => { state.settings = { ...state.settings, extensions: state.settings.extensions.filter(id => id !== "meeting") }; renderSettings(); });
  await expect(row(page).locator(".meeting-agentstage")).toBeHidden();
  await expect(page.locator("#meetingPanel")).toBeVisible();
});

for (const [name, viewport] of [["upright", { width: 390, height: 844 }], ["sideways", { width: 844, height: 390 }]]) {
  test.describe(`a phone ${name}`, () => {
    test.use({ viewport, hasTouch: true, isMobile: true });
    test("the panel folds as the agent gets the screen, and the view fits the phone", async ({ page, request }) => {
      const s = await seated(page, request);
      s.has({ kind: "diff", title: "Fix the limit", body: `@@ -1 +1 @@\n-${"long ".repeat(60)}\n+short` });
      await expect(view(page)).toBeVisible();
      await expect(page.locator("#meetingPanel")).toHaveClass(/minimized/);
      const box = await picture(page).boundingBox();
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(viewport.width);
      expect(box.y + box.height).toBeLessThanOrEqual(viewport.height);
      expect(await page.evaluate(() => document.scrollingElement.scrollWidth)).toBeLessThanOrEqual(viewport.width);
      // The agent's name is whole, whatever the buttons beside it need.
      expect(await page.locator("#screenStageWho").evaluate(el => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
      await expect(page.getByRole("button", { name: "Full screen" })).toBeVisible();
      const stop = await page.locator("#screenStageStop").boundingBox();
      expect(stop.height).toBeGreaterThanOrEqual(32);
      expect(stop.x + stop.width).toBeLessThanOrEqual(viewport.width);
    });
  });
}
