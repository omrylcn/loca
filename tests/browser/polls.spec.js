// Polls in a loca's chat on the page: the poll bar, the poll card, an added option, the open dialog and the sidebar's poll mark.
//
// A Smaster opens the loca (and so may open polls); the members are plain
// people invited to it, who vote but open none. Every name is made for the
// test, so the spec runs again on the suite's one server.
const { test, expect } = require("@playwright/test");
const { MASTER, tagOf, principalOf, openAs } = require("./support/meeting");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

async function stagePolls(request, rooms = 1) {
  const tag = tagOf();
  const deputy = `deniz-${tag}`;
  const minted = await (await request.post("/smasters", { headers: MASTER, data: { name: deputy } })).json();
  const session = await (await request.post("/sessions", {
    headers: { "x-admin-token": minted.token }, data: { name: deputy, kind: "user" },
  })).json();
  const names = Array.from({ length: rooms }, (_, n) => `poll-${tag}${n ? `-${n}` : ""}`);
  for (const room of names) {
    const opened = await request.post("/rooms", { headers: { "x-session-token": session.session_token }, data: { name: room } });
    expect(opened.status(), await opened.text()).toBe(201);
  }
  const people = { smaster: { name: deputy, session, id: await principalOf(request, deputy) } };
  for (const first of ["ana", "bo"]) {
    const name = `${first}-${tag}`;
    const admitted = await request.post("/members", { headers: MASTER, data: { name, kind: "user" } });
    expect(admitted.ok(), await admitted.text()).toBeTruthy();
    const { token } = await admitted.json();
    for (const room of names) {
      const invited = await request.post(`/rooms/${room}/invites`, { headers: MASTER, data: { name } });
      expect(invited.ok(), await invited.text()).toBeTruthy();
    }
    const s = await request.post("/sessions", { headers: { "x-room-token": token }, data: { name, kind: "user" } });
    expect(s.ok(), await s.text()).toBeTruthy();
    people[first] = { name, key: token, session: await s.json() };
  }
  return { room: names[0], rooms: names, people };
}

// A poll opened over HTTP by the Smaster: the poll as its opener reads it.
async function openPoll(request, people, room, body) {
  const opened = await request.post(`/rooms/${room}/polls`, {
    headers: { "x-session-token": people.smaster.session.session_token }, data: body,
  });
  expect(opened.status(), await opened.text()).toBe(201);
  return opened.json();
}

async function pageAs(browser, who, room) {
  const context = await browser.newContext();
  const page = await context.newPage();
  await openAs(page, who, room, { extension: false });
  return page;
}

const sidebarMark = (page, room) =>
  page.locator("#roomList .roomitem", { has: page.locator(".rname", { hasText: new RegExp(`^${room}$`) }) }).locator(".pollmark");

test("a rank opens a poll; a member sees the bar and the card, votes, and the opener's count follows live", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { room, people } = await stagePolls(request);
  const opener = await pageAs(browser, people.smaster, room);
  const member = await pageAs(browser, people.ana, room);

  // A plain member is offered no way to open one; the rank is.
  await expect(member.locator("#pollOpenBtn")).toBeHidden();
  await expect(opener.locator("#pollOpenBtn")).toBeVisible();

  // The dialog: a question, two options (a third added and removed), named, one choice.
  await opener.locator("#pollOpenBtn").click();
  await expect(opener.locator("#pollDialog")).toBeVisible();
  await opener.locator("#pollQuestion").fill("Which day suits the release?");
  await expect(opener.locator("#pollDialog .polloptinput")).toHaveCount(2);
  await opener.locator("#pollAddOption").click();
  await expect(opener.locator("#pollDialog .polloptinput")).toHaveCount(3);
  await opener.locator("#pollDialog .polloptremove").last().click();
  await expect(opener.locator("#pollDialog .polloptinput")).toHaveCount(2);
  await opener.locator("#pollDialog .polloptinput").nth(0).fill("Monday");
  await opener.locator("#pollDialog .polloptinput").nth(1).fill("Tuesday");
  await opener.locator("#pollSubmit").click();
  await expect(opener.locator("#pollDialog")).toBeHidden();

  // The poll's message is a card in both feeds.
  const openerCard = opener.locator("#feed .pollcard");
  await expect(openerCard).toHaveCount(1);
  await expect(openerCard.locator(".pollq")).toHaveText("Which day suits the release?");
  const card = member.locator("#feed .pollcard");
  await expect(card.locator(".pollopt")).toHaveCount(2);
  await expect(card.locator(".polltags")).toContainText("One choice");
  // Like any message to everyone: drawn as addressed to the reader.
  await expect(member.locator("#feed .row", { has: member.locator(".pollcard") })).toHaveClass(/mentioned/);

  // The bar, above the chat, until the member votes; the sidebar marks the loca.
  const bar = member.locator("#pollBar");
  await expect(bar).toBeVisible();
  await expect(bar).toContainText("Which day suits the release?");
  await expect(bar.locator(".pollvote")).toBeVisible();
  await expect(sidebarMark(member, room)).toHaveCount(1);
  // Close is the opener's and the ranks', not a member's.
  await expect(card.locator(".pollclose")).toHaveCount(0);
  await expect(openerCard.locator(".pollclose")).toHaveCount(1);

  // Vote from the bar: it opens the choices; one click on a one-choice poll votes.
  await bar.locator(".pollvote").click();
  await bar.locator('.pollopt[data-idx="1"]').click();
  await expect(bar).toHaveClass(/slim/);
  await expect(bar).toContainText("You voted");
  await expect(card.locator('.pollopt[data-idx="1"]')).toHaveAttribute("aria-checked", "true");
  await expect(sidebarMark(member, room)).toHaveCount(0);

  // The opener's card follows the ballot live, with the voter's name (a named poll).
  await expect(openerCard.locator('.pollopt[data-idx="1"] .pollcount')).toHaveText("1");
  await expect(openerCard.locator(".polltotal")).toContainText("1 voted");
  await expect(openerCard.locator('.pollvoters[data-idx="1"]')).toContainText(people.ana.name);

  // Survives a reload: the member's own choice comes back from the server.
  await member.reload();
  await expect.poll(() => member.evaluate(() => state.authStatus)).toBe("authenticated");
  await expect.poll(() => member.evaluate(r => (state.rooms || []).some(x => x.room === r), room)).toBe(true);
  await member.evaluate(r => joinRoom(r), room);
  await expect(member.locator('#feed .pollcard .pollopt[data-idx="1"]')).toHaveAttribute("aria-checked", "true");
  await expect(member.locator("#pollBar")).toHaveClass(/slim/);

  // The opener closes it: the card says so, the bar goes, the result line comes.
  await openerCard.locator(".pollclose").click();
  await expect(member.locator("#feed .pollcard .polltags")).toContainText("Closed");
  await expect(member.locator("#pollBar")).toBeHidden();
  await expect(member.locator("#feed .row").last()).toContainText("Poll closed: Which day suits the release?");
  await expect(member.locator('#feed .pollcard .pollopt[data-idx="0"]')).toBeDisabled();
});

test("a poll's words are words: marks inside a line go, what a line begins with stays", async ({ browser, request }) => {
  const { room, people } = await stagePolls(request);
  await openPoll(request, people, room, { question: "Is **Monday** good for `release-2`?", options: ["*Yes*, at [ten](https://example.test/ten)", "> 5 days later", "1. Never"] });
  const member = await pageAs(browser, people.ana, room);
  const card = member.locator("#feed .pollcard");
  await expect(card.locator(".pollq")).toHaveText("Is Monday good for release-2?");
  await expect(card.locator(".polltext")).toHaveText(["Yes, at ten", "> 5 days later", "1. Never"]);
  await expect(member.locator("#pollBar .pintext")).toHaveText("Is Monday good for release-2?");
  await member.context().close();
});

test("an anonymous poll with several choices shows counts and never a name", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { room, people } = await stagePolls(request);
  const poll = await openPoll(request, people, room, {
    question: "Which checks should run nightly?", options: ["Unit", "Browser", "Gate"], multiple: true, anonymous: true,
  });
  const member = await pageAs(browser, people.bo, room);
  const card = member.locator(`#feed .row[data-id="${poll.id}"] .pollcard`);
  await expect(card.locator(".polltags")).toContainText("Several choices");
  await expect(card.locator(".polltags")).toContainText("Anonymous");
  // Two ticks, then Vote.
  await card.locator('.pollopt[data-idx="0"]').click();
  await card.locator('.pollopt[data-idx="2"]').click();
  await card.locator(".pollsubmit").click();
  await expect(card.locator('.pollopt[data-idx="0"] .pollcount')).toHaveText("1");
  await expect(card.locator('.pollopt[data-idx="2"] .pollcount')).toHaveText("1");
  await expect(card.locator('.pollopt[data-idx="1"] .pollcount')).toHaveText("0");
  await expect(card.locator(".pollvoters")).toHaveCount(0);
  await expect(card).not.toContainText(people.bo.name);
  // Taken back: the ballot is gone and the bar asks again.
  await card.locator(".pollwithdraw").click();
  await expect(card.locator(".polltotal")).toContainText("0 voted");
  await expect(member.locator("#pollBar .pollvote")).toBeVisible();
});

test("the sidebar marks another loca's open poll on the room refresh, until the reader votes", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { rooms, people } = await stagePolls(request, 2);
  const [here, there] = rooms;
  const member = await pageAs(browser, people.ana, here);
  await expect(sidebarMark(member, there)).toHaveCount(0);
  const poll = await openPoll(request, people, there, { question: "Lunch at noon?", options: ["Yes", "No"] });
  // Several open polls: the bar says how many and goes through them.
  await openPoll(request, people, there, { question: "Coffee after?", options: ["Yes", "No"] });
  await expect(sidebarMark(member, there)).toHaveCount(1, { timeout: 20_000 });
  await expect(sidebarMark(member, here)).toHaveCount(0);
  await member.evaluate(r => joinRoom(r), there);
  const bar = member.locator("#pollBar");
  await expect(bar).toContainText("2 open polls");
  await expect(bar).toContainText("Lunch at noon?");
  await bar.locator(".pollnext").click();
  await expect(bar).toContainText("Coffee after?");
  await member.locator(`#feed .row[data-id="${poll.id}"] .pollopt[data-idx="0"]`).click();
  await bar.locator(".pollvote").click();
  await bar.locator('.pollopt[data-idx="1"]').click();
  await expect(sidebarMark(member, there)).toHaveCount(0);
  await expect(bar).toHaveClass(/slim/);
});

test("a member adds an option to an open poll; another page shows it live, and the field goes once used", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { room, people } = await stagePolls(request);
  const poll = await openPoll(request, people, room, { question: "Which day suits the demo?", options: ["Monday", "Tuesday"] });
  const ana = await pageAs(browser, people.ana, room);
  const bo = await pageAs(browser, people.bo, room);
  const anaCard = ana.locator(`#feed .row[data-id="${poll.id}"] .pollcard`);
  const boCard = bo.locator(`#feed .row[data-id="${poll.id}"] .pollcard`);
  await expect(boCard.locator(".pollopt")).toHaveCount(2);

  // Ana adds one: her field goes, and her card shows it with her name.
  await anaCard.locator(".polladdinput").fill("Friday");
  await anaCard.locator(".polladdinput").press("Enter");
  await expect(anaCard.locator(".pollopt")).toHaveCount(3);
  await expect(anaCard.locator(".polladdform")).toHaveCount(0);
  // Bo's card follows live, says who added it, and still offers him one.
  await expect(boCard.locator('.pollopt[data-idx="2"] .polltext')).toContainText("Friday");
  await expect(boCard.locator('.pollopt[data-idx="2"] .polladdedby')).toHaveText(`added by ${people.ana.name}`);
  await expect(boCard.locator(".polladdinput")).toBeVisible();
  await expect(bo.locator("#feed .row", { hasText: "Option 3 added: Friday" })).toHaveCount(1);
  // Refused: the server's sentence under the card, and nothing added.
  await boCard.locator(".polladdinput").fill("friday");
  await boCard.locator(".polladdsubmit").click();
  await expect(boCard.locator(".pollnote")).toContainText("has that option already");
  await expect(boCard.locator(".pollopt")).toHaveCount(3);
  // The new option takes votes like the others.
  await boCard.locator('.pollopt[data-idx="2"]').click();
  await expect(anaCard.locator('.pollopt[data-idx="2"] .pollcount')).toHaveText("1");

  // An anonymous poll names nobody who added one.
  const secret = await openPoll(request, people, room, { question: "Rename the loca?", options: ["Yes", "No"], anonymous: true });
  const secretCard = ana.locator(`#feed .row[data-id="${secret.id}"] .pollcard`);
  await bo.locator(`#feed .row[data-id="${secret.id}"] .pollcard .polladdinput`).fill("Later");
  await bo.locator(`#feed .row[data-id="${secret.id}"] .pollcard .polladdsubmit`).click();
  await expect(secretCard.locator(".pollopt")).toHaveCount(3);
  await expect(secretCard.locator(".polladdedby")).toHaveCount(0);
  await expect(secretCard).not.toContainText(people.bo.name);

  // A closed poll takes none: the field goes from every card.
  const closed = await request.post(`/rooms/${room}/polls/${poll.id}/close`, { headers: { "x-session-token": people.smaster.session.session_token } });
  expect(closed.ok(), await closed.text()).toBeTruthy();
  await expect(boCard.locator(".polltags")).toContainText("Closed");
  await expect(boCard.locator(".polladdform")).toHaveCount(0);
  await ana.context().close();
  await bo.context().close();
});

// The card is drawn again whenever a count moves: what is being typed in its
// add field stays, and so does the caret, in the middle of a word too.
test("typing an option goes on where it was while the poll's counts move", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { room, people } = await stagePolls(request);
  const poll = await openPoll(request, people, room, { question: "Where shall we meet?", options: ["Harbour", "Library"] });
  const ana = await pageAs(browser, people.ana, room);
  const card = ana.locator(`#feed .row[data-id="${poll.id}"] .pollcard`);
  const field = card.locator(".polladdinput");
  const vote = async choices => {
    const cast = await request.post(`/rooms/${room}/polls/${poll.id}/vote`, {
      headers: { "x-session-token": people.bo.session.session_token }, data: { choices } });
    expect(cast.ok(), await cast.text()).toBeTruthy();
  };
  await field.click();
  await ana.keyboard.type("The old garden");
  await field.evaluate(el => el.setSelectionRange(4, 7));   // "old"
  await vote([1]);
  await expect(card.locator('.pollopt[data-idx="1"] .pollcount')).toHaveText("1");
  await expect(field).toBeFocused();
  expect(await field.evaluate(el => [el.selectionStart, el.selectionEnd])).toEqual([4, 7]);
  await ana.keyboard.type("walled");
  await expect(field).toHaveValue("The walled garden");

  // An input method at work on a word: the drawing waits until it is done.
  await field.evaluate(el => { window.fieldBefore = el; el.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true })); });
  await vote([0]);
  await expect.poll(() => ana.evaluate(id => polls.get(id).poll.options[0].count, poll.id)).toBe(1);
  expect(await field.evaluate(el => el === window.fieldBefore)).toBe(true);
  await field.evaluate(el => el.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true })));
  await expect(card.locator('.pollopt[data-idx="0"] .pollcount')).toHaveText("1");
  await expect(field).toHaveValue("The walled garden");
  await expect(field).toBeFocused();
  await ana.context().close();
});

// Phone keyboards compose ordinary words: the press on Add ends the word, and
// a vote that came meanwhile must not take the button from under the finger.
test("Add pressed while a word is being composed asks once, votes arriving or not", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { room, people } = await stagePolls(request);
  const poll = await openPoll(request, people, room, { question: "Where to?", options: ["Hill", "Shore"] });
  const ana = await pageAs(browser, people.ana, room);
  const card = ana.locator(`#feed .row[data-id="${poll.id}"] .pollcard`);
  const field = card.locator(".polladdinput");
  const asked = [];
  ana.on("request", r => { if (r.method() === "POST" && r.url().endsWith(`/polls/${poll.id}/options`)) asked.push(r.postDataJSON().text); });
  const compose = kind => field.evaluate((el, k) => el.dispatchEvent(new CompositionEvent(k, { bubbles: true })), kind);

  await field.click();
  await compose("compositionstart");
  await ana.keyboard.type("Forest");
  const cast = await request.post(`/rooms/${room}/polls/${poll.id}/vote`, {
    headers: { "x-session-token": people.bo.session.session_token }, data: { choices: [0] } });
  expect(cast.ok(), await cast.text()).toBeTruthy();
  await expect.poll(() => ana.evaluate(id => polls.get(id).poll.options[0].count, poll.id)).toBe(1);
  await card.locator(".polladdsubmit").hover();
  await ana.mouse.down();
  await compose("compositionend");
  await ana.mouse.up();
  await expect(card.locator(".pollopt")).toHaveCount(3);
  await expect(card.locator('.pollopt[data-idx="0"] .pollcount')).toHaveText("1");
  expect(asked).toEqual(["Forest"]);
  await ana.context().close();
});

// The server's answer still on its way: the poll's own frame may come first
// and draw the card again, and another press must not ask a second time.
test("a second press while an option is on its way sends nothing; a refusal gives the field back", async ({ browser, request }) => {
  test.setTimeout(90_000);
  const { room, people } = await stagePolls(request);
  const poll = await openPoll(request, people, room, { question: "What shall we read?", options: ["Poems", "Letters"] });
  const ana = await pageAs(browser, people.ana, room);
  const card = ana.locator(`#feed .row[data-id="${poll.id}"] .pollcard`);
  const asked = [];
  let answer = null;
  await ana.route(`**/rooms/${room}/polls/${poll.id}/options`, route => {
    asked.push(route.request().postDataJSON());
    answer = () => route.fulfill({ status: 503, body: "could not save the poll — try again" });
  });
  await card.locator(".polladdinput").fill("Maps");
  await card.locator(".polladdinput").press("Enter");
  await expect.poll(() => asked.length).toBe(1);
  await expect(card.locator(".polladdsubmit")).toBeDisabled();
  // A vote draws the card again; Enter and the form's own submit are both held.
  const cast = await request.post(`/rooms/${room}/polls/${poll.id}/vote`, {
    headers: { "x-session-token": people.bo.session.session_token }, data: { choices: [0] } });
  expect(cast.ok()).toBeTruthy();
  await expect(card.locator('.pollopt[data-idx="0"] .pollcount')).toHaveText("1");
  await expect(card.locator(".polladdsubmit")).toBeDisabled();
  await card.locator(".polladdinput").press("Enter");
  await card.locator(".polladdform").evaluate(form => form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
  await answer();
  await expect(card.locator(".pollnote")).toHaveText("could not save the poll — try again");
  await expect(card.locator(".polladdsubmit")).toBeEnabled();
  await expect(card.locator(".polladdinput")).toHaveValue("Maps");
  expect(asked).toEqual([{ text: "Maps" }]);
  await ana.unroute(`**/rooms/${room}/polls/${poll.id}/options`);
  await card.locator(".polladdsubmit").click();
  await expect(card.locator(".pollopt")).toHaveCount(3);
  await expect(card.locator(".polladdform")).toHaveCount(0);
  await expect(card.locator(".pollnote")).toHaveCount(0);
  await ana.context().close();
});

test("a plain member who asks for a poll anyway is told why not", async ({ browser, request }) => {
  const { room, people } = await stagePolls(request);
  const member = await pageAs(browser, people.ana, room);
  // The button is hidden; the dialog's answer to a refusal is the server's sentence.
  await member.evaluate(() => pollView.openDialog());
  await member.locator("#pollQuestion").fill("May I?");
  await member.locator("#pollDialog .polloptinput").nth(0).fill("Yes");
  await member.locator("#pollDialog .polloptinput").nth(1).fill("No");
  await member.locator("#pollSubmit").click();
  await expect(member.locator("#pollError")).toContainText("opening a poll takes the loca's Operator");
  await expect(member.locator("#pollDialog")).toBeVisible();
});

// A vote the server refuses from the open bar: the bar stays open with the
// server's sentence, one request went out, and none follows by itself.
test("a vote refused from the bar says why in the bar and is not sent again", async ({ browser, request }) => {
  const { room, people } = await stagePolls(request);
  const poll = await openPoll(request, people, room, { question: "Ship on Friday?", options: ["Yes", "No"] });
  const voter = await pageAs(browser, people.ana, room);
  const votes = [];
  await voter.route(`**/rooms/${room}/polls/${poll.id}/vote`, route => {
    votes.push(route.request().postDataJSON());
    return votes.length === 1 ? route.fulfill({ status: 409, body: "the poll is closed" }) : route.abort("internetdisconnected");
  });
  const bar = voter.locator("#pollBar");
  await bar.locator(".pollvote").click();
  await bar.locator(".pollopt", { hasText: "Yes" }).click();
  await expect(bar.locator(".pollnote")).toHaveText("the poll is closed");
  await expect(bar).toHaveClass(/expanded/);
  // Nothing re-sends it; a second press is a second request, and no answer says so.
  await voter.evaluate(() => new Promise(resolve => setTimeout(resolve, 700)));
  expect(votes).toHaveLength(1);
  await bar.locator(".pollopt", { hasText: "No" }).click();
  await expect(bar.locator(".pollnote")).toContainText("the server did not answer");
  expect(votes).toHaveLength(2);
  await voter.unroute(`**/rooms/${room}/polls/${poll.id}/vote`);
  await request.post(`/rooms/${room}/polls/${poll.id}/close`, { headers: { "x-session-token": people.smaster.session.session_token } });
  await voter.context().close();
});

// A closed (read-only) loca takes no vote and no close: its open poll is
// shown as it stands, and nothing asks for a vote the server would refuse.
test("a closed loca asks nobody to vote in the poll it still holds", async ({ browser, request }) => {
  const { room, people } = await stagePolls(request);
  await openPoll(request, people, room, { question: "Keep the old name?", options: ["Keep", "Change"] });
  const voter = await pageAs(browser, people.ana, room);
  await expect(voter.locator("#pollBar .pollvote")).toBeVisible();
  const closed = await request.put(`/rooms/${room}/settings`, { headers: MASTER, data: { archived: true } });
  expect(closed.ok(), await closed.text()).toBeTruthy();
  await expect(voter.locator("#pollBar")).toBeHidden();
  const card = voter.locator("#feed .pollcard");
  await expect(card.locator(".pollopt").first()).toBeDisabled();
  await expect(card.locator(".pollclose")).toHaveCount(0);
  await expect(sidebarMark(voter, room)).toHaveCount(0);
  await voter.context().close();
});
