"use strict";
// The door's e-mail: what a sign-in by hand sends with a key, the username a free key's new account takes, and the wait for the Master.
//
// A key is access; a person is found again by their e-mail. At the door a
// person types both, and the server judges the key first (the answer it
// gives instead of a session is session.js `doorAnswer`). A reload, a
// renewal or a saved session sends no e-mail and signs in as always. A free
// key (one the Master generated with no name) makes nobody: with an address
// no account holds, its holder chooses a username and is a new person; with
// an account's address the Master is asked, and this page waits, across a
// reload too (the key is remembered as a seat is).

let doorNameTyped = false;  // the name field was typed in on this page
let doorClaimPoll = null;   // the timer asking how a waiting key stands

function doorEmailInput() { return $("doorEmail"); }

// The body of POST /sessions (session.js takeSessionFor). `door` is what a
// sign-in pressed by hand carries for that one exchange (doorSignIn):
// `by_hand` (the server then asks a person's key for an e-mail, never the
// Master's), the address typed, a username when they typed one here or the
// door asked for it, and `match` when they said a taken username is theirs.
// Every other exchange carries none of it.
function doorBody(adminExchange, door) {
  const body = { name: adminExchange ? "" : state.name, kind: "user" };
  if (adminExchange || !door) return body;
  body.by_hand = true;
  if (door.email) body.email = door.email;
  if (doorNameTyped || doorAnswer?.door === "choose_username") body.username = $("name").value.trim();
  if (door.match) body.match = true;
  return body;
}

// The sign-in button: a sign-in by hand, with what was typed. The Master's
// pairing code goes as it always did.
function doorSignIn(match = false) {
  const master = state.entryPath === "master";
  stopDoorClaimPoll();
  doConnect(state.room || state.homeRoom, master ? null : { email: doorEmailInput().value.trim(), match });
}

// What the door's answer asks of the page, beside the line it says
// (session.js signedOutDoorline): a username field to fill, the choice a
// taken username brings, or the card that waits for the Master. Called
// whenever the door closes again.
function paintDoorAnswer() {
  const said = doorAnswer;
  const waiting = said?.door === "waiting";
  const card = $("doorClaim") || (waiting ? doorClaimCard() : null);
  if (card) card.dataset.phase = waiting ? "waiting" : "";
  if (!waiting) stopDoorClaimPoll();
  doorNameChoice(said?.door === "choose_username" ? said.taken : "");
  if (said?.door === "choose_username" && !said.taken) {
    $("name").focus();
    $("name").select();
  } else if (said && ["email_invalid", "email_needed", "pair_mismatch", "cannot_match"].includes(said.door)) {
    doorEmailInput().focus();
  }
  if (!waiting) return;
  $("doorClaimStatus").textContent = "Waiting for the Master…";
  rememberWaitingKey();
  startDoorClaimPoll();
}

// A username someone wears: two choices of equal weight, in place of the
// sign-in button: it is theirs (the Master is asked, as for an e-mail), or
// another username (back to the field). Drawn once, under the name's hint.
function doorNameChoice(taken) {
  let choice = $("doorNameChoice");
  if (!choice && taken) {
    choice = document.createElement("div");
    choice.id = "doorNameChoice";
    choice.setAttribute("role", "group");
    choice.innerHTML = `<button type="button" id="doorMatchBtn"></button>` +
      `<button type="button" id="doorOtherNameBtn">Choose another username</button>`;
    $("connectBtn").before(choice);
    $("doorMatchBtn").addEventListener("click", () => {
      $("name").value = choice.dataset.taken;
      doorSignIn(true);
    });
    $("doorOtherNameBtn").addEventListener("click", () => {
      doorNameChoice("");
      $("name").focus();
      $("name").select();
    });
  }
  if (!choice) return;
  choice.hidden = !taken;
  $("connectBtn").hidden = !!taken;
  choice.dataset.taken = taken || "";
  choice.setAttribute("aria-label", taken ? `@${taken} is taken` : "");
  $("doorMatchBtn").textContent = taken ? `@${taken} is me: ask the Master` : "";
  if (taken) $("doorMatchBtn").focus();
}

// The card a waiting free key shows, the join request's own
// (joinrequest.js doorWaitingCardHtml), under the sign-in button.
function doorClaimCard() {
  const card = document.createElement("div");
  card.className = "joinreq";
  card.id = "doorClaim";
  card.innerHTML = doorWaitingCardHtml({
    kicker: "Asked to be matched",
    title: "Your key is with the Master",
    lead: "Keep this page open, or come back to it with the same key: you are let in the moment the Master says it is yours.",
    statusId: "doorClaimStatus",
    steps: ["Sign in with your key and e-mail", "The Master confirms it is you", "You are in, as yourself"],
    now: 1,
  });
  card.insertAdjacentHTML("beforeend", `<button type="button" class="entryswitch" id="doorClaimCancel">Cancel this request</button>`);
  $("connectBtn").after(card);
  $("doorClaimCancel").addEventListener("click", cancelDoorClaim);
  return card;
}

// The holder aimed at the wrong account: the request is closed (the Master's
// list drops it) and the key is free again, still in the field.
// When the Master answered first there is nothing to cancel (401): the
// door is taken again, and signs in or says why.
async function cancelDoorClaim() {
  const gen = state.buildingGen;
  let r = null;
  try { r = await requestJson("DELETE", "/door/claim"); } catch (e) { r = null; }
  if (buildingStale(gen)) return;
  if (r?.status === 401) {
    stopDoorClaimPoll();
    doConnect(state.room || state.homeRoom);
    return;
  }
  if (!r?.ok) {
    $("doorClaimStatus").textContent = "Could not cancel: the server did not answer. Still waiting for the Master…";
    return;
  }
  // The request is closed either way; a body that cannot be read only loses the server's wording.
  let said = "Request cancelled.";
  try { said = (await r.json())?.message || said; }
  catch (e) { said = "Request cancelled."; }
  if (buildingStale(gen)) return;
  stopDoorClaimPoll();
  doorAnswer = null;
  $("doorClaim").dataset.phase = "";
  $("doorline").textContent = said;
  doorEmailInput().focus();
}

// A reload comes back to the same wait: the key is kept where a seat's is,
// and the reload signs in with it as with any remembered key.
function rememberWaitingKey() {
  try {
    localStorage.setItem("loca-seat", JSON.stringify({ name: state.name || "operator", roomToken: state.roomToken, room: null }));
  } catch (e) {
    $("doorClaimStatus").textContent = "Waiting for the Master… (this browser cannot keep it across a reload: keep the page open)";
  }
}

// Every five seconds: how does the key stand? Anything but "waiting" (the
// Master approved or refused, the request expired, the key was revoked)
// takes the door again with the same key, which then signs in or says why.
function startDoorClaimPoll() {
  if (doorClaimPoll) return;
  const gen = state.buildingGen;
  const key = state.roomToken;
  doorClaimPoll = setInterval(async () => {
    if (buildingStale(gen) || state.roomToken !== key || state.authStatus === "authenticated") {
      stopDoorClaimPoll();
      return;
    }
    let door = "";
    try {
      const r = await requestJson("GET", "/door/claim");
      door = r.ok ? ((await r.json())?.door || "") : r.status === 401 ? "gone" : "";
    } catch (e) {
      door = "";
    }
    if (buildingStale(gen) || state.roomToken !== key || !door || door === "waiting") return;
    stopDoorClaimPoll();
    if (door === "approved") $("doorClaimStatus").textContent = "Approved: letting you in…";
    doConnect(state.room || state.homeRoom);
  }, 5000);
}

function stopDoorClaimPoll() {
  if (doorClaimPoll) clearInterval(doorClaimPoll);
  doorClaimPoll = null;
}

// The sentence a sign-in brought about the e-mail (the address now on the
// account, or not the one on file, or not recorded), said once where it is
// seen after entry, the notifications' own toast, and kept under the e-mail
// in Profile (personemail.js).
function showDoorNote() {
  const note = takeDoorNote();
  if (!note) return;
  showNotifToast([{ title: note.text, from: "Loca" }], true);
  showProfileEmailNote(note.text, false);
}

$("name").addEventListener("input", () => { doorNameTyped = true; });
