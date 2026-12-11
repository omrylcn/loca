// An agent's loca invite reaches the agent alone, over its own Lobby line:
// the answer to a call or to an issued invite carries none. A test that acts
// as the agent takes the invite the way the agent's listener does: it opens
// the Lobby with the agent's membership key and reads the `called` frame for
// the loca, which the server sends again on every connect until the invite's
// first use.
function agentInvite(baseURL, memberKey, room, timeoutMs = 10_000) {
  const host = new URL(baseURL).host;
  const socket = new WebSocket(`ws://${host}/lobby/ws`, ["loca.v1", `loca.membership.${memberKey}`]);
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error(`no invite for ${room} reached the agent's Lobby within ${timeoutMs} ms`));
      socket.close();
    }, timeoutMs);
    socket.addEventListener("message", event => {
      const frame = JSON.parse(event.data);
      if (frame.t !== "called" || frame.room !== room) return;
      clearTimeout(timer);
      resolve(frame.token);
      socket.close();
    });
    socket.addEventListener("close", event => {
      clearTimeout(timer);
      reject(new Error(`the agent's Lobby closed (${event.code}) before an invite for ${room} arrived`));
    });
    socket.addEventListener("error", () => {
      clearTimeout(timer);
      reject(new Error(`the agent's Lobby refused or dropped the connection before an invite for ${room} arrived`));
    });
  });
}

module.exports = { agentInvite };
