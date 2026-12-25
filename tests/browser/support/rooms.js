const { finished } = require("./finished");

// The sidebar's loca list read again by the test itself, after any refresh
// already under way (a health tick) has ended. `roomsRefreshing` holds the
// generation of the refresh under way, and a page's first generation is 0:
// only `false` means none is.
async function refreshed(page) {
  await finished(page, async () => {
    while (roomsRefreshing !== false) await new Promise(r => setTimeout(r, 20));
    await refreshRooms();
  });
}

module.exports = { refreshed };
