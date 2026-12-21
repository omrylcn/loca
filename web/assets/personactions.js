"use strict";
// What one can do with a person from their card (profile.js) and from the
// ⋯ menu of their seat (roster.js): write to them, and call them. Both open
// their Birebir the way every Message button does (dm.js openDm); Call then
// starts the call through audiocall.js, the same start as the header's phone.
//   personActions(person)   what to offer: { message, call } for a person
//                           { name, id, kind, role }; call is the phone's
//                           state (audiocall.js phoneFor), for an agent the
//                           Talk (talk.js) in its Birebir, or null
//   personCallLabel(call)   the words of a Call control in that state
//   messagePerson(name)     their Birebir, the message box focused
//   callPerson(name, id, kind)  their Birebir, and the call (an agent: Talk)
// The server still decides: a Birebir it will not open says why in the chat,
// as from any other Message button.

function personActions({ name, id = null, kind = "", role = "" } = {}) {
  const self = !name || name === state.name || (!!id && id === state.principalId);
  const human = !!kind && kind !== "agent";
  const phone = !self && human && id && window.locaAudioCall ? window.locaAudioCall.phone(id, "user") : null;
  // An agent is talked to, not called: its Birebir's Talk, where the person
  // speaks and the answers are read (talk.js). Never the Master's own agent.
  const busy = !!window.locaAudioCall?.busy?.(), inMeeting = locaMeeting.seated();
  const talk = !self && kind === "agent" && role !== "master_agent" && !!id && !!state.session
    ? { talk: true, disabled: busy || inMeeting,
      title: busy ? "End the audio call before talking to an agent." : inMeeting ? "Leave the meeting before talking to an agent."
        : `Talk to @${name}: what you say is sent as messages, the answers are read aloud` }
    : null;
  return {
    // Agents too; never the Master's own agent, which takes no Birebir.
    message: !self && role !== "master_agent",
    call: phone?.shown ? phone : talk,
  };
}

// "Call"; "Return to call" when the call is with them; while another call is
// open, the header's own words for that.
function personCallLabel(call) {
  if (call.talk) return "Talk";
  if (call.on) return "Return to call";
  return call.name === "On another call" ? call.name : "Call";
}

async function messagePerson(name) {
  if (typeof closePersonCard === "function") closePersonCard(false);
  await openDm(name);
  if (isDm(state.room) && dmOf(state.room)?.peer === name) $("msg")?.focus({ preventScroll: true });
}

async function callPerson(name, id, kind = "") {
  if (typeof closePersonCard === "function") closePersonCard(false);
  if (kind === "agent") {
    const there = () => isDm(state.room) && dmOf(state.room)?.peer === name;
    if (!there()) await openDm(name);
    if (!there()) return;
    // A Birebir just opened has not heard who sits there yet: the talk would
    // say the agent is not connected. Wait for its table, three seconds at most.
    const seated = () => (state.members || []).some(m => (id && m.principal_id === id) || m.name === name);
    for (let waited = 0; !seated() && waited < 3000; waited += 100) await new Promise(done => setTimeout(done, 100));
    if (there()) await locaTalk.start({ pressed: false });
    return;
  }
  await window.locaAudioCall?.call(() => openDm(name), id);
}
