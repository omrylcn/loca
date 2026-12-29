// Agents in a Meeting, in the page: Add agent and its menu, the agent's row, Ask by voice and typed, the answer card, the chat chip, the strip and Call information.
//
// The audio channel is the test's (support/meeting.js fakeChannel): it sees
// meeting_agent and answers with rosters that carry `agents`. The agents
// are real seats of the file's server, connected by a WebSocket here, and
// answer through the REST post. The browser's recogniser is a fake the test
// drives: it hears words (hear), settles a phrase (say), and ends.
const { test, expect } = require("./support/suite")(__filename);
const { MASTER, stage, openAs, fakeChannel, fakeMedia, roster, joinAndConnect, principalOf } = require("./support/meeting");

let sockets = [], pageErrors = [];
test.beforeEach(({ page }) => {
  sockets = []; pageErrors = [];
  page.on("pageerror", error => pageErrors.push(error.message));
});
test.afterEach(() => {
  for (const socket of sockets) socket.close();
  expect(pageErrors).toEqual([]);
});

async function fakeRecognizer(page, { present = true, phone = false } = {}) {
  await page.addInitScript(({ present, phone }) => {
    window.askRuns = [];
    if (phone) Object.defineProperty(navigator, "userAgent", { configurable: true, get: () => "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1" });
    if (!present) { delete window.SpeechRecognition; delete window.webkitSpeechRecognition; return; }
    class Recognizer {
      constructor() { this.index = 0; window.askRuns.push(this); }
      start() { this.started = true; this.onstart?.(); }
      stop() { this.stopped = true; if (this.pending) this.say(this.pending); this.onend?.(); }
      abort() { this.aborted = true; this.onend?.(); }
      results(text, final) {
        const result = [{ transcript: text }];
        result.isFinal = final;
        const results = [];
        results[this.index] = result;
        this.onresult?.({ resultIndex: this.index, results });
        if (final) this.index += 1;
      }
      hear(text) { this.pending = text; this.results(text, false); }
      say(text) { this.pending = ""; this.results(text, true); }
      end() { this.onend?.(); }
    }
    Object.defineProperty(window, "SpeechRecognition", { configurable: true, value: Recognizer });
    delete window.webkitSpeechRecognition;
  }, { present, phone });
}
// An agent of the Building seated in `room` by invite, connected by its own socket.
async function seatAgent(page, request, room, first) {
  const name = `${first}-${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`.replace(/\d/g, d => "abcdefghij"[d]);
  const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "agent" } });
  expect(admitted.ok(), await admitted.text()).toBeTruthy();
  const { token } = await admitted.json();
  const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
  expect(invited.ok(), await invited.text()).toBeTruthy();
  const session = (await (await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "agent" } })).json()).session_token;
  const base = new URL(test.info().project.use.baseURL);
  const frames = [];
  const socket = new WebSocket(`ws://${base.host}/ws?room=${encodeURIComponent(room)}&name=${name}&type=agent`, ["loca.v1", `loca.session.${session}`]);
  sockets.push(socket);
  socket.addEventListener("message", event => frames.push(JSON.parse(event.data).t));
  await expect.poll(() => frames.includes("history")).toBe(true);
  await expect.poll(() => page.evaluate(n => state.members.some(p => p.name === n && p.principal_id), name)).toBe(true);
  return { name, session, id: await principalOf(request, name), room, socket };
}
async function answer(request, agent, text, replyTo = null) {
  const r = await request.post(`/rooms/${encodeURIComponent(agent.room)}/messages`, {
    headers: { "x-session-token": agent.session }, data: { sender: agent.name, sender_type: "agent", text, ...(replyTo ? { reply_to: replyTo } : {}) } });
  expect(r.ok(), await r.text()).toBeTruthy();
  return (await r.json()).id;
}
// Ada seated in a running meeting of her loca, with `agents` connected there (none in the meeting yet).
async function inMeeting(page, request, { agents = ["backend"], recognizer = {} } = {}) {
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  await fakeRecognizer(page, recognizer);
  const signal = await fakeChannel(page, me);
  await openAs(page, me, s.room);
  const seated = [];
  for (const first of agents) seated.push(await seatAgent(page, request, s.room, first));
  const people = [[me.name, me.id, 1], ["ece", "p-ece", 2]];
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now() - 60_000, full: false }] });
  await joinAndConnect(page, signal, s.room, { people });
  let rev = 1;
  const withAgents = list => signal.send({ ...roster(s.room, ++rev, people),
    agents: list.map(a => ({ principal_id: a.id, name: a.name, added_by: me.name })) });
  return { ...s, me, signal, agents: seated, withAgents };
}
const panel = page => page.locator("#meetingPanel");
const agentRow = (page, agent) => page.locator(`#meetingPanel .meeting-agent[data-agent="${agent.id}"]`);
const askBox = (page, agent) => agentRow(page, agent).locator(".meeting-askbox");
const posted = (request, room) => request.get(`/rooms/${encodeURIComponent(room)}/messages?limit=50`, { headers: MASTER }).then(r => r.json())
  .then(list => (Array.isArray(list) ? list : list.messages || []).filter(m => m.sender_type === "user"));

test("Add agent lists the loca's agents, greys those that cannot come, and the row comes with the roster and goes by Remove", async ({ page, request }) => {
  const s = await inMeeting(page, request, { agents: ["backend", "docs", "release", "review"] });
  const [backend, docs, release, review] = s.agents;
  const agents = panel(page).locator(".meeting-agents");
  await expect(agents.getByRole("heading", { name: "Agents" })).toBeVisible();
  await agents.getByRole("button", { name: "Add agent" }).click();
  const menu = panel(page).getByRole("menu", { name: "Add agent" });
  await expect(menu.getByRole("menuitem")).toHaveCount(4);
  for (const a of s.agents) await expect(menu.getByRole("menuitem", { name: `@${a.name}` })).not.toHaveAttribute("aria-disabled", "true");
  await menu.getByRole("menuitem", { name: `@${backend.name}` }).click();
  await expect.poll(() => s.signal.sent("meeting_agent")).toEqual([{ t: "meeting_agent", room: s.room, agent: backend.id, seated: true }]);
  await expect(menu).toBeHidden();

  // The roster brings the row, with the soft tone: the agents' own mark (*), the @name, the state, Ask.
  const tones = () => page.evaluate(() => __soundLog.filter(x => x.kind === "meeting").length);
  const before = await tones();
  s.withAgents([backend]);
  await expect.poll(tones).toBe(before + 1);
  await expect(agentRow(page, backend)).toBeVisible();
  await expect(agentRow(page, backend).locator(".face-agent")).toHaveText("*");
  await expect(agentRow(page, backend)).toContainText(`@${backend.name}`);
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("ready");
  await expect(agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` })).toBeVisible();

  // One already in the meeting, and every one once three are, is greyed, with no reason.
  await agents.getByRole("button", { name: "Add agent" }).click();
  await expect(menu.getByRole("menuitem", { name: `@${backend.name}` })).toHaveAttribute("aria-disabled", "true");
  await expect(menu.getByRole("menuitem", { name: `@${docs.name}` })).not.toHaveAttribute("aria-disabled", "true");
  s.withAgents([backend, docs, release]);
  await expect(menu.getByRole("menuitem", { name: `@${review.name}` })).toHaveAttribute("aria-disabled", "true");
  await expect(menu).not.toContainText("not connected");
  await menu.getByRole("menuitem", { name: `@${review.name}` }).click({ force: true });
  await expect.poll(() => s.signal.sent("meeting_agent").length).toBe(1);
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await expect(agents.getByRole("button", { name: "Add agent" })).toBeFocused();

  // A refusal is said in the block, and the seat stays.
  s.signal.send({ t: "meeting_error", room: s.room, for: "meeting_agent", code: "full" });
  await expect(agents.locator(".meeting-agentwarn")).toHaveText("A meeting takes at most 3 agents.");
  await expect(panel(page)).toBeVisible();
  expect(s.signal.sent("meeting_leave")).toEqual([]);

  // Remove from meeting, from the row's menu.
  await agentRow(page, docs).getByRole("button", { name: `Actions for @${docs.name}` }).click();
  await agentRow(page, docs).getByRole("menuitem", { name: "Remove from meeting" }).click();
  await expect.poll(() => s.signal.sent("meeting_agent").at(-1)).toEqual({ t: "meeting_agent", room: s.room, agent: docs.id, seated: false });
  s.withAgents([backend, release]);
  await expect(agentRow(page, docs)).toHaveCount(0);
  expect(await tones()).toBe(before + 2);
  await expect(panel(page).locator(".meeting-agent")).toHaveCount(2);
});

test("Ask by voice: the notice first, the words shown plainly, nothing posted until the second press; Esc drops them", async ({ page, request }) => {
  const s = await inMeeting(page, request);
  const [backend] = s.agents;
  s.withAgents([backend]);
  const ask = agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` });

  // Esc drops what was heard, and nothing goes.
  await ask.click();
  await expect(askBox(page, backend)).toContainText(`Listening… speak to @${backend.name}`);
  await expect(askBox(page, backend).locator(".meeting-asknotice")).toContainText("Your browser may send audio to its speech service.");
  await expect(askBox(page, backend).locator(".meeting-asknotice")).toContainText("Nothing is sent until you press Send.");
  await page.evaluate(() => askRuns[0].say("forget this"));
  await expect(askBox(page, backend).locator(".meeting-askwords")).toHaveText("forget this");
  await askBox(page, backend).getByRole("button", { name: "Send" }).focus();
  await page.keyboard.press("Escape");
  await expect(askBox(page, backend)).toBeHidden();
  await expect.poll(() => page.evaluate(() => askRuns[0].aborted)).toBe(true);
  await expect(ask).toBeFocused();

  // The notice is shown once; a pause sends nothing; the second press of Ask posts.
  // Muted, voice typing would be allowed, but not while Ask listens.
  await panel(page).getByRole("button", { name: "Mute microphone" }).click();
  await ask.click();
  await expect.poll(() => page.evaluate(() => askRuns.length)).toBe(2);
  await expect(askBox(page, backend)).toContainText(`Listening… speak to @${backend.name}`);
  await expect(askBox(page, backend).locator(".meeting-asknotice")).toBeHidden();
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLiveStatus")).toContainText("Send or cancel your question to the agent to use voice typing.");
  expect(await page.evaluate(() => askRuns.length)).toBe(2);
  await expect(askBox(page, backend)).toContainText(`Listening… speak to @${backend.name}`);
  await page.evaluate(() => { askRuns[1].say("is four twelve merged"); askRuns[1].hear("on staging"); });
  await expect(askBox(page, backend).locator(".meeting-askwords")).toHaveText("is four twelve merged on staging");
  await expect(agentRow(page, backend).getByRole("button", { name: `Send to @${backend.name}` })).toHaveAttribute("aria-pressed", "true");
  expect(await posted(request, s.room)).toEqual([]);
  const request1 = page.waitForRequest(r => r.method() === "POST" && r.url().endsWith(`/rooms/${s.room}/messages`));
  await agentRow(page, backend).getByRole("button", { name: `Send to @${backend.name}` }).click();
  const body = (await request1).postDataJSON();
  expect(body).toMatchObject({ sender: s.me.name, sender_type: "user", target: backend.name, text: `@${backend.name} is four twelve merged on staging`, meeting: true });
  await expect(askBox(page, backend)).toBeHidden();
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("asked · waiting");
  await expect(page.locator("#feed .row", { hasText: "is four twelve merged on staging" })).toBeVisible();
});

test("a message said in the meeting carries the chip beside its time; an ordinary one none", async ({ page, request }) => {
  const s = await inMeeting(page, request, { recognizer: { present: false } });
  const [backend] = s.agents;
  s.withAgents([backend]);
  await agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` }).click();
  await askBox(page, backend).getByRole("textbox").fill("which branch is on staging");
  await askBox(page, backend).getByRole("button", { name: "Send" }).click();
  const asked = page.locator("#feed .row.mine", { hasText: "which branch is on staging" });
  await expect(asked).toBeVisible();
  // The server keeps the mark only for a seat in its own running meeting (crates/server/tests/ws/meeting_mark.rs);
  // this spec's meeting is the test's, so the line is drawn as the server sends a marked one.
  await page.evaluate(([room, sender, target]) => addMsg({ id: 900000000 + Math.floor(Math.random() * 1e6), room, sender, sender_type: "user", target,
    text: `@${target} which tag is on staging`, ts: Date.now(), meeting: Date.now() - 60_000 }, { live: true }), [s.room, s.me.name, backend.name]);
  const row = page.locator("#feed .row", { hasText: "which tag is on staging" });
  await expect(row.locator(".meetingsaid")).toHaveText("said in the meeting");
  await expect(row.locator(".meetingsaid")).toHaveAttribute("title", "Said to the agent in a live meeting");
  await expect(row.locator(".meetingsaid")).toHaveCount(1);
  await page.locator("#msg").fill("an ordinary line");
  await page.locator("#msg").press("Enter");
  await expect(page.locator("#feed .row.mine", { hasText: "an ordinary line" })).toBeVisible();
  await expect(page.locator("#feed .row.mine", { hasText: "an ordinary line" }).locator(".meetingsaid")).toHaveCount(0);
});

test("the answer card shows the agent's reply to the Ask, not its other messages, and Open in chat goes to it", async ({ page, request }) => {
  const s = await inMeeting(page, request);
  const [backend] = s.agents;
  s.withAgents([backend]);
  await agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` }).click();
  await page.evaluate(() => askRuns[0].say("what blocks the release"));
  await askBox(page, backend).getByRole("button", { name: "Send" }).click();
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("asked · waiting");
  const asked = (await posted(request, s.room)).at(-1).id;

  // Replying… while the agent types; an unrelated line is no answer.
  backend.socket.send(JSON.stringify({ t: "typing", on: true }));
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("replying…");
  await answer(request, backend, "Unrelated: the nightly build is green.");
  await expect(page.locator("#feed .row", { hasText: "nightly build is green" })).toBeVisible();
  await expect(agentRow(page, backend).locator(".meeting-answer")).toBeHidden();

  const long = "The second review of the retry fix. It has one approval and its checks are green on staging, and it needs one more review before it can merge; the release waits on it and nothing else.";
  const replyId = await answer(request, backend, long, asked);
  const card = agentRow(page, backend).locator(".meeting-answer");
  await expect(card).toBeVisible();
  await expect(card.locator(".meeting-answertext")).toHaveText(long);
  await expect(card.locator(".meeting-answerhead")).toContainText(`@${backend.name}`);
  await expect(card.locator("time")).toBeVisible();
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("ready");
  // Three lines at most.
  const lines = await card.locator(".meeting-answertext").evaluate(el => Math.round(el.getBoundingClientRect().height / parseFloat(getComputedStyle(el).lineHeight)));
  expect(lines).toBeLessThanOrEqual(3);
  await page.locator("#feed").evaluate(feed => { feed.scrollTop = 0; });
  await card.getByRole("button", { name: "Open in chat" }).click();
  await expect(page.locator(`#feed .row[data-id="${replyId}"]`)).toBeInViewport();
});

test("with no reply to the Ask, the card shows the agent's newest message after two minutes", async ({ page, request }) => {
  const s = await inMeeting(page, request);
  const [backend] = s.agents;
  await page.clock.install();
  s.withAgents([backend]);
  await agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` }).click();
  await page.evaluate(() => askRuns[0].say("status of the deploy"));
  await askBox(page, backend).getByRole("button", { name: "Send" }).click();
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("asked · waiting");
  await answer(request, backend, "The deploy finished at noon.");
  await expect(page.locator("#feed .row", { hasText: "The deploy finished at noon." })).toBeVisible();
  await expect(agentRow(page, backend).locator(".meeting-answer")).toBeHidden();
  await page.clock.runFor(121_000);
  await expect(agentRow(page, backend).locator(".meeting-answertext")).toHaveText("The deploy finished at noon.");
});

test("without a recogniser the Ask is a typed field; Enter posts the same message", async ({ page, request }) => {
  const s = await inMeeting(page, request, { recognizer: { present: false } });
  const [backend] = s.agents;
  s.withAgents([backend]);
  await agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` }).click();
  const field = askBox(page, backend).getByRole("textbox", { name: `Type to @${backend.name}` });
  await expect(field).toBeFocused();
  await expect(askBox(page, backend)).toContainText(`Type to @${backend.name}`);
  await field.fill("who reviews the retry fix");
  const sent = page.waitForRequest(r => r.method() === "POST" && r.url().endsWith(`/rooms/${s.room}/messages`));
  await field.press("Enter");
  expect((await sent).postDataJSON()).toMatchObject({ target: backend.name, text: `@${backend.name} who reviews the retry fix`, meeting: true });
  await expect(askBox(page, backend)).toBeHidden();
});

test("on a phone the Ask is typed, even where the browser has a recogniser, and Open in chat folds the panel", async ({ page, request }) => {
  await page.setViewportSize({ width: 400, height: 860 });
  const s = await inMeeting(page, request, { recognizer: { phone: true } });
  const [backend] = s.agents;
  s.withAgents([backend]);
  await agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` }).click();
  await expect(askBox(page, backend).getByRole("textbox", { name: `Type to @${backend.name}` })).toBeVisible();
  expect(await page.evaluate(() => askRuns.length)).toBe(0);
  await askBox(page, backend).getByRole("button", { name: "Cancel" }).click();
  await expect(askBox(page, backend)).toBeHidden();
  expect(await posted(request, s.room)).toEqual([]);
  await agentRow(page, backend).getByRole("button", { name: `Ask @${backend.name}` }).click();
  await askBox(page, backend).getByRole("textbox").fill("is the tag signed");
  await askBox(page, backend).getByRole("button", { name: "Send" }).click();
  await expect(agentRow(page, backend).locator(".meeting-agentstate")).toHaveText("asked · waiting");
  const replyId = await answer(request, backend, "Yes, the tag is signed.", (await posted(request, s.room)).at(-1).id);
  await agentRow(page, backend).getByRole("button", { name: "Open in chat" }).click();
  await expect(panel(page)).toHaveClass(/minimized/);
  await expect(page.locator(`#feed .row[data-id="${replyId}"]`)).toBeInViewport();
});

test("the strip counts the meeting's agents, and Call information says who may come and that agents hear nothing", async ({ page, request }) => {
  const s = await stage(request, { members: ["ada"] });
  await fakeMedia(page);
  const signal = await fakeChannel(page, s.people.ada);
  await openAs(page, s.people.ada, s.room);
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 4, started_at: Date.now() - 60_000, full: false, agents: 1 }] });
  await expect(page.locator("#meetingStrip")).toContainText("4 people·1 agent·");
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 4, started_at: Date.now() - 60_000, full: false, agents: 2 }] });
  await expect(page.locator("#meetingStrip")).toContainText("4 people·2 agents·");
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 4, started_at: Date.now() - 60_000, full: false }] });
  await expect(page.locator("#meetingStrip")).not.toContainText("agent");
  await joinAndConnect(page, signal, s.room, { people: [[s.people.ada.name, s.people.ada.id, 1]] });
  await panel(page).getByText("Call information").click();
  await expect(panel(page).locator(".meeting-details")).toContainText("Up to 12 people seated at this loca, with sound. People may bring in up to 3 agents seated here; agents hear no sound and answer in writing; your own browser reads the answer aloud.");
});
