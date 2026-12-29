// The page's own clock, for a test that would otherwise sit out a poll, a retry
// or a time limit. A page opened with ownClock() runs its timers at their usual
// pace; pass() runs the next `ms` of them at once, in short steps, and between
// two steps the answers the page asked for arrive. So a poll that is due is
// really made and really answered: only the waiting is left out.
const { expect } = require("@playwright/test");

const STEP = 500;
const asked = new WeakMap(); // page -> the requests it still waits for
const held = new WeakSet();  // requests not answered in time: a test holds them

// Before page.goto(). One clock per browser context.
async function ownClock(page) {
  const out = new Set();
  asked.set(page, out);
  page.on("request", r => out.add(r));
  for (const end of ["requestfinished", "requestfailed"]) page.on(end, r => out.delete(r));
  await page.clock.install();
}

const real = ms => new Promise(resolve => setTimeout(resolve, ms));
async function answered(page) {
  const out = asked.get(page), until = Date.now() + 1000;
  do await real(15); while (Date.now() < until && [...out].some(r => !held.has(r)));
  for (const r of out) held.add(r);
}
// One a test held and has just let go is on its way: it gets a moment to land.
async function landed(page) {
  const out = asked.get(page), until = Date.now() + 200;
  while (Date.now() < until && out.size) await real(15);
}

// `pages`: one page, or all whose timers the test is about (each its own clock).
async function pass(pages, ms) {
  const all = [pages].flat();
  for (const page of all) if (!asked.has(page)) throw new Error("pass(): the page was not opened with ownClock()");
  await Promise.all(all.map(landed));
  for (let left = ms; left > 0; left -= STEP) {
    await Promise.all(all.map(page => page.clock.runFor(Math.min(STEP, left))));
    await Promise.all(all.map(answered));
  }
}

// expect.poll whose waiting is the page's time: what a poll or a retry brings
// is there as soon as the page has made it.
//   await soon(page, () => attempts.length).toBeGreaterThan(0);
function soon(pages, read, options) {
  let again = false;
  return expect.poll(async () => {
    if (again) await pass(pages, STEP);
    again = true;
    return read();
  }, { intervals: [20], timeout: 20_000, ...options });
}

// The time on the page's clock, to measure what the page keeps apart.
const pageNow = page => page.evaluate(() => Date.now());

const hasClock = page => asked.has(page);

module.exports = { hasClock, ownClock, pass, soon, pageNow };
