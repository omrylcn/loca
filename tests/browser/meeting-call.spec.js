// Calling a person into a Meeting with two and three real pages on a real server (support/callhouse.js): the ring, the seat it gives, the way in, and what each side is told when it ends otherwise.
const { test, expect, house, pageOf, sitDown, phase } = require("./support/callhouse");
const { closePagesAfterEach } = require("./support/pages");
closePagesAfterEach(test);

const panel = page => page.locator("#meetingPanel");
const callKey = page => panel(page).getByRole("button", { name: "Call someone" });
const row = (page, who) => panel(page).locator(`.meeting-callrow[data-call="${who.id}"]`);
const stateOf = (page, who) => row(page, who).locator(".meeting-callstate");
const incoming = page => page.locator("#audioCallPanel");
const join = page => incoming(page).locator("#audioCallAccept");
const decline = page => incoming(page).locator("#audioCallReject");
const names = page => page.evaluate(() => (locaMeeting.describe().panel?.people || []).map(p => p.name).sort());
const inRoom = page => page.evaluate(() => state.room);
// Where the ring is for this page, or "".
const said = page => page.evaluate(() => (document.querySelector("#audioCallPanel").classList.contains("hidden") ? "" : document.querySelector("#audioCallStatus").textContent));

async function call(page, who) {
  if (await callKey(page).getAttribute("aria-expanded") !== "true") await callKey(page).click();
  await row(page, who).getByRole("button", { name: `Call @${who.name}` }).click();
}
// deniz sits in the loca's meeting; the others are where `people` says.
async function begin(browser, request, people) {
  const h = await house(request, { deniz: "seated", ...people });
  const deniz = await pageOf(browser, h.people.deniz, { room: h.room });
  await sitDown(deniz);
  return { ...h, deniz };
}

test("someone on the Floor with no seat in the loca is called in: they join, and the loca reads at whose call", async ({ browser, request }) => {
  const h = await begin(browser, request, { kerem: "seated", ada: "floor", lale: "outside" });
  const { ada, lale, deniz: caller } = h.people;
  const kerem = await pageOf(browser, h.people.kerem, { room: h.room });
  await sitDown(kerem);
  const page = await pageOf(browser, ada);
  await callKey(h.deniz).click();
  await expect(row(h.deniz, ada)).toHaveCount(1);
  await expect(row(h.deniz, lale)).toHaveCount(0);
  await call(h.deniz, ada);
  await expect(stateOf(h.deniz, ada)).toHaveText("Calling…");
  await expect(incoming(page).locator("#audioCallStatus")).toHaveText(`@${caller.name} calls you into the Meeting in #${h.room}`);
  await expect(join(page)).toHaveAccessibleName(`Join the Meeting in #${h.room}`);
  expect(await h.seats()).not.toContain(ada.name);
  // No microphone before the answer.
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(0);
  await join(page).click();
  await expect.poll(() => phase(page)).toBe("connected");
  expect(await inRoom(page)).toBe(h.room);
  expect(await page.evaluate(() => meetingMock.requests.length)).toBe(1);
  const all = [caller.name, h.people.kerem.name, ada.name].sort();
  for (const one of [h.deniz, kerem, page]) await expect.poll(() => names(one)).toEqual(all);
  await expect(row(h.deniz, ada)).toHaveCount(0);
  await expect(incoming(page)).toBeHidden();
  expect(await h.seats()).toContain(ada.name);
  await expect(kerem.locator("#feed")).toContainText(`Meeting · @${ada.name} has a seat, called in by @${caller.name}`);
  expect(await h.lines()).toEqual([`Meeting · @${ada.name} has a seat, called in by @${caller.name}`]);
});

test("the device that answers joins and the other stops ringing", async ({ browser, request }) => {
  const h = await begin(browser, request, { ada: "seated" });
  const { ada } = h.people;
  const desk = await pageOf(browser, ada), phone = await pageOf(browser, ada, { viewport: { width: 390, height: 780 } });
  await call(h.deniz, ada);
  for (const one of [desk, phone]) await expect(join(one)).toBeVisible();
  await join(phone).click();
  await expect.poll(() => phase(phone)).toBe("connected");
  await expect.poll(() => said(desk)).toBe("You answered on another device.");
  await expect(join(desk)).toBeHidden();
  expect(await phase(desk)).toBe("");
  // They had a seat: none is given, and nothing is written.
  expect(await h.lines()).toEqual([]);
});

test("Decline, the caller's Cancel and the caller leaving each stop the ring and leave no seat", async ({ browser, request }) => {
  const h = await begin(browser, request, { ada: "floor", kerem: "floor", ece: "floor" });
  const { ada, kerem, ece } = h.people;
  const pages = { ada: await pageOf(browser, ada), kerem: await pageOf(browser, kerem), ece: await pageOf(browser, ece) };
  await call(h.deniz, ada);
  await decline(pages.ada).click();
  await expect(incoming(pages.ada)).toBeHidden();
  await expect(stateOf(h.deniz, ada)).toHaveText("Declined");
  // Called again at once: declined still, and their page does not ring.
  await row(h.deniz, ada).getByRole("button", { name: `Call @${ada.name}` }).click();
  await expect(stateOf(h.deniz, ada)).toHaveText("Declined");
  await expect(incoming(pages.ada)).toBeHidden();

  await call(h.deniz, kerem);
  await expect(join(pages.kerem)).toBeVisible();
  await row(h.deniz, kerem).getByRole("button", { name: `Cancel the call to @${kerem.name}` }).click();
  await expect.poll(() => said(pages.kerem)).toBe("The call was cancelled.");
  await expect(stateOf(h.deniz, kerem)).toHaveText("");

  await call(h.deniz, ece);
  await expect(join(pages.ece)).toBeVisible();
  await panel(h.deniz).locator('[data-meeting="leave"]').click();
  // deniz was the only one in it: the meeting is over with them.
  await expect.poll(() => said(pages.ece)).toMatch(/^(The call was cancelled|The meeting ended)\.$/);
  await expect(join(pages.ece)).toBeHidden();
  expect(await h.seats()).toEqual([h.people.deniz.name]);
  expect(await h.lines()).toEqual([]);
});

test("someone with no page open is not here, someone in another meeting is busy, and a switch turned off takes the key away", async ({ browser, request }) => {
  const h = await begin(browser, request, { ada: "seated", kerem: "seated" });
  const other = `salon-${h.tag}`;
  await h.ask("POST", "/rooms", { name: other, group: h.floor, extensions: ["meeting"] });
  await h.ask("POST", `/rooms/${other}/invites`, { name: h.people.kerem.name });
  await call(h.deniz, h.people.ada);
  await expect(stateOf(h.deniz, h.people.ada)).toHaveText("Not here");
  const kerem = await pageOf(browser, h.people.kerem, { room: other });
  await sitDown(kerem);
  await call(h.deniz, h.people.kerem);
  await expect(stateOf(h.deniz, h.people.kerem)).toHaveText("Busy");
  await expect(incoming(kerem)).toBeHidden();
  const off = await request.delete(`/rooms/${h.room}/extensions/meeting`, { headers: { "x-admin-token": "MASTER" } });
  expect(off.ok(), await off.text()).toBeTruthy();
  await expect(callKey(h.deniz)).toBeHidden();
  // The meeting that runs goes on.
  expect(await phase(h.deniz)).toBe("connected");
});
