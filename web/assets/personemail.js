"use strict";
// A person's e-mail in the page: their own in Profile, everyone's for the ranks in People, and the Master's answer to a free key.
//
// The e-mail is how a human account is found again when its key is lost:
// unique in the Building, never sent to, shown only to its owner, the Master
// and the Smasters (GET /profile/email, GET /people/emails). The Master sets
// someone's from a People row's ⋯ (PUT /people/:principal_id/email). A free
// key (generated with no name) whose holder typed an address that is an
// account's waits under Join requests until the Master approves or refuses
// it (POST /key-claims/:id/approve | refuse). Nothing here is kept in
// `state`; what is read belongs to the person signed in when it was read.

// ---- One's own, in Profile › You -------------------------------------------
let ownEmail = { gen: -1, principal: "", email: null, loaded: false, loading: false };

const OWN_EMAIL_HINT = "How your account is found again if you lose your key. Only you, the Master and the Smasters see it; Loca sends no e-mail.";
const MASTER_EMAIL_HINT = "Optional for the Master: your account is recovered with the root key and a pairing code. Only you and the Smasters see it; Loca sends no e-mail.";
const NO_EMAIL_HINT = "Add your e-mail: without one, a new key cannot be matched to you if you sign out and lose yours. Only you, the Master and the Smasters see it; Loca sends no e-mail.";

function profileEmailHtml(principal) {
  if (!principal || principal.kind === "agent") return "";
  if (ownEmail.gen !== state.buildingGen || ownEmail.principal !== principal.id) {
    ownEmail = { gen: state.buildingGen, principal: principal.id, email: null, loaded: false, loading: false };
  }
  if (!ownEmail.loaded && !ownEmail.loading) loadOwnEmail();
  const email = ownEmail.email || "";
  // The Master's account is recovered with the root key and a pairing code:
  // an e-mail is theirs to add or not, and its absence warns of nothing.
  const master = state.profile?.building_role === "master";
  return `<div class="profilerename profileemail">` +
    `<label for="profileEmailInput">E-mail</label>` +
    `<div class="profilerenamerow"><input id="profileEmailInput" class="pfield" type="email" maxlength="254" autocomplete="email" spellcheck="false"` +
    ` placeholder="${ownEmail.loaded ? "name@example.com" : "…"}" value="${esc(email)}" />` +
    `<button type="button" class="pbtn" id="profileEmailSave">${email ? "Change" : "Save"}</button></div>` +
    `<p class="profilecardhint" id="profileEmailHint">${master ? MASTER_EMAIL_HINT : ownEmail.loaded && !email ? NO_EMAIL_HINT : OWN_EMAIL_HINT}</p>` +
    `<div class="profilerenamenote" id="profileEmailNote" role="status"></div></div>`;
}

// Read once per person and page; the field is filled in where it stands, so
// nothing typed meanwhile is lost.
async function loadOwnEmail() {
  const mine = ownEmail;
  mine.loading = true;
  let email = null;
  try {
    const r = await requestJson("GET", "/profile/email");
    email = r.ok ? ((await r.json())?.email ?? null) : null;
    mine.loaded = r.ok;
  } catch (e) {
    mine.loaded = false;
  }
  mine.loading = false;
  if (ownEmail !== mine || mine.gen !== state.buildingGen) return;
  mine.email = email;
  showOwnEmail();
}

function showOwnEmail() {
  const input = $("profileEmailInput");
  if (!input) return;
  if (document.activeElement !== input) input.value = ownEmail.email || "";
  input.placeholder = "name@example.com";
  $("profileEmailSave").textContent = ownEmail.email ? "Change" : "Save";
  $("profileEmailHint").textContent = state.profile?.building_role === "master" ? MASTER_EMAIL_HINT
    : ownEmail.email ? OWN_EMAIL_HINT : NO_EMAIL_HINT;
}

async function saveOwnEmail() {
  const input = $("profileEmailInput");
  const note = $("profileEmailNote");
  const typed = input?.value.trim() || "";
  if (!input || !typed || typed === ownEmail.email) return;
  const mine = ownEmail;
  $("profileEmailSave").disabled = true;
  let said;
  try {
    const r = await requestJson("PUT", "/profile/email", { email: typed });
    if (ownEmail !== mine || mine.gen !== state.buildingGen) return;
    if (r.ok) {
      mine.email = (await r.json())?.email || typed;
      said = `Saved: ${mine.email}.`;
    } else {
      said = (await r.text()) || `Not saved (error ${r.status}).`;
    }
  } catch (e) {
    said = "Not saved: the server did not answer. Try again.";
  }
  if (ownEmail !== mine) return;
  const button = $("profileEmailSave");
  if (button) button.disabled = false;
  showOwnEmail();
  if (note) note.textContent = said;
}

// The sentence a sign-in at the door brought about the e-mail (doorkey.js
// showDoorNote), said once where the e-mail is; `open` opens the account
// menu on it.
function showProfileEmailNote(text, open) {
  const menu = $("whoami").querySelector("details.profilemenu");
  const note = $("profileEmailNote");
  if (!menu || !note) return;
  note.textContent = text;
  if (!open) return;
  menu.open = true;
  $("profileEmailInput")?.scrollIntoView({ block: "nearest" });
}

$("whoami").addEventListener("click", (event) => {
  if (event.target.closest("#profileEmailSave")) saveOwnEmail();
});

// A notice an account check sent says what is missing; its button opens
// Profile at the e-mail (notifications.js draws it from the notice's
// `action`). A coworker request's answers are coworker.js's; an agent's
// locas to choose open its window (agentwindow.js).
function notifActionHtml(notice) {
  if (notice.action === "coworker-request") return coworkerNoticeHtml(notice);
  if (notice.action === "outbox-locas") return agentWindowNoticeHtml(notice);
  if (outbox.isNotice(notice)) return outboxNoticeHtml();
  return notice.action === "profile-email"
    ? `<button type="button" class="btn primary notifaction" data-notif-profile-email>Add your e-mail in Profile</button>`
    : "";
}
document.addEventListener("click", (event) => {
  if (!event.target.closest("[data-notif-profile-email]")) return;
  closeNotifPanel();
  const menu = $("whoami").querySelector("details.profilemenu");
  if (menu) menu.open = true;
  const input = $("profileEmailInput");
  if (!input) return;
  input.scrollIntoView({ block: "center" });
  input.focus();
});
$("whoami").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.target.id === "profileEmailInput") saveOwnEmail();
});

// ---- Everyone's, for the ranks, in People ----------------------------------
let peopleEmails = { gen: -1, byPrincipal: new Map() };

// Read with the People list (people.js fetchPeople, refreshPeopleRuntime);
// the list is drawn again when an address changed.
async function loadPeopleEmails() {
  if (!isAdmin()) return;
  const gen = state.buildingGen;
  let rows = null;
  try {
    const r = await requestJson("GET", "/people/emails");
    rows = r.ok ? await r.json() : null;
  } catch (e) {
    rows = null;
  }
  if (buildingStale(gen) || !Array.isArray(rows)) return;
  const next = new Map(rows.map(row => [row.principal_id, row.email]));
  const before = peopleEmails.gen === gen ? peopleEmails.byPrincipal : new Map();
  const changed = next.size !== before.size || [...next].some(([id, email]) => before.get(id) !== email);
  peopleEmails = { gen, byPrincipal: next };
  if (changed && state.tab === "people") renderPeople();
}

function personEmail(principalId) {
  return peopleEmails.gen === state.buildingGen ? peopleEmails.byPrincipal.get(principalId) || "" : "";
}

// Under a person's name in People: their e-mail, for the ranks.
function peopleEmailHtml(principalId, kind) {
  if (!principalId || kind === "agent" || peopleEmails.gen !== state.buildingGen) return "";
  const email = personEmail(principalId);
  return email ? `<span class="pnowhere pemail" title="Only the ranks and they themselves see it">${esc(email)}</span>` : "";
}

// ---- The Master sets someone's: a row's ⋯ › E-mail… -------------------------
// Drawn in its own place above the list (#peopleEmailEdit), which the poll
// does not draw again, so what is typed stays.
let emailEdit = null;   // { gen, principalId, name }

function openPersonEmail(principalId, name) {
  emailEdit = { gen: state.buildingGen, principalId, name };
  const box = $("peopleEmailEdit");
  const email = personEmail(principalId);
  box.innerHTML = `<div class="newkey" role="group" aria-label="E-mail of @${esc(name)}">` +
    `<b class="keyfor">E-mail of @${esc(name)}</b>` +
    `<span class="keydim">How their account is found again if they lose their key: a free key typed with it asks you to match it to them. Only the ranks and they themselves see it.</span>` +
    `<div class="keysecret"><input id="peopleEmailInput" type="email" maxlength="254" autocomplete="off" spellcheck="false" placeholder="name@example.com" value="${esc(email)}" aria-label="E-mail of @${esc(name)}" />` +
    `<button type="button" class="btn primary" data-pemail-save>Save</button>` +
    (email ? `<button type="button" class="btn" data-pemail-clear>Remove</button>` : "") +
    `<button type="button" class="btn" data-pemail-cancel>Cancel</button></div>` +
    `<span class="keydim" id="peopleEmailNote" role="status"></span></div>`;
  box.classList.remove("hidden");
  $("peopleEmailInput").focus();
}

function closePersonEmail() {
  emailEdit = null;
  const box = $("peopleEmailEdit");
  box.innerHTML = "";
  box.classList.add("hidden");
}

async function savePersonEmail(clear) {
  const edit = emailEdit;
  if (!edit || edit.gen !== state.buildingGen) { closePersonEmail(); return; }
  const typed = clear ? null : ($("peopleEmailInput")?.value.trim() || "");
  if (typed === "") { $("peopleEmailNote").textContent = "Type the address, or Cancel."; return; }
  let said;
  let done = false;
  try {
    const r = await requestJson("PUT", `/people/${encodeURIComponent(edit.principalId)}/email`, { email: typed });
    if (emailEdit !== edit || buildingStale(edit.gen)) return;
    done = r.ok;
    said = r.ok
      ? (typed ? `@${edit.name}'s e-mail is ${typed.toLowerCase()} now.` : `@${edit.name} has no e-mail now.`)
      : (await r.text()) || `Not saved (error ${r.status}).`;
  } catch (e) {
    said = "Not saved: the server did not answer. Try again.";
  }
  if (emailEdit !== edit) return;
  if (!done) { $("peopleEmailNote").textContent = said; return; }
  closePersonEmail();
  $("peopleNotice").textContent = said;
  loadPeopleEmails();
}

$("peopleEmailEdit").addEventListener("click", (event) => {
  if (event.target.closest("[data-pemail-save]")) savePersonEmail(false);
  else if (event.target.closest("[data-pemail-clear]")) savePersonEmail(true);
  else if (event.target.closest("[data-pemail-cancel]")) closePersonEmail();
});
$("peopleEmailEdit").addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.target.id === "peopleEmailInput") savePersonEmail(false);
  if (event.key === "Escape") closePersonEmail();
});
document.addEventListener("loca-building-tab-left", () => closePersonEmail());

// ---- A free key asking for an account, under Join requests ------------------
// The server lists them for the Master alone (GET /join-requests,
// `key_claims`); people.js keeps them in state.keyClaims with the requests.
function keyWhenShort(ms) {
  return ms ? new Date(ms).toLocaleString([], { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit" }) : "—";
}

// Two lines: who the key asks to be and how its holder is known (the
// e-mail they typed; the key: when, by whom, for which rank), then what
// approving does. The words are the server's facts, drawn here.
function keyClaimRowHtml(claim) {
  const account = claim.account;
  const rank = claim.key_role === "smaster" ? "a Smaster" : "a member";
  const email = `<b>${esc(claim.email)}</b>`;
  const key = `the key was generated ${esc(keyWhenShort(claim.key_issued_at))} by ${esc(claim.key_issued_by || "the Master")}, for ${rank}`;
  const named = account
    ? (account.full_name ? `<bdi>${esc(account.full_name)}</bdi> (@${esc(account.name)})` : `@${esc(account.name)}`)
    : "";
  const theirs = account?.role === "smaster" ? "a Smaster" : "a member";
  const at = account ? `@${esc(account.name)}` : "";
  let who;
  let then;
  let approve = true;
  if (!account) {
    who = `The e-mail ${email} is no longer on the account it asked for; ${key}.`;
    then = "Refuse it; its holder can sign in again.";
    approve = false;
  } else if (account.role === "master" || account.kind === "agent") {
    who = `<b>${at}</b> (${account.kind === "agent" ? "an agent's" : "your own"} account): a free key asks to be it, with the e-mail ${email}; ${key}.`;
    then = account.kind === "agent" ? "A free key cannot be matched to an agent. Refuse it." : "A free key never opens the Master's account. Refuse it.";
    approve = false;
  } else if (account.state === "removed") {
    who = `<b>${at}</b> (removed): a free key comes with the e-mail ${email}, which was theirs; ${key}.`;
    then = `Approve makes a new account, @${esc(claim.username || "")}, and moves the e-mail to it; ${at} is not restored.`;
  } else {
    const by = claim.matched_by === "username"
      ? `by the username ${at} and the e-mail ${email}`
      : `with their own e-mail ${email}`;
    who = `<b>${named}</b>: a free key asks to be this account, ${by}; ${key}. The same person?`;
    const recorded = claim.matched_by !== "username" ? ""
      : account.email && account.email !== claim.email ? `; their e-mail stays <b>${esc(account.email)}</b>`
      : account.email ? "" : "; this e-mail is recorded as theirs";
    then = account.state === "suspended"
      ? "They are suspended: resume them under Members first, or refuse."
      : `Approve binds this key to ${at}; they stay ${theirs}${recorded}. Their other keys keep working; end them in Keys if this key replaces a lost one.`;
  }
  return `<div class="jrrow kcrow"><span class="jrwho">${kindMark("human")}<span>${who}<br><span class="keydim">${then}</span></span></span>` +
    `<span class="jracts">${approve ? `<button class="btn primary" data-kc-approve="${esc(claim.id)}">Approve</button>` : ""}` +
    `<button class="btn" data-kc-refuse="${esc(claim.id)}">Refuse</button></span></div>`;
}

function keyClaimsHtml() {
  const claims = Array.isArray(state.keyClaims) ? state.keyClaims : [];
  if (!claims.length) return "";
  return `<div class="jrhead"><h2 class="bsection jrtitle">${claims.length === 1 ? "A free key asks" : `${claims.length} free keys ask`} for an account</h2></div>` +
    claims.map(keyClaimRowHtml).join("");
}

async function answerKeyClaim(button, approve) {
  const id = approve ? button.dataset.kcApprove : button.dataset.kcRefuse;
  const gen = state.buildingGen;
  button.disabled = true;
  let said;
  try {
    const r = await requestJson("POST", `/key-claims/${encodeURIComponent(id)}/${approve ? "approve" : "refuse"}`);
    const text = await r.text();
    try { said = JSON.parse(text).message; } catch (e) { said = text; }
    said = said || `Nothing changed (error ${r.status}).`;
  } catch (e) {
    said = "Nothing changed: the server did not answer. Try again.";
  }
  if (buildingStale(gen)) return;
  await fetchPeople();
  if (buildingStale(gen)) return;
  // Above the tabs, where the list's poll does not draw over it.
  $("peopleNotice").textContent = said;
}

$("peopleList").addEventListener("click", (event) => {
  const approve = event.target.closest("[data-kc-approve]");
  if (approve) { answerKeyClaim(approve, true); return; }
  const refuse = event.target.closest("[data-kc-refuse]");
  if (refuse) answerKeyClaim(refuse, false);
});
