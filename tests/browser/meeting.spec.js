// The Meeting in the page, with the server's side of the audio channel
// played by the test and fake media (support/meeting.js): the strip, the
// sidebar mark and the tone as meetings come and go; Join, the seat, the
// offer and the answer; people in seat order and who speaks; every control,
// shown only to those who may; every refusal and every end in a sentence;
// the connection lost and found again; two tabs; the pill; a reload.
const { test, expect } = require("./support/suite")(__filename);
const { stage, openAs, fakeChannel, fakeMedia, offerSdp, roster, joinAndConnect } = require("./support/meeting");
const { doorEmail } = require("./support/door");
const { closePagesAfterEach } = require("./support/pages");
const { ownClock, pass } = require("./support/clock");
const { personKnown } = require("./support/ready");
closePagesAfterEach(test);

const NAMES = ["ada", "kerem", "lale", "ece", "oya", "sena", "tuna", "umut", "vera", "yusuf", "mira"];
// A meeting of `n` people (the viewer among them at `seat`), the rest invented ids.
function seatsWith(me, n, seat = 1) {
  const people = [];
  let k = 0;
  for (let s = 1; s <= n; s++) {
    if (s === seat) people.push([me.name, me.id, s]);
    else { const name = NAMES[k++]; people.push([name, `p-${name}`, s]); }
  }
  return people;
}
async function meetingLoca(page, request, { as = "ada", members = ["ada"], features = ["meeting"], extension = true, linux = false } = {}) {
  const s = await stage(request, { members });
  const me = as === "smaster" ? s.people.smaster : s.people[as];
  await fakeMedia(page, { linux });
  const signal = await fakeChannel(page, me, { features });
  await openAs(page, me, s.room, { extension });
  // A rank opens a loca at its door: it takes its seat, as a person at the table.
  if (as === "smaster") { await page.evaluate(() => setSeat(true)); await expect.poll(() => page.evaluate(() => isWatchingDoor())).toBe(false); }
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(features.includes("meeting"));
  return { ...s, me, signal };
}
const strip = page => page.locator("#meetingStrip");
// End for everyone and Remove ask once more, inside the panel.
async function endForEveryone(page) {
  await page.locator("#meetingPanel").getByRole("button", { name: "End meeting for everyone" }).click();
  await page.locator("#meetingPanel .meeting-confirm").getByRole("button", { name: "End meeting" }).click();
}
async function removePerson(page, name) {
  await page.locator("#meetingPanel").getByRole("menuitem", { name: "Remove from meeting" }).click();
  await page.locator("#meetingPanel .meeting-confirm").getByRole("button", { name: "Remove" }).click();
}
const panel = page => page.locator("#meetingPanel");
const tile = (page, id) => page.locator(`#meetingPanel [data-person="${id}"]`);

// The page's first sign-in runs while its later scripts still load: the
// door that locks clears the meeting's parts before meeting.js is there.
// Held back two seconds here, as a slow network or a busy machine does.
test("a sign-in that runs before meeting.js has loaded raises no error, and the meeting still paints", async ({ page, request }) => {
  const errors = [];
  page.on("pageerror", error => errors.push(String(error)));
  await page.route("**/assets/meeting.js", async route => {
    const response = await route.fetch();
    await new Promise(resolve => setTimeout(resolve, 2000)); // real: a file still on its way
    await route.fulfill({ response });
  });
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  await expect(page.locator("body")).toHaveClass(/locked/);
  await expect.poll(() => page.evaluate(() => typeof locaMeeting.describe)).toBe("function");
  expect(errors).toEqual([]);
  await page.unroute("**/assets/meeting.js");
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await expect(strip(page)).toBeVisible();
  // The transcript's and the agents' parts paint through meeting.js once it is there.
  const painted = await page.evaluate(() => {
    let paints = 0;
    const paint = meetingPanel.paint;
    meetingPanel.paint = model => { paints++; paint(model); };
    locaMeetingText.press("textTab", "people");
    document.dispatchEvent(new CustomEvent("loca-typers", { detail: [] }));
    meetingPanel.paint = paint;
    return paints;
  });
  expect(painted).toBe(2);
  expect(errors).toEqual([]);
});

test("with no media service the page shows no Meeting anywhere, whatever frames arrive", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { features: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 3, started_at: Date.now(), full: false }] });
  s.signal.send(roster(s.room, 1, [["ece", "p-ece", 1]]));
  // The Birebir still works on the same channel: the page took the frame and drew nothing.
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(false);
  await expect(strip(page)).toBeHidden();
  await expect(page.locator("#meetingStartBtn")).toBeHidden();
  await expect(page.locator(".meetingmark")).toHaveCount(0);
});

test("a meeting appears: the strip and the sidebar mark come, one soft tone, and both go when it ends", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 500));
  // The list on connect is what already runs: no tone for it.
  s.signal.send({ t: "meetings", rooms: [] });
  await expect(page.locator("#meetingStartBtn")).toBeVisible();
  await expect(page.locator("#meetingStartBtn")).toHaveAccessibleName("Start meeting");
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 3, started_at: Date.now() - 134_000, full: false }] });
  s.signal.send(roster(s.room, 1, [["ece", "p-ece", 1], ["mira", "p-mira", 2], ["aras", "p-aras", 3]]));
  await expect(strip(page)).toBeVisible();
  await expect(strip(page)).toContainText("Meeting in progress");
  await expect(strip(page)).toContainText("3 people");
  await expect(strip(page)).toContainText("2:14");
  await expect(strip(page).locator(".meeting-face")).toHaveCount(3);
  await expect(strip(page).getByRole("button", { name: "Join" })).toBeEnabled();
  await expect(page.locator("#meetingStartBtn")).toBeHidden();
  const mark = page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`);
  await expect(mark).toHaveText("3");
  await expect(mark).toHaveAttribute("aria-label", "Meeting in progress · 3 people");
  await expect.poll(() => page.evaluate(() => __soundLog.filter(x => x.kind === "meeting").length)).toBe(1);
  // The clock moves on the strip.
  await page.clock.runFor(2000);
  await expect(strip(page)).toContainText("2:16");
  // It ends and starts again within five minutes: no second tone for this loca.
  s.signal.send({ t: "meetings", rooms: [] });
  await expect(strip(page)).toBeHidden();
  await expect(mark).toHaveCount(0);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await expect(strip(page)).toContainText("1 person");
  await page.clock.runFor(1000);
  expect(await page.evaluate(() => __soundLog.filter(x => x.kind === "meeting").length)).toBe(1);
  // After five minutes it may sound again.
  s.signal.send({ t: "meetings", rooms: [] });
  await page.clock.runFor(5 * 60_000);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await expect.poll(() => page.evaluate(() => __soundLog.filter(x => x.kind === "meeting").length)).toBe(2);
});

test("a full meeting says so and offers no Join; a watcher at the door is told to take a seat", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 12, started_at: Date.now() - 1_120_000, full: true }] });
  await expect(strip(page)).toContainText("This meeting is full (12)");
  await expect(strip(page).getByRole("button", { name: "Join" })).toBeDisabled();
  await page.evaluate(() => { window.isWatchingDoor = () => true; });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 7, started_at: Date.now() - 724_000, full: false }] });
  await expect(strip(page)).toContainText("Take a seat to join");
  await expect(strip(page).getByRole("button", { name: "Join" })).toHaveCount(0);
});

test("Join asks for the microphone only then, takes the seat, answers the offer, and shows people in seat order", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now() - 60_000, full: false }] });
  s.signal.send(roster(s.room, 1, [["ece", "p-ece", 1], ["mira", "p-mira", 3]]));
  await expect(strip(page)).toBeVisible();
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2], ["mira", "p-mira", 3]], rev: 2 });
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(1);
  expect(s.signal.sent("meeting_join")).toEqual([{ t: "meeting_join", room: s.room, conn }]);
  expect(conn).toMatch(/^[0-9a-f]{24}$/);
  // The answer names the offer it answers.
  expect(s.signal.last("meeting_answer")).toEqual({ t: "meeting_answer", room: s.room, n: 1, sdp: "v=0\r\nanswer-of-12-lines\r\n" });
  // The microphone on the line media receives; eleven slots, each playing.
  const lines = await page.evaluate(() => {
    const pc = meetingMock.pcs.at(-1);
    return pc.transceivers.map(t => ({ mid: t.mid, direction: t.direction, sending: !!t.sender.track }));
  });
  expect(lines[0]).toEqual({ mid: "0", direction: "sendonly", sending: true });
  expect(lines.slice(1).every(l => l.direction === "recvonly" && !l.sending)).toBe(true);
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
  await expect(panel(page).locator(".meeting-status")).toHaveText("Connected · 3 people");
  await expect(panel(page).locator("#meetingTitle")).toContainText(`Meeting · # ${s.room}`);
  await expect.poll(() => panel(page).locator("[data-person]").evaluateAll(els => els.map(e => e.dataset.person))).toEqual(["p-ece", s.me.id, "p-mira"]);
  await expect(tile(page, s.me.id)).toContainText("You");
  // No strip while the panel is open on this loca; the mark says you are in it.
  await expect(strip(page)).toBeHidden();
  await expect(page.locator(`#roomList .roomitem:has([data-room="${s.room}"]) .meetingmark`)).toHaveClass(/mine/);
  await expect(page.locator("#meetingAnnounce")).toHaveText(`You joined the meeting in ${s.room}.`);
  await expect.poll(() => page.evaluate(() => __soundLog.filter(x => x.kind === "connected").length)).toBe(1);
});

test("the speaking ring follows the slot of each person, by the seat mapping, and one's own microphone", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  // The viewer in seat 3: seat 1 on slot 0 (mid 1), seat 2 on slot 1 (mid 2), seat 4 on slot 2 (mid 3), seat 12 on slot 10 (mid 11).
  const people = [["ece", "p-ece", 1], ["mira", "p-mira", 2], [s.me.name, s.me.id, 3], ["aras", "p-aras", 4], ["yusuf", "p-yusuf", 12]];
  await joinAndConnect(page, s.signal, s.room, { seat: 3, people });
  const speaking = () => panel(page).locator(".meeting-tile.speaking").evaluateAll(els => els.map(e => e.dataset.person));
  await expect.poll(speaking).toEqual([]);
  await page.evaluate(() => { meetingMock.levels["2"] = 0.4; });
  await expect.poll(speaking).toEqual(["p-mira"]);
  await page.evaluate(() => { meetingMock.levels["2"] = 0; meetingMock.levels["3"] = 0.3; meetingMock.levels["11"] = 0.2; });
  await expect.poll(speaking).toEqual(["p-aras", "p-yusuf"]);
  await expect(tile(page, "p-aras")).toHaveAttribute("aria-label", "@aras, speaking");
  await page.evaluate(() => { meetingMock.levels["3"] = 0; meetingMock.levels["11"] = 0; meetingMock.levels["1"] = 0.5; });
  await expect.poll(speaking).toEqual(["p-ece"]);
  // Someone in seat 2 leaves and another takes seat 2: slot 1 is theirs now.
  s.signal.send(roster(s.room, 3, [["ece", "p-ece", 1], ["lale", "p-lale", 2], [s.me.name, s.me.id, 3], ["aras", "p-aras", 4], ["yusuf", "p-yusuf", 12]]));
  await page.evaluate(() => { meetingMock.levels["1"] = 0; meetingMock.levels["2"] = 0.4; });
  await expect.poll(speaking).toEqual(["p-lale"]);
});

test("Mute, Raise hand, Their sound and Leave: each sends what it says and releases what it held", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  const mute = panel(page).getByRole("button", { name: "Mute microphone" });
  await expect(mute).toHaveAttribute("aria-pressed", "false");
  await mute.click();
  await expect(panel(page).getByRole("button", { name: "Unmute microphone" })).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: true });
  // Muted, the line has no track: no packet leaves, not even silence.
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).transceivers[0].sender.track)).toBeNull();
  await expect(tile(page, s.me.id).locator(".meeting-mutedmark")).toBeVisible();
  // The track goes back on the line before the server hears of it: the first words are not cut.
  await page.evaluate(() => { meetingMock.log = []; meetingMock.holdTrack = true; });
  await panel(page).getByRole("button", { name: "Unmute microphone" }).click();
  await expect.poll(() => page.evaluate(() => meetingMock.log)).toEqual(["track:on"]);
  expect(s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: true });
  await page.evaluate(() => { meetingMock.holdTrack = false; meetingMock.release(); });
  await expect.poll(() => s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: false });
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).transceivers[0].sender.track?.enabled)).toBe(true);
  await panel(page).getByRole("button", { name: "Raise hand" }).click();
  expect(s.signal.last("meeting_hand")).toEqual({ t: "meeting_hand", room: s.room, raised: true });
  // Their sound off: every slot is silent here, nobody is told.
  const before = s.signal.frames.length;
  await panel(page).getByRole("button", { name: "Turn their sound off" }).click();
  await expect.poll(() => page.evaluate(() => meetingMock.audios.filter(a => a.srcObject).every(a => a.muted))).toBe(true);
  expect(s.signal.frames.length).toBe(before);
  await panel(page).getByRole("button", { name: "Turn their sound on" }).click();
  await expect.poll(() => page.evaluate(() => meetingMock.audios.filter(a => a.srcObject).some(a => a.muted))).toBe(false);
  await panel(page).getByRole("button", { name: "Leave meeting" }).click();
  await expect(panel(page)).toBeHidden();
  expect(s.signal.last("meeting_leave")).toEqual({ t: "meeting_leave", room: s.room });
  await expect.poll(() => page.evaluate(() => ({ live: meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length,
    closed: meetingMock.pcs.at(-1)?.closed, playing: meetingMock.audios.filter(a => a.__playing).length }))).toEqual({ live: 0, closed: true, playing: 0 });
  await expect(page.locator("#meetingAnnounce")).toHaveText("You left the meeting.");
  await expect.poll(() => page.evaluate(() => __soundLog.filter(x => x.kind === "ended").length)).toBe(1);
});

test("the hand queue is in order; one's own hand is lowered by oneself; a rank lowers others'", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  s.signal.send(roster(s.room, 5, [[s.me.name, s.me.id, 1, { hand_at: 30 }], ["ece", "p-ece", 2, { hand_at: 20 }], ["oya", "p-oya", 3, { hand_at: 40 }], ["mira", "p-mira", 4]]));
  const hands = panel(page).locator(".meeting-hands li");
  await expect(hands).toHaveText(["ece Lower", "You Lower", "oya Lower"]);
  await expect(tile(page, "p-ece").locator(".meeting-handmark")).toBeVisible();
  await expect(tile(page, "p-mira").locator(".meeting-handmark")).toBeHidden();
  await panel(page).getByRole("button", { name: "Lower the hand of @ece" }).click();
  expect(s.signal.last("meeting_hand_lower")).toEqual({ t: "meeting_hand_lower", room: s.room, principal: "p-ece" });
  await panel(page).locator(".meeting-hands").getByRole("button", { name: "Lower your hand" }).click();
  expect(s.signal.last("meeting_hand")).toEqual({ t: "meeting_hand", room: s.room, raised: false });
  s.signal.send(roster(s.room, 6, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["oya", "p-oya", 3, { hand_at: 40 }], ["mira", "p-mira", 4]]));
  await expect(hands).toHaveCount(1);
});

test("in the pill the muted-by note is not shown, and the meeting's pill row comes before the call's", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  s.signal.send({ t: "meeting_muted_by", room: s.room, by: "ece" });
  s.signal.send(roster(s.room, 3, [[s.me.name, s.me.id, 1, { muted: true, muted_by: "ece" }], ["ece", "p-ece", 2]]));
  await expect(panel(page).locator(".meeting-mutednote")).toBeVisible();
  await page.evaluate(() => joinRoom("lobby"));
  const pill = page.locator("#meetingBarHost #meetingPanel");
  await expect(pill).toBeVisible();
  await expect(pill.locator(".meeting-mutednote")).toBeHidden();
  expect(await page.evaluate(() => [...document.querySelector(".main").children].map(el => el.id).filter(id => id.endsWith("BarHost"))))
    .toEqual(["meetingBarHost", "audioCallBarHost"]);
});

test("someone mutes you: the microphone goes off here too, the note says who, and you may unmute", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["mira", "p-mira", 3]] });
  s.signal.send({ t: "meeting_muted_by", room: s.room, by: "ece" });
  s.signal.send(roster(s.room, 3, [[s.me.name, s.me.id, 1, { muted: true, muted_by: "ece" }], ["ece", "p-ece", 2], ["mira", "p-mira", 3]]));
  const note = panel(page).locator(".meeting-mutednote");
  await expect(note).toHaveText("@ece muted you · Unmute when you are ready");
  await expect(page.locator("#meetingAnnounce")).toHaveText("@ece muted you. Unmute when you are ready.");
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.transceivers[0].sender.track)).toBeNull();
  await panel(page).getByRole("button", { name: "Unmute microphone" }).click();
  await expect.poll(() => s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: false });
  await expect(note).toBeHidden();
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).transceivers[0].sender.track?.enabled)).toBe(true);
});

test("a member sees no control over others; Silence for me is theirs, and sends nothing", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2], ["mira", "p-mira", 3, { hand_at: 5 }]] });
  await expect(panel(page).locator(".meeting-rank")).toBeEmpty();
  await expect(panel(page).getByRole("button", { name: /Mute everyone|End meeting/ })).toHaveCount(0);
  await expect(panel(page).getByRole("button", { name: "Lower the hand of @mira" })).toHaveCount(0);
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  const menu = panel(page).getByRole("menu", { name: "Actions for @ece" });
  await expect(menu.getByRole("menuitem")).toHaveText(["Silence for me"]);
  const sent = s.signal.frames.length;
  await menu.getByRole("menuitem", { name: "Silence for me" }).click();
  // Slot 0 (seat 1) is silent here, the others are not.
  await expect.poll(() => page.evaluate(() => meetingMock.audios.filter(a => a.srcObject).map(a => a.muted).slice(0, 3))).toEqual([true, false, false]);
  await expect(tile(page, "p-ece")).toContainText("silenced for you");
  expect(s.signal.frames.length).toBe(sent);
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await panel(page).getByRole("menuitem", { name: "Hear again" }).click();
  await expect.poll(() => page.evaluate(() => meetingMock.audios.filter(a => a.srcObject)[0].muted)).toBe(false);
});

test("a Smaster mutes and removes people, never the Master; Mute everyone and End follow the starter's rank", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const people = [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["master", s.masterId, 3]];
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people });
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Mute", "Silence for me", "Remove from meeting"]);
  await panel(page).getByRole("menuitem", { name: "Mute" }).click();
  expect(s.signal.last("meeting_mute_person")).toEqual({ t: "meeting_mute_person", room: s.room, principal: "p-ece" });
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await removePerson(page, "ece");
  expect(s.signal.last("meeting_evict")).toEqual({ t: "meeting_evict", room: s.room, principal: "p-ece" });
  // The Master: nothing but one's own silence.
  await tile(page, s.masterId).getByRole("button", { name: "Actions for @master" }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Silence for me"]);
  await page.keyboard.press("Escape");
  await expect(panel(page).getByRole("menu")).toHaveCount(0);
  await expect(tile(page, s.masterId).getByRole("button", { name: "Actions for @master" })).toBeFocused();
  await panel(page).getByRole("button", { name: "Mute everyone" }).click();
  expect(s.signal.last("meeting_mute_all")).toEqual({ t: "meeting_mute_all", room: s.room });
  await endForEveryone(page);
  expect(s.signal.last("meeting_end")).toEqual({ t: "meeting_end", room: s.room });
  // Started by the Master: a Smaster may not end it.
  s.signal.send(roster(s.room, 9, people, { started_by_rank: 3 }));
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toHaveCount(0);
  // Everyone it may mute is muted already: no Mute everyone.
  s.signal.send(roster(s.room, 10, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2, { muted: true, muted_by: s.me.name }], ["master", s.masterId, 3]], { started_by_rank: 3 }));
  await expect(panel(page).getByRole("button", { name: "Mute everyone" })).toHaveCount(0);
  await expect(tile(page, "p-ece").locator(".meeting-mutedmark")).toHaveAttribute("title", `Muted by @${s.me.name}`);
});

test("an Operator controls people but not a Smaster; ends what anyone or an Operator started", async ({ browser, page, request }) => {
  const s = await meetingLoca(page, request, { members: ["ada", "kerem"] });
  // The Smaster sits at the table in a page of its own: the loca's roster
  // carries its rank (meeting_roster carries none).
  const deputy = await (await browser.newContext()).newPage();
  await openAs(deputy, s.people.smaster, s.room, { extension: false });
  await deputy.evaluate(() => setSeat(true));
  const appointed = await request.post(`/rooms/${s.room}/operators`, { headers: { "x-session-token": s.people.smaster.session.session_token },
    data: { principal_id: s.me.id, replaces: s.people.smaster.id } });
  expect(appointed.status(), await appointed.text()).toBe(201);
  await page.reload();
  await personKnown(page);
  await page.evaluate(r => joinRoom(r), s.room);
  await expect.poll(() => page.evaluate(() => isLocaContextReady("settings") && isLocaOperator())).toBe(true);
  await page.evaluate(() => { state.settings = { ...state.settings, extensions: [...(state.settings.extensions || []), "meeting"] }; renderSettings(); });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const people = [[s.me.name, s.me.id, 1], [s.people.kerem.name, s.people.kerem.id, 2], [s.people.smaster.name, s.people.smaster.id, 3]];
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people });
  await expect.poll(() => page.evaluate(id => personIdentityById(id)?.role, s.people.smaster.id)).toBe("smaster");
  await tile(page, s.people.kerem.id).getByRole("button", { name: `Actions for @${s.people.kerem.name}` }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Mute", "Silence for me", "Remove from meeting"]);
  await page.keyboard.press("Escape");
  await tile(page, s.people.smaster.id).getByRole("button", { name: `Actions for @${s.people.smaster.name}` }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Silence for me"]);
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toBeVisible();
  s.signal.send(roster(s.room, 4, people, { started_by_rank: 2 }));
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toHaveCount(0);
  await deputy.context().close();
});

test("every refusal of a join is a sentence on the strip, with the way forward where there is one", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  const cases = [
    ["full", "This meeting is full (12 people).", null],
    ["forbidden", "You cannot join this meeting: you were removed from it, or you may not post in this loca.", null],
    ["off", "Meetings are off in this loca. Its Operator can turn them on under This Loca › Extensions.", null],
    ["unavailable", "Meetings are unavailable right now: this Building's media service is not running.", "Join again"],
    ["elsewhere", "You are in this meeting in another tab or on another device.", "Join here"],
    ["busy", "You are on an audio call. End it to join the meeting.", "Join again"],
    ["rate", "Too many tries in a short time. Wait a moment, then try again.", "Join again"],
    ["not_seated", "You are not in this meeting any more.", "Join again"],
    ["bad_answer", "This browser's audio setup was refused. Try again, or join from another browser.", "Join again"],
  ];
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now(), full: false }] });
  for (const [code, text, again] of cases) {
    await strip(page).getByRole("button", { name: "Join", exact: true }).click();
    await expect.poll(() => page.evaluate(() => locaMeeting.describe().panel?.phase)).toBe("joining");
    s.signal.send({ t: "meeting_error", room: s.room, code });
    await expect(strip(page).locator(".meetingstrip-notice")).toHaveText(text);
    // A code that is no English word never shows (full, off and busy are words the sentences use).
    if (code.includes("_") || ["forbidden", "elsewhere", "rate"].includes(code)) await expect(strip(page)).not.toContainText(code);
    if (again) await expect(strip(page).getByRole("button", { name: again })).toBeVisible();
    else await expect(strip(page).getByRole("button", { name: /Join/ })).toHaveCount(0);
    // Nothing is held: no microphone, no connection.
    await expect.poll(() => page.evaluate(() => meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length)).toBe(0);
    await strip(page).getByRole("button", { name: "Dismiss" }).click();
  }
  // The microphone is asked for with the seat; refused, the seat is given back at once.
  await page.evaluate(() => { meetingMock.mode = "denied"; });
  const joins = s.signal.sent("meeting_join").length, leaves = s.signal.sent("meeting_leave").length;
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect(strip(page).locator(".meetingstrip-notice")).toContainText(/microphone/i);
  await expect.poll(() => s.signal.sent("meeting_leave").length).toBe(leaves + 1);
  expect(s.signal.sent("meeting_join").length).toBe(joins + 1);
});

test("refusals while seated are a passing line in the panel; the seat stays", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  await endForEveryone(page);
  s.signal.send({ t: "meeting_error", room: s.room, code: "forbidden" });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("Only an Operator, a Smaster or the Master ends a meeting for everyone, and not one a higher rank started.");
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await panel(page).getByRole("menuitem", { name: "Mute" }).click();
  s.signal.send({ t: "meeting_error", room: s.room, code: "forbidden" });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("Your rank does not allow that for this person.");
  s.signal.send({ t: "meeting_error", room: s.room, code: "rate" });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("Too many tries in a short time. Wait a moment, then try again.");
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
});

test("every way out of a meeting is said on the strip, with who did it", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  const cases = [
    [{ reason: "ended", by: "ece" }, "@ece ended the meeting for everyone.", null],
    [{ reason: "evicted", by: "ece" }, "@ece removed you from the meeting.", null],
    [{ reason: "replaced" }, "The meeting moved to your other tab or device.", null],
    [{ reason: "eligibility_changed" }, "You can no longer be in this meeting: your seat here, or your right to post, changed.", "Join again"],
    [{ reason: "lost" }, "Your seat in the meeting was let go while you were away.", "Join again"],
  ];
  for (const [frame, text, again] of cases) {
    s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
    await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
    s.signal.send({ t: "meeting_left", room: s.room, ...frame });
    await expect(panel(page)).toBeHidden();
    await expect(strip(page).locator(".meetingstrip-notice")).toHaveText(text);
    if (again) await expect(strip(page).getByRole("button", { name: again })).toBeVisible();
    else await expect(strip(page).getByRole("button", { name: /Join/ })).toHaveCount(0);
    await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.closed)).toBe(true);
    // The microphone is let go too, and no slot keeps playing.
    await expect.poll(() => page.evaluate(() => ({ live: meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length,
      playing: meetingMock.audios.filter(a => a.srcObject).length }))).toEqual({ live: 0, playing: 0 });
    await strip(page).getByRole("button", { name: "Dismiss" }).click();
  }
});

test("disconnected for five seconds is lost: a resync, at most one in three seconds, until an offer connects again", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 500));
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  await page.evaluate(() => meetingMock.pcs.at(-1).state("disconnected"));
  await page.clock.runFor(4900);
  expect(s.signal.sent("meeting_resync")).toHaveLength(0);
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
  await page.clock.runFor(200);
  await expect.poll(() => s.signal.sent("meeting_resync")).toEqual([{ t: "meeting_resync", room: s.room }]);
  await expect(panel(page).locator(".meeting-status")).toHaveText("Reconnecting the meeting's audio…");
  // The first went at 5.0 s (the clock reads 5.1 s): the next not before 8.0 s.
  await page.clock.runFor(2800);
  expect(s.signal.sent("meeting_resync")).toHaveLength(1);
  await page.clock.runFor(200);
  await expect.poll(() => s.signal.sent("meeting_resync").length).toBe(2);
  // A fresh offer: a new connection, the old one closed.
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(2);
  expect(await page.evaluate(() => [meetingMock.pcs.length, meetingMock.pcs[0].closed])).toEqual([2, true]);
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  await expect(panel(page).locator(".meeting-status")).toHaveText("Connected · 2 people");
  const resyncs = s.signal.sent("meeting_resync").length;
  await page.clock.runFor(20000);
  expect(s.signal.sent("meeting_resync").length).toBe(resyncs);
  // "failed" is lost at once.
  await page.evaluate(() => meetingMock.pcs.at(-1).state("failed"));
  await expect.poll(() => s.signal.sent("meeting_resync").length).toBe(resyncs + 1);
});

test("a connection that never comes back leaves after two minutes and says so", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 500));
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await page.evaluate(() => meetingMock.pcs.at(-1).state("failed"));
  await page.clock.runFor(121_000);
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("The meeting's connection was lost and did not come back. Join again when your network is back.");
  expect(s.signal.last("meeting_leave")).toEqual({ t: "meeting_leave", room: s.room });
  const n = s.signal.sent("meeting_resync").length;
  expect(n).toBeGreaterThan(3);
  expect(n).toBeLessThanOrEqual(121 / 3 + 1);
});

test("media restarts: the connection is dropped, the next offer builds a new one; none coming asks again", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 500));
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  s.signal.send({ t: "meeting_reset", room: s.room });
  await expect(panel(page)).toHaveAttribute("data-phase", "reconnecting");
  expect(await page.evaluate(() => meetingMock.pcs[0].closed)).toBe(true);
  await page.clock.runFor(9900);
  expect(s.signal.sent("meeting_resync")).toHaveLength(0);
  await page.clock.runFor(200);
  await expect.poll(() => s.signal.sent("meeting_resync").length).toBe(1);
  s.signal.send({ t: "meeting_offer", room: s.room, n: 5, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(5);
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
  // The joined tone is not played again for a reconnection.
  expect(await page.evaluate(() => __soundLog.filter(x => x.kind === "connected").length)).toBe(1);
});

test("the audio channel drops and returns: the seat comes back with its key, and the same connection plays on", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 4, people: [[s.me.name, s.me.id, 4]] });
  // The seat and its key are kept in this tab only.
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("loca-meeting-tab")))).toEqual({ owner: s.me.id, room: s.room, seat: 4, key: "key-4", muted: false, hand: false });
  expect(await page.evaluate(() => Object.keys(localStorage).filter(k => k.startsWith("loca-meeting")))).toEqual([]);
  await page.evaluate(() => { window.firstPeer = meetingMock.pcs.at(-1); });
  await panel(page).getByRole("button", { name: "Raise hand" }).click();
  await s.signal.connections.at(-1).close();
  await expect(panel(page).locator(".meeting-status")).toHaveText("Reconnecting to Loca… the meeting goes on");
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).closed)).toBe(false);
  await expect.poll(() => s.signal.connections.length, { timeout: 15000 }).toBe(2);
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(2);
  expect(s.signal.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn, seat: 4, key: "key-4", muted: false, hand: true, rejoin: true });
  // The same seat, no offer: the very same connection goes on, nothing is answered again.
  s.signal.send({ t: "meeting_joined", room: s.room, conn, seat: 4, key: "key-4b" });
  await expect(panel(page).locator(".meeting-status")).toHaveText("Connected · 1 person");
  expect(await page.evaluate(() => [meetingMock.pcs.length, meetingMock.pcs.at(-1) === firstPeer, firstPeer.closed])).toEqual([1, true, false]);
  expect(s.signal.sent("meeting_answer")).toHaveLength(1);
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("loca-meeting-tab")).key)).toBe("key-4b");
  // A server that no longer holds the seat: tried once more, then given up.
  s.signal.send({ t: "meeting_error", room: s.room, code: "not_seated" });
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(3);
  s.signal.send({ t: "meeting_error", room: s.room, code: "not_seated" });
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("Your seat in the meeting was let go while you were away.");
  expect(await page.evaluate(() => sessionStorage.getItem("loca-meeting-tab"))).toBeNull();
});

test("room-server restarts: the page returns, gets a new seat, says it is muted, then answers the new offer on a new connection", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  await panel(page).getByRole("button", { name: "Mute microphone" }).click();
  await s.signal.connections.at(-1).close();
  await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 15000 }).toBe(2);
  expect(s.signal.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn, seat: 2, key: "key-2", muted: true, hand: false, rejoin: true });
  // The restarted server kept no seat: a fresh one, and its offer.
  const before = s.signal.frames.length;
  s.signal.send({ t: "meeting_joined", room: s.room, conn, seat: 5, key: "key-5" });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.closed)).toBe(true);
  s.signal.send({ t: "meeting_offer", room: s.room, n: 9, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(9);
  const after = s.signal.frames.slice(before).map(f => f.t);
  expect(after.indexOf("meeting_mute")).toBeGreaterThanOrEqual(0);
  expect(after.indexOf("meeting_mute")).toBeLessThan(after.indexOf("meeting_answer"));
  expect(s.signal.frames.slice(before).find(f => f.t === "meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: true });
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  expect(await page.evaluate(() => meetingMock.pcs.length)).toBe(2);
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
  // Seat 5 now: seat 1 is heard on slot 0, as before; a person in seat 4 on slot 3.
  s.signal.send(roster(s.room, 7, [["ece", "p-ece", 1], ["oya", "p-oya", 4], [s.me.name, s.me.id, 5]]));
  await page.evaluate(() => { meetingMock.levels["4"] = 0.4; });
  await expect.poll(() => panel(page).locator(".meeting-tile.speaking").evaluateAll(els => els.map(e => e.dataset.person))).toEqual(["p-oya"]);
});

test("a refused answer to an offer since replaced is ignored; one to the current offer asks for a fresh one", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(2);
  // The refusal of answer 1 arrives late: offer 2 is answered, nothing changes.
  s.signal.send({ t: "meeting_error", room: s.room, code: "bad_answer", for: "meeting_answer", n: 1 });
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
  expect(s.signal.sent("meeting_resync")).toHaveLength(0);
  await expect(panel(page).locator(".meeting-warning")).toHaveText("");
  // The refusal of answer 2, the current one, at once: a fresh offer is asked for.
  s.signal.send({ t: "meeting_error", room: s.room, code: "bad_answer", for: "meeting_answer", n: 2 });
  await expect.poll(() => s.signal.sent("meeting_resync").length).toBe(1);
});

test("Meeting comes and goes with the media service, with no reload: Start, the strip and the mark follow it", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [] });
  await expect(page.locator("#meetingStartBtn")).toBeVisible();
  s.signal.send({ t: "meeting_available", available: false });
  await expect(page.locator("#meetingStartBtn")).toBeHidden();
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now(), full: false }] });
  await expect(strip(page)).toBeHidden();
  await expect(page.locator(".meetingmark")).toHaveCount(0);
  s.signal.send({ t: "meeting_available", available: true });
  await expect(strip(page)).toContainText("Meeting in progress");
  await expect(page.locator(".meetingmark")).toHaveCount(1);
  // Seated when media goes: the seat stays and says why it is silent; it clears when media is back.
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  s.signal.send({ t: "meeting_available", available: false });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("Meetings are unavailable right now: this Building's media service is not running.");
  await expect(panel(page)).toBeVisible();
  s.signal.send({ t: "meeting_available", available: true });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("");
});

test("removed from a meeting: a join there says so until the next one; an end with no meeting left says it ended", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  const started = Date.now() - 60_000;
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: started, full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  await endForEveryone(page);
  s.signal.send({ t: "meeting_error", room: s.room, code: "not_seated" });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("This meeting has already ended.");
  expect(s.signal.sent("meeting_join")).toHaveLength(1);
  s.signal.send({ t: "meeting_left", room: s.room, reason: "evicted", by: "ece" });
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("@ece removed you from the meeting.");
  await strip(page).getByRole("button", { name: "Dismiss" }).click();
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(2);
  s.signal.send({ t: "meeting_error", room: s.room, code: "forbidden" });
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("You were removed from this meeting. You can join the next one in this loca.");
});

test("the seat let go while away: told once, no join by itself, Join offered", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await s.signal.connections.at(-1).close();
  await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 15000 }).toBe(2);
  s.signal.send({ t: "meeting_left", room: s.room, reason: "lost" });
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("Your seat in the meeting was let go while you were away.");
  await expect(strip(page).getByRole("button", { name: "Join again" })).toBeVisible();
  await expect(panel(page)).toBeHidden();
  // Nothing more is sent by itself, even when the channel drops and returns again.
  await s.signal.connections.at(-1).close();
  await expect.poll(() => s.signal.connections.length, { timeout: 15000 }).toBe(3);
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  expect(s.signal.sent("meeting_join")).toHaveLength(2);
});

test("the line a meeting leaves in its loca is the server's words with the time, and has no Call back", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.evaluate(() => addMsg({ id: 999001, kind: "call", sender: "loca", text: "Meeting · 4 people · 12 min", ts: Date.now() }));
  const line = page.locator('#feed [data-id="999001"]');
  await expect(line).toHaveClass(/meetingline/);
  await expect(line).toContainText("Meeting · 4 people · 12 min");
  await expect(line.locator(".callback, [data-call-back]")).toHaveCount(0);
  // A person's call line is still one, with its Call back.
  await page.evaluate(id => addMsg({ id: 999002, kind: "call", sender: "ada", sender_principal: id, text: "Audio call · not answered", ts: Date.now() }), s.me.id);
  await expect(page.locator('#feed [data-id="999002"] .callback')).toHaveCount(1);
});

test("two tabs: the second is told the meeting is elsewhere, Join here takes it over, the first is told it moved", async ({ browser, request }) => {
  const context = await browser.newContext();
  const first = await context.newPage(), second = await context.newPage();
  const s = await meetingLoca(first, request);
  await fakeMedia(second);
  const other = await fakeChannel(second, s.me);
  await openAs(second, s.me, s.room);
  for (const signal of [s.signal, other]) signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const firstConn = await joinAndConnect(first, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await strip(second).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => other.sent("meeting_join").length).toBe(1);
  const secondConn = other.last("meeting_join").conn;
  expect(secondConn).not.toBe(firstConn);
  other.send({ t: "meeting_error", room: s.room, code: "elsewhere" });
  await expect(strip(second).locator(".meetingstrip-notice")).toHaveText("You are in this meeting in another tab or on another device.");
  await strip(second).getByRole("button", { name: "Join here" }).click();
  await expect.poll(() => other.sent("meeting_join").length).toBe(2);
  expect(other.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn: secondConn, replace: true });
  s.signal.send({ t: "meeting_left", room: s.room, reason: "replaced" });
  await expect(strip(first).locator(".meetingstrip-notice")).toHaveText("The meeting moved to your other tab or device.");
  other.send({ t: "meeting_joined", room: s.room, conn: secondConn, seat: 1 });
  other.send({ t: "meeting_offer", room: s.room, n: 1, sdp: offerSdp() });
  await expect.poll(() => other.sent("meeting_answer").length).toBe(1);
  await expect(panel(second)).toBeVisible();
  await context.close();
});

test("in another loca the meeting is a pill at the top; a press on it brings the loca and the panel back", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now() - 724_000, full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  await page.evaluate(() => joinRoom("lobby"));
  const pill = page.locator("#meetingBarHost #meetingPanel");
  await expect(pill).toBeVisible();
  await expect(pill).toContainText(`${s.room} · 2`);
  await expect(pill.getByRole("button", { name: "Mute microphone" })).toBeVisible();
  await expect(pill.getByRole("button", { name: "Leave meeting" })).toBeVisible();
  await expect(pill.locator(".meeting-grid")).toBeHidden();
  await pill.getByRole("button", { name: "Mute microphone" }).click();
  expect(s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: true });
  await pill.getByRole("button", { name: "Show meeting panel" }).click();
  await expect.poll(() => page.evaluate(() => state.room)).toBe(s.room);
  await expect(page.locator("body > #meetingPanel")).toBeVisible();
  await expect(page.locator("body")).toHaveClass(/meeting-open/);
  // Minimize with the panel's key, and Escape too.
  await panel(page).getByRole("button", { name: "Minimize meeting panel" }).click();
  await expect(pill).toBeVisible();
  await pill.locator(".meeting-pillline").click();
  await expect(page.locator("body > #meetingPanel")).toBeVisible();
  await panel(page).getByRole("button", { name: "Mute microphone" }).or(panel(page).getByRole("button", { name: "Unmute microphone" })).focus();
  await page.keyboard.press("Escape");
  await expect(pill).toBeVisible();
});

test("leaving the page tells the server; the reload offers Rejoin, and takes the seat back on a press", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  // The page going away, as the browser says it before a reload (a frame
  // sent in the real one may be cut with the page, so it is checked here).
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false })));
  await expect.poll(() => s.signal.sent("meeting_leave").length).toBe(1);
  expect(s.signal.last("meeting_leave")).toEqual({ t: "meeting_leave", room: s.room, unload: true });
  await page.reload();
  await personKnown(page);
  await page.evaluate(r => joinRoom(r), s.room);
  await expect(strip(page)).toContainText("This page was reloaded during the meeting.");
  // The browser keeps no microphone permission here: nothing until a press.
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  await strip(page).getByRole("button", { name: "Rejoin" }).click();
  await expect.poll(() => s.signal.last("meeting_join")?.replace).toBe(true);
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(1);
});

test("the microphone is chosen under the arrow beside Mute, and a lost one gives way to the default", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await panel(page).getByRole("button", { name: "Choose microphone" }).click();
  const menu = panel(page).getByRole("menu", { name: "Microphone" });
  await expect(menu.getByRole("menuitemradio")).toHaveText(["Built-in microphone", "Headset (USB)"]);
  await expect(menu.getByRole("menuitemradio", { name: "Built-in microphone" })).toHaveAttribute("aria-checked", "true");
  await menu.getByRole("menuitemradio", { name: "Headset (USB)" }).click();
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.transceivers[0].sender.track.label)).toBe("usb");
  expect(await page.evaluate(() => meetingMock.requests.at(-1))).toEqual({ audio: { deviceId: { exact: "usb" } }, video: false });
  // The headset is unplugged: the default microphone takes its place.
  await page.evaluate(() => { const t = meetingMock.pcs.at(-1).transceivers[0].sender.track; t.readyState = "ended"; t.onended(); });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.transceivers[0].sender.track.label)).toBe("default");
  expect(s.signal.sent("meeting_leave")).toHaveLength(0);
});

test("Still there? after five minutes alone; the button answers, no answer leaves the meeting", async ({ page, request }) => {
  test.setTimeout(120000);
  const s = await meetingLoca(page, request);
  await page.clock.install();
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 500));
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await page.clock.runFor(5 * 60_000 + 5000);
  await expect(panel(page).locator(".meeting-ask")).toContainText("Still there? Nobody else has joined.");
  await panel(page).getByRole("button", { name: "I'm still here" }).click();
  await expect(panel(page).locator(".meeting-ask")).toBeHidden();
  await page.clock.runFor(5 * 60_000 + 5000);
  await expect(panel(page).locator(".meeting-ask")).toBeVisible();
  await page.clock.runFor(65_000);
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("You left the meeting: nobody answered \"Still there?\".");
  expect(s.signal.last("meeting_leave")).toEqual({ t: "meeting_leave", room: s.room });
});

test("twelve people fit the panel at desk width, in a grid of four, every face and control in view", async ({ page, request }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 11, started_at: Date.now(), full: false }] });
  const people = seatsWith(s.me, 12, 1);
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people });
  await expect(panel(page).locator("[data-person]")).toHaveCount(12);
  // Three rows of four, every face inside the window.
  await expect.poll(() => panel(page).locator("[data-person]").evaluateAll(els => {
    const boxes = els.map(e => e.getBoundingClientRect());
    return { rows: new Set(boxes.map(b => Math.round(b.top))).size, inside: boxes.every(b => b.right <= innerWidth && b.bottom <= innerHeight) };
  })).toEqual({ rows: 3, inside: true });
  for (const name of ["Mute microphone", "Raise hand", "Turn their sound off", "Leave meeting"]) await expect(panel(page).getByRole("button", { name })).toBeInViewport();
  expect(await panel(page).evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expect(panel(page).locator(".meeting-status")).toHaveText("Connected · 12 people");
});

test("on a phone the panel is the whole screen, twelve faces and the keys reachable; the strip fits the width", async ({ page, request }) => {
  await page.setViewportSize({ width: 400, height: 860 });
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 3, started_at: Date.now() - 134_000, full: false }] });
  s.signal.send(roster(s.room, 1, [["ece", "p-ece", 1], ["mira", "p-mira", 2], ["aras", "p-aras", 3]]));
  await expect(strip(page)).toBeVisible();
  expect(await strip(page).evaluate(el => el.getBoundingClientRect().right <= innerWidth && el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  const join = strip(page).getByRole("button", { name: "Join" });
  expect((await join.boundingBox()).height).toBeGreaterThanOrEqual(36);
  await joinAndConnect(page, s.signal, s.room, { seat: 4, people: seatsWith(s.me, 12, 4), rev: 2 });
  const box = await panel(page).boundingBox();
  expect(box.width).toBe(400);
  await expect(panel(page).locator("[data-person]")).toHaveCount(12);
  await expect.poll(() => panel(page).locator("[data-person]").evaluateAll(els => els.every(e => e.getBoundingClientRect().right <= innerWidth))).toBe(true);
  for (const name of ["Mute microphone", "Raise hand", "Turn their sound off", "Leave meeting"]) {
    const key = panel(page).getByRole("button", { name });
    await key.scrollIntoViewIfNeeded();
    expect((await key.boundingBox()).height).toBeGreaterThanOrEqual(44);
  }
});

test("the Linux desktop app says to open the loca in a browser, and offers neither Start nor Join", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { linux: true });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now(), full: false }] });
  await expect(strip(page)).toContainText("This desktop app cannot join meetings on Linux: it has no WebRTC. Open this loca in a browser to join.");
  await expect(strip(page).getByRole("button", { name: "Join" })).toHaveCount(0);
  s.signal.send({ t: "meetings", rooms: [] });
  await expect(page.locator("#meetingStartBtn")).toBeVisible();
  await expect(page.locator("#meetingStartBtn")).toBeDisabled();
  await expect(page.locator("#meetingStartBtn")).toHaveAttribute("title", /Open this loca in a browser/);
});

test("Start meeting starts one where none runs, only in a loca with the extension, never in the Lobby", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { extension: false });
  s.signal.send({ t: "meetings", rooms: [] });
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  await expect(page.locator("#meetingStartBtn")).toBeHidden();
  await page.evaluate(() => { state.settings = { ...state.settings, extensions: [...(state.settings.extensions || []), "meeting"] }; renderSettings(); });
  await expect(page.locator("#meetingStartBtn")).toBeVisible();
  await page.locator("#meetingStartBtn").click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(1);
  expect(s.signal.last("meeting_join").room).toBe(s.room);
  s.signal.send({ t: "meeting_error", room: s.room, code: "off" });
  await page.evaluate(() => joinRoom("lobby"));
  await expect.poll(() => page.evaluate(() => state.room)).toBe("lobby");
  await expect(page.locator("#meetingStartBtn")).toBeHidden();
  await expect(strip(page)).toBeHidden();
});

test("joins and leaves of others are said once, together, in the polite live region", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  await expect(page.locator("#meetingAnnounce")).toHaveAttribute("aria-live", "polite");
  s.signal.send(roster(s.room, 2, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["ada", "p-ada", 3]]));
  s.signal.send(roster(s.room, 3, [[s.me.name, s.me.id, 1], ["ada", "p-ada", 3], ["kerem", "p-kerem", 4]]));
  await expect(page.locator("#meetingAnnounce")).toHaveText("@ada and @kerem joined the meeting. @ece left the meeting.", { timeout: 6000 });
  // An old roster arriving late changes nothing.
  s.signal.send(roster(s.room, 2, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]]));
  await expect(panel(page).locator("[data-person]")).toHaveCount(3);
});

test("the answer goes as soon as the local description is set: no waiting for gathering, no STUN or TURN", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(1);
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 1, sdp: offerSdp() });
  await expect.poll(() => s.signal.sent("meeting_answer").length).toBe(1);
  // The fake gatherer never completes: the answer did not wait for it.
  expect(await page.evaluate(() => [meetingMock.pcs.at(-1).iceGatheringState, meetingMock.pcs.at(-1).config.iceServers])).toEqual(["gathering", []]);
});

test("the microphone is asked for on the press, with the seat; an offer waits for it, then is answered with the microphone on", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.evaluate(() => { meetingMock.mode = "defer"; });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  // Both at once: the browser still asks while the seat is asked for.
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(1);
  expect(await page.evaluate(() => [meetingMock.requests.length, meetingMock.pending.length])).toEqual([1, 1]);
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 1, sdp: offerSdp() });
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.length)).toBe(1);
  expect(s.signal.sent("meeting_answer")).toHaveLength(0);
  await page.evaluate(() => meetingMock.pending[0]());
  await expect.poll(() => s.signal.sent("meeting_answer").length).toBe(1);
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).transceivers[0].sender.track?.readyState)).toBe("live");
});

test("the time from Join to the first sound is measured for tests and the console, and shown nowhere", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  expect((await page.evaluate(() => locaMeeting.timing())).firstSoundMs).toBeNull();
  await page.evaluate(() => { meetingMock.levels["1"] = 0.01; });
  await expect.poll(() => page.evaluate(() => locaMeeting.timing().firstSoundMs)).toBeGreaterThanOrEqual(0);
  const t = await page.evaluate(() => locaMeeting.timing());
  expect(t.pressedAt).toBeLessThanOrEqual(t.offerAt);
  expect(t.offerAt).toBeLessThanOrEqual(t.answerAt);
  expect(t.answerAt).toBeLessThanOrEqual(t.connectedAt);
  await expect(page.locator("body")).not.toContainText(`${t.firstSoundMs} ms`);
});

test("a duplicated tab carries the seat and the tab's id: it takes the seat, the old page is told and starts afresh without rejoining", async ({ browser, request }) => {
  const context = await browser.newContext();
  const first = await context.newPage();
  const s = await meetingLoca(first, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(first, s.signal, s.room, { seat: 3, people: [[s.me.name, s.me.id, 3]] });
  const stored = await first.evaluate(() => ({ conn: sessionStorage.getItem("loca-meeting-conn"), seat: sessionStorage.getItem("loca-meeting-tab") }));
  expect(stored.conn).toBe(conn);
  // The copy: a new tab whose sessionStorage is the first one's, as a browser's Duplicate makes it.
  const copy = await context.newPage();
  await copy.addInitScript(kept => { if (!sessionStorage.getItem("loca-meeting-conn")) { sessionStorage.setItem("loca-meeting-conn", kept.conn); sessionStorage.setItem("loca-meeting-tab", kept.seat); } }, stored);
  await fakeMedia(copy);
  const other = await fakeChannel(copy, s.me);
  await openAs(copy, s.me, s.room);
  other.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await strip(copy).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => other.sent("meeting_join").length).toBe(1);
  expect(other.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn, seat: 3, key: "key-3", muted: false, hand: false });
  // The server gives the seat to the copy and tells the old page.
  s.signal.send({ t: "meeting_left", room: s.room, reason: "replaced" });
  await expect(strip(first).locator(".meetingstrip-notice")).toHaveText("The meeting moved to your other tab or device.");
  await expect(strip(first).getByRole("button", { name: /Join/ })).toHaveCount(0);
  const after = await first.evaluate(() => ({ conn: sessionStorage.getItem("loca-meeting-conn"), seat: sessionStorage.getItem("loca-meeting-tab"), model: locaMeeting.conn }));
  expect(after.seat).toBeNull();
  expect(after.conn).toMatch(/^[0-9a-f]{24}$/);
  expect(after.conn).not.toBe(conn);
  expect(after.model).toBe(after.conn);
  // It does not come back by itself, not even when its channel drops and returns.
  await s.signal.connections.at(-1).close();
  await expect.poll(() => s.signal.connections.length, { timeout: 15000 }).toBe(2);
  await expect.poll(() => first.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  expect(s.signal.sent("meeting_join")).toHaveLength(1);
  // Joined again by a press, it is a new tab to the server.
  await strip(first).getByRole("button", { name: "Dismiss" }).click();
  await strip(first).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(2);
  expect(s.signal.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn: after.conn });
  await context.close();
});

test("a reload comes back as the same tab: the same id, the seat and its key; a lower roster rev changes nothing", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]], rev: 5 });
  s.signal.send(roster(s.room, 4, [["ece", "p-ece", 1], [s.me.name, s.me.id, 2], ["oya", "p-oya", 3]]));
  // A lower rev is older than what is shown: oya never appears. A marker frame after it proves it was read.
  s.signal.send({ t: "meeting_muted_by", room: s.room, by: "ece" });
  await expect(page.locator("#meetingAnnounce")).toHaveText("@ece muted you. Unmute when you are ready.");
  await expect(tile(page, "p-oya")).toHaveCount(0);
  await panel(page).getByRole("button", { name: "Unmute microphone" }).click();
  s.signal.send(roster(s.room, 6, [["ece", "p-ece", 1], [s.me.name, s.me.id, 2], ["lale", "p-lale", 4]]));
  await expect.poll(() => panel(page).locator("[data-person]").evaluateAll(els => els.map(e => e.dataset.person))).toEqual(["p-ece", s.me.id, "p-lale"]);
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false })));
  await page.reload();
  await personKnown(page);
  await page.evaluate(r => joinRoom(r), s.room);
  await strip(page).getByRole("button", { name: "Rejoin" }).click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(2);
  expect(s.signal.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn, replace: true, rejoin: true, seat: 2, key: "key-2", muted: false, hand: false });
  // After a reload the old connection is gone: whatever comes is followed (here, a fresh offer).
  s.signal.send({ t: "meeting_joined", room: s.room, conn, seat: 2, key: "key-2c" });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 3, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(3);
  // The new socket counts rosters from its own start: a low rev is shown.
  s.signal.send(roster(s.room, 1, [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]]));
  await expect(panel(page).locator("[data-person]")).toHaveCount(2);
});

test("the roster's rank decides every control, the page's own guess only where the roster says none", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  // The viewer is a plain member to this page; the roster says the loca made them its Operator.
  const people = [[s.me.name, s.me.id, 1, { rank: 1 }], ["ece", "p-ece", 2, { rank: 0 }], ["sena", "p-sena", 3, { rank: 2 }], ["mira", "p-mira", 4, { rank: 1, hand_at: 9 }]];
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people });
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Mute", "Silence for me", "Remove from meeting"]);
  await page.keyboard.press("Escape");
  // A Smaster the page has never seen: the roster says so, and nothing is offered that would be refused.
  await tile(page, "p-sena").getByRole("button", { name: "Actions for @sena" }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Silence for me"]);
  await page.keyboard.press("Escape");
  // Another Operator: an Operator may act on one.
  await expect(panel(page).getByRole("button", { name: "Lower the hand of @mira" })).toBeVisible();
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toBeVisible();
  // Started by a Smaster (the same numbers): no End for an Operator; started by nobody of rank (0): End.
  s.signal.send(roster(s.room, 5, people, { started_by_rank: 2 }));
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toHaveCount(0);
  s.signal.send(roster(s.room, 6, people, { started_by_rank: 0 }));
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toBeVisible();
  // The roster says this person has no rank after all: every control goes.
  s.signal.send(roster(s.room, 7, people.map(([n, id, seat, extra]) => [n, id, seat, id === s.me.id ? { rank: 0 } : extra])));
  await expect(panel(page).locator(".meeting-rank")).toBeEmpty();
  await expect(tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" })).toBeVisible();
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await expect(panel(page).getByRole("menu").getByRole("menuitem")).toHaveText(["Silence for me"]);
});

test("a refusal names what it answers: the sentence follows `for`, and a refused answer its `n`", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  // The last press was a person's mute, but the refusal says it answers an End.
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await panel(page).getByRole("menuitem", { name: "Mute" }).click();
  s.signal.send({ t: "meeting_error", room: s.room, code: "forbidden", for: "meeting_end" });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("Only an Operator, a Smaster or the Master ends a meeting for everyone, and not one a higher rank started.");
  s.signal.send({ t: "meeting_error", room: s.room, code: "forbidden", for: "meeting_evict" });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("Your rank does not allow that for this person.");
  // A join refused while seated (a return) is no reason to leave: the seat is taken back once.
  s.signal.send({ t: "meeting_error", room: s.room, code: "not_seated", for: "meeting_join" });
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(2);
  await expect(panel(page)).toBeVisible();
  // A refused answer to an older offer: nothing; to the current one: a fresh offer is asked for.
  s.signal.send({ t: "meeting_offer", room: s.room, n: 4, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(4);
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  s.signal.send({ t: "meeting_error", room: s.room, code: "bad_answer", for: "meeting_answer", n: 1 });
  await expect(panel(page)).toHaveAttribute("data-phase", "connected");
  expect(s.signal.sent("meeting_resync")).toHaveLength(0);
  s.signal.send({ t: "meeting_error", room: s.room, code: "bad_answer", for: "meeting_answer", n: 4 });
  await expect.poll(() => s.signal.sent("meeting_resync").length).toBe(1);
});

test("a member's session gone with a server restart: the app renews it its one way, then the seat comes back with its key on the same connection", async ({ page, request }) => {
  test.setTimeout(90_000);
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  const refuse = { now: false };
  const signal = await fakeChannel(page, me, { refuse });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  if (await page.locator("#connBox").isHidden()) await page.evaluate(() => setConnOpen(true));
  await page.locator("#name").fill(me.name);
  await page.locator("#roomToken").fill(me.key);
  await page.locator("#doorEmail").fill(doorEmail(me.key));
  await page.evaluate(r => doConnect(r), s.room);
  await expect.poll(() => page.evaluate(() => state.room)).toBe(s.room);
  await expect.poll(() => page.evaluate(() => !!state.session && state.ws && state.ws.readyState), { timeout: 15_000 }).toBe(1);
  await expect.poll(() => page.evaluate(() => isLocaContextReady("settings"))).toBe(true);
  await page.evaluate(() => { state.settings = { ...state.settings, extensions: [...(state.settings.extensions || []), "meeting"] }; renderSettings(); });
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [me.name, me.id, 2]] });
  await page.evaluate(() => { window.firstPeer = meetingMock.pcs.at(-1); });
  const s1 = await page.evaluate(() => state.session);
  // The server restarts: the member's session is gone, and its audio channel is refused until a new one comes.
  refuse.now = true;
  expect((await request.delete("/sessions", { headers: { "x-session-token": s1 } })).status()).toBe(204);
  await signal.connections.at(-1).close();
  await expect.poll(() => signal.refused.length, { timeout: 15_000 }).toBeGreaterThan(0);
  await expect.poll(() => page.evaluate(() => state.session), { timeout: 20_000 }).not.toBe(s1);
  refuse.now = false;
  // The channel opens with the new session, and the page takes its seat back with the key.
  await expect.poll(() => signal.sent("meeting_join").length, { timeout: 30_000 }).toBe(2);
  expect(signal.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn, seat: 2, key: "key-2", muted: false, hand: false, rejoin: true });
  signal.send({ t: "meeting_joined", room: s.room, conn, seat: 2, key: "key-2b" });
  await expect(panel(page).locator(".meeting-status")).toHaveText("Connected · 2 people");
  expect(await page.evaluate(() => [meetingMock.pcs.length, meetingMock.pcs.at(-1) === firstPeer, firstPeer.closed])).toEqual([1, true, false]);
  expect(signal.sent("meeting_answer")).toHaveLength(1);
});

test("a muted person with a raised hand who reloads comes back muted, hand up, and sends nothing before the server knows", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  await panel(page).getByRole("button", { name: "Mute microphone" }).click();
  await panel(page).getByRole("button", { name: "Raise hand" }).click();
  await expect.poll(() => s.signal.last("meeting_hand")?.raised).toBe(true);
  // The browser keeps the microphone permission: the reloaded page takes its seat back by itself.
  await page.evaluate(() => sessionStorage.setItem("test-mic-permission", "granted"));
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false })));
  await page.reload();
  await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 15_000 }).toBe(2);
  expect(s.signal.last("meeting_join")).toEqual({ t: "meeting_join", room: s.room, conn, replace: true, rejoin: true, seat: 2, key: "key-2", muted: true, hand: true });
  await page.evaluate(r => joinRoom(r), s.room);
  s.signal.send({ t: "meeting_joined", room: s.room, conn, seat: 2, key: "key-2c" });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(2);
  // Not one packet: the line carries no track, and the panel says Unmute.
  expect(await page.evaluate(() => [meetingMock.pcs.at(-1).transceivers[0].sender.track, meetingMock.tracks.find(t => !t.label.startsWith("remote"))?.enabled])).toEqual([null, false]);
  await expect(panel(page).getByRole("button", { name: "Unmute microphone" })).toBeVisible();
  await expect(panel(page).getByRole("button", { name: "Lower your hand" }).first()).toBeVisible();
});

test("End for everyone and Remove ask once more inside the panel; Cancel sends nothing", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["oya", "p-oya", 3]] });
  await panel(page).getByRole("button", { name: "End meeting for everyone" }).click();
  const confirm = panel(page).locator(".meeting-confirm");
  await expect(confirm).toContainText("End the meeting for all 3 people?");
  await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
  expect(s.signal.sent("meeting_end")).toHaveLength(0);
  await confirm.getByRole("button", { name: "Cancel" }).click();
  await expect(confirm).toHaveCount(0);
  await expect(panel(page).getByRole("button", { name: "End meeting for everyone" })).toBeFocused();
  expect(s.signal.sent("meeting_end")).toHaveLength(0);
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await panel(page).getByRole("menuitem", { name: "Remove from meeting" }).click();
  await expect(confirm).toContainText("Remove @ece until this meeting ends?");
  await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
  expect(s.signal.sent("meeting_evict")).toHaveLength(0);
  await page.keyboard.press("Escape");
  await expect(confirm).toHaveCount(0);
  expect(s.signal.sent("meeting_evict")).toHaveLength(0);
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).click();
  await removePerson(page, "ece");
  expect(s.signal.sent("meeting_evict")).toEqual([{ t: "meeting_evict", room: s.room, principal: "p-ece" }]);
  await endForEveryone(page);
  expect(s.signal.sent("meeting_end")).toEqual([{ t: "meeting_end", room: s.room }]);
});

test("a Birebir call ringing during a meeting cannot be accepted, and a meeting is not joined over a ringing call", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  const ring = id => ({ t: "ringing", call_id: id, room: "dm-test", caller: { principal_id: "p-kerem", name: "kerem" }, callee: { principal_id: s.me.id, name: s.me.name }, incoming: true });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  // Ringing first: Join says to answer or decline it, and takes no microphone.
  s.signal.send(ring("call-a"));
  await expect(page.locator("#audioCallAccept")).toBeVisible();
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("A call is ringing: answer or decline it before you join the meeting.");
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  s.signal.send({ t: "ended", call_id: "call-a", reason: "cancelled" });
  await strip(page).getByRole("button", { name: "Dismiss" }).click();
  // Seated first: a ring that comes through cannot be accepted.
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  s.signal.send(ring("call-b"));
  await expect(page.locator("#audioCallAccept")).toBeDisabled();
  await expect(page.locator("#audioCallAccept")).toHaveAttribute("title", "Leave the meeting to answer");
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(1);
});

test("a reloaded page whose seat comes back without an offer asks for one at once", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false })));
  await page.reload();
  await page.clock.install();
  await page.clock.pauseAt(await page.evaluate(() => Date.now() + 500));
  await personKnown(page);
  await page.evaluate(r => joinRoom(r), s.room);
  await strip(page).getByRole("button", { name: "Rejoin" }).click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(2);
  // Media still holds the seat: no offer. This page has no connection: it asks within a second, not ten.
  s.signal.send({ t: "meeting_joined", room: s.room, conn, seat: 2, key: "key-2c" });
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().panel?.phase)).toBe("connecting");
  await page.clock.runFor(900);
  expect(s.signal.sent("meeting_resync")).toHaveLength(0);
  await page.clock.runFor(200);
  await expect.poll(() => s.signal.sent("meeting_resync").length).toBe(1);
});

test("warnings go with their cause: a failed setup clears when connected, and a blocked sound plays on the next press", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => s.signal.sent("meeting_join").length).toBe(1);
  s.signal.send({ t: "meeting_joined", room: s.room, conn: s.signal.last("meeting_join").conn, seat: 1, key: "key-1" });
  // An offer with no microphone line: the setup fails and says it tries again.
  s.signal.send({ t: "meeting_offer", room: s.room, n: 1, sdp: offerSdp().replace("a=recvonly", "a=sendonly") });
  await expect(panel(page).locator(".meeting-warning")).toHaveText("This browser could not set up the meeting audio. Trying again…");
  await page.evaluate(() => { meetingMock.playRejects = true; });
  s.signal.send({ t: "meeting_offer", room: s.room, n: 2, sdp: offerSdp() });
  await expect.poll(() => s.signal.last("meeting_answer")?.n).toBe(2);
  await page.evaluate(() => meetingMock.pcs.at(-1).state("connected"));
  await expect(panel(page).locator(".meeting-warning")).toHaveText("This browser blocked the meeting's sound. Press anywhere on the page to hear it.");
  await page.evaluate(() => { meetingMock.playRejects = false; });
  await page.locator("#feed").click();
  await expect(panel(page).locator(".meeting-warning")).toHaveText("");
  expect(await page.evaluate(() => meetingMock.audios.filter(a => a.srcObject && a.__playing).length)).toBe(11);
});

test("a hidden strip keeps nothing: no names and no sentence stay in the page", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 2, started_at: Date.now(), full: false }] });
  s.signal.send(roster(s.room, 1, [["ece", "p-ece", 1], ["kerem", "p-kerem", 2]]));
  await expect(strip(page)).toContainText("2 people");
  s.signal.send({ t: "meetings", rooms: [] });
  await expect(strip(page)).toBeHidden();
  expect(await strip(page).evaluate(el => el.innerHTML)).toBe("");
});

test("a Building switch ends the seat here: the server is told, everything is let go, and the next Building gets no join", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  const joins = s.signal.sent("meeting_join").length;
  await page.evaluate(() => moveBuildingOn());
  await expect.poll(() => s.signal.sent("meeting_leave").length).toBe(1);
  await expect(panel(page)).toBeHidden();
  await expect.poll(() => page.evaluate(() => ({ closed: meetingMock.pcs.at(-1)?.closed,
    live: meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length,
    seat: sessionStorage.getItem("loca-meeting-tab") }))).toEqual({ closed: true, live: 0, seat: null });
  // Whatever channel opens next, it is not asked for the old seat.
  for (const ws of s.signal.connections) ws.send(JSON.stringify({ t: "ready", principal_id: s.me.id, ice_servers: [], connectivity: "direct-only", negotiation_timeout_ms: 45000, rejoin_ms: 20000, features: ["meeting"] }));
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().panel)).toBeNull();
  expect(s.signal.sent("meeting_join")).toHaveLength(joins);
});

test("unmuting after someone muted you holds, even when a roster still says muted", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  s.signal.send({ t: "meeting_muted_by", room: s.room, by: "ece" });
  s.signal.send(roster(s.room, 3, [[s.me.name, s.me.id, 1, { muted: true, muted_by: "ece" }], ["ece", "p-ece", 2]]));
  await panel(page).getByRole("button", { name: "Unmute microphone" }).click();
  await expect.poll(() => s.signal.last("meeting_mute")?.muted).toBe(false);
  // A roster written before the server read the unmute.
  s.signal.send(roster(s.room, 4, [[s.me.name, s.me.id, 1, { muted: true, muted_by: "ece", hand_at: 5 }], ["ece", "p-ece", 2]]));
  await expect(tile(page, s.me.id).locator(".meeting-handmark")).toBeVisible();
  await expect(panel(page).getByRole("button", { name: "Mute microphone" })).toBeVisible();
  expect(await page.evaluate(() => meetingMock.pcs.at(-1).transceivers[0].sender.track?.enabled)).toBe(true);
});

test("a repaint keeps the focus: an open person menu and a focused key survive another person's change", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]] });
  await tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" }).focus();
  s.signal.send(roster(s.room, 3, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2, { hand_at: 7 }]]));
  await expect(tile(page, "p-ece").locator(".meeting-handmark")).toBeVisible();
  await expect(tile(page, "p-ece").getByRole("button", { name: "Actions for @ece" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(panel(page).getByRole("menu", { name: "Actions for @ece" })).toBeVisible();
  await panel(page).getByRole("menuitem", { name: "Silence for me" }).focus();
  s.signal.send(roster(s.room, 4, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2, { hand_at: 7, muted: true }]]));
  await expect(tile(page, "p-ece").locator(".meeting-mutedmark")).toBeVisible();
  await expect(panel(page).getByRole("menuitem", { name: "Silence for me" })).toBeFocused();
});

test("twenty joins and leaves leave no sound element playing and no connection open", async ({ page, request }) => {
  test.setTimeout(120_000);
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  for (let i = 0; i < 20; i++) {
    await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]], rev: i + 1 });
    await panel(page).getByRole("button", { name: "Leave meeting" }).click();
    await expect(panel(page)).toBeHidden();
  }
  await expect.poll(() => page.evaluate(() => ({ pcs: meetingMock.pcs.length, open: meetingMock.pcs.filter(pc => !pc.closed).length,
    attached: meetingMock.audios.filter(a => a.srcObject).length, playing: meetingMock.audios.filter(a => a.__playing).length,
    live: meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length })))
    .toEqual({ pcs: 20, open: 0, attached: 0, playing: 0, live: 0 });
});

test("the meeting and every other use of the microphone and the speakers: each yields, and says why", async ({ page, request }) => {
  await page.addInitScript(() => {
    window.dictations = 0;
    window.SpeechRecognition = class { constructor() { window.dictations++; } start() { this.onstart?.(); } abort() { this.onend?.(); } stop() { this.onend?.(); } };
  });
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  // A talk with an agent holds the microphone: Join says so and opens nothing.
  await page.evaluate(() => { window.talkListening = locaTalk.listening; locaTalk.listening = () => true; });
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("End the talk with the agent before you join the meeting.");
  await page.evaluate(() => { locaTalk.listening = window.talkListening; });
  await strip(page).getByRole("button", { name: "Dismiss" }).click();
  // A connected Birebir call: the same.
  await page.evaluate(() => { window.callBusy = locaAudioCall.busy; locaAudioCall.busy = () => true; });
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("You are on an audio call. End it to join the meeting.");
  await page.evaluate(() => { locaAudioCall.busy = window.callBusy; });
  await strip(page).getByRole("button", { name: "Dismiss" }).click();
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  // Joining stops reading aloud and dictation at the press.
  await page.evaluate(() => {
    window.stops = { speech: 0, voice: 0 };
    const speech = window.cancelSpeechOutput, voice = window.cancelVoiceInput;
    window.cancelSpeechOutput = (...a) => { stops.speech++; return speech?.(...a); };
    window.cancelVoiceInput = (...a) => { stops.voice++; return voice?.(...a); };
  });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  expect(await page.evaluate(() => [stops.speech > 0, stops.voice > 0])).toEqual([true, true]);
  // Seated and live: voice typing says to mute first; muted, it may type; unmuting takes the microphone back.
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceLive")).toContainText("Mute your microphone in the meeting to use voice typing.");
  expect(await page.evaluate(() => dictations)).toBe(0);
  await panel(page).getByRole("button", { name: "Mute microphone" }).click();
  await page.locator("#voiceBtn").click();
  await expect.poll(() => page.evaluate(() => dictations)).toBe(1);
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "true");
  await panel(page).getByRole("button", { name: "Unmute microphone" }).click();
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "false");
  // Seated: a Birebir phone and an agent's Talk are offered disabled, each with its reason.
  const offers = await page.evaluate(() => ({ phone: locaAudioCall.phone("pr_someone", "user"), talk: personActions({ name: "atlas", id: "pr_agent", kind: "agent" }).call }));
  expect(offers.phone).toMatchObject({ disabled: true, title: "Leave the meeting to start an audio call." });
  expect(offers.talk).toMatchObject({ talk: true, disabled: true, title: "Leave the meeting before talking to an agent." });
});

test("voice typing started while the browser still asks for the meeting's microphone gives way once it opens", async ({ page, request }) => {
  await page.addInitScript(() => {
    window.dictations = 0;
    window.SpeechRecognition = class { constructor() { window.dictations++; } start() { this.onstart?.(); } abort() { this.onend?.(); } stop() { this.onend?.(); } };
  });
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await page.evaluate(() => { meetingMock.mode = "defer"; });
  await strip(page).getByRole("button", { name: "Join", exact: true }).click();
  await expect.poll(() => page.evaluate(() => meetingMock.pending.length)).toBe(1);
  await page.locator("#voiceBtn").click();
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "true");
  await page.evaluate(() => meetingMock.pending[0]());
  await expect(page.locator("#voiceBtn")).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => dictations)).toBe(1);
});

test("a reload after the meeting ended rejoins nothing: no microphone, no new meeting, the saved seat dropped", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  await page.evaluate(() => sessionStorage.setItem("test-mic-permission", "granted"));
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false })));
  // The meeting is ended meanwhile: the server's list after ready names none.
  s.signal.rooms = [];
  const joins = s.signal.sent("meeting_join").length;
  await page.reload();
  await personKnown(page);
  await page.evaluate(r => joinRoom(r), s.room);
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("loca-meeting-tab"))).toBeNull();
  expect(s.signal.sent("meeting_join").length).toBe(joins);
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  await expect(strip(page)).toBeHidden();
});

test("a return waits for the meetings list, says it is a return, and an ended meeting it finds is said and lets go", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  const listed = [{ room: s.room, count: 2, started_at: Date.now(), full: false }];
  s.signal.send({ t: "meetings", rooms: listed });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  // The channel drops; the server's first list on the new one still names the meeting.
  s.signal.rooms = listed;
  await s.signal.connections.at(-1).close();
  await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 15_000 }).toBe(2);
  expect(s.signal.last("meeting_join")).toMatchObject({ conn, seat: 2, key: "key-2", rejoin: true });
  // The meeting ended before the return reached it: said, and nothing is held.
  s.signal.send({ t: "meeting_left", room: s.room, reason: "ended" });
  await expect(strip(page).locator(".meetingstrip-notice")).toHaveText("The meeting ended.");
  await expect.poll(() => page.evaluate(() => meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length)).toBe(0);
  // A reload with the permission kept: the join goes only once the list says the meeting runs, marked as a return.
  await strip(page).getByRole("button", { name: "Dismiss" }).click();
  await joinAndConnect(page, s.signal, s.room, { seat: 3, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 3]], rev: 9 });
  await page.evaluate(() => sessionStorage.setItem("test-mic-permission", "granted"));
  await page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: false })));
  s.signal.rooms = listed;
  const joins = s.signal.sent("meeting_join").length;
  await page.reload();
  await expect.poll(() => s.signal.sent("meeting_join").length, { timeout: 15_000 }).toBe(joins + 1);
  expect(s.signal.last("meeting_join")).toMatchObject({ conn, seat: 3, rejoin: true, replace: true });
  // A join the person presses is no return.
  const pressed = s.signal.frames.filter(f => f.t === "meeting_join" && !f.rejoin);
  expect(pressed.length).toBeGreaterThan(0);
});

test("a renewal of the same person's session mid-meeting keeps the seat and the connection; a sign-out ends it", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const conn = await joinAndConnect(page, s.signal, s.room, { seat: 2, people: [["ece", "p-ece", 1], [s.me.name, s.me.id, 2]] });
  await page.evaluate(() => { window.firstPeer = meetingMock.pcs.at(-1); });
  s.signal.rooms = [{ room: s.room, count: 2, started_at: Date.now(), full: false }];
  // The page's session is renewed in place, the way takeSessionFor does it: no session for a moment, then a new one.
  await page.evaluate(async () => {
    const old = state.session;
    state.authStatus = "unknown"; state.session = null;
    document.body.classList.toggle("meeting-probe");
    await new Promise(r => setTimeout(r, 50));
    state.session = old; state.authStatus = "authenticated";
    document.body.classList.toggle("meeting-probe");
  });
  await expect(panel(page)).toBeVisible();
  // The channel comes back with the renewed session and asks for the same seat with its key, as a return.
  await expect.poll(() => s.signal.connections.length).toBe(2);
  await expect.poll(() => s.signal.last("meeting_join")).toMatchObject({ room: s.room, rejoin: true, seat: 2, key: expect.any(String) });
  expect(s.signal.sent("meeting_leave")).toHaveLength(0);
  expect(await page.evaluate(() => [meetingMock.pcs.at(-1) === firstPeer, firstPeer.closed])).toEqual([true, false]);
  // A real change of person (sign-out) ends it, with its Leave.
  await page.evaluate(() => signOutHere());
  await expect.poll(() => s.signal.sent("meeting_leave").length).toBe(1);
  await expect.poll(() => page.evaluate(() => meetingMock.pcs.at(-1)?.closed)).toBe(true);
  expect(conn).toBeTruthy();
});

test("focus stays on a later tile while the muted-by note shows and while an earlier seat leaves", async ({ page, request }) => {
  await ownClock(page);
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  const people = [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["kerem", "p-kerem", 3], ["lale", "p-lale", 4], ["oya", "p-oya", 5], ["sena", "p-sena", 6]];
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people });
  s.signal.send({ t: "meeting_muted_by", room: s.room, by: "ece" });
  await expect(panel(page).locator(".meeting-mutednote")).toBeVisible();
  const sena = () => tile(page, "p-sena").getByRole("button", { name: "Actions for @sena" });
  await sena().focus();
  // The clock repaints every second.
  await pass(page, 2200);
  await expect(sena()).toBeFocused();
  await sena().press("Enter");
  await expect(panel(page).getByRole("menu", { name: "Actions for @sena" })).toBeVisible();
  await panel(page).getByRole("menuitem", { name: "Mute" }).focus();
  // Someone in an earlier seat leaves.
  s.signal.send(roster(s.room, 5, people.filter(([n]) => n !== "kerem")));
  await expect(tile(page, "p-kerem")).toHaveCount(0);
  await expect(panel(page).getByRole("menuitem", { name: "Mute" })).toBeFocused();
});

test("an audio channel that never opens is given up after fifteen seconds and tried again", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await page.clock.install();
  // The next channels hang in their handshake: TCP accepted, the upgrade never answered.
  await page.evaluate(() => {
    const Real = window.WebSocket;
    window.stalled = [];
    window.WebSocket = class extends EventTarget {
      constructor(url, protocols) {
        if (!window.stallAudio || !String(url).includes("/audio/ws")) return new Real(url, protocols);
        super(); this.url = url; this.readyState = 0; stalled.push(this);
      }
      send() { throw new Error("not open"); }
      close() { if (this.readyState === 3) return; this.readyState = 3; this.onclose?.({ code: 1006 }); }
    };
    Object.assign(window.WebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
    window.stallAudio = true;
  });
  await s.signal.connections.at(-1).close();
  await page.clock.runFor(5000);
  await expect.poll(() => page.evaluate(() => stalled.length)).toBe(1);
  // It was made about three seconds after the drop: at fifteen seconds of its own it is given up.
  await page.clock.runFor(12_000);
  expect(await page.evaluate(() => stalled[0].readyState)).toBe(0);
  await page.evaluate(() => { stallAudio = false; });
  await page.clock.runFor(2000);
  expect(await page.evaluate(() => stalled[0].readyState)).toBe(3);
  await page.clock.runFor(10_000);
  await expect.poll(() => s.signal.connections.length, { timeout: 15_000 }).toBe(2);
});

test("a loca socket that never opens is given up after fifteen seconds and tried again", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  await page.evaluate(() => {
    const Real = window.WebSocket;
    window.stalled = [];
    window.WebSocket = class extends EventTarget {
      constructor(url, protocols) {
        if (!window.stallLoca || !/\/ws\?/.test(String(url))) return new Real(url, protocols);
        super(); this.url = url; this.readyState = 0; stalled.push(this);
      }
      send() { throw new Error("not open"); }
      close() { if (this.readyState === 3) return; this.readyState = 3; this.onclose?.({ code: 1006 }); }
    };
    Object.assign(window.WebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
    window.stallLoca = true;
    openWs();
  });
  await expect.poll(() => page.evaluate(() => stalled.length)).toBe(1);
  await page.clock.runFor(14_000);
  expect(await page.evaluate(() => stalled[0].readyState)).toBe(0);
  await page.evaluate(() => { stallLoca = false; });
  await page.clock.runFor(2000);
  expect(await page.evaluate(() => stalled[0].readyState)).toBe(3);
  await page.clock.runFor(3000);
  await expect.poll(() => page.evaluate(() => state.ws && state.ws.readyState), { timeout: 15_000 }).toBe(1);
  expect(s.room).toBeTruthy();
});

test("an audio channel refused for long keeps trying every thirty seconds, says so after a minute, and Try now tries at once", async ({ page, request }) => {
  const refuse = { now: false };
  const s = await stage(request, { members: ["ada"] });
  await fakeMedia(page);
  const signal = await fakeChannel(page, s.people.ada, { refuse });
  await openAs(page, s.people.ada, s.room);
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, signal, s.room, { seat: 1, people: [[s.people.ada.name, s.people.ada.id, 1]] });
  await page.clock.install();
  refuse.now = true;
  await signal.connections.at(-1).close();
  // A second at a time: each refusal's close arrives in real time, after the timer that opened it.
  const tick = async ms => { for (let t = 0; t < ms; t += 1000) await page.clock.runFor(1000); };
  await tick(60_000);
  await expect(panel(page).locator(".meeting-status")).toHaveText("Loca's audio channel is not answering. Your seat is held for a few minutes.");
  await tick(5 * 60_000);
  const refused = signal.refused.length;
  // Still trying, no faster than every thirty seconds and no slower.
  await tick(61_000);
  await expect.poll(() => signal.refused.length).toBeGreaterThanOrEqual(refused + 2);
  expect(signal.refused.length).toBeLessThanOrEqual(refused + 3);
  refuse.now = false;
  await panel(page).getByRole("button", { name: "Try now" }).click();
  await expect.poll(() => signal.connections.length, { timeout: 15_000 }).toBe(2);
});

test("a refusal the server names stops the retries and ends the seat with its sentence; coming back to the page tries again", async ({ page, request }) => {
  const refuse = { now: false, code: "capacity" };
  const s = await stage(request, { members: ["ada"] });
  await fakeMedia(page);
  const signal = await fakeChannel(page, s.people.ada, { refuse });
  await openAs(page, s.people.ada, s.room);
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, signal, s.room, { seat: 1, people: [[s.people.ada.name, s.people.ada.id, 1]] });
  await page.clock.install();
  refuse.now = true;
  await signal.connections.at(-1).close();
  const tick = async ms => { for (let t = 0; t < ms; t += 1000) await page.clock.runFor(1000); };
  // Backing off 3, 6, 12, 24, 48 and 96 s: the sixth refusal is the last.
  await tick(200_000);
  await expect(page.locator(".meetingstrip-notice")).toHaveText("Too many of your tabs or devices hold Loca's audio channel: close one, then join again.");
  await expect(panel(page)).toBeHidden();
  expect(await page.evaluate(() => meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).length)).toBe(0);
  const refused = signal.refused.length;
  expect(refused).toBe(6);
  await tick(10 * 60_000);
  expect(signal.refused.length).toBe(refused);
  // Coming back to the page starts again.
  refuse.now = false;
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect.poll(() => signal.connections.length).toBe(2);
});

test("a channel whose ready names another person is not heard by the meeting either: the seat is not dropped for it", async ({ page, request }) => {
  await ownClock(page);
  const s = await stage(request, { members: ["ada", "kerem"] });
  await fakeMedia(page);
  // The channel's ready names whoever `as` is when it opens.
  const as = { ...s.people.ada };
  const signal = await fakeChannel(page, as);
  await openAs(page, s.people.ada, s.room);
  await expect.poll(() => page.evaluate(() => locaMeeting.describe().offered)).toBe(true);
  signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, signal, s.room, { seat: 1, people: [[s.people.ada.name, s.people.ada.id, 1]] });
  // The channel drops, and the one that answers says it is Kerem's.
  as.id = s.people.kerem.id;
  await signal.connections.at(-1).close();
  await expect.poll(() => signal.connections.length, { timeout: 15_000 }).toBe(2);
  await pass(page, 1500);
  // Not this page's channel: the meeting goes on waiting for its own, the seat and microphone kept.
  await expect(panel(page)).toBeVisible();
  expect(await page.evaluate(() => [locaMeeting.seated(), meetingMock.pcs.at(-1).closed])).toEqual([true, false]);
  expect(signal.sent("meeting_leave")).toEqual([]);
});

test("a renewal already on its way is awaited: the audio channel comes back with the new session as soon as it lands", async ({ page, request }) => {
  test.setTimeout(90_000);
  const s = await stage(request, { members: ["ada"] });
  const me = s.people.ada;
  await fakeMedia(page);
  const refuse = { now: false };
  const signal = await fakeChannel(page, me, { refuse });
  await page.addInitScript(() => localStorage.setItem("loca-gs-seen", "1"));
  await page.goto("/");
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("unauthenticated");
  if (await page.locator("#connBox").isHidden()) await page.evaluate(() => setConnOpen(true));
  await page.locator("#name").fill(me.name);
  await page.locator("#roomToken").fill(me.key);
  await page.locator("#doorEmail").fill(doorEmail(me.key));
  await page.evaluate(r => doConnect(r), s.room);
  await expect.poll(() => page.evaluate(() => !!state.session && state.ws && state.ws.readyState), { timeout: 15_000 }).toBe(1);
  // The renewal's exchange is held until both sockets have seen the session gone.
  const held = {};
  held.arrived = new Promise(resolve => { held.seen = resolve; });
  const released = new Promise(resolve => { held.release = resolve; });
  await page.route("**/sessions", async route => {
    if (route.request().method() !== "POST" || held.taken) return route.fallback();
    held.taken = true; held.seen(); await released; await route.fallback();
  });
  const s1 = await page.evaluate(() => state.session);
  refuse.now = true;
  expect((await request.delete("/sessions", { headers: { "x-session-token": s1 } })).status()).toBe(204);
  await signal.connections.at(-1).close();
  await held.arrived;
  await expect.poll(() => signal.refused.length, { timeout: 15_000 }).toBeGreaterThan(0);
  refuse.now = false;
  held.release();
  // No DOM change, no focus or network event: the channel opens with the new session within seconds.
  await expect.poll(() => page.evaluate(() => state.session), { timeout: 15_000 }).not.toBe(s1);
  await expect.poll(() => signal.connections.length, { timeout: 8_000 }).toBe(2);
});

test("the End confirmation keeps its focus when the count changes; with one person it asks plainly", async ({ page, request }) => {
  const s = await meetingLoca(page, request, { as: "smaster", members: [] });
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await panel(page).getByRole("button", { name: "End meeting for everyone" }).click();
  const confirm = panel(page).locator(".meeting-confirm");
  await expect(confirm).toContainText("End the meeting?");
  await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
  s.signal.send(roster(s.room, 3, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2]]));
  await expect(confirm).toContainText("End the meeting for both of you?");
  await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
  s.signal.send(roster(s.room, 4, [[s.me.name, s.me.id, 1], ["ece", "p-ece", 2], ["oya", "p-oya", 3]]));
  await expect(confirm).toContainText("End the meeting for all 3 people?");
  await expect(confirm.getByRole("button", { name: "Cancel" })).toBeFocused();
});

test("an unmute the browser refuses stays muted and says so; the last sentence spoken does not stay in the page", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  await page.clock.install();
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await panel(page).getByRole("button", { name: "Mute microphone" }).click();
  await expect.poll(() => s.signal.last("meeting_mute")?.muted).toBe(true);
  await page.evaluate(() => { const sender = meetingMock.pcs.at(-1).transceivers[0].sender; sender.replaceTrack = async () => { throw new Error("refused"); }; });
  await panel(page).getByRole("button", { name: "Unmute microphone" }).click();
  await expect(panel(page).locator(".meeting-warning")).toHaveText("The microphone could not be switched. Leave and join again.");
  await expect(panel(page).getByRole("button", { name: "Unmute microphone" })).toBeVisible();
  expect(s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: true });
  // The live region speaks, then empties.
  await expect(page.locator("#meetingAnnounce")).not.toBeEmpty();
  await page.clock.runFor(11_000);
  await expect(page.locator("#meetingAnnounce")).toBeEmpty();
});

test("a mute the browser refuses still mutes: the track goes off and the server is told", async ({ page, request }) => {
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await page.evaluate(() => { const sender = meetingMock.pcs.at(-1).transceivers[0].sender; sender.replaceTrack = async () => { throw new Error("refused"); }; });
  await panel(page).getByRole("button", { name: "Mute microphone" }).click();
  await expect.poll(() => s.signal.last("meeting_mute")).toEqual({ t: "meeting_mute", room: s.room, muted: true });
  await expect(panel(page).getByRole("button", { name: "Unmute microphone" })).toBeVisible();
  await expect(panel(page).locator(".meeting-warning")).toHaveText("The microphone could not be switched. Leave and join again.");
  expect(await page.evaluate(() => [locaMeeting.describe().panel.muted, meetingMock.pcs.at(-1).transceivers[0].sender.track?.enabled ?? null,
    meetingMock.tracks.filter(t => t.readyState === "live" && !t.label.startsWith("remote")).every(t => !t.enabled)])).toEqual([true, false, true]);
});

test("Start on a phone is one sign with an accessible name; the pill keeps the loca's name short", async ({ page, request }) => {
  await page.setViewportSize({ width: 400, height: 860 });
  const s = await meetingLoca(page, request);
  s.signal.send({ t: "meetings", rooms: [] });
  const start = page.locator("#meetingStartBtn");
  await expect(start).toBeVisible();
  await expect(start).toHaveAccessibleName("Start meeting");
  await expect(start).toHaveText("");
  expect((await start.boundingBox()).width).toBe(36);
  s.signal.send({ t: "meetings", rooms: [{ room: s.room, count: 1, started_at: Date.now(), full: false }] });
  await joinAndConnect(page, s.signal, s.room, { seat: 1, people: [[s.me.name, s.me.id, 1]] });
  await page.evaluate(() => joinRoom("lobby"));
  await expect(page.locator("#meetingBarHost .meeting-pillname")).toHaveText(s.room);
});
