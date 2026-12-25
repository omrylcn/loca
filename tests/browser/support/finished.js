// Runs one of the page's own async functions to its end and gives its answer.
//
// `await page.evaluate(name => openDm(name), name)` waits on a promise that
// only Chromium's debugger knows of, and Chromium may collect it while the
// page's code is still running. The test then fails with "Resulting promise
// was garbage collected" though nothing in the page went wrong. Here the page
// keeps the run and its outcome, and the test asks for the outcome.
const { expect } = require("@playwright/test");

let runs = 0;

async function finished(page, work, arg) {
  const run = `run-${++runs}`;
  const given = arg === undefined ? "undefined" : JSON.stringify(arg);
  await page.evaluate(`(() => {
    const outcome = (window.__finished ||= {})[${JSON.stringify(run)}] = { done: false };
    (async () => (${work})(${given}))().then(
      value => Object.assign(outcome, { done: true, value }),
      error => Object.assign(outcome, { done: true, error: String(error && error.stack || error) }),
    );
  })()`);
  // Until the test's own time limit: how long the page takes is not judged here.
  await expect.poll(() => page.evaluate(run => window.__finished?.[run]?.done, run), {
    message: `the page finishes ${work}`, intervals: [20, 50, 100, 250], timeout: 0,
  }).toBe(true);
  const { error, value } = await page.evaluate(run => window.__finished[run], run);
  if (error) throw new Error(`in the page: ${error}`);
  return value;
}

module.exports = { finished };
