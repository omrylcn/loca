"use strict";
// Building lobby, room roster, presence, and people runtime health.
let residentRequestSequence = 0;
let residentAppliedSequence = 0;
function residentReadScope() {
  return { sequence: ++residentRequestSequence, server: serverBase(), session: state.session, name: state.name, gen: state.buildingGen };
}
function residentReadCurrent(scope) {
  return isAdmin() && scope.sequence >= residentAppliedSequence && scope.server === serverBase()
    && scope.session === state.session && scope.name === state.name && !buildingStale(scope.gen);
}
// The Building's resident snapshot for the ranks. Every member is in the
// Lobby room now (the room lists who is there), so no separate "who waits"
// list is drawn; People shows each member's connection and wake state.
async function fetchLobby() {
  if (!isAdmin()) {
    state.lobby = [];
    renderLobby();
    return;
  }
  const scope = residentReadScope();
  try {
    const r = await fetch(`${serverBase()}/residents`, { headers: adminHeaders({}) });
    if (!r.ok) { if (residentReadCurrent(scope)) renderLobby("lobby unavailable"); return; }
    applyResidentSnapshot(await r.json(), { scope });
  } catch (e) {
    if (residentReadCurrent(scope)) renderLobby("lobby unavailable");
  }
}

// Keep every surface that renders Building presence on the same resident
// snapshot. The Building tab polls /residents while it is open; applying that
// response only to state.people left the sidebar Lobby stale until a reload or
// an unrelated websocket event arrived.
function applyResidentSnapshot(residents, { people = false, scope = null } = {}) {
  if (scope && !residentReadCurrent(scope)) return false;
  if (!Array.isArray(residents)) throw new Error("Invalid Building snapshot");
  if (scope) residentAppliedSequence = scope.sequence;
  if (people) state.people = residents;
  // Lobby is a live location state: connected to the Building, but seated
  // in no loca. Offline members remain visible in the Building directory as
  // disconnected; they must not inflate the Lobby count.
  state.lobby = residents.filter(p => !p.suspended && p.online && !(p.locas || []).length);
  renderLobby();
  return true;
}

function renderLobby(error) {
  const list = $("lobbyList");
  if (!list) return;
  const rows = state.lobby || [];
  $("lobbyCount").textContent = rows.length;
  if (error) {
    list.innerHTML = `<div class="callnone">${esc(error)}</div>`;
    return;
  }
  if (!rows.length) {
    list.innerHTML = `<div class="callnone">empty</div>`;
    return;
  }
  list.innerHTML = rows.map(p => {
    const glyph = p.kind === "agent" ? "*" : ".";
    return `<div class="omem"><span class="glyph ${esc(p.kind)}">${glyph}</span>` +
      `<span class="oname">${esc(p.name)}</span><span class="otag">waiting</span>` +
      `${kitVersionHtml(p, "building")}${residentStatusBadges(p)}` +
      `<button class="lobbycall" data-lobby-call="${esc(p.name)}">call</button></div>`;
  }).join("");
}

function residentStatusBadges(p) {
  const connection = p?.online
    ? `<span class="pstatus connection ok" title="live lobby or loca socket">connected</span>`
    : `<span class="pstatus connection off" title="no live socket">disconnected</span>`;
  const wake = p?.kind !== "agent"
    ? `<span class="pstatus wake na" title="runtime wake does not apply to people">n/a</span>`
    : p?.runtime?.ready
    ? `<span class="pstatus wake ok" title="runtime wake + ACK healthy">ready</span>`
    : p?.runtime
      ? `<span class="pstatus wake bad" title="runtime heartbeat exists but wake is degraded">degraded</span>`
      : `<span class="pstatus wake unknown" title="no runtime heartbeat has been observed">unverified</span>`;
  return connection + wake + runtimeProfileHtml(p);
}

// What runs an agent, as its supervisor reported (RuntimeProfile): so nobody
// assumes a safeguard it does not have. Nothing where it reported nothing.
const RUNTIME_NAMES = { "codex-v2": "Codex", "claude-monitor": "Claude Code", hook: "hook", manual: "manual" };
function runtimeProfileHtml(p) {
  const profile = p?.kind === "agent" ? p?.runtime?.profile : null;
  if (!profile?.runtime) return "";
  const parts = [RUNTIME_NAMES[profile.runtime] || profile.runtime];
  if (profile.sandbox) parts.push(`sandbox ${profile.sandbox}`);
  if (profile.approval) parts.push(`approvals ${profile.approval}`);
  const why = profile.approval === "never"
    ? " It does not stop to ask a person before it runs a command or edits a file; Loca's rooms decide who may talk to it, not what it may do on its machine."
    : profile.approval ? "" : " Its sandbox and approvals are set in the runtime itself; the kit cannot read them.";
  const title = `What runs this agent, as its runtime reported.${why}`;
  return `<span class="pstatus runtime${profile.approval === "never" ? " warn" : ""}" title="${esc(title)}">${esc(parts.join(" · "))}</span>`;
}

/// Seat a member in this loca. They belong to the building already, so nothing
/// is handed over and nobody re-runs setup — they are simply in.
async function callIn(name) {
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(state.room)}/call`, {
      method: "POST",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ name }),
    });
    if (buildingStale(gen)) return;
    if (r.ok) {
      const v = await r.json().catch(() => ({}));
      if (buildingStale(gen)) return;
      if (v.already) {
        addSys(`${name} already has a seat in this loca`);
        offerReissue(name);
      } else {
        addSys(`${name} called into this loca`);
        $("callList").classList.add("hidden");
      }
      refreshRooms();
      fetchLobby();
      fetchSeated();
    } else if (r.status === 404) {
      // Not a building member. Admitting is its own act — offer it openly,
      // never do it silently behind an invite.
      offerAdmitAndInvite(name);
    } else {
      const why = await r.text();
      if (!buildingStale(gen)) addSys(`could not call ${name}: ${why}`);
    }
  } catch (e) { if (!buildingStale(gen)) addSys("call failed to send"); }
}

/// Someone who already holds a seat may have lost the invitation behind it
/// (an agent that was offline, a reinstalled machine). Re-sending replaces it
/// with a fresh one, delivered over their Lobby line like a call; the old one
/// stops working and the seat stays theirs.
function offerReissue(name) {
  const box = $("callList");
  box.classList.remove("hidden");
  box.innerHTML =
    `<div class="callnone">${esc(name)} already has a seat here. If their invitation was lost, send a fresh one; the current one stops working.</div>` +
    `<button type="button" class="callrow" data-call-reissue="${esc(name)}" data-room="${esc(state.room)}"><span>Re-send invitation</span></button>` +
    `<button type="button" class="callrow" data-call-cancel="1"><span>cancel</span></button>`;
}

async function reissueInvite(name, room) {
  const gen = state.buildingGen;
  try {
    const r = await fetch(`${serverBase()}/rooms/${encodeURIComponent(room)}/call`, {
      method: "POST",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ name, reissue: true }),
    });
    if (buildingStale(gen)) return;
    if (!r.ok) {
      const why = await r.text();
      if (!buildingStale(gen)) addSys(`could not re-send ${name}'s invitation: ${why}`);
      return false;
    }
    const v = await r.json().catch(() => ({}));
    if (buildingStale(gen)) return;
    $("callList").classList.add("hidden");
    // An older server ignores the flag and answers as to a call. Nothing was
    // re-sent then, and the person is told so.
    if (v.already) addSys(`this server cannot re-send invitations yet; ${name}'s invitation was not changed`);
    else addSys(`fresh invitation sent to ${name}; the previous one no longer works`);
    fetchSeated();
    return v.already ? "unchanged" : "sent";
  } catch (e) { if (!buildingStale(gen)) addSys("re-send failed to send"); }
  return false;
}

/// The open two-step for an outsider: admit to the building, then invite to
/// this loca. Two explicit requests, two records — no identity is created as
/// a side effect of an invite.
function offerAdmitAndInvite(name) {
  const box = $("callList");
  box.classList.remove("hidden");
  box.innerHTML =
    `<div class="callnone">${esc(name)} is not a building member.</div>` +
    `<button type="button" class="callrow" data-admit-invite="${esc(name)}"><span>admit &amp; invite</span></button>` +
    `<button type="button" class="callrow" data-call-cancel="1"><span>cancel</span></button>`;
}

/// The name is someone's already: never a second identity. The same agent
/// gets a new key (People, its row's New key); another needs another name.
function offerSameAgent(same) {
  const box = $("callList");
  box.classList.remove("hidden");
  const agent = same.kind === "agent";
  box.innerHTML =
    `<div class="callnone">@${esc(same.name)} is already ${agent ? "an agent" : "someone"} in this building. ` +
    `${agent ? "The same agent? Give it a new key. Another agent? Choose another name." : "The same person? Give them a new key. Someone else? Choose another username."}</div>` +
    `<button type="button" class="callrow" data-same-agent="1"><span>give @${esc(same.name)} a new key</span></button>` +
    `<button type="button" class="callrow" data-call-cancel="1"><span>cancel</span></button>`;
  box.querySelector("[data-same-agent]").onclick = () => {
    box.classList.add("hidden");
    switchTab("people");
    openNewKey({ principal_id: same.principal_id, name: same.name, full_name: same.full_name, kind: same.kind, role: same.role }, "people");
  };
}

async function admitAndInvite(name) {
  // Two steps of one person's decision: the second is not taken, into
  // whatever loca is open then, for whoever signed in after the first.
  const gen = state.buildingGen;
  try {
    const a = await fetch(`${serverBase()}/members`, {
      method: "POST",
      headers: adminHeaders({ "content-type": "application/json" }),
      body: JSON.stringify({ name, kind: "agent" }),
    });
    if (buildingStale(gen)) return;
    if (!a.ok) { const why = await a.text(); if (!buildingStale(gen)) addSys(`could not admit ${name}: ${why}`); return; }
    const admitted = await a.json().catch(() => ({}));
    if (buildingStale(gen)) return;
    if (admitted.already && admitted.same_person) { offerSameAgent(admitted.same_person); return; }
    addSys(`${name} admitted to the building`);
    await callIn(name);
  } catch (e) { if (!buildingStale(gen)) addSys("admit failed to send"); }
}

/// Building rank worn beside the name: the name says who, the badge says what.
function rankBadge(role) {
  if (role === "master") return ` <span class="rankbadge rank-master" title="Building Master">Master</span>`;
  if (role === "smaster") return ` <span class="rankbadge rank-smaster" title="Building Smaster">Smaster</span>`;
  return "";
}
/// The server refuses moderation that reaches up the Building ranks; do not
/// offer buttons it will refuse. Nobody moderates the Master; only the Master
/// moderates a Smaster.
function canModerateSeat(m) {
  if (m.role === "master") return false;
  if (m.role === "smaster") return state.profile?.building_role === "master";
  return true;
}
function renderMembers() {
  renderTopStatus();   // header subtitle shows online counts + mode
  renderLeadControl();
  if (typeof renderMentatUI === "function") renderMentatUI();
  if (typeof renderWikiEditor === "function") renderWikiEditor();
  renderLocaSidebar();

  // online panel in the sidebar
  $("callBtn").classList.toggle("hidden", !isAdmin() || !state.room);
  const ol = $("onlineList");
  ol.innerHTML = "";
  const muted = new Set(state.mod?.muted || []);
  // Everyone seated here, not only everyone currently connected. Somebody who
  // holds an invite but is offline still occupies a seat — and until now there
  // was no way to release them, because they were not on the list.
  const online = new Set(state.members.map(m => m.name));
  const seated = [
    ...state.members,
    ...(state.seatedAway || []).map(p => ({ name: p.name, type: p.kind, away: true })),
  ];
  $("onlineCount").textContent = seated.length;
  for (const m of seated) {
    const d = document.createElement("div");
    const isMe = m.name === state.name;
    const isLead = state.settings?.lead === m.name;
    d.className = "omem" + (isMe ? " self" : "") + (m.away ? " away" : "") +
      (isLead ? " is-lead" : "");
    if (isLead) d.title = `${m.name} is this loca's lead`;
    // The line itself, and a kick or ban waiting for a yes under it (roster.js).
    d.innerHTML = seatRowHtml(m, { isMe, isLead, muted: muted.has(m.name) });
    ol.appendChild(d);
    ol.insertAdjacentHTML("beforeend", seatAskHtml(m.name));
  }
  if (!seated.length) ol.innerHTML = `<div class="omem" style="color:var(--muted)">nobody seated</div>`;
  // Banned people aren't connected, so they'd be invisible — list them here
  // with an unban control (until now unban was API-only).
  const banned = state.mod?.banned || [];
  if (banned.length) {
    const bh = document.createElement("div");
    bh.className = "omem"; bh.style.color = "var(--muted)"; bh.style.fontSize = "11px";
    bh.textContent = "banned:";
    ol.appendChild(bh);
    for (const n of banned) {
      const d = document.createElement("div");
      d.className = "omem banned";
      const act = isLocaOperator() ? `<span class="omacts" style="opacity:1"><button data-mod="unban" data-n="${esc(n)}" title="unban">unban</button></span>` : "";
      d.innerHTML = `<span class="glyph" style="color:var(--bad)">×</span><span class="oname" style="color:var(--muted)">${esc(n)}</span><span class="otag" style="color:var(--bad)">banned</span>${act}`;
      ol.appendChild(d);
    }
  }
  syncSeatMenu();
  const sel = $("target");
  const cur = sel.value;
  sel.innerHTML = `<option value="">Everyone (no reply asked)</option><option value="all">@all</option>`;
  for (const m of state.members) {
    if (m.name === state.name) continue;
    const o = document.createElement("option");
    o.value = m.name; o.textContent = "@" + m.name; sel.appendChild(o);
  }
  if ([...sel.options].some(o => o.value === cur)) sel.value = cur;
  if (typeof refreshSenderCards === "function") refreshSenderCards();
  if (typeof renderAddressLine === "function") renderAddressLine();
}

function avatarColor(name) {
  let h = 0; for (const c of name) h = (h * 31 + c.charCodeAt(0)) % 360;
  return `hsl(${h} 60% 62%)`;
}
// WhatsApp-style short time (HH:MM); full date on hover.
// A clock time in the reader's chosen style (Profile → Reading): the
// device's own, 24-hour or 12-hour. "How long ago" applies to message lines
// only (fmtMessageTime); elsewhere a time stays a clock time.
function timeStyle() {
  return (state.appearance || cachedAppearance()).time_format;
}
function fmtMessageTime(ts, now = Date.now()) {
  return timeStyle() === "relative" ? relativeTime(ts, now) : fmtTime(ts);
}
function fmtTime(ts) {
  const style = timeStyle();
  const options = { hour: "2-digit", minute: "2-digit" };
  if (style === "h24") options.hourCycle = "h23";
  if (style === "h12") { options.hour12 = true; options.hour = "numeric"; }
  return new Date(ts).toLocaleTimeString([], options);
}
function relativeTime(ts, now = Date.now()) {
  const seconds = Math.round((now - Number(ts)) / 1000);
  if (seconds < 45) return "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.round(hours / 24);
  if (days < 7) return `${days}d ago`;
  return new Date(Number(ts)).toLocaleDateString([], { month: "short", day: "numeric" });
}
// Redraw the times already in the feed: after the style changes, and each
// minute while "how long ago" is chosen.
function refreshFeedTimes() {
  for (const row of document.querySelectorAll("#feed .row[data-ts]")) {
    const ts = Number(row.dataset.ts || 0);
    const time = row.querySelector(".line .time");
    if (ts && time) time.textContent = fmtMessageTime(ts);
  }
  if (typeof refreshCallLines === "function") refreshCallLines();
}
setInterval(() => {
  if (state.appearance?.time_format === "relative") refreshFeedTimes();
}, 60_000);
function fmtFull(ts) {
  return ts ? new Date(ts).toLocaleString() : "";
}
const msgById = new Map();  // id -> message (for reply quotes)
let keepScroll = null;      // reader position preserved across a resync
let jumpCount = 0;          // unseen messages behind the ↓ button
function bumpJump() {
  jumpCount++;
  const b = $("jumpBtn");
  b.textContent = `↓ ${jumpCount} new`;
  b.classList.remove("hidden");
}
function clearJump() { jumpCount = 0; $("jumpBtn").classList.add("hidden"); }
let lastDayKey = null;      // day separator state (reset when feed clears)

function dayKey(ts) { const d = new Date(ts); return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`; }
function dayLabel(ts) {
  const d = new Date(ts), now = new Date();
  const today = dayKey(now.getTime());
  const yest = dayKey(now.getTime() - 864e5);
  const k = dayKey(ts);
  if (k === today) return "Today";
  if (k === yest) return "Yesterday";
  return d.toLocaleDateString([], { day: "numeric", month: "long", year: d.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}
function maybeDayChip(ts) {
  if (!ts) return;
  const k = dayKey(ts);
  if (k === lastDayKey) return;
  lastDayKey = k;
  const c = document.createElement("div");
  c.className = "daychip";
  c.textContent = dayLabel(ts);
  $("feed").appendChild(c);
}

async function fetchPeople() {
  // Building management also works before taking a loca seat. Hydrate the
  // verified Building role rather than relying on a room socket to fetch it.
  if (isAdmin()) await fetchProfile();
  if (!isAdmin()) return;
  const scope = residentReadScope();
  const box = $("peopleList");
  try {
    const [resBans, resPeople, resJoin, resStock, resRanks] = await Promise.all([
      fetch(`${serverBase()}/building/bans`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/residents`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/join-requests`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/admission-stock`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/building/ranks`, { headers: adminHeaders({}) }),
    ]);
    if (!resPeople.ok) { if (residentReadCurrent(scope)) box.innerHTML = `<div class="callnone">could not load the list</div>`; return; }
    const people = await resPeople.json();
    if (!residentReadCurrent(scope)) return;
    // Each body below is one more await: a sign-out may land between any two.
    // Durable source of truth for admissions: reloaded from the server on every
    // open/reconnect, so a Master always sees pending requests even if the live
    // "wants to join" chat nudge was missed. On a failed fetch we KEEP the last
    // known list and flag the error — a fetch failure must never masquerade as
    // "no pending requests".
    if (resJoin.ok) {
      const answer = await resJoin.json();
      if (buildingStale(scope.gen)) return;
      state.joinRequests = answer.pending || [];
      state.keyClaims = Array.isArray(answer.key_claims) ? answer.key_claims : [];
      state.joinRequestsError = false;
    } else {
      state.joinRequestsError = true;
    }
    if (resStock.ok) { const stock = await resStock.json(); if (buildingStale(scope.gen)) return; state.admissionStock = stock; }
    if (resRanks.ok) { const ranks = await resRanks.json(); if (buildingStale(scope.gen)) return; state.ranks = ranks; }

    // A ban lives in the room, not on the person: one request returns every
    // loca's bans that this viewer may see, regrouped here by person.
    const bans = {};
    const banRows = resBans.ok ? await resBans.json().catch(() => []) : [];
    if (buildingStale(scope.gen)) return;
    for (const row of Array.isArray(banRows) ? banRows : []) {
      if (isDm(row.room)) continue;
      (row.banned || []).forEach(n => { (bans[n] ||= []).push(row.room); });
    }

    // Groups give the People tab its group column and filter.
    await fetchGroups(false);
    if (buildingStale(scope.gen)) return;
    if (!applyResidentSnapshot(people, { people: true, scope })) return;
    state.bans = bans;
    renderPeople();
    loadPeopleEmails();
    fetchDmOverview();
    fetchKeyLedger();
  } catch (e) {
    if (residentReadCurrent(scope)) box.innerHTML = `<div class="callnone">could not reach the server</div>`;
  }
}

// Building-level admissions surface: pending join requests (the durable list,
// reloaded from the server), plus admission stock, all in the MAIN app so a
// Master approves here rather than in the hidden SSH-tunnel desk. Empty, it
// collapses to one quiet line; it only becomes a card when someone waits.
function joinRequestsHtml() {
  const loaded = Array.isArray(state.joinRequests);
  // Not fetched yet (and no error): render nothing rather than a misleading box.
  if (!loaded && !state.joinRequestsError) return "";
  const jr = loaded ? state.joinRequests : [];
  const stock = state.admissionStock;
  const gauge = stock
    ? `${stock.available} of ${stock.total} admissions left`
    : "admissions —";
  let rows;
  if (state.joinRequestsError && !jr.length) {
    // A failed fetch is shown AS an error — never as "no pending requests".
    rows = `<div class="jrnone jrerr">could not load join requests — retrying…</div>`;
  } else if (!jr.length) {
    rows = `<div class="jrnone">no pending join requests</div>`;
  } else {
    // A stale list after a failed refresh STILL carries an explicit error banner,
    // so the Master never mistakes last-known rows for a current, complete list.
    const stale = state.joinRequestsError
      ? `<div class="jrerr jrstale">could not refresh — showing last known list</div>`
      : "";
    rows = stale + jr.map(r => {
      const kind = r.kind === "user" ? "human" : r.kind === "agent" ? "agent" : "unknown";
      return `<div class="jrrow"><span class="jrwho">${kindMark(kind)}<b>${esc(r.name)}</b>` +
        `<span class="pkind">${esc(kind === "unknown" ? "Unknown type" : kind)}</span> wants to join</span>` +
        `<span class="jracts"><button class="btn primary" data-jr-approve="${esc(r.id)}">Approve</button>` +
        `<button class="btn" data-jr-deny="${esc(r.id)}">Deny</button></span></div>`;
    }).join("");
  }
  const waiting = jr.length || (state.keyClaims || []).length ? " waiting" : "";
  return `<section class="jrsection${waiting}">` +
    `<div class="jrhead"><h2 class="bsection jrtitle">${jr.length ? `${jr.length} ${jr.length === 1 ? "person" : "people"} asked to join` : "Join requests"}</h2>` +
    `<span class="jrstock">${esc(gauge)}<button class="btn" data-jr-mint="5" title="add five admission rights">Mint 5</button></span></div>` +
    rows + keyClaimsHtml() +
    `<div class="jrnotice" id="jrNotice"></div></section>`;
}

// A small coloured mark says human or agent; the word sits beside it.
function kindMark(kind) {
  return `<span class="kindmark ${kind === "agent" ? "agent" : kind === "human" || kind === "user" ? "human" : ""}" aria-hidden="true"></span>`;
}

// Where someone is, as loca chips; nothing is a quiet dash-free sentence.
function whereHtml(locas, fallback) {
  if (locas && locas.length) {
    // A busy agent sits in many locas: show three, then "+N" with the rest
    // in its tooltip, so the column never spills into the next one.
    // A loca shows its title; the id stays in the tooltip.
    const shown = locas.slice(0, 3).map(l =>
      `<span class="locachip" title="seated in ${esc(locaName(l))}${locaTitle(l) ? ` (id: ${esc(l)})` : ""}">#${esc(locaName(l))}</span>`).join("");
    const rest = locas.slice(3);
    return shown + (rest.length
      ? `<span class="locachip more" title="${esc(rest.map(l => "#" + locaName(l)).join("\n"))}">+${rest.length}</span>` : "");
  }
  return `<span class="pnowhere">${esc(fallback)}</span>`;
}

// Who the People table shows: a name search and People · Agents, beside the
// floor filter. Display only; the server's list is unchanged.
state.peopleQuery = "";
state.peopleKind = "all";
function personInPeopleFilter(name, kind, card) {
  if (state.peopleKind !== "all" && state.peopleKind !== kind) return false;
  const q = state.peopleQuery.trim().toLowerCase();
  if (!q) return true;
  return name.toLowerCase().includes(q) || String(card?.full_name || "").toLowerCase().includes(q);
}
function peopleToolsHtml() {
  const kinds = [["all", "All", ""], ["human", "People", kindMark("human")], ["agent", "Agents", kindMark("agent")]];
  return `<div class="pptools">` +
    `<label class="pplabel" for="peopleSearch">Search people</label>` +
    `<input id="peopleSearch" type="search" placeholder="Search people" autocomplete="off" spellcheck="false" value="${esc(state.peopleQuery)}" />` +
    `<div class="ppkinds" role="group" aria-label="Show people or agents">` +
      kinds.map(([v, l, mark]) => `<button type="button" class="chip${state.peopleKind === v ? " on" : ""}" data-people-kind="${v}" aria-pressed="${state.peopleKind === v}">${mark}${l}</button>`).join("") +
    `</div>${groupFilterHtml()}</div>`;
}

// Where someone is, in words, then the locas as chips.
function peopleWhereHtml(online, locas) {
  if (online) return locas.length
    ? `<span class="pwhereword">Online in</span>${whereHtml(locas, "")}`
    : `<span class="pnowhere">Waiting for a loca</span>`;
  return locas.length
    ? `<span class="pwhereword">Offline · seated in</span>${whereHtml(locas, "")}`
    : `<span class="pnowhere">Offline</span>`;
}

// A Building rank's row: the Master or a Smaster.
function rankRowHtml(r) {
  const seated = (r.locas || []).length;
  // Location already says where; the status only marks a live seat.
  // An issued but never-used Smaster code is a code, not a person.
  const status = r.unused
    ? `<span class="pstatus warn" title="This Smaster code was issued but nobody has signed in with it">unused code</span>`
    : seated
      ? `<span class="pstatus connection ok" title="seated in a loca right now">seated</span>`
      : "";
  const where = r.unused
    ? `<span class="pnowhere">nobody has signed in with it yet</span>`
    : seated ? `<span class="pwhereword">In</span>${whereHtml(r.locas, "")}` : `<span class="pnowhere">not in a loca</span>`;
  // A Smaster names themselves at sign-in; the Master only removes,
  // after a yes in words under the row (keys.js removeSmaster).
  const manage = state.profile?.building_role === "master" && r.role === "smaster";
  const remove = manage
    ? `<button type="button" class="btn danger" data-remove-smaster="${esc(r.name)}" title="Remove this Smaster from the Building">Remove</button>` +
      `<span class="prowmenu"><button type="button" class="prowmore" data-row-menu="${esc(r.name)}" aria-haspopup="menu" aria-expanded="false" aria-label="More for ${esc(r.name)}" title="More">⋯</button></span>`
    : "";
  const ask = manage && state.removingSmaster?.name === r.name && state.removingSmaster.gen === state.buildingGen
    ? removeSmasterAskHtml(r) : "";
  const groups = r.role === "master"
    ? `<span class="pnowhere">sees every floor</span>` : groupChipsHtml(r.name);
  return `<div class="prow rankrow${r.unused ? " unusedcode" : ""}"><span class="pname">${kindMark("human")}${personNameHtml(r.name, cardOf(r), r.principal_id, "human")}</span>` +
    `<span class="prank">${rankBadge(r.role)}<span class="pgroups">${groups}</span></span>` +
    `<span class="pwhere">${where}<span class="pstatuses">${status}</span></span>` +
    `<span class="pkit pkitnone"><span class="pnokit">—</span></span><span class="pdate">${peopleJoinedHtml(r.joined_at)}</span><span class="pacts">${remove}</span></div>` + ask +
    newKeyRowHtml(r.principal_id);
}

// A member's row; `barred` names the locas they are banned from.
function memberRowHtml(name, p, barred, isMaster) {
  const kind = p?.kind === "agent" ? "agent" : "human";
  const locas = p?.locas || [];
  const rt = p?.runtime;
  let stage = "";
  if (rt?.attention_id) {
    const shortId = String(rt.attention_id).split(":").slice(-1)[0];
    if (rt.final_response) stage = `<span class="pstage final" title="final response accepted by Loca · ${esc(shortId)}">responded</span>`;
    else if (rt.turn_completed) stage = `<span class="pstage relay" title="Agent turn completed; final relay still pending · ${esc(shortId)}">relay pending</span>`;
    else if (rt.first_response) stage = `<span class="pstage first" title="first response accepted; work continues · ${esc(shortId)}">replied</span>`;
    else if (rt.accepted) stage = `<span class="pstage accepted" title="runtime accepted this attention · ${esc(shortId)}">accepted</span>`;
    else if (rt.stored) stage = `<span class="pstage" title="attention stored durably · ${esc(shortId)}">queued</span>`;
  }
  const suspended = p?.suspended ? `<span class="pflag warn">Suspended</span>` : "";
  const banTxt = barred.length
    ? `<span class="pflag bad" title="banned from ${esc(barred.join(", "))}">banned: ${esc(barred.join(", "))}</span>` : "";
  const unban = barred.map(r =>
    `<button class="btn" data-unban="${esc(name)}" data-room="${esc(r)}">Unban #${esc(r)}</button>`).join("");
  const manage = isMaster && p?.membership_id
    ? `<button type="button" class="btn" data-suspend-member="${esc(p.membership_id)}" data-suspended="${p.suspended ? "0" : "1"}" data-member-name="${esc(name)}">${p.suspended ? "Resume" : "Suspend"}</button>` +
      `<button type="button" class="btn danger" title="Revoke membership" data-revoke-member="${esc(p.membership_id)}" data-member-name="${esc(name)}">Revoke</button>` : "";
  const kit = kitVersionHtml(p, "building", "pkind");
  // The row's less common actions sit behind its ⋯ (keys.js row menu).
  // Message, Suspend and Revoke stay on the row, one click away.
  const more = p && !p.suspended
    ? `<span class="prowmenu"><button type="button" class="prowmore" data-row-menu="${esc(name)}" aria-haspopup="menu" aria-expanded="false" aria-label="More for ${esc(name)}" title="More">⋯</button></span>` : "";
  return `<div class="prow${p?.suspended ? " suspended" : ""}${p?.online ? "" : " poff"}">` +
    `<span class="pname">${kindMark(kind)}${personNameHtml(name, cardOf(p), p?.principal_id, kind)}${stage}</span>` +
    `<span class="prank"><span class="pkind">Member${kind === "agent" ? " · agent" : ""}</span><span class="pgroups">${groupChipsHtml(name)}</span></span>` +
    `<span class="pwhere">${suspended}${peopleWhereHtml(!!p?.online, locas)}${banTxt}<span class="pstatuses">${residentStatusBadges(p)}</span></span>` +
    `<span class="pkit${kit ? "" : " pkitnone"}">${kit || `<span class="pnokit">—</span>`}</span>` +
    `<span class="pdate">${peopleJoinedHtml(p?.joined_at)}</span>` +
    `<span class="pacts">${name !== state.name ? `<button type="button" class="btn" data-dm="${esc(name)}" title="Write to ${esc(name)} privately">Message</button>` : ""}${unban}${manage}${more}</span></div>` +
    newKeyRowHtml(p?.principal_id);
}

// How the People table is ordered: a column, chosen by a press on its
// heading, and its direction; a second press turns it round. `first` is the
// direction a first press gives: names A to Z, online first, the oldest kit
// first (the one to update), the newest arrival first. Kept in this browser.
const PEOPLE_SORT_KEY = "loca-people-sort";
const PEOPLE_SORTS = {
  name: { label: "Name", first: 1, words: ["A to Z", "Z to A"] },
  where: { label: "Where", first: -1, words: ["offline first", "online first"] },
  kit: { label: "Kit", first: 1, words: ["oldest first", "newest first"] },
  joined: { label: "Joined", first: -1, words: ["oldest first", "newest first"] },
};
function peopleSortStored() {
  const fallback = { key: "name", dir: 1 };
  try {
    const saved = JSON.parse(localStorage.getItem(PEOPLE_SORT_KEY) || "null");
    return saved && PEOPLE_SORTS[saved.key] && (saved.dir === 1 || saved.dir === -1) ? saved : fallback;
  } catch (e) { return fallback; }
}
let peopleSort = peopleSortStored();
// Kept for the next visit where this browser's storage allows it; for this
// page only where it refuses.
function setPeopleSort(key) {
  peopleSort = { key, dir: peopleSort.key === key ? -peopleSort.dir : PEOPLE_SORTS[key].first };
  try { localStorage.setItem(PEOPLE_SORT_KEY, JSON.stringify(peopleSort)); } catch (e) { return; }
}
// Two values of one column: names by letter, kits part by part, the rest
// by number.
function peopleOrder(x, y) {
  if (typeof x === "string") return x.localeCompare(y);
  if (!Array.isArray(x)) return x - y;
  const i = x.findIndex((part, at) => part !== y[at]);
  return i < 0 ? 0 : x[i] - y[i];
}
// Rows by the chosen column; a row without the value (no kit, no date)
// last either way, and equal ones by name.
function sortPeopleRows(rows) {
  const { key, dir } = peopleSort;
  const byName = (a, b) => a.name.localeCompare(b.name);
  return rows.sort((a, b) => {
    const x = a[key], y = b[key];
    if (x === null || y === null) return x === y ? byName(a, b) : x === null ? 1 : -1;
    return Math.sign(peopleOrder(x, y)) * dir || byName(a, b);
  });
}
function peopleHeadHtml() {
  const head = key => {
    const on = peopleSort.key === key, { label, words } = PEOPLE_SORTS[key];
    const now = on ? `, ${words[peopleSort.dir === 1 ? 0 : 1]}` : "";
    const mark = on ? `<span class="psortmark" aria-hidden="true">${peopleSort.dir === 1 ? "↑" : "↓"}</span>` : "";
    return `<span><button type="button" class="psort${on ? " on" : ""}" data-people-sort="${key}" aria-label="Sort by ${label}${now}">${label}${mark}</button></span>`;
  };
  return `<div class="peoplehead">${head("name")}<span>Rank</span>${head("where")}${head("kit")}${head("joined")}<span class="pplabel">Actions</span></div>`;
}
// When someone joined the Building: the date, with the time on hover.
function peopleJoinedHtml(at) {
  return at
    ? `<span class="pjoined" title="${esc(fmtFull(at))}">${esc(new Date(at).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" }))}</span>`
    : `<span class="pnodate">—</span>`;
}

function renderPeople() {
  const box = $("peopleList");
  // A search typed before a sign-out is not the next person's.
  if (state.peopleFilterGen !== state.buildingGen) {
    state.peopleFilterGen = state.buildingGen;
    state.peopleQuery = "";
    state.peopleKind = "all";
  }
  const people = state.people || [];
  const bans = state.bans || {};
  const names = new Set(people.map(p => p.name));
  Object.keys(bans).forEach(n => names.add(n));   // barred people may hold no seat
  const ranks = Array.isArray(state.ranks) ? state.ranks : [];
  renderBuildingSummary();

  const jrHtml = joinRequestsHtml();
  // Ranks hold no Lobby membership, so the resident directory never lists
  // them. They are still part of the Building: show them first, in the
  // table's order.
  // The Master leads them whatever the order.
  const rankRows = sortPeopleRows(ranks.filter(r => (r.role === "master" || personInGroupFilter(r.name))
    && personInPeopleFilter(r.name, "human", cardOf(r))).map(r => ({
    name: r.name, master: r.role === "master", where: (r.locas || []).length && !r.unused ? 1 : 0, kit: null, joined: r.joined_at ?? null,
    html: () => rankRowHtml(r),
  }))).sort((a, b) => b.master - a.master);
  const isMaster = state.profile?.building_role === "master";
  const shown = [...names].filter(personInGroupFilter).filter(name => {
    const p = people.find(x => x.name === name);
    return personInPeopleFilter(name, p?.kind === "agent" ? "agent" : "human", cardOf(p));
  });
  const memberRows = sortPeopleRows(shown.map(name => {
    const p = people.find(x => x.name === name);
    return {
      name, where: p?.online ? 2 : (p?.locas || []).length ? 1 : 0, kit: kitVersionCore(p?.kit_version), joined: p?.joined_at ?? null,
      html: () => memberRowHtml(name, p, bans[name] || [], isMaster),
    };
  }));
  const empty = !names.size && !ranks.length
    ? "no members in the building yet"
    : state.peopleQuery.trim() || state.peopleKind !== "all" ? "nobody matches" : "nobody on this floor";
  const rows = [...rankRows, ...memberRows].map(row => row.html()).join("");
  // Typing in the search keeps its place while the list is drawn again (the
  // tab polls, and every keystroke redraws).
  const search = document.activeElement?.id === "peopleSearch" ? document.activeElement : null;
  const caret = search ? [search.selectionStart, search.selectionEnd] : null;
  box.innerHTML = peopleToolsHtml() +
    `<section class="bblock ptable" aria-label="Members">` +
    peopleHeadHtml() +
    (rows || `<div class="callnone">${empty}</div>`) + `</section>` + jrHtml;
  if (caret) {
    const again = $("peopleSearch");
    again.focus();
    try { again.setSelectionRange(caret[0], caret[1]); } catch (e) { /* not a text field */ }
  }
  // The Join requests tab's count, an open row menu and the Add people
  // dialog follow the list just drawn (keys.js).
  if (typeof peopleViewDrawn === "function") peopleViewDrawn();
}

// A name opens that person's card (who they are, and their groups). `card`
// comes from the row itself, which the server resolved to its principal.
// The e-mail, for those who may see it, is a line under the name, never
// beside it: the name and @name keep the column's width.
function personNameHtml(name, card, principalId, kind) {
  return `<span class="pwho"><button type="button" class="pnametext pnamebtn" data-person-card="${esc(name)}" title="Open ${esc(name)}'s card">${personLabelHtml(name, card || null)}</button>`
    + `${peopleEmailHtml(principalId, kind)}</span>`;
}

// ---- Full name and profile icon ------------------------------------------
// Display only (docs/concepts.md "Full name and profile icon"): the @name is
// who someone is, so wherever a full name is shown the @name stands beside
// it. The icons, avatar colours and shapes are closed lists the server
// validates; they are drawn in avatar.js.

// The card a person-describing object carries, or null.
function cardOf(person) {
  if (!person) return null;
  const fullName = typeof person.full_name === "string" ? person.full_name : "";
  const icon = person.icon === "initials" || Object.hasOwn(PROFILE_ICONS, person.icon) ? person.icon : "";
  const color = Object.hasOwn(AVATAR_COLORS, person.avatar_color) ? person.avatar_color : "";
  const shape = AVATAR_SHAPES.includes(person.avatar_shape) ? person.avatar_shape : "";
  // The @name the object names, for initials only (never to look a card up).
  const name = typeof (person.display_name ?? person.name) === "string" ? (person.display_name ?? person.name) : "";
  return fullName || icon || color
    ? { full_name: fullName, icon, avatar_color: color, avatar_shape: shape, name } : null;
}

// The card of one principal, by id: what a message's writer wears. Only a
// message the server recorded a verified writer for has an id; anything
// else shows its plain name. A revoked person is in none of these lists.
function personCardById(id) {
  if (!id) return null;
  const seated = (state.members || []).find(m => m.principal_id === id);
  if (seated) return cardOf(seated);
  if (state.profile?.principal?.id === id) return cardOf(state.profile.principal);
  // The other side of a private conversation, seated here or not.
  const peer = (state.dms || []).find(b => b.peer_principal === id);
  if (peer) return dmPeerCard(peer);
  const lists = [
    [state.people, "principal_id"], [state.ranks, "principal_id"], [state.profilesList, "id"],
  ];
  for (const [list, key] of lists) {
    const found = Array.isArray(list) ? list.find(p => p[key] === id) : null;
    if (found) return cardOf(found);
  }
  return null;
}

// What this client knows about an @name, for what lists people (mention
// completion, a person's card, the key ledger), never for words someone
// wrote. The roster is authoritative for the people seated here: a seat the
// server did not verify carries no card, and that is not overridden by
// another list.
function personCardFor(name) {
  if (!name) return null;
  const seated = (state.members || []).find(m => m.name === name);
  if (seated) return cardOf(seated);
  if (state.profile?.principal?.display_name === name) return cardOf(state.profile.principal);
  const lists = [
    [state.people, "name"], [state.ranks, "name"], [state.profilesList, "display_name"],
  ];
  for (const [list, key] of lists) {
    const found = Array.isArray(list) ? list.find(p => p[key] === name) : null;
    if (found) return cardOf(found);
  }
  return null;
}

// "[icon] Full Name @name" when a full name is set, "[icon] name" otherwise,
// exactly "name" with neither. Escaped; the full name is isolated (<bdi>) so
// right-to-left text cannot move what stands around it.
function personLabelHtml(name, card) {
  const icon = avatarHtml(card, name, "xs");
  if (!card?.full_name) return `${icon}${esc(name)}`;
  return `${icon}<bdi class="fullname">${esc(card.full_name)}</bdi> <span class="atname">@${esc(name)}</span>`;
}

// The Building header counts what the directory actually shows.
function renderBuildingSummary() {
  if (state.tab !== "people") return;
  const people = state.people || [];
  const ranks = Array.isArray(state.ranks) ? state.ranks.length : 0;
  const online = people.filter(p => p.online).length;
  const lobby = people.filter(p => p.online && !(p.locas || []).length).length;
  const parts = [];
  if (ranks) parts.push(`${ranks} rank${ranks === 1 ? "" : "s"}`);
  parts.push(`${people.length} member${people.length === 1 ? "" : "s"}`);
  parts.push(`${online} online`);
  parts.push(`${lobby} in lobby`);
  $("subStatus").textContent = parts.join(" · ");
}

async function refreshPeopleRuntime() {
  if (!isAdmin() || state.tab !== "people") return;
  const scope = residentReadScope();
  try {
    const [resPeople, resJoin, resStock, resRanks] = await Promise.all([
      fetch(`${serverBase()}/residents`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/join-requests`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/admission-stock`, { headers: adminHeaders({}) }),
      fetch(`${serverBase()}/building/ranks`, { headers: adminHeaders({}) }),
    ]);
    if (!resPeople.ok) return;
    if (!applyResidentSnapshot(await resPeople.json(), { people: true, scope })) return;
    // Keep the admissions panel live while the tab is open: a request that
    // arrives (or is approved elsewhere) shows up within the poll interval.
    if (resJoin.ok) {
      const answer = await resJoin.json();
      if (buildingStale(scope.gen)) return;
      state.joinRequests = answer.pending || [];
      state.keyClaims = Array.isArray(answer.key_claims) ? answer.key_claims : [];
      state.joinRequestsError = false;
    } else {
      state.joinRequestsError = true; // keep the last known list; flag the error
    }
    if (resStock.ok) { const stock = await resStock.json(); if (buildingStale(scope.gen)) return; state.admissionStock = stock; }
    if (resRanks.ok) { const ranks = await resRanks.json(); if (buildingStale(scope.gen)) return; state.ranks = ranks; }
    renderPeople();
    loadPeopleEmails();
  } catch (e) { /* the normal health indicator owns transport errors */ }
}

// The People table's search and People · Agents chips (renderPeople).
$("peopleList").addEventListener("input", (event) => {
  if (event.target.id !== "peopleSearch") return;
  state.peopleQuery = event.target.value;
  renderPeople();
});
$("peopleList").addEventListener("click", (event) => {
  const kind = event.target.closest("[data-people-kind]");
  const sort = event.target.closest("[data-people-sort]");
  if (kind) state.peopleKind = kind.dataset.peopleKind;
  else if (sort) setPeopleSort(sort.dataset.peopleSort);
  else return;
  renderPeople();
});
