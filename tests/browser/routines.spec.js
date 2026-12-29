// The Routines tab: cards by state, Done and Undo, the past, the form, what each role is offered, its dot, live frames, refusals, and nothing while it is off.
//
// The loca and its people are the suite server's own. The routines
// themselves are answered here as docs/protocol.md section 10 gives them
// (fakeRoutines), because a period turns overdue only days after it was made;
// the last test runs the whole way against the server.
const { test, expect } = require("./support/suite")(__filename);
const { MASTER, stage, openAs } = require("./support/meeting");
const { personKnown } = require("./support/ready");

const HOUR = 3600_000, DAY = 24 * HOUR;
// Every page here reads its clock in one zone, so the words can be written out.
test.use({ timezoneId: "Europe/Istanbul", locale: "en-GB" });
const OFFSET = 180;

async function stageLoca(request, members = ["ana", "bo"], extensions = ["routines"]) {
  const s = await stage(request, { members });
  for (const id of extensions) {
    const on = await request.put(`/rooms/${s.room}/extensions/${id}`, { headers: MASTER });
    expect(on.ok(), await on.text()).toBeTruthy();
  }
  return s;
}

const local = ts => new Date(ts + OFFSET * 60_000);
// A routine as the server answers it, due `due` (Unix ms), weekly.
function weekly(room, id, owner, due, state, more = {}) {
  const at = local(due);
  const period = { key: `2026-W${40 + id}`, due_at: due, state, ...(more.period || {}) };
  return {
    id, room, rev: 1, title: `Routine ${id}`, owner, cadence: "weekly", day: ((at.getUTCDay() + 6) % 7) + 1,
    due_minute: at.getUTCHours() * 60 + at.getUTCMinutes(), utc_offset_min: OFFSET, watchers: [], created_by: "deniz",
    paused: false, created_at: due - 60 * DAY, next_due_at: due > Date.now() ? due : due + 7 * DAY, history: [], can_finish: true, ...more, period,
  };
}
function paused(room, id, owner, more = {}) {
  const { period, next_due_at, ...routine } = weekly(room, id, owner, Date.now(), "due", { paused: true, ...more });
  return routine;
}

// The routes under /rooms/{room}/routines answered by the test. `self.refuse`:
// {status, text} or "offline" for the next writes; `self.writes`: each one sent.
async function fakeRoutines(page, room, { routines = [], canManage = false, people = [] } = {}) {
  const self = { routines, canManage, people, writes: [], reads: 0, refuse: null, hold: null, rolls: null };
  await page.route(url => url.pathname.startsWith(`/rooms/${room}/routines`), async route => {
    const request = route.request();
    const [, id, act] = /\/routines(?:\/(\d+))?(?:\/(\w+))?$/.exec(new URL(request.url()).pathname);
    if (request.method() === "GET") {
      self.reads += 1;
      return route.fulfill({ json: { routines: self.routines, can_manage: self.canManage, people: self.people } });
    }
    const body = request.postDataJSON();
    self.writes.push({ method: request.method(), id: id ? Number(id) : null, act: act || null, body });
    if (self.hold) await self.hold;
    if (self.refuse === "offline") return route.abort();
    if (self.refuse) return route.fulfill({ status: self.refuse.status, body: self.refuse.text });
    const held = self.routines.find(r => r.id === Number(id));
    if (request.method() === "DELETE") {
      self.routines = self.routines.filter(r => r !== held);
      return route.fulfill({ status: 204 });
    }
    if (request.method() === "POST" && !id) {
      const made = { ...weekly(room, 90 + self.writes.length, body.owner, Date.now() + 2 * DAY, "upcoming"), ...body };
      self.routines = [...self.routines, made];
      return route.fulfill({ status: 201, json: made });
    }
    const next = { ...held, rev: held.rev + 1 };
    if (act === "done") next.period = { ...held.period, state: "done", done_by: self.me, done_at: Date.now(), ...(body.note ? { note: body.note } : {}) };
    if (act === "done" && self.rolls) {
      // A late Done: the answer already shows the next period.
      next.history = [next.period, ...held.history];
      next.period = { ...self.rolls, state: "upcoming" };
    } else if (act === "undone") {
      const { key, due_at } = held.period;
      next.period = { key, due_at, state: due_at + DAY <= Date.now() ? "overdue" : due_at <= Date.now() ? "due" : "upcoming" };
    } else if (act !== "done") Object.assign(next, body, body.paused === false ? { paused_reason: undefined } : {});
    self.routines = self.routines.map(r => (r === held ? next : r));
    return route.fulfill({ json: next });
  });
  return self;
}
const frame = (page, f) => page.evaluate(f => onFrame(f), f);

const peopleOf = s => [
  { principal_id: s.people.smaster.id, name: s.people.smaster.name, kind: "user", seated: true },
  ...["ana", "bo"].filter(n => s.people[n]).map(n => ({ principal_id: s.people[n].id, name: s.people[n].name, kind: "user", seated: true })),
  { principal_id: "p-codex", name: "codex", kind: "agent", seated: true },
];
async function pageAs(browser, s, who, fake) {
  const page = await browser.newPage();
  const server = await fakeRoutines(page, s.room, { people: peopleOf(s), ...fake });
  server.me = s.people[who].id;
  await openAs(page, s.people[who], s.room, { extension: false });
  await page.locator("#tabRoutines").click();
  await expect(page.locator("#routinesPanel")).toBeVisible();
  return { page, server };
}
const card = (page, title) => page.locator(".rtcard", { has: page.locator(".rttitle", { hasText: title }) });

test("the cards stand overdue, due, upcoming, done, paused, each with its words", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const { ana, bo } = s.people;
  const now = Date.now();
  const doneToday = weekly(s.room, 4, bo.id, now + DAY, "done", { title: "Tidy the wiki", next_due_at: now + 8 * DAY,
    period: { done_by: bo.id, done_at: now - 60_000, note: "Two pages <b>merged</b>" } });
  const { page } = await pageAs(browser, s, "ana", { routines: [
    paused(s.room, 5, ana.id, { title: "Renew the certificate" }), doneToday,
    weekly(s.room, 3, "p-codex", now + 3 * DAY, "upcoming", { title: "Check the backups", watchers: [ana.id] }),
    weekly(s.room, 2, ana.id, now - 60_000, "due", { title: "Send the report" }),
    weekly(s.room, 1, bo.id, now - 2 * DAY, "overdue", { title: "<img src=x onerror=alert(1)>" }),
  ] });
  await expect(page.locator(".rttitle")).toHaveText(["<img src=x onerror=alert(1)>", "Send the report", "Check the backups", "Tidy the wiki", "Renew the certificate"]);
  await expect(page.locator(".rtcard img")).toHaveCount(0);
  await expect(page.locator(".rtstate")).toHaveText(["Overdue", /^Due (today|yesterday)$/, "Upcoming", `Done by @${bo.name}`, "Paused"]);
  await expect(card(page, "Check the backups").locator(".rtowner")).toHaveText("@codex Agent");
  await expect(card(page, "Check the backups").locator(".rtothers")).toHaveText(`Also reminded: @${ana.name}`);
  await expect(card(page, "Tidy the wiki")).toContainText("Two pages <b>merged</b>");
  await expect(card(page, "Tidy the wiki")).toContainText("Next due");
  // The owner's name opens the owner's card.
  await card(page, "Send the report").locator(".rtowner [data-person-ref]").click();
  await expect(page.locator("#personCard")).toBeVisible();
  await page.close();
});

test("a schedule is said in the reader's time, with the routine's own where they differ", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  const at = { due_minute: 600, day: 1 };
  const due = Date.now() + 2 * DAY;
  const { page } = await pageAs(browser, s, "ana", { routines: [
    weekly(s.room, 1, s.people.ana.id, due, "upcoming", { title: "A", ...at }),
    weekly(s.room, 2, s.people.ana.id, due + 1, "upcoming", { title: "B", ...at, utc_offset_min: 0 }),
    weekly(s.room, 3, s.people.ana.id, due + 2, "upcoming", { title: "C", day: 7, due_minute: 1380, utc_offset_min: 0 }),
    weekly(s.room, 4, s.people.ana.id, due + 3, "upcoming", { title: "D", cadence: "monthly", ...at }),
    weekly(s.room, 5, s.people.ana.id, due + 4, "upcoming", { title: "E", cadence: "monthly", day: 31, due_minute: 540, utc_offset_min: -210 }),
    weekly(s.room, 6, s.people.ana.id, due + 5, "upcoming", { title: "F", cadence: "monthly", day: 1, due_minute: 1380, utc_offset_min: 0 }),
  ] });
  await expect(page.locator(".rtschedule")).toHaveText([
    "Every Monday at 10:00",
    "Every Monday at 13:00 your time (10:00 UTC)",
    "Every Monday at 02:00 your time (Sunday 23:00 UTC)",
    "Every month on the 1st at 10:00",
    "Every month on the 31st, or its last day, at 15:30 your time (09:00 UTC-3:30)",
    "Every month on the 1st at 23:00 UTC (02:00 the day after, your time)",
  ]);
  await page.close();
});

test("a member reads, marks only their own done with a note, and is offered no control", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const now = Date.now();
  const { page, server } = await pageAs(browser, s, "ana", { routines: [
    weekly(s.room, 1, s.people.ana.id, now - 60_000, "due", { title: "Mine" }),
    weekly(s.room, 2, s.people.bo.id, now - 30_000, "due", { title: "Theirs" }),
  ] });
  await expect(page.locator(".rtcard")).toHaveCount(2);
  await expect(page.locator("#routineNew")).toBeHidden();
  await expect(page.locator(".rtmanage")).toHaveCount(0);
  await expect(card(page, "Theirs").locator('[data-rt-act="done"]')).toHaveCount(0);
  const mine = card(page, "Mine");
  await mine.getByRole("button", { name: "Add a note: Mine" }).click();
  await expect(mine.locator(".rtnote")).toBeFocused();
  await page.keyboard.type("Sent to everyone");
  // Another change arrives: the words, the focus and the caret stay.
  await frame(page, { t: "routine", routine: { ...server.routines[0], rev: 2, can_finish: undefined, title: "Mine, renamed" } });
  await expect(card(page, "Mine, renamed").locator(".rtnote")).toHaveValue("Sent to everyone");
  await expect(card(page, "Mine, renamed").locator(".rtnote")).toBeFocused();
  server.routines[0].rev = 2;
  await page.keyboard.press("Enter");
  await expect(card(page, "Mine").locator(".rtstate")).toHaveText(`Done by @${s.people.ana.name}`);
  await expect(card(page, "Mine")).toContainText("Sent to everyone");
  expect(server.writes).toEqual([{ method: "POST", id: 1, act: "done", body: { period: "2026-W41", note: "Sent to everyone" } }]);
  await page.close();
});

test("Enter held on a late Done marks that week alone, not the next one it makes way for", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const now = Date.now();
  const { page, server } = await pageAs(browser, s, "ana", { routines: [weekly(s.room, 1, s.people.ana.id, now - 5 * DAY, "overdue", { title: "Mine" })] });
  server.rolls = { key: "2026-W42", due_at: now + 2 * DAY };
  const done = card(page, "Mine").locator('[data-rt-act="done"]');
  await done.focus();
  await page.keyboard.down("Enter");
  await expect(card(page, "Mine").locator(".rtstate")).toHaveText("Upcoming");
  await expect(card(page, "Mine").locator(".rttitle")).toBeFocused();
  await page.keyboard.down("Enter"); // the key's own repeat
  await page.keyboard.up("Enter");
  await expect(done).toBeEnabled();
  expect(server.writes).toEqual([{ method: "POST", id: 1, act: "done", body: { period: "2026-W41" } }]);
  await page.close();
});

test("frames keep the list live: a new one, an older rev, a removed one; the owner decides Done", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const due = Date.now() - 60_000;
  const first = weekly(s.room, 1, s.people.bo.id, due, "due", { title: "Now", rev: 5 });
  const { page, server } = await pageAs(browser, s, "ana", { routines: [first] });
  await expect(page.locator(".rttitle")).toHaveText(["Now"]);
  await frame(page, { t: "routine", routine: bare({ ...first, rev: 4, title: "Before" }) });
  await expect(page.locator(".rttitle")).toHaveText(["Now"]);
  await expect(page.locator('[data-rt-act="done"]')).toHaveCount(0);
  await frame(page, { t: "routine", routine: bare({ ...first, rev: 6, owner: s.people.ana.id }) });
  await expect(page.locator('[data-rt-act="done"]')).toHaveCount(1);
  await frame(page, { t: "routine", routine: bare(weekly(s.room, 2, s.people.bo.id, due - 3 * DAY, "overdue", { title: "Added" })) });
  await expect(page.locator(".rttitle")).toHaveText(["Added", "Now"]);
  await frame(page, { t: "routine_removed", id: 1 });
  await expect(page.locator(".rttitle")).toHaveText(["Added"]);
  // A frame that was still on its way brings nothing back.
  await frame(page, { t: "routine", routine: bare({ ...first, rev: 9 }) });
  await expect(page.locator(".rttitle")).toHaveText(["Added"]);
  // Someone the page has no name for: the list is read once more, and only once.
  const reads = server.reads;
  const added = weekly(s.room, 3, "p-new", due, "due", { title: "By a newcomer" });
  server.routines = [added];
  server.people = [...server.people, { principal_id: "p-new", name: "lale", kind: "user", seated: true }];
  await frame(page, { t: "routine", routine: bare(added) });
  await expect(card(page, "By a newcomer").locator(".rtowner")).toHaveText("@lale Person");
  await frame(page, { t: "routine", routine: bare({ ...added, rev: 2, watchers: ["p-nobody"] }) });
  await expect(card(page, "By a newcomer").locator(".rtothers")).toHaveText("Also reminded: someone who left");
  await frame(page, { t: "routine", routine: bare({ ...added, rev: 3, watchers: ["p-nobody"] }) });
  await expect.poll(() => server.reads).toBe(reads + 2);
  await page.close();
});

test("the past is shown on demand: done by whom and when, or missed", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const due = Date.now() + DAY;
  const { page } = await pageAs(browser, s, "ana", { routines: [weekly(s.room, 1, s.people.ana.id, due, "upcoming", { title: "R", history: [
    { key: "2026-W51", due_at: due - 7 * DAY, state: "missed" },
    { key: "2026-W50", due_at: due - 14 * DAY, state: "done", done_by: s.people.bo.id, done_at: due - 14 * DAY + HOUR, note: "By phone" },
  ] })] });
  const toggle = page.getByRole("button", { name: "Show past weeks: R" });
  await expect(page.locator(".rtpast")).toHaveCount(0);
  await toggle.focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".rtpast li")).toHaveCount(2);
  await expect(page.locator(".rtpast li").nth(0)).toContainText("Missed");
  await expect(page.locator(".rtpast li").nth(1)).toContainText(`Done by @${s.people.bo.name}`);
  await expect(page.locator(".rtpast li").nth(1)).toContainText("By phone");
  const hide = page.getByRole("button", { name: "Hide past weeks: R" });
  await expect(hide).toBeFocused();
  await expect(hide).toHaveAttribute("aria-expanded", "true");
  await page.close();
});

test("whoever may manage declares one: the form asks what is missing and sends the reader's own offset", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const { page, server } = await pageAs(browser, s, "smaster", { canManage: true });
  await expect(page.locator("#routinesEmpty")).toBeVisible();
  await expect(page.locator("#routinesEmpty")).toHaveText("No routines here yet.");
  await expect(page.locator(".rtintro")).toContainText("a job that repeats every week or month");
  await page.locator("#routineNew").click();
  const dialog = page.locator("#routineDialog");
  await expect(page.locator("#routineTitle")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("#routineError")).toHaveText("Write what repeats.");
  await page.locator("#routineTitle").fill("Send the invoices");
  await page.locator("#routineSave").click();
  await expect(page.locator("#routineError")).toHaveText("Choose who does it.");
  await expect(page.locator("#routineOwner optgroup")).toHaveCount(2);
  await expect(page.locator("#routineOwner optgroup").first()).toHaveAttribute("label", "People");
  await expect(page.locator("#routineOwner optgroup").last()).toHaveAttribute("label", "Agents");
  await page.locator("#routineOwner").selectOption({ label: "codex" });
  await page.locator("#routineCadence").selectOption("monthly");
  await expect(page.locator("#routineLastDay")).toBeHidden();
  await page.locator("#routineDay").selectOption("31");
  await expect(page.locator("#routineLastDay")).toBeVisible();
  await page.locator("#routineTime").fill("09:30");
  // The owner is not also offered as someone to remind.
  await expect(page.locator("#routineWatchers input")).toHaveCount(3);
  await page.locator("#routineWatchers label", { hasText: s.people.ana.name }).click();
  await page.locator("#routineSave").click();
  await expect(dialog).toBeHidden();
  await expect(page.locator("#routineNew")).toBeFocused();
  await expect(card(page, "Send the invoices")).toBeVisible();
  expect(server.writes).toEqual([{ method: "POST", id: null, act: null, body: {
    title: "Send the invoices", owner: "p-codex", cadence: "monthly", day: 31, due_minute: 570, utc_offset_min: 180, watchers: [s.people.ana.id] } }]);
  await page.close();
});

test("an edit sends only what changed, keeps the routine's own offset until asked, and outlives other changes", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const it = weekly(s.room, 1, s.people.ana.id, Date.now() + DAY, "upcoming", { title: "Report", day: 2, due_minute: 600, utc_offset_min: 60 });
  const { page, server } = await pageAs(browser, s, "smaster", { canManage: true, routines: [it] });
  const edit = card(page, "Report").locator('[data-rt-act="edit"]');
  await edit.click();
  await expect(page.locator("#routineTime")).toHaveValue("10:00");
  await expect(page.locator("#routineZoneNote")).toHaveText("The day and time are in UTC+1, where it was made.");
  await page.locator("#routineTitle").fill("Weekly report");
  await frame(page, { t: "routine", routine: { ...it, rev: 2, watchers: [s.people.bo.id] } });
  await expect(card(page, "Report").locator(".rtothers")).toBeVisible();
  await expect(page.locator("#routineTitle")).toHaveValue("Weekly report");
  await page.locator("#routineDay").selectOption("4");
  await page.locator("#routineSave").click();
  await expect(page.locator("#routineDialog")).toBeHidden();
  await expect(edit).toBeFocused();
  expect(server.writes[0].body).toEqual({ title: "Weekly report", cadence: "weekly", day: 4 });
  // Nothing changed: nothing is sent. The reader's own clock, when asked for.
  await edit.click();
  await page.locator("#routineSave").click();
  await expect(page.locator("#routineDialog")).toBeHidden();
  expect(server.writes).toHaveLength(1);
  await edit.click();
  await page.locator("#routineMyTime").check();
  await page.locator("#routineSave").click();
  await expect.poll(() => server.writes.slice(1).map(w => w.body)).toEqual([{ utc_offset_min: 180 }]);
  await page.close();
});

test("pause, resume, delete with its question; a routine whose owner left asks for one to resume", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const { page, server } = await pageAs(browser, s, "smaster", { canManage: true, routines: [
    weekly(s.room, 1, s.people.ana.id, Date.now() + DAY, "upcoming", { title: "One" }),
    paused(s.room, 2, "p-gone", { title: "Two", paused_reason: "owner_left" }),
  ] });
  server.people.push({ principal_id: "p-gone", name: "kerem", kind: "user", seated: false });
  await page.evaluate(() => routines.load());
  const one = card(page, "One"), two = card(page, "Two");
  await one.getByRole("button", { name: "Pause: One" }).click();
  await expect(one.locator(".rtstate")).toHaveText("Paused");
  await expect(one.locator('[data-rt-act="done"]')).toHaveCount(0);
  await one.getByRole("button", { name: "Resume: One" }).click();
  await expect.poll(() => server.writes.map(w => w.body)).toEqual([{ paused: true }, { paused: false }]);

  await expect(two).toContainText("Paused because its owner left this loca.");
  await two.getByRole("button", { name: "Resume: Two" }).click();
  await expect(page.locator("#routineOwner")).toBeFocused();
  await expect(page.locator("#routineOwner")).toHaveValue("");
  // One who left is offered neither as owner nor as someone to remind.
  await expect(page.locator("#routineDialog")).not.toContainText("kerem");
  await page.locator("#routineSave").click();
  await expect(page.locator("#routineError")).toHaveText("Choose who does it.");
  await page.locator("#routineOwner").selectOption({ label: s.people.bo.name });
  await page.locator("#routineSave").click();
  await expect.poll(() => server.writes.at(-1)).toEqual({ method: "PATCH", id: 2, act: null, body: { owner: s.people.bo.id, paused: false } });

  await one.getByRole("button", { name: "Delete: One" }).click();
  await expect(one.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(one.getByRole("button", { name: "Delete: One" })).toBeFocused();
  expect(server.writes).toHaveLength(3);
  await page.keyboard.press("Enter");
  await one.getByRole("button", { name: "Delete: One" }).click();
  await expect(one).toHaveCount(0);
  expect(server.writes.at(-1)).toMatchObject({ method: "DELETE", id: 1 });
  await page.close();
});

for (const [how, refuse, sentence] of [
  ["401", { status: 401, text: "sign in again" }, "sign in again"],
  ["409", { status: 409, text: "a loca holds at most 50 routines" }, "a loca holds at most 50 routines"],
  ["503", { status: 503, text: "" }, "The server refused it (HTTP 503)."],
  ["offline", "offline", /^The server did not answer\./],
]) {
  test(`a refused write (${how}) is sent once, says why and keeps what was typed`, async ({ browser, request }) => {
    const s = await stageLoca(request);
    const it = weekly(s.room, 1, s.people.smaster.id, Date.now() - 60_000, "due", { title: "Report" });
    const { page, server } = await pageAs(browser, s, "smaster", { canManage: true, routines: [it] });
    server.refuse = refuse;
    const it1 = card(page, "Report");
    await it1.locator('[data-rt-act="note"]').click();
    await page.keyboard.type("half of it");
    await it1.locator('[data-rt-act="done"]').click();
    await expect(it1.locator(".rtsaid")).toHaveText(sentence);
    await expect(it1.locator(".rtnote")).toHaveValue("half of it");
    // Redraws send nothing again.
    await frame(page, { t: "routine", routine: { ...it, rev: 2 } });
    await page.evaluate(() => routinesView.draw());
    expect(server.writes).toHaveLength(1);

    await page.locator("#routineNew").click();
    await page.locator("#routineTitle").fill("Another");
    await page.locator("#routineOwner").selectOption({ label: s.people.ana.name });
    await page.locator("#routineSave").click();
    await expect(page.locator("#routineError")).toHaveText(sentence);
    await expect(page.locator("#routineTitle")).toHaveValue("Another");
    await expect(page.locator("#routineSave")).toBeEnabled();
    await expect(page.locator("#routineSave")).toBeFocused();
    expect(server.writes).toHaveLength(2);
    server.refuse = null;
    await page.locator("#routineSave").click();
    await expect(page.locator("#routineDialog")).toBeHidden();
    await expect(card(page, "Another")).toBeVisible();
    await page.close();
  });
}

test("a second press while the first is on its way sends nothing", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const { page, server } = await pageAs(browser, s, "ana", { routines: [weekly(s.room, 1, s.people.ana.id, Date.now() - 60_000, "due", { title: "R" })] });
  let release;
  server.hold = new Promise(resolve => { release = resolve; });
  await page.locator('[data-rt-act="done"]').click();
  await expect(page.locator('[data-rt-act="done"]')).toBeDisabled();
  await page.evaluate(() => routines.done(1, "again"));
  release();
  await expect(page.locator(".rtstate")).toHaveText(/^Done by/);
  expect(server.writes).toHaveLength(1);
  await page.close();
});

test("a list that cannot be read says so and is tried again on request; a closed loca only reads", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const { page, server } = await pageAs(browser, s, "smaster", { canManage: true, routines: [weekly(s.room, 1, s.people.ana.id, Date.now() - 60_000, "due", { title: "R" })] });
  await expect(page.locator(".rtmanage")).toHaveCount(1);
  delete server.routines[0].period; // as the server answers for a closed loca
  await page.evaluate(() => { state.settings = { ...state.settings, archived: true }; renderSettings(); });
  await expect(page.locator(".rtstate")).toHaveText("Loca closed");
  await expect(page.locator(".rtmanage")).toHaveCount(0);
  await expect(page.locator('[data-rt-act="done"]')).toHaveCount(0);
  await expect(page.locator("#routineNew")).toBeHidden();

  await page.route(`**/rooms/${s.room}/routines`, route => route.fulfill({ status: 503, body: "routines need the Building's database" }));
  await page.reload();
  await personKnown(page);
  await expect.poll(() => page.evaluate(r => (state.rooms || []).some(x => x.room === r), s.room)).toBe(true);
  await page.evaluate(r => joinRoom(r), s.room);
  await page.locator("#tabRoutines").click();
  await expect(page.locator("#routinesError")).toContainText("routines need the Building's database");
  await expect.poll(() => page.evaluate(() => routines.status().status)).toBe("failed");
  await page.unroute(`**/rooms/${s.room}/routines`);
  const reads = server.reads;
  await page.locator('[data-rt-act="reload"]').click();
  await expect(page.locator(".rttitle")).toHaveText(["R"]);
  await expect(page.locator("#routinesError")).toBeHidden();
  expect(server.reads).toBe(reads + 1);
  await page.close();
});

test("the clock alone turns a period: the list is read again when it is due", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const due = Date.now() + 60_000;
  const it = weekly(s.room, 1, s.people.ana.id, due, "due", { title: "R" });
  const page = await browser.newPage();
  await page.clock.install({ time: Date.now() });
  const server = await fakeRoutines(page, s.room, { people: peopleOf(s), routines: [it] });
  await openAs(page, s.people.ana, s.room, { extension: false });
  await page.locator("#tabRoutines").click();
  await expect(page.locator(".rtwhen")).toContainText("Next due");
  const reads = server.reads;
  await page.clock.runFor(70_000);
  await expect.poll(() => server.reads).toBeGreaterThan(reads);
  await expect(page.locator(".rtwhen")).toContainText("Was due");
  await page.close();
});

test("with Routines off nothing of it shows or is asked; turned off in use, the page goes back to the chat", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"], []);
  const page = await browser.newPage();
  const server = await fakeRoutines(page, s.room, { canManage: true, people: peopleOf(s) });
  await openAs(page, s.people.ana, s.room, { extension: false });
  await expect(page.locator("#tabNotes")).toBeVisible();
  await expect(page.locator("#tabRoutines")).toBeHidden();
  await expect(page.locator("#routinesPanel")).toBeHidden();
  expect(server.reads).toBe(0);
  const set = on => request[on ? "put" : "delete"](`/rooms/${s.room}/extensions/routines`, { headers: MASTER });
  await set(true);
  await page.locator("#tabRoutines").click();
  await page.locator("#routineNew").click();
  await expect(page.locator("#routineDialog")).toBeVisible();
  await set(false);
  await expect(page.locator("#tabRoutines")).toBeHidden();
  await expect(page.locator("#routineDialog")).toBeHidden();
  await expect(page.locator("#routinesPanel")).toBeHidden();
  await expect(page.locator("#feed")).toBeVisible();
  await page.close();
});

// A reminder of routine `id` as the server sends it to `who`.
function reminder(s, id, who, at, more = {}) {
  return { t: "attention", attention: { id: `attention:${s.room}:routine:${id}:2026-W${40 + id}:${s.people[who].id}:2`, room: s.room,
    reason: "routine_reminder", subject: `Routine due: "Routine ${id}"`, audience: { kind: "person", name: s.people[who].name },
    owner: s.people[who].name, created_by: "care", created_at: at, delivered_at: at, attempt: 1, status: "open", ...more } };
}
// In the loca with its lists read, the chat on screen.
async function chatAs(browser, s, who, fake) {
  const page = await browser.newPage();
  const server = await fakeRoutines(page, s.room, { people: peopleOf(s), ...fake });
  server.me = s.people[who].id;
  await openAs(page, s.people[who], s.room, { extension: false });
  await expect.poll(() => page.evaluate(() => isLocaContextReady("goals") && isLocaContextReady("operator"))).toBe(true);
  return { page, server };
}
const bare = routine => { const { can_finish, ...rest } = routine; return rest; };

test("a routine's reminders go wherever reminders are listed when Routines is switched off, and come back with it", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  const now = Date.now();
  const { page } = await chatAs(browser, s, "ana");
  await frame(page, reminder(s, 9, "ana", now - 60_000, { id: "silence-1", reason: "room_silence", subject: "Nobody has spoken" }));
  await frame(page, reminder(s, 1, "ana", now));
  const bubble = page.locator("#feed .row.locareminder");
  const says = async text => {
    await expect(bubble).toHaveCount(1);
    await expect(bubble).toContainText(text);
    await expect(page.locator("#reminderLastDelivery")).toContainText(text);
  };
  await says("Routine 1");
  await expect(page.locator("#reminderHistoryList .rhsubject")).toHaveCount(2);
  const set = on => request[on ? "put" : "delete"](`/rooms/${s.room}/extensions/routines`, { headers: MASTER });
  await set(false);
  await says("Nobody has spoken");
  await expect(page.locator("#reminderHistoryList .rhsubject")).toHaveText(["Nobody has spoken"]);
  await set(true);
  await says("Routine 1");
  await expect(page.locator("#reminderHistoryList .rhsubject")).toHaveCount(2);
  await page.close();
});

test("two of mine due light the tab's dot until both are done; a settled reminder leaves the chat to the other", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const now = Date.now();
  const [one, two] = [1, 2].map(id => weekly(s.room, id, s.people.ana.id, now - id * 60_000, "due"));
  const { page } = await chatAs(browser, s, "ana", { routines: [one, two] });
  const dot = page.locator("#routinesDot");
  const bubble = page.locator("#feed .row.locareminder");
  await expect(dot).toBeVisible(); // the tab was never opened
  await frame(page, reminder(s, 1, "ana", now - 2000));
  await frame(page, reminder(s, 2, "ana", now - 1000));
  await expect(bubble).toContainText("Routine 2");
  const done = routine => ({ t: "routine", routine: bare({ ...routine, rev: 2, period: { ...routine.period, state: "done", done_by: s.people.bo.id, done_at: now } }) });
  await frame(page, done(two));
  await frame(page, reminder(s, 2, "ana", now - 1000, { status: "resolved", resolved_at: now }));
  await expect(bubble).toHaveCount(1);
  await expect(bubble).toContainText("Routine 1");
  await expect(dot).toBeVisible();
  await frame(page, done(one));
  await frame(page, reminder(s, 1, "ana", now - 2000, { status: "resolved", resolved_at: now }));
  await expect(bubble).toHaveCount(0);
  await expect(dot).toBeHidden();
  await page.close();
});

test("the dot is put out by a pause, a delete and switching Routines off", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  const { page, server } = await chatAs(browser, s, "ana");
  const dot = page.locator("#routinesDot");
  const due = (id, more = {}) => bare(weekly(s.room, id, s.people.ana.id, Date.now() - 60_000, "due", more));
  await expect.poll(() => page.evaluate(() => routines.status().status)).toBe("ready");
  await expect(dot).toBeHidden();
  await frame(page, { t: "routine", routine: due(1) });
  await expect(dot).toBeVisible();
  await frame(page, { t: "routine", routine: { ...paused(s.room, 1, s.people.ana.id), rev: 2 } });
  await expect(dot).toBeHidden();
  await frame(page, { t: "routine", routine: due(2) });
  await expect(dot).toBeVisible();
  await frame(page, { t: "routine_removed", id: 2 });
  await expect(dot).toBeHidden();
  await frame(page, { t: "routine", routine: due(3) });
  await expect(dot).toBeVisible();
  server.routines = [due(3)];
  await request.delete(`/rooms/${s.room}/extensions/routines`, { headers: MASTER });
  await expect(page.locator("#tabRoutines")).toBeHidden();
  await expect.poll(() => page.evaluate(() => $("routinesDot").classList.contains("on"))).toBe(false);
  await request.put(`/rooms/${s.room}/extensions/routines`, { headers: MASTER });
  await expect(dot).toBeVisible();
  await page.close();
});

test("the dot is lit for whom the routine reminds: a watcher once it is overdue, the Operator a day later, else the Master", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const page = await browser.newPage();
  await fakeRoutines(page, s.room, { people: peopleOf(s) });
  const ana = { principal_id: s.people.ana.id, display_name: s.people.ana.name };
  const seat = { appointed: ana, building_master: { principal_id: "p-master", display_name: "deniz" } };
  await page.route(`**/rooms/${s.room}/operators`, route => route.fulfill({ json: seat }));
  await openAs(page, s.people.ana, s.room, { extension: false });
  await expect.poll(() => page.evaluate(() => routines.status().status === "ready" && isLocaContextReady("operator"))).toBe(true);
  const dot = page.locator("#routinesDot");
  let rev = 1;
  const others = (days, state, watchers = []) => frame(page, { t: "routine",
    routine: bare(weekly(s.room, 1, s.people.bo.id, Date.now() - days * DAY, state, { watchers, rev: ++rev })) });
  await others(0.5, "due", [s.people.ana.id]);
  await expect(page.locator("#tabRoutines")).toBeVisible();
  await expect(dot).toBeHidden();
  await others(1.5, "overdue", [s.people.ana.id]);
  await expect(dot).toBeVisible();
  await others(1.5, "overdue");
  await expect(dot).toBeHidden();
  await others(2.5, "overdue");
  await expect(dot).toBeVisible();
  // Somebody else is the Operator: the Master is not told, nor is this member.
  const reseat = async next => { Object.assign(seat, next); await page.evaluate(() => fetchLocaSidebar()); };
  await reseat({ appointed: { principal_id: s.people.bo.id, display_name: s.people.bo.name }, building_master: ana });
  await expect(dot).toBeHidden();
  await reseat({ appointed: null });
  await expect(dot).toBeVisible();
  await page.close();
});

test("the dot's hour for the Operator comes by the clock, with no tab opened and no frame", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const page = await browser.newPage();
  await page.clock.install({ time: Date.now() });
  await fakeRoutines(page, s.room, { people: peopleOf(s), routines: [weekly(s.room, 1, s.people.bo.id, Date.now() - 2 * DAY + 60_000, "overdue")] });
  await page.route(`**/rooms/${s.room}/operators`, route => route.fulfill({ json: { appointed: { principal_id: s.people.ana.id, display_name: s.people.ana.name } } }));
  await openAs(page, s.people.ana, s.room, { extension: false });
  await expect.poll(() => page.evaluate(() => routines.status().status === "ready" && isLocaContextReady("operator"))).toBe(true);
  await expect(page.locator("#routinesDot")).toBeHidden();
  await page.clock.runFor(70_000);
  await expect(page.locator("#routinesDot")).toBeVisible();
  await page.close();
});

test("Undo takes a Done back: for whoever may finish, once per press, and a refusal is said", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const now = Date.now();
  const done = (id, owner, title) => weekly(s.room, id, owner, now - 2 * HOUR, "done", { title, period: { done_by: owner, done_at: now - HOUR } });
  const { page, server } = await pageAs(browser, s, "ana", { routines: [done(1, s.people.ana.id, "Mine"), done(2, s.people.bo.id, "Theirs")] });
  await expect(page.locator(".rtcard")).toHaveCount(2);
  await expect(card(page, "Theirs").locator('[data-rt-act="undo"]')).toHaveCount(0);
  const undo = page.getByRole("button", { name: "Undo Done: Mine" });
  server.refuse = { status: 409, text: "the loca is closed" };
  await undo.click();
  await expect(card(page, "Mine").locator(".rtsaid")).toHaveText("the loca is closed");
  await expect(undo).toBeFocused();
  server.refuse = null;
  let letGo;
  server.hold = new Promise(resolve => { letGo = resolve; });
  await undo.click();
  await expect(undo).toBeDisabled();
  await page.evaluate(() => { routines.undone(1); });
  letGo();
  await expect(card(page, "Mine").locator(".rtstate")).toHaveText(/^Due (today|yesterday)$/);
  await expect(card(page, "Mine").locator(".rtsaid")).toHaveCount(0);
  await expect(card(page, "Mine").locator('[data-rt-act="done"]')).toBeEnabled();
  await expect(card(page, "Mine").locator(".rttitle")).toBeFocused();
  await expect(page.locator("#routinesDot")).toBeVisible();
  const sent = { method: "POST", id: 1, act: "undone", body: { period: "2026-W41" } };
  expect(server.writes).toEqual([sent, sent]);
  await page.close();
});

test("a saved routine says when it is first due, as the server answers, and what that replaces", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const friday = Date.UTC(2031, 0, 3, 7), monday = Date.UTC(2031, 0, 6, 7);
  const it = weekly(s.room, 1, s.people.ana.id, friday, "upcoming", { title: "Send <i>it</i>" });
  const { page, server } = await pageAs(browser, s, "smaster", { canManage: true, routines: [it] });
  const saved = page.locator("#routinesSaved");
  const answer = due => page.route(`**/rooms/${s.room}/routines/1`, route => {
    server.routines = [{ ...server.routines[0], ...route.request().postDataJSON(), rev: server.routines[0].rev + 1, next_due_at: due, period: { key: "2031-W02", due_at: due, state: "upcoming" } }];
    return route.fulfill({ json: server.routines[0] });
  });
  await answer(monday);
  await page.locator('[data-rt-act="edit"]').click();
  await page.locator("#routineDay").selectOption("1");
  await page.locator("#routineSave").click();
  await expect(saved).toHaveText("“Send <i>it</i>” is first due Monday, 6 January 2031 10:00, instead of Friday, 3 January 2031 10:00.");
  // A change that moves no due moment says nothing of one.
  await page.locator('[data-rt-act="edit"]').click();
  await expect(saved).toHaveText("");
  await page.locator("#routineTitle").fill("Send it");
  await page.locator("#routineSave").click();
  await expect(page.locator(".rttitle")).toHaveText(["Send it"]);
  await expect(page.locator("#routineDialog")).toBeHidden();
  await expect(saved).toHaveText("");
  await page.locator("#routineNew").click();
  await page.locator("#routineTitle").fill("Another");
  await page.locator("#routineOwner").selectOption(s.people.bo.id);
  await page.locator("#routineSave").click();
  await expect(saved).toHaveText(/^“Another” is first due \w+,? \d+ \w+( \d{4})? \d\d:\d\d\.$/);
  await page.close();
});

test("a note's 200 characters are counted as the server counts them, and a longer one is said, not cut", async ({ browser, request }) => {
  const s = await stageLoca(request, ["ana"]);
  const { page, server } = await pageAs(browser, s, "ana", { routines: [weekly(s.room, 1, s.people.ana.id, Date.now() - 60_000, "due", { title: "R" })] });
  await page.locator('[data-rt-act="note"]').click();
  const note = page.locator(".rtnote");
  await note.fill("🌱".repeat(201));
  await page.keyboard.press("Enter");
  await expect(page.locator(".rtcard .rtsaid")).toHaveText("A note is at most 200 characters.");
  await expect(note).toHaveValue("🌱".repeat(201));
  await expect(note).toBeFocused();
  expect(server.writes).toEqual([]);
  await note.fill(` ${"🌱".repeat(200)} `);
  await page.keyboard.press("Enter");
  await expect(page.locator(".rtstate")).toContainText("Done by");
  expect(server.writes.map(w => w.body.note)).toEqual(["🌱".repeat(200)]);
  await page.close();
});

test("with Edit open, a deletion is said and keeps the words; Routines switched off closes the form and says no such thing", async ({ browser, request }) => {
  const s = await stageLoca(request);
  const [one, two] = [1, 2].map(id => weekly(s.room, id, s.people.ana.id, Date.now() + id * DAY, "upcoming"));
  const { page, server } = await pageAs(browser, s, "smaster", { canManage: true, routines: [one, two] });
  await card(page, "Routine 1").locator('[data-rt-act="edit"]').click();
  await page.locator("#routineTitle").fill("Typed");
  server.routines = [two];
  await frame(page, { t: "routine_removed", id: 1 });
  await expect(page.locator("#routineError")).toContainText("This routine was deleted.");
  await expect(page.locator("#routineTitle")).toHaveValue("Typed");
  await page.keyboard.press("Escape");
  await card(page, "Routine 2").locator('[data-rt-act="edit"]').click();
  await expect(page.locator("#routineDialog")).toBeVisible();
  await page.evaluate(() => {
    window.formSaid = [];
    new MutationObserver(() => window.formSaid.push($("routineError").textContent)).observe($("routineError"), { childList: true, characterData: true, subtree: true });
  });
  await request.delete(`/rooms/${s.room}/extensions/routines`, { headers: MASTER });
  await expect(page.locator("#routineDialog")).toBeHidden();
  expect(await page.evaluate(() => window.formSaid)).toEqual([]);
  await page.close();
});

// The whole way: the server's own routes, checks and frames, on two pages.
test("on the server: declared for a member, seen and done by them, closed out by the one who runs it", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const s = await stageLoca(request);
  const open = async who => {
    const page = await browser.newPage();
    await openAs(page, s.people[who], s.room, { extension: false });
    await page.locator("#tabRoutines").click();
    await expect(page.locator("#routinesEmpty")).toBeVisible();
    return page;
  };
  const [runs, owner, other] = [await open("smaster"), await open("ana"), await open("bo")];
  await expect(owner.locator("#routineNew")).toBeHidden();

  await runs.locator("#routineNew").click();
  await runs.locator("#routineTitle").fill("Water the <i>plants</i>");
  await runs.locator("#routineOwner").selectOption({ label: s.people.ana.name });
  await runs.locator("#routineWatchers label", { hasText: s.people.bo.name }).click();
  await runs.locator("#routineSave").click();
  await expect(runs.locator("#routineDialog")).toBeHidden();

  // It appears on the others' pages by itself; only its owner may finish it.
  await expect(owner.locator(".rttitle")).toHaveText(["Water the <i>plants</i>"]);
  await expect(other.locator(".rttitle")).toHaveText(["Water the <i>plants</i>"]);
  await expect(other.locator(".rtowner")).toContainText(`@${s.people.ana.name}`);
  await expect(other.locator('[data-rt-act="done"]')).toHaveCount(0);
  await owner.locator('[data-rt-act="note"]').click();
  await owner.keyboard.type("All but the cactus");
  await owner.locator('[data-rt-act="done"]').click();
  for (const page of [owner, other, runs]) {
    await expect(page.locator(".rtstate")).toHaveText(`Done by @${s.people.ana.name}`);
    await expect(page.locator(".rtcard")).toContainText("All but the cactus");
  }
  // Taken back by whoever runs the loca: to do again for everyone, without the note; another member is offered no Undo.
  await expect(owner.locator('[data-rt-act="undo"]')).toBeVisible();
  await expect(other.locator('[data-rt-act="undo"]')).toHaveCount(0);
  await runs.locator('[data-rt-act="undo"]').click();
  for (const page of [owner, other, runs]) {
    await expect(page.locator(".rtstate")).not.toContainText("Done by");
    await expect(page.locator(".rtcard")).not.toContainText("All but the cactus");
  }
  await expect(owner.locator('[data-rt-act="done"]')).toBeEnabled();

  await runs.locator('[data-rt-act="pause"]').click();
  await expect(other.locator(".rtstate")).toHaveText("Paused");
  await runs.locator('[data-rt-act="resume"]').click();
  await expect(other.locator(".rtstate")).not.toHaveText("Paused");
  await runs.locator('[data-rt-act="edit"]').click();
  await runs.locator("#routineCadence").selectOption("monthly");
  await runs.locator("#routineDay").selectOption("31");
  await runs.locator("#routineSave").click();
  await expect(other.locator(".rtschedule")).toHaveText("Every month on the 31st, or its last day, at 10:00");

  // Refused by the server's own check: its sentence, and the words stay.
  await runs.locator("#routineNew").click();
  await runs.locator("#routineTitle").fill("Two\u200blines");
  await runs.locator("#routineOwner").selectOption({ label: s.people.bo.name });
  await runs.locator("#routineSave").click();
  await expect(runs.locator("#routineError")).toContainText("one line of plain text");
  await expect(runs.locator("#routineOwner")).toHaveValue(s.people.bo.id);
  await runs.keyboard.press("Escape");

  await runs.locator('[data-rt-act="ask"]').click();
  await runs.locator('[data-rt-act="delete"]').click();
  for (const page of [runs, owner, other]) {
    await expect(page.locator(".rtcard")).toHaveCount(0);
    await expect(page.locator("#routinesEmpty")).toBeVisible();
    await page.close();
  }
});
