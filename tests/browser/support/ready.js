// When a page may be acted on. The one place that says it: a spec that waits
// for less acts on a page that does not know yet who is signed in, and falls
// on a slow or a quick machine (18 tests on 2026-12-26).
const { expect } = require("@playwright/test");

// Signed in, and the page has read who that is: what is kept per person (a
// draft, a voice choice, a look) is there from now on.
async function personKnown(page, options) {
  await expect.poll(() => page.evaluate(() => (state.principalId ? state.authStatus : `${state.authStatus}, person not known`)), options)
    .toBe("authenticated");
}

// Signed in, and nothing more: for a test that holds /profile back to look at
// the moment before the person is known, and for a session with no person
// behind it (the shared Building key).
async function sessionOnly(page) {
  await expect.poll(() => page.evaluate(() => state.authStatus)).toBe("authenticated");
}

// In a loca: signed in, its name on the header, its socket open and its
// history drawn (joinedRoomNeedsBottom, socket.js, falls with it). Drawing the
// history empties the feed: what a test puts there earlier is gone. The roster
// says nothing here: a Master who only watches an empty loca hears an empty one.
async function inLoca(page, room) {
  await personKnown(page);
  await expect(page.locator("#curRoom")).toHaveText(room);
  await expect.poll(() => page.evaluate(() => state.ws?.readyState === 1 && !joinedRoomNeedsBottom)).toBe(true);
}

module.exports = { personKnown, sessionOnly, inLoca };
