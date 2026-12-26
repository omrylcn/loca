"use strict";
// A rank's seats kept on the server: where a Master or Smaster sits at a loca's table and where they watch from the door.
// `GET /profile` carries them (`seats`) and `PUT /profile/seats` keeps
// them, so they are the same at every address and on every device. This
// browser's two lists (state.js, SEATED_ROOMS_KEY and DOOR_ROOMS_KEY) stay
// the copy the page reads at once and the one other tabs follow (app.js):
// the server's copy replaces them once per sign-in, and every Take a seat or
// Step out is sent on.
//
// Before the server kept seats, those lists were the only record, one per
// browser and address. Each browser adds its own once, on the first sync of
// the first person to sign in there (a second person does not take them): a
// seat as a seat, a stepped-out Care as the door. While nothing is kept yet,
// the server offers the locas the person wrote in as seats; a browser that
// holds its old lists sends each offered loca it is not seated in as the
// door, since stepping out of a loca only took it off the seated list.

const SEATS_SYNCED_KEY = "loca-seats-synced";
// The sign-in whose seats this page has applied, and the sync under way:
// each keyed by the building generation and the principal.
let seatsAppliedFor = "";
let seatSync = null;

function rankSeatsKey(gen, principal) { return `${gen}\n${principal}`; }

// Seated in this browser's own lists, as isWatchingDoor reads them.
function seatedInLists(room) {
  return isRankHome(room) ? !roomSet(DOOR_ROOMS_KEY).has(room) : roomSet(SEATED_ROOMS_KEY).has(room);
}
function holdsSeatLists() {
  try {
    return localStorage.getItem(SEATED_ROOMS_KEY) !== null || localStorage.getItem(DOOR_ROOMS_KEY) !== null;
  } catch (e) { return false; }
}
function listedSeatChoices() {
  const seats = new Map();
  for (const room of roomSet(SEATED_ROOMS_KEY)) seats.set(room, true);
  for (const room of roomSet(DOOR_ROOMS_KEY)) seats.set(room, false);
  return seats;
}
function keepSeatsHere(seats) {
  const pick = seated => new Set([...seats].filter(([, s]) => s === seated).map(([room]) => room));
  saveRoomSet(SEATED_ROOMS_KEY, pick(true));
  saveRoomSet(DOOR_ROOMS_KEY, pick(false));
}
function seatListsClaimed() { return roomSet(SEATS_SYNCED_KEY).size > 0; }
function markSeatsSyncedHere(principal) {
  const synced = roomSet(SEATS_SYNCED_KEY);
  synced.add(principal);
  saveRoomSet(SEATS_SYNCED_KEY, synced);
}
const seatRows = seats => [...seats].map(([room, seated]) => ({ room, seated }));
// `{stored, seats}` as the server answers it, or null for anything else: a
// rank's seats not read, or `{error}`, which is never "nothing kept".
function seatsAnswer(kept) {
  return kept && typeof kept.stored === "boolean" && Array.isArray(kept.seats) ? kept : null;
}
const seatMap = kept => new Map(kept.seats.map(seat => [seat.room, seat.seated === true]));

// The shown loca follows the seats as they now are: a socket opened from the
// door before they were read reopens at the table, and the other way round.
function followSeatsHere() {
  if (!state.room || state.adminSession !== true) return;
  const wasWatching = state.ws && /[?&]watch=1/.test(state.ws.url || "");
  if (wasWatching !== isWatchingDoor()) openWs(); else renderDoor();
}

// This person's seats as the server keeps them: the profile already read
// when it is theirs and carries them, else read again. Null when not read.
async function readRankSeats(principal) {
  if (state.profile?.principal?.id === principal) {
    const kept = seatsAnswer(state.profile.seats);
    if (kept) return kept;
  }
  const response = await requestJson("GET", "/profile");
  if (!response.ok) return null;
  const profile = await response.json();
  return profile.principal?.id === principal ? seatsAnswer(profile.seats) : null;
}

// Once per sign-in: add this browser's old lists if it has not yet, then
// take the server's seats as this browser's copy. A failure leaves the lists
// as they are; the next sign-in or loca shown tries again.
async function loadRankSeats() {
  const principal = state.principalId;
  const gen = state.buildingGen;
  if (!principal || state.adminSession !== true) return;
  const key = rankSeatsKey(gen, principal);
  if (seatsAppliedFor === key || seatSync?.key === key) return;
  const sync = { key, edits: new Map() };
  seatSync = sync;
  const current = () => !buildingStale(gen) && principal === state.principalId;
  try {
    const kept = await readRankSeats(principal);
    if (!kept || !current()) return;
    let seats = seatMap(kept);
    // What is new for the server: the offered locas, while nothing is kept;
    // and this browser's old lists, once.
    const fresh = kept.stored ? new Map() : new Map(seats);
    if (!seatListsClaimed()) {
      if (!kept.stored && holdsSeatLists()) {
        for (const room of fresh.keys()) fresh.set(room, seatedInLists(room));
      }
      for (const [room, seated] of listedSeatChoices()) fresh.set(room, seated);
    }
    // Nothing kept and nothing to send: keep Care as this browser has it, so
    // one row is kept for good and the server stops searching every message
    // for the locas written in. Care's id is the Building's once /health has
    // answered (api.js pollHealth sets the epoch with it).
    if (!kept.stored && fresh.size === 0 && state.epoch !== null) {
      fresh.set(state.homeRoom, seatedInLists(state.homeRoom));
    }
    if (fresh.size) {
      const response = await requestJson("PUT", "/profile/seats", { seats: seatRows(fresh) });
      const saved = response.ok ? seatsAnswer(await response.json()) : null;
      if (!saved || !current()) return;
      seats = seatMap(saved);
    }
    markSeatsSyncedHere(principal);
    seatsAppliedFor = key;
    for (const [room, seated] of sync.edits) seats.set(room, seated);
    keepSeatsHere(seats);
    // A click during the sync may have reached the server before the upload
    // above: say it once more, so the newer choice is the one kept.
    if (fresh.size) for (const [room, seated] of sync.edits) sendRankSeat(room, seated);
    followSeatsHere();
  } catch (error) {
    if (error?.name !== "AbortError") console.warn("seats: kept in this browser only for now", error);
  } finally {
    if (seatSync === sync) seatSync = null;
  }
}

function sendRankSeat(room, seated) {
  requestJson("PUT", "/profile/seats", { seats: [{ room, seated }] })
    .then(response => { if (!response.ok) console.warn("seats: not kept on the server", response.status); })
    .catch(error => { if (error?.name !== "AbortError") console.warn("seats: not kept on the server", error); });
}

// One seat taken or left (admin.js setSeat): kept on the server too, and
// remembered by a sync under way for the same sign-in.
function saveRankSeat(room, seated) {
  if (state.adminSession !== true || !room) return;
  if (seatSync?.key === rankSeatsKey(state.buildingGen, state.principalId)) seatSync.edits.set(room, seated);
  sendRankSeat(room, seated);
}

// A sign-in (api.js doConnect), a page restored from a stored session
// (app.js bootstrapIdentity), a person first known after that (profile.js
// fetchProfile) and every loca or tab shown (socket.js, focus.js) try the sync; once it is done for this sign-in, they return at
// once.
document.addEventListener("loca:seat-taken", () => { loadRankSeats(); });
document.addEventListener("loca-view", () => { loadRankSeats(); });
