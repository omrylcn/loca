"use strict";
// What one can do with a person from their card (profile.js) and from the
// ⋯ menu of their seat (roster.js): write to them, and call them. Both open
// their Birebir the way every Message button does (dm.js openDm); Call then
// starts the call through audiocall.js, the same start as the header's phone.
//   personActions(person)   what to offer: { message, call } for a person
//                           { name, id, kind, role }; call is the phone's
//                           state (audiocall.js phoneFor), or null
//   personCallLabel(call)   the words of a Call control in that state
//   messagePerson(name)     their Birebir, the message box focused
//   callPerson(name, id)    their Birebir, and the call
// The server still decides: a Birebir it will not open says why in the chat,
// as from any other Message button.

function personActions({ name, id = null, kind = "", role = "" } = {}) {
  const self = !name || name === state.name || (!!id && id === state.principalId);
  const human = !!kind && kind !== "agent";
  const phone = !self && human && id && window.locaAudioCall ? window.locaAudioCall.phone(id, "user") : null;
  return {
    // Agents too; never the Master's own agent, which takes no Birebir.
    message: !self && role !== "master_agent",
    call: phone?.shown ? phone : null,
  };
}

// "Call"; "Return to call" when the call is with them; while another call is
// open, the header's own words for that.
function personCallLabel(call) {
  if (call.on) return "Return to call";
  return call.name === "On another call" ? call.name : "Call";
}

async function messagePerson(name) {
  if (typeof closePersonCard === "function") closePersonCard(false);
  await openDm(name);
  if (isDm(state.room) && dmOf(state.room)?.peer === name) $("msg")?.focus({ preventScroll: true });
}

async function callPerson(name, id) {
  if (typeof closePersonCard === "function") closePersonCard(false);
  await window.locaAudioCall?.call(() => openDm(name), id);
}
