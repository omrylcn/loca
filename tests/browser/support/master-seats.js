// The suite's Master is one principal for every spec on a server, and a
// rank's seats are kept on the server (PUT /profile/seats): one spec's seat
// or step out is the next spec's. This puts the Master's seats in a known
// state: something kept, so locas it wrote in are not offered as seats, and
// Care seated, as a rank sits there by default.
const MASTER = { "x-admin-token": "MASTER" };

async function resetMasterSeats(request) {
  const health = await (await request.get("/health")).json();
  const care = health.loca_agent_room;
  const paired = await request.post("/pairings?ttl_hours=1", { headers: MASTER });
  const { pairing_code } = await paired.json();
  const signedIn = await request.post("/sessions", {
    headers: { "x-pairing-code": pairing_code }, data: { name: "", kind: "user" },
  });
  if (!signedIn.ok()) throw new Error(`Master session: ${signedIn.status()} ${await signedIn.text()}`);
  const { session_token } = await signedIn.json();
  const session = { "x-session-token": session_token };
  try {
    const saved = await request.put("/profile/seats", {
      headers: session, data: { seats: [{ room: care, seated: true }] },
    });
    const body = saved.ok() ? await saved.json() : null;
    if (!body?.stored || !body.seats.some(s => s.room === care && s.seated)) {
      throw new Error(`Master seats not reset: ${saved.status()} ${JSON.stringify(body)}`);
    }
  } finally {
    await request.delete("/sessions", { headers: session });
  }
}

module.exports = { resetMasterSeats };
