// Before any spec of a run (one shard): the Master's seats in a known state
// (support/master-seats.js). The web server is up before this runs.
const { request } = require("@playwright/test");
const { resetMasterSeats } = require("./master-seats");

module.exports = async function globalSetup(config) {
  const context = await request.newContext({ baseURL: config.projects[0].use.baseURL });
  try {
    await resetMasterSeats(context);
  } finally {
    await context.dispose();
  }
};
