"use strict";
// The line above the message box: who a message will reach, said before it
// is sent. It shows the server's addressing as it stands (protocol.md:
// `target`, an @name in the words, `reply_to`); it decides nothing itself.
// Nobody named: everyone at the table reads it and nobody is asked to
// answer, unless Live is on, when every agent is. @all asks every agent.
// A Birebir has no line: every word there is said to the other person
// (PRINCIPLES "Birebir"), and the placeholder already names them.
// Loaded before api.js and app.js: joinRoom and renderSettings call it, and
// may run while the page's later scripts are still loading.

// The caretaker sits at few tables, and its name asks it all the same: it is
// known here as the @ list offers it (api.js).
function addressees() {
  const known = new Map([...(isDm(state.room) ? [] : state.locaAgents || []), ...(state.members || []).map(m => m.name)]
    .map(name => [String(name).toLowerCase(), name]));
  known.set("all", "all");
  const named = [];
  const add = (name) => {
    const found = known.get(String(name).toLowerCase());
    if (found && found !== state.name && !named.includes(found)) named.push(found);
  };
  const target = $("target")?.value || "";
  if (target) add(target);
  for (const name of mentionedNames($("msg")?.value)) add(name);
  const reply = state.replyTo != null && typeof msgById !== "undefined" ? msgById.get(Number(state.replyTo)) : null;
  if (reply?.sender) add(reply.sender);
  return named;
}

function renderAddressLine() {
  const line = $("addressLine");
  if (!line) return;
  line.hidden = isDm(state.room);
  const named = addressees();
  line.classList.toggle("addressed", named.length > 0);
  if (!named.length) {
    line.textContent = state.settings?.live
      ? "To everyone · Live: every agent is asked"
      : "To everyone · nobody is asked to answer";
  } else if (named.includes("all")) {
    line.textContent = "→ @all · every agent is asked";
  } else {
    line.textContent = "→ " + named.map(n => "@" + n).join(", ");
  }
}

$("msg").addEventListener("input", renderAddressLine);
$("target").addEventListener("change", renderAddressLine);
