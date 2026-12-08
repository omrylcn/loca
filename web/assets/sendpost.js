"use strict";
// Posting one message a person wrote or spoke: the request and its one safe retry, a session renewed after a 401, and what a refusal says.
//
// The composer and a thread's reply box (api.js sendFrom) and calling an
// agent (talk.js) post through deliverPost. It answers { posted, message }:
// posted is false when the words did not go, and `restore(error, {
// newOperation })` has then been told why, unless the writer signed out
// meanwhile (`gen`); message is the stored copy, when its answer can be read.
const NOT_POSTED = Object.freeze({ posted: false, message: null });
async function deliverPost(room, payload, gen, restore) {
  const refuse = async (label, response) => {
    const why = await response.text();
    if (!buildingStale(gen)) restore(label + why);
  };
  // What a refused post means, whichever attempt it was (the first, or the
  // one retried under a renewed session). False when the response is not a
  // refusal handled here: it succeeded, or it is a 401.
  const settleRefusal = async (response) => {
    if (response.status === 403) { await refuse("blocked: ", response); return true; }
    if (response.status === 429) { await refuse("rate limited: ", response); return true; }
    if (response.status === 409) {
      // The server cannot tell whether an operation with this id, stored
      // before an upgrade, was this person's. Retrying the same id would be
      // refused for ever, and nothing is sent again by itself: the words go
      // back to where they were written, and sending them again is the
      // person's choice and a new operation.
      const why = await response.text();
      if (!buildingStale(gen)) {
        restore(
          `not sent: ${why}. Check the conversation: it may already be there. `
            + "Send again to post it as a new message.",
          { newOperation: true },
        );
      }
      return true;
    }
    if (!response.ok && response.status !== 401) {
      await refuse(`send failed (${response.status}): `, response);
      return true;
    }
    return false;
  };
  try {
    // Admin token (if set) is sent so the admin can bypass mode gating.
    const r = await postMessageWithSafeRetry(room, payload, gen);
    if (buildingStale(gen)) return NOT_POSTED;
    if (r.status === 401) {
      // An invite session may have died with a restart; renew and retry once.
      // The 401 is about the session the message went out with. Renew only
      // when that is still the page's session, or the page has none and is
      // not taking one: a session taken since (taking one's seat again) is
      // used, not replaced, and one still being taken is waited for, not
      // raced. Replacing it would leave it valid on the server, held by
      // nobody. The retry carries the same op_id either way.
      const refused = messageSentWith.get(r) ?? null;
      // The server answers 401 both when a session is no longer valid and
      // when a valid session may not enter this loca (its invite revoked, a
      // kick). Only the first is cured by a new session, and the server says
      // which: a session it no longer accepts is turned away before any loca
      // is looked at ("davet required", routes/access.rs require_membership),
      // while "davet required for this loca" comes from the loca's own door
      // (RoomAccess), which a request reaches only with a session the server
      // accepted. That session is not replaced: the person is told the truth.
      if (refused && refused === state.session
          && (await r.text().catch(() => "")).trim() === "davet required for this loca") {
        if (buildingStale(gen)) return NOT_POSTED;
        restore("you are no longer in this loca — you are still signed in");
        return NOT_POSTED;
      }
      if (sessionTaking) {
        if (!(await sessionTaking.promise) || buildingStale(gen)) return NOT_POSTED;
      } else if (!state.session || state.session === refused) {
        // Replaced, it is ended (the server has just said it is gone; this
        // only makes sure).
        endUnheldSession(state.server || serverBase(), state.session);
        if (!(await takeSession()) || buildingStale(gen)) return NOT_POSTED;
      }
      if (state.session && state.session !== refused) {
        const again = await postMessageWithSafeRetry(room, payload, gen);
        if (buildingStale(gen)) return NOT_POSTED;
        if (again.ok) return { posted: true, message: await acceptPostedMessage(again, room, gen) };
        // The retry was answered in its own right: say what it said, not
        // "unauthorized".
        if (await settleRefusal(again)) return NOT_POSTED;
      }
      restore("unauthorized — check the loca key");
      return NOT_POSTED;
    }
    if (await settleRefusal(r)) return NOT_POSTED;
    return { posted: true, message: await acceptPostedMessage(r, room, gen) };
  } catch (e) {
    if (!buildingStale(gen)) restore("send uncertain — message restored; retry is safe and will not duplicate");
    return NOT_POSTED;
  }
}
