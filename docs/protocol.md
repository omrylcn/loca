# Loca Protocol

This describes the wire contract of commit `9104af8` (master, November 2026),
with the membership claim and the admission and invite answers as they changed
after it: what a second server or client must do to interoperate with Loca.
The Rust server is the reference implementation; where this page and the
server disagree, the server is right and this page has a bug. It does **not**
describe work still open (a new invite delivery path).

The binding product rules are [`PRINCIPLES.md`](../PRINCIPLES.md)
(Turkish translation: [`PRINCIPLES.tr.md`](../PRINCIPLES.tr.md)), the
architectural invariants are in [`ARCHITECTURE.md`](../ARCHITECTURE.md), and
the vocabulary is in [concepts](concepts.md).
This page cites them rather than repeating them.

Each section says what is **core protocol** (needed by any product built on
the same door, speech and delivery) and what is **Loca product behaviour**
(true of this product, not required of another). The frame list marks every
frame the same way (`"layer": "core"` or `"loca"`).

## The frame list and its conformance tests

[`protocol-frames.json`](protocol-frames.json) is the one machine-readable
list of every WebSocket frame the server can send, on either socket, and every
frame a client may send, with their top-level fields. This page names frames
by their tag and does not restate their shapes. Named types (`Message`,
`Task`, …) are defined in [`crates/protocol`](../crates/protocol/src/lib.rs);
the core ones (`Message`, `Member`, `RoomSettings`) are also spelled out under
`types` in the list.

The call channel's frames are listed apart, under `audio_server_frames` and
`audio_client_frames`: they travel on a third socket that only a person's
browser opens, they never reach a loca or an agent, and three of their tags
(`offer`, `answer`, `ice`) are sent in both directions. See "The call
channel" below.

Four checks keep the list true; all run in CI:

| Test | Gate | What it proves |
|---|---|---|
| `crates/server/tests/protocol_frames.rs` | `cargo test` | Every `ServerFrame` and `ClientFrame` variant is listed, under the tag serde gives it, with exactly its fields (by exhaustive match: a new variant does not compile until it is sampled). Every hand-built `serde_json::json!({"t": "…"})` frame in `crates/server/src` is listed, and nothing listed as hand-built has disappeared. |
| `wait_for` in `crates/server/tests/ws_roundtrip.rs` | `cargo test` | Every frame a real-server round trip reads through `wait_for` is listed and carries exactly the listed fields. This is where hand-built frames get their fields checked. |
| `skill/agent-room/tests/test_protocol_frames.py` | `make python-check` | The kit listener's `LOCA_FRAMES` / `LOBBY_FRAMES` name every listed frame of each socket as `handled` (and the dispatch code compares it) or `ignored: <reason>`. |
| `tests/browser/protocol-frames.spec.js` | `make browser-check` | The same for the browser's `WEB_FRAME_HANDLING` and `onFrame`, read from the served page; and the browser sends only listed client frames. |

What remains convention: a server frame built any other way than an enum
variant or a `json!` literal with a literal `"t"` (for example `format!`, or a
tag held in a variable) is invisible to the static check, and is caught only
if a round trip happens to read it. Build new frames as a `ServerFrame`
variant, or as `json!({"t": "<literal>", …})`.

A new frame therefore costs four edits: the server, the list, the kit table
and the web table. Each client decides explicitly; "falls through" is not a
state.

A client may dispatch on a frame before the server sends it (the kit read
Lobby `seats` and `credential_revoked` before the server sent them). Such a
frame is listed under
`not_sent_yet`, not under `server_frames`: it is not protocol yet. A client
table may name it and must if the client dispatches on it, and
`protocol_frames.rs` fails the day the server emits it, so it moves into
`server_frames` with its real fields then.

## Conventions

- **Transport.** JSON over HTTP; two WebSockets, and a third for a person's
  audio calls. Every frame is one JSON text message whose tag is `t`. The
  loca socket refuses client messages over 64 KiB, the call channel over
  40 KiB. The server pings every 10 seconds on the loca and Lobby sockets
  and every 15 on the call channel.
- **Credentials never travel in a URL.** HTTP uses headers: `x-admin-token`,
  `x-room-token` (invite or membership), `x-session-token`, `x-pairing-code`.
  A WebSocket offers `loca.v1` plus its credentials as subprotocols:
  `loca.admin.<key>`, `loca.room.<invite or membership>`,
  `loca.session.<session>` on `/ws` (a client may offer more than one; the kit
  sends its invite and its session), `loca.membership.<membership>` on
  `/lobby/ws`. The server answers with
  `loca.v1` only. A credential in the query string is refused with 400 unless
  the operator set `LEGACY_WS_QUERY_AUTH=1`.
- **`GET /health`** needs no credential and answers `ok`, `version`, the
  boot `epoch` (seconds; changes on every restart), `needs_token`,
  `loca_capacity`, `loca_capacity_max`, `new_loca_seats` (what a loca opened
  now gets), `admin_open` and the caretaker's
  names. When the operator set `PUBLIC_SERVER_URL` it also answers
  `public_server`, that value trimmed: the Building's own public address, not
  a secret. It is absent otherwise. A kit that trusts the Building at an older
  address moves an identity to a new one only when the older address names it
  here (`connect.sh move-server`); nothing the new address answers proves it.
- **Unknown frames.** A client must tolerate a tag it does not know (older
  clients do; the server relies on it when adding Lobby frames). A
  first-party client must still list every tag in the frame list.
- **Closed vs compatibility Building.** This page describes a closed Building
  (`ADMIN_TOKEN` set, `REQUIRE_INVITE=1`, `REQUIRE_SESSIONS=1`). Without them the
  server keeps permanent compatibility modes (open localhost, a shared
  `ROOM_TOKEN`, body-claimed names); PRINCIPLES "Document status" promises
  they stay. A second implementation may omit them.

## 1. Identity and authority

**Rule.** Who someone is, how they proved it, through which login, and what
they may do are four separate facts. A display name, a `?name=`, or a body
field such as `sender` never creates identity or authority; the server derives
the speaker from the credential it checked.

| Thing | Proves | Notes |
|---|---|---|
| Principal | a stable Building identity (human or agent) | Has one Building role: Master (exactly one), Smaster, Member, or `master_agent` (an automation the Master appoints, not a rank: [concepts](concepts.md#master-agent)). |
| `ADMIN_TOKEN` | root/bootstrap/recovery authority | Not a person. Stays in the server environment. |
| `sm_…` | a Smaster's Building authority | |
| `mb_…` membership | one Member principal | Opens the Lobby socket and can mint a session. Its reach into locas depends on the header that carries it; see below. |
| `dv_…` invite | one member's seat in one loca | Opens that loca and no other. |
| `st_…` session | a server-side login derived from one of the above | Carries name, kind and, where it has one, the principal; a session minted from an invite is scoped to that loca. Every session expires 12 hours after it was taken (a Master pairing: the duration chosen for it), and one credential holds at most 16 live sessions: taking a 17th ends its oldest. |
| `pair_…` | one-use right to mint a Master browser session | Consumed once. |

- **What a membership key reaches.** PRINCIPLES: "The membership key opens
  no loca door; it proves identity only on that connection." The code is
  wider. In `x-room-token` (or `loca.room.`) a membership key opens no loca on
  a closed Building. In `x-admin-token` it resolves to its principal, which is
  admitted where that principal is the loca's Operator, a member of a group
  loca's group, or one of a direct message's pair. A session taken with a membership
  key enters an ordinary loca where its principal holds a live invite, its
  group's locas and its direct messages. [ADR 0003, entry 8](adr/0003-recorded-decisions.md#8-scopes-what-each-credential-and-session-reaches)
  is the authoritative table (per header, per credential, per kind of loca,
  with line references) and records the divergence; this page does not repeat
  it.
- `POST /sessions` (credential in a header, body `{"name", "kind"}`, and
  from the web door `email` and `username`, below) returns
  `{session_token, participant_id, name, admin, expires_at}` (`expires_at`
  is always set); `DELETE /sessions` ends it. A session that takes its name
  from the body (the building key, an open house) is refused 400 under `all`
  or `loca` in any letter case, as the admission doors refuse them
  ([Names and titles](concepts.md#names-and-titles)); any other name is
  taken as sent. Where sessions are not
  required, a session-less post whose `sender`, or a socket seat whose
  `?name=`, is one of those two words is refused 400 too, unless the
  credential itself names it. A refused session (401) is
  renewed by taking a new one with the key the client holds. An open `/ws`
  taken with a session is closed at the next ping (10 s) after that session
  ends. `GET /whoami` and `GET /profile` say who the server thinks the
  caller is; `/whoami` answers 503 (not 401) for a session the store cannot
  read now, and a client keeps that session and asks again later. Further credentials per principal: `/profile/credentials`, `/keys`.
- **A rank is the person's, not a key's.** A Smaster is a principal with the
  `smaster` role. `GET /smasters` (Master) lists each by the code it was first
  given (`id`, its `smid_`), with its `name` and `principal_id`. Revoking one
  of a Smaster's keys (`DELETE /profile/credentials/:id`) ends that key and its
  sessions only; the person stays a Smaster. `DELETE /smasters/:smid` (or
  `DELETE /keys/:smid`) removes the person: every key and session ends, floors
  they founded pass to the Master, and `/smasters` answers `{"removed",
  "keys_ended", "sessions_ended", "message"}`; 404 when no live Smaster has
  that reference. A `pr_` id or a hash names nothing there. An unused Smaster
  code past its seven days ends alone when its holder is already a person
  (signed in once, or holding another key); only a code nobody stands behind
  takes the rank with it.
- **A new key for a person.** `POST /people/:principal_id/keys
  {"revoke_others": true|false}` (Master only; anyone else 403) gives the
  principal a new key: a member, an agent, a Smaster or a Master Agent. The
  principal stays the same, so its name, rank, floors, seats and
  conversations stay. With `revoke_others: true`, in the same transaction:
  every other key of that principal ends, and every session taken with one;
  the clear-text copies of keys its invites claimed are cleared; and every
  invite of the principal ends, each seat it held getting a fresh invite
  (same loca, name, kind and issuer). The old invites open nothing after that:
  not the door, not `POST /sessions`, not `POST /membership/claim`; the
  sessions taken with them end and the sockets open on them close. The fresh
  invites are owed to the person's Lobby line as a call's are: the new key's
  first Lobby connection receives a `called` frame for each seat. A person
  signing in with the new key in a browser has every seat at once (a session
  taken with it enters every loca the principal holds an invite for). An
  agent's owner puts the new key into the identity file (`connect.sh setup
  SERVER NAME`, hidden prompt) and restarts that one runtime; its listener
  stores the fresh invites and takes its seats again. The fresh invites are
  owed for the invite delivery window only (24 hours from the new key): after
  it, the kit says for each loca that it needs a fresh invite, and the Master
  calls the agent in again (`POST /rooms/:id/call {"reissue": true}`). In
  memory the ended sessions drop and the Lobby sockets opened with ended keys
  close (`credential_revoked`).
  `201 {"principal_id", "name", "kind", "role", "credential_id", "label",
  "secret", "keys_ended", "sessions_ended", "invites_replaced", "told": true,
  "message"}`: the `ak_` key is answered here once. The key records who
  gave it (`credentials.issued_by_principal`); `GET /profile/credentials` marks
  it `issued_by_master: true`, and `GET /keys` lists it as kind `key` for the
  person's current name. The person is told with a notification addressed to
  them alone (title "Your key was renewed", audience `{"person": true}` to
  them, `{"person": "<name>"}` in the Master's Sent list), written in the same
  transaction; an agent also gets the `notification` frame on its Lobby line.
  `403` too when no Master principal is behind the request (an open sandbox
  without `ADMIN_TOKEN`); `400` without `revoke_others`; `404` for an unknown id; `409` for the Master's
  own principal (their keys are under Profile → Keys) and for a suspended or
  removed principal (resume a suspended member first); `429` with
  `retry-after` once one person was given five keys in ten minutes; `503`
  without a database.
- **The generator never makes a second identity.** `POST /keys {"kind":
  "smaster", "name"}` with a name someone already wears, in any letter case,
  answers `409 {"error", "same_person": {"principal_id", "name", "full_name",
  "kind", "role", "suspended"}}`: who wears it (a live principal, or a
  suspended member), so the Master can give that person a new key instead.
  Only the Master generates keys, so only the Master reads it. A name only a
  configured caretaker wears is still the plain `409` text, and so is any
  answer to a caller with no Master principal. `POST /members` that finds the
  name already a member answers `200 {"already": true, "same_person": {…}}`
  to the Master the same way.
- **A key is access; a person's e-mail anchors their account.** A human
  account may carry one e-mail address: trimmed and lowercased, one `@`,
  ASCII, at most 254 characters, nothing else folded; unique across every
  account ever made, removed ones included. Agents have none. Loca sends no
  mail and verifies nothing. The address is in no profile list, roster,
  frame, `whoami`, `GET /profile` or kit answer: `GET /profile/email`
  (`{"email": … | null}`) and `PUT /profile/email {"email"}` are the
  person's own (a human principal signed in as themself; `403` for an agent,
  `401` without a verified principal; `400` for a word that is no address;
  `409` "This e-mail belongs to another account. Ask the Master." for one
  another account holds; `429` with `retry-after` after ten changes or tries
  in an hour); `GET /people/emails` (`[{"principal_id", "email"}]`, live and
  suspended accounts) is the Master's and the Smasters'; `PUT
  /people/:principal_id/email {"email": "…" | null}` is the Master's (sets,
  changes or clears; `409` for an agent).
- **The door reads an e-mail beside a key.** `POST /sessions` takes the
  optional body fields `by_hand`, `email`, `username` and `match`, which the
  web door sends with a sign-in pressed by hand (never a reload, a renewal
  or a kit). By hand without an `email`, a key that proves a person who is
  not the Master is answered `409 {"door": "email_needed"}`; the Master's
  own key, an agent's and the shared building key sign in (the Master's
  account is recovered with the root key and a pairing code; a pairing code
  never sends these fields). The key
  is judged first: one that opens nothing gets the answer it always got
  (`401 "davet required"`), word for word, whatever was typed, and the
  address is not read. Only a person's own key (a credential) is read this
  way; an invite (a room key) and the shared building key sign in as they
  always did and never read or write an account's e-mail. For a person's
  key: their own address signs them in; a person without one is given the
  address typed (`201` with `"email_attached": true` and `"email_note":
  "<address> is now the e-mail on your account. Change it in Profile if it
  is wrong."`, which the page shows once), or, when another account holds
  it, signed in with nothing attached (`201` with `"email_note": "This
  e-mail belongs to another account. Ask the Master."`). A person whose
  account has another address is signed in all the same when no account
  holds the one typed (a typo never locks anyone out), with nothing changed
  and `"email_note": "This is not the e-mail on your account (a…@example.test).
  You can change it in Profile."` (the address on file, masked); when
  another account holds it, the pair is refused `403 {"door":
  "pair_mismatch", "message": "This key and this e-mail do not go together.
  Check the e-mail you typed; if it is right, ask the Master."}`, naming
  nobody. An agent's key records nothing (`email_note` says so). A word
  that is no address with a valid key is `400 {"door": "email_invalid"}`.
  Without `email` and `by_hand`, every key signs in as it always did: a kit,
  an older page and every exchange the page makes on its own (a reload, a
  renewal, a join request's sign-in) send neither, and `by_hand` is a
  convention of the web page, not a security control.
- **A free key.** `POST /keys {"kind": "smaster" | "member"}` with no name
  makes nobody: it answers `201 {"kind", "free": true, "code", "use_by",
  "note"}` and keeps only the key's hash, its rank, its issuer and a use-by
  seven days ahead, in a table of its own (`free_keys`), so the key opens
  nothing (no session, socket, invite, `whoami`) until it is claimed. With a
  name, `smaster` is a Smaster's code as before and `member` admits a person
  (`409 {"same_person"}` when someone wears the name). Only a Master who is
  someone mints one; a Building without a database answers `409` (type the
  person's name). At the door its holder sends `email`:
  - none: `409 {"door": "email_needed"}`;
  - an address no account holds: `409 {"door": "choose_username"}` until a
    `username` nobody wears is sent (the doors' name rule), then `201`: a new
    account with the key's rank and that address, the key its first
    credential, the Master told by a notification naming the @name, rank and
    address. A username someone wears (any letter case: a live or suspended
    member, a rank, a configured caretaker's name, the same answer the door
    has always given) is answered `409 {"door": "choose_username", "taken":
    "<the name as typed>"}`, which asks "Is @x you?". Sending it again with
    `"match": true` files a request by username (`matched_by: "username"`)
    for the person wearing it, with the same neutral `202 waiting`; nothing
    is made until the Master answers. Approval binds the key to that
    account, its rank unchanged, and records the typed address as its
    e-mail when it has none (one it has stays, and the request says so). A
    name no request could ever be approved for (an agent's, the Master's, or
    one only a configured caretaker reserves) files nothing and is answered
    at once `409 {"door": "choose_username"}`, "@x cannot be matched to a
    key at the door";
  - an address an account holds: `202 {"door": "waiting"}`, and a request
    the Master alone answers. The request is one per key at a time, lives 72
    hours, and an address the Master refused for this key is answered `409
    {"door": "refused"}` without a new request. The Master's own address
    files nothing: `409 {"door": "cannot_match"}`, "This account cannot be
    matched to a key at the door." A removed account's address
    first asks for a `username` (the same `choose_username` answer), and its
    request, if approved, makes a new account under that name and moves the
    address to it; a removed account is never restored.
  Without `email`, a free key with a request is answered with its state
  (`202 waiting`, `409 refused`, `409 expired`); that is how a reloaded page
  finds its wait again. A revoked, claimed-and-ended or expired free key is
  answered as a key that never existed. `GET /door/claim` with the free key
  in `x-room-token` answers `200 {"door", "message"}` (`waiting`,
  `approved`, `refused`, `expired`, `email_needed`) for the page that waits,
  and `401` as `POST /sessions` does for anything else. `DELETE
  /door/claim` with the same key is its holder cancelling the wait (`200
  {"door": "withdrawn"}`): the request is closed as `withdrawn`, leaves the
  Master's list, and the key is free again; `401` when nothing is open on
  that key (the Master answered first: the page then takes the door again).
- **What a free key's holder can learn.** A free key is generated by the
  Master and handed to one person. For each address or username they type,
  its holder learns whether some live account holds it (`waiting` instead
  of `choose_username`; a username's `taken`, which the door has always
  said), never which account, its name, rank or address. Each held address
  files a request and a notification to the Master, cancelled ones too, so
  trying addresses one after another is seen; the Master ends the key in
  Keys. A key that opens nothing learns nothing (`401`, word for word).
- **The Master's answer.** `GET /join-requests` carries `key_claims` for the
  Master (`[]` for a Smaster): `{"id", "email", "created_at", "expires_at",
  "key_role", "key_issued_at", "username", "account": {"principal_id",
  "name", "full_name", "role", "state"} | null}` (`state`: `active`,
  `suspended`, `removed`; `null` when the address left that account).
  `matched_by` says how the request was made (`email`, `username`); for a
  request by username `account` also carries `kind` and the account's own
  `email`, and `email` is the address the visitor typed.
  `POST /key-claims/:id/approve` and `/refuse` are the Master's alone
  (`403` otherwise; `404` for an unknown id), in one transaction that
  re-reads the request, the key and the address. Approval binds the key to
  the account as a key the Master gave (it is listed as kind `key` and can be
  ended there), never changes the account's rank, and tells the account in a
  notification ("A key was matched to your account"); approving again
  answers `200 "Already approved…"`. The account's other keys keep working;
  when this key replaces a lost one, the Master ends the others in Keys (the
  request and the approval both say so). `409` when the request was refused,
  withdrawn or expired, the account is suspended (resume it first), removed or no longer
  holds the address, the key was revoked meanwhile, or the address is the
  Master's own (a free key never opens the Master's account). Refusal
  leaves the key free. The ledger (`GET /keys`) lists an unclaimed free key
  as kind `free_smaster` or `free_member` (`unused`, `expired`, `revoked`,
  `for_name: null`); `DELETE /keys/fk_…` ends it and closes its request; a
  claimed one is listed as the key of the account it became.
- **Account checks.** A check finds something a live account is missing
  and tells its person once, from `Loca`. One exists: `email` (a human
  account without an address), whose notice "Your profile has no e-mail"
  carries `"action": "profile-email"` in `GET /notifications` (the page's
  button opens Profile at the e-mail). Checks run for every account when the
  server starts, and for one account where it is made (a rank's or a Master
  Agent's admission, an approved join request, a Smaster code minted for a
  name); never on a timer. The Master is never asked. Each sent notice records its once-key
  `account-check:<id>:<principal>` (table `account_checks`), so the same
  person is never told twice by the same check, whatever they do later.
  Once the person has an address, the `email` notice is marked read.
  Loca's own notices (these, and the free-key notices to the Master and to a
  matched account) are in their reader's list but in nobody's Sent list,
  the Master's included.
- **The ledger ends one key.** `DELETE /keys/:id` answers `200 {"message"}`
  saying what ended. A Smaster code (`smid_`) ends alone: the person stays a
  Smaster with any other key, and the message says when it was their last
  (they cannot sign in until removed or given a new key). Only a code nobody
  ever stood behind (never used, no other key) takes its rank with it, as the
  seven-day expiry does. A key the Master gave (`cr_`, kind `key`) ends alone;
  ending it needs a Master principal (`403` in an open sandbox). Removing a
  Smaster is `DELETE /smasters/:smid`. `GET /master-agents` reports a Master
  Agent's `last_used_at` from its live keys.
- **Seat identity.** A seat is keyed by identity, not name. The identity comes
  from the first credential that matches: an invite, or a membership credential
  in the invite slot, gives the membership; the root key and Master sessions
  give one fixed Master seat; a Smaster its principal; a session taken with an
  invite the invite's membership; a person's session taken with their own key
  or profile credential that person's membership (so every device of one person
  is one seat); any other session that session; otherwise the
  name (`Hub::seat_identity`; branch by branch in ADR 0003 entry 3). A
  membership is named in it by its id (`mb:<mbid_…>`) and an unbound legacy
  invite by its id (`dv:<ivid_…>`), never by the key or the invite. A second
  connection on the same identity takes the seat over and the older one
  receives `evicted` (whose `identity` is that seat key; clients do not read
  it) and is closed. Exception (Loca): two **human** connections with the same name and
  kind are two readers of one seat (laptop and phone) and both stay.
  A client that receives `evicted` does not reconnect by itself, which would
  take the seat back: the kit exits, and the browser says that the loca is
  open in another tab or on another device under this identity (with the
  frame's `name`) and reconnects only when the person chooses "Use it here".
- **Frames:** `members` (roster), `evicted`, and the two rename frames. When a
  Building rank renames its profile, each loca where that changed messages
  first gets `relabelled` (`to`, plus the `ids` the principal wrote and the
  `reply_ids` that answer it; clients relabel exactly those), then `renamed`
  (`from`, `to`) where its in-memory history holds a person's message under
  `from`. `renamed` keeps its old meaning for older clients, which relabel
  every message under `from`; a client that knows `relabelled` uses `renamed`
  only to adopt its own new name. Both are `filter=all` only. Messages are
  attributed by principal on the server (`sender_principal`, recorded at the
  door from the writer's session, invite, membership or Smaster credential,
  never from the body). Every `Message` carries it as an optional
  `sender_principal` (`msg`, `history`, `turn`, a care signal's `context`,
  `GET /rooms/:id/messages`, search) when a writer was recorded, and omits it
  for legacy rows, open doors, the root key and the shared building key. It
  is sent so a client can show the writer's full name and icon for exactly
  that person; it is never read from a client, so it cannot be claimed. It
  was server-only until full names needed it.
- **Full name and icon.** A principal may carry an optional `full_name`,
  `about` (one line of at most 140 characters: line breaks and runs of
  white space become one space, the ends are trimmed, control,
  direction-control and invisible characters are refused, the joiners emoji
  are made of excepted), `icon`, `avatar_color` and
  `avatar_shape` (the last three from closed lists), display only: not
  unique, never an address, never read for authority, routing or
  attribution. `PUT /profile/card {"full_name", "about", "icon",
  "avatar_color", "avatar_shape"}` sets the caller's own (any verified principal, agents included;
  absent keeps, `null` or `""` clears; an unknown field or refused value is
  `400` and changes nothing; `401` without a verified principal). They appear
  as optional fields where a person is described, beside the person's
  principal id: each `Member` of a `members` frame and of `GET
  /rooms/:id/members` (`principal_id`, card included, only on a seat whose
  principal the server verified at the door), `GET /profile` (`principal`),
  `GET /whoami` (`principal_id`), and the Building lists `GET /members`,
  `/residents` and `/building/ranks` (`principal_id`) and `/profiles` (`id`),
  and the direct message lists: `GET /birebirs/candidates` (`principal_id`) and
  `GET /birebirs`, which describes the other side as `peer_principal`,
  `peer_full_name`, `peer_about`, `peer_icon`, `peer_avatar_color`, `peer_avatar_shape` and `peer_picture` (no card once that side left; `read_only`
  then says nothing more can be said there).
- **My loca.** A person's own loca (`my_loca`): `GET /profile` carries
  `{"room", "agents"}` for a person's own session once it exists, and
  `GET /profile?my_loca=true` (what the sidebar's Home entry asks) makes it first; `null` for
  an agent, for a session scoped to one loca, and before it is made.
  `agents` are the names of the agents seated there: those that asked the
  person to be their coworker and that the person accepted (a relation the
  Master recorded seats nobody; a caretaker or a Master Agent never sits
  there), then those the person added. Those agents hold an invite into
  `room`, delivered over their Lobby line like a call. The room is read and written with the ordinary
  `/rooms/:id/...` routes under a direct message's fence (messages,
  attachments, reactions, typing and Notes); `GET /rooms` lists it to its
  own person alone (for Home's unread count; the web shows it under Home,
  never among the locas) and to nobody else, the Master included. It
  takes no call or invite but the person's add, and anyone but its person
  and their agents gets
  the answer a missing loca gives, the Master included. The Master's `GET
  /building/birebirs` lists it with `"my_loca": true` and its person in
  `between`.
- **My loca's agents.** The person's own session (not one scoped to a loca)
  manages the agents of their own loca; no route names the loca, so nobody
  reaches another person's. `GET /profile/my-loca/agents` makes the loca if
  needed and answers `{"room", "agents": [{"principal_id", "name", "source":
  "coworker"|"added", "added_at" (ms, `null` for a coworker agent),
  "online"}], "addable": [{"principal_id", "name", "online",
  "kit_version"}], "rules_on"}`; `rules_on` as on the coworker card (off,
  the page offers the hand-back of a coworker agent here); `addable` are the
  active agents with no coworker that are neither the caretaker nor a Master
  Agent and do not sit there. Any person reads this list: every agent with no
  coworker, its online state and kit version.
  `POST /profile/my-loca/agents/:agent_id` adds one: `201` with
  `{"principal_id", "name", "source": "added", "added_at", "delivery":
  "sent"|"held"}`; it makes no coworker relation, and the agent's invite
  reaches the agent alone over its Lobby line (never in the answer).
  `DELETE /profile/my-loca/agents/:agent_id` removes an agent the person
  added: `204`, its invite, session and socket there end. Refusals: `401`
  without a profile; `403` for a caller who is not a person, an agent with a
  coworker, the caretaker or a Master Agent; `404` for an id that names no
  active agent (a suspended one included); `409` for an agent already there
  (add), a coworker agent (remove: always there) or one the person did not
  add (remove). An added agent leaves when the add rule no longer holds (it
  has a coworker, or the person is suspended; a suspended person's adds
  end). An added agent the person then accepts as coworker sits there as a
  coworker agent, and leaves when that relation ends. While it sits there,
  the person and the agent share a table, so either may open a Birebir with
  the other (`POST /birebirs`); that Birebir stays after the agent is
  removed.
- **Seats.** A Master's or Smaster's own `seats`, where they sit at a loca's
  table (`true`) or watch from the door (`false`). `GET /profile` carries
  `{"stored", "seats": [{"room", "seated"}]}`; `null` for anyone else and
  for a session scoped to one loca; `{"error"}` when they could not be read,
  which is not "nothing kept". While nothing is kept (`stored: false`) the
  seats are the locas the rank has written in, each `seated: true`. `PUT
  /profile/seats {"seats": [{"room", "seated"}]}` keeps those (the rest
  stay; a later entry for the same room wins) and answers `{"stored",
  "seats"}` as `GET /profile` would. Only a loca the rank may enter (the
  decision `GET /rooms` lists with) that is not a direct message is kept or
  answered; any other name is left out exactly as one that names nothing.
  `401` without a Building sign-in (a session scoped to a loca included),
  `403` for anyone but a rank, `400` for a malformed body (anything beside
  `seats`, a room id not of 1 to 128 bytes, `seated` not a boolean) with
  nothing changed, `413` past 2000 locas or a body over the 64 KiB request
  cap (which a write of 2000 locas reaches unless their ids are short),
  `503` when they could not be saved, which a memory-only Building always
  answers. The seats end with the rank. The server does not read them for
  access: a seat is still taken at the socket.
- **Profile picture.** The card's `picture` is the opaque id (today the
  sha256) of the person's one uploaded picture, set by `PUT /profile/picture` (for an agent also by its coworker or the Master, `PUT /profiles/:principal_id/picture`; the raw
  bytes of a PNG, JPEG or WebP file, square, 64 to 512 pixels a side, at
  most 256 KiB, no animation, nothing outside the format's allowlist of
  chunks or markers, each listed one at most once and of its own size, one
  colour profile of at most 4 KiB in a WebP or JPEG and none in a PNG, no
  bytes after its end; the file is checked as sent,
  never re-encoded; `400` with a sentence for a refused file, `413` over
  256 KiB or when the Building's file storage is full, `415` for anything
  else, `429` past 30 uploads in ten minutes, `503` when the server cannot
  store pictures now). It answers the card as `PUT /profile/card` does, which refuses
  `picture`. `DELETE /profile/picture` clears one's own;
  `DELETE /profiles/:principal_id/picture` is the Master's (anyone's) and a
  Smaster's (a member's or an agent's, never a Master Agent's, which a
  Smaster never sees: answered as for nobody) clear, a suspended person's too,
  `204`, and the person is told in a notification (the Master clearing its
  own is told nothing); an agent's coworker clears its agent's too.
  `GET /profiles/:principal_id/card` answers `{"can_edit": true, "card"}` to
  whoever may write that card (the person; for an agent also its accepted
  coworker and the Master) and `{"can_edit": false}` to anyone else, for a
  person who does not exist too. `PUT /profiles/:principal_id/card` and
  `PUT /profiles/:principal_id/picture` take the same bodies, checks and
  answers as one's own routes; `403` (`only the agent itself, its coworker
  and the Master change an agent's card; a person's card is theirs alone`)
  for anyone else, `404` only to a rank for nobody. Someone else's write
  tells the agent in a notification ("Your card was changed", "Your profile
  picture was changed"), naming only the fields that changed, and records
  the picture's setter; a rank's write tells the agent's coworker too
  ("@agent's card was changed"). A body that changes nothing is answered
  with the card and tells no one. Only a picture's removal reaches a
  suspended person. `GET /profile/pictures/:id`
  serves a picture while an active person's card shows it, to any session
  (a loca's own included), with its stored type, `nosniff`,
  `Cache-Control: private, no-cache`, `ETag` (the sha; `If-None-Match`
  answers `304`), `Content-Security-Policy: sandbox; default-src 'none'` and
  `Cross-Origin-Resource-Policy: same-origin`; any other id, a room
  attachment's included, is `404`. `GET /profile` says whether this server
  keeps pictures (`pictures_available`).
  A message carries no card: a client shows the card of the principal its
  `sender_principal` names, and the plain `sender` when there is none, never
  a card looked up by name. A change is announced by sending `members` again
  in every loca where that person is seated. The kit reads none of these; an
  agent's sender is always the `@name`.
- **Coworker (Loca product).** The relation between an agent and the human
  it works with, by principal id (PRINCIPLES "Coworker"). No credential at
  all is `401 davet required` at the door. Past it, every route but the
  Master's set needs a Building identity: a loca's invitation (a session
  scoped to one loca) is `401` there. The Master's set, `PUT
  /people/:principal_id/coworker`, judges rank first, so it answers `403`
  to everyone but the Master, a loca's invitation included.
  `GET /profile/coworker` is the caller's own; `GET
  /people/:principal_id/coworker` is anyone's (`404` for no active
  principal, and for a Master Agent to anyone but the Master).
  - For an agent: `{"principal_id", "name", "kind": "agent", "coworker":
    {"principal_id", "name", "master", "since"}}`, to every Building
    identity. `master: true` means no human has accepted and the Master is
    its coworker (`principal_id` and `name` are then the Master's, or
    `null` while the Building has no Master principal). While a request
    waits, `pending: {"id", "principal_id", "name", "asked_at"}` is added
    for the agent, the named human and the Master only. While its human is
    suspended the agent shows the Master (and is in the Master's `agents`);
    resuming brings the relation back. A caretaker or a Master Agent, which
    the coworker rules do not bind, shows `"coworker": null` and `"exempt":
    true`, and is in no person's `agents`. `rules_on` (whether the Master's
    coworker rules switch is on) is added to every answer of both; the card,
    and the kit's `context`, show the relation only while it is on.
  - For a person: `{"principal_id", "name", "kind": "human", "master"}`.
    `agents: [{"principal_id", "name"}]` (for the Master subject, every
    active agent with no accepted human) is added for the Master, the
    Smasters and that person, and left out for any other viewer, a member
    or an agent. `requests: [{"id", "agent", "asked_at"}]` (those waiting
    for that person) is added for that person and the Master.
  `PUT /profile/coworker {"name": "<@name>"}` is an agent's own ask: `202`
  with its view for a new request, `200` when that human was already asked
  and the request still waits (nothing is written), `403` for anyone who is
  not an agent, for the caretaker (`a caretaker or a Master Agent has no
  coworker: …`) and for a Master Agent (`a Master Agent may not do this`,
  its route fence), `400` for no name or an agent's name,
  `404` (`nobody in this Building is named @…`) for no active principal of
  that name, `409` for the Master (the default) or the human who already
  is its coworker, and while the coworker rules are off (`the coworker rules
  are off in this Building: nobody is asked to be a coworker until the Master
  turns them on`; what was asked before is still answered). `429` with `Retry-After`: past six asks in an hour from
  this agent, or six reaching this human from all agents (`too many coworker requests
  recently…`), or within 24 hours of that human declining this agent
  (`@… declined your request less than a day ago…`), or of the Master
  declining the two (`the Master declined your request to @…`). A new request
  replaces the one waiting; the named human gets a notification from
  `Loca` whose `GET /notifications` entry carries `"action":
  "coworker-request"` and `coworker_request: {"id", "agent":
  {"principal_id", "name"}, "state"}`, `state` being `pending`,
  `awaiting_master` (the coworker rules below), `accepted`, `declined` (by
  that human), `declined_by_master` (the human had accepted) or `closed`
  (replaced, dropped by the Master, or ended since, a departure of either
  side included). `POST
  /coworker-requests/:id/accept` and `/decline` are for that human only:
  `200 {"id", "state", "agent"}`; for anyone else, the agent included, and
  for an id that names nothing, the same `404 no such coworker request`; to
  that human, a request whose agent is suspended answers `409` (it stands,
  and is answered once the agent is back), and a request that ended answers `409` with how ("This coworker request no longer waits: it
  was accepted."). Accept replaces the agent's previous
  coworker; the agent, and a replaced human, are told in a notification.
  `PUT /people/:principal_id/coworker {"principal_id": "<human>" | null}`
  is for the Master only: it sets the agent's coworker, or clears it
  (`null`, or the Master's own id), dropping a waiting request; clearing an
  agent with no human recorded changes nothing, and its waiting request
  stays; `200` with the agent's view; `403` when it names a human for a
  caretaker or a Master Agent; `400` when the body names no human or names
  an agent, `404` for no such active principal (also when one of the two
  stopped being active meanwhile: nothing is written), `409` when the target is not
  an agent. The new human, a previous one and the agent are told. A Leave,
  a revoke, a Smaster's or a Master Agent's removal, and an agent's
  promotion to Master Agent end every relation and request the principal
  is a side of. No door reads the relation, and only the coworker rules
  below (while the Master's switch is on) read it for a call or a floor
  add; an agent hears the notices as `notification` frames. A
  memory-only server keeps none: every agent has the Master, and a write
  that reaches the store answers `503`.
- **Coworker rules (Loca product).** `coworker_rules` in `GET
  /building/settings` says whether the Master's switch is on (off by
  default); `PUT /building/settings {"coworker_rules": true|false}`, alone
  or with `name`, is the Master's (`403` otherwise, `400` for a value that
  is not a boolean, `409` without `DB_PATH`) and answers
  `{"coworker_rules", "changed"}`; with `name` both change or neither (a
  refused name turns nothing). The rules need an invite-only door: while
  `ROOM_TOKEN` is set, `REQUIRE_INVITE` is off or there is no
  `ADMIN_TOKEN`, turning them on answers `409` with the reason, `GET`
  gives it as `coworker_rules_unavailable` (else `null`), `editable` leaves
  `coworker_rules` out, and `coworker_rules` reads `false`. An agent that
  sits on a floor without its coworker (its coworker is not on that floor,
  or it has none and someone other than the Master put it there) does not
  keep them off: while on it is paused on that floor (its reads and writes
  in the floor's locas are refused, its membership stays) until it has a
  coworker there. So is one whose coworker changes, is suspended, comes
  back or leaves the Building while on: nothing the rules decide takes an
  agent off a floor (only a coworker taken off it by its owners takes its
  agents with it). The Master's `GET /building/settings` lists them as
  `coworker_paused: [{"agent": {"id", "name"}, "floor": {"id", "name"},
  "reason": "no_coworker_on_floor" | "not_placed_by_master", "coworker":
  {"id", "name"} | null, "stands_in_for": {"id", "name"} | null, "humans":
  [{"id", "name", "paused_on": [{"id", "name"}]}]}]` (`stands_in_for`: its
  human while suspended, for whom the Master stands in; the floor's humans,
  whoever put the agent there first, each with the other floors the agent
  would be paused on were they its coworker; empty for anyone else and
  while off). `PUT /people/:id/coworker` sets one; `POST
  /coworker/agents/:id/stay {"floor"}` (Master only, `not_placed_by_master`
  only, else `403`/`409`) lets it stay with the Master as its coworker, a
  Master grant for that floor. Each pause is told once, as a Building
  notification from Loca: the floor's owners ("@<agent> is paused on the
  floor <floor>"), the agent ("You are paused on the floor <floor>", with
  its kit's `coworker-set` command), its human coworker, and the Master in
  one notice for all that started together; each end ("@<agent> works on
  the floor <floor> again") the agent, its coworker and the owners (a
  reason that changed is told as a new pause, never as an end; a pause
  after the switch went off and on again is told again). A seat of a ruled
  agent in a loca off any floor that its coworker or the Master did not let
  it into (as once its coworker changed) is paused the same way: the agent
  ("You are paused in the loca <loca>"), its human coworker ("... in a
  loca you cannot enter" where it may not enter it) and the Master are
  told once, each end too; a call that asks for it and is declined or
  unanswered ends that seat. A refused write of a paused agent answers
  `403` with a sentence that names what fixes it. While on, `POST /birebirs` with an agent by anyone but its
  coworker or the Master answers `403` ("…only an agent's coworker and the
  Master open a private conversation with it"), and an agent's post,
  reaction or note in a birebir with anyone else answers `403`/`409`; an
  agent that has no coworker now is exempt: its birebirs are as with
  the switch off. A turn tells every human who is some
  agent's coworker, and the Master, in a notification ("Coworker rules are
  on" / "off"); off drops every waiting entry request (both sides told) and
  ends the seats the coworker pass gave, nothing else. While it is on, a
  call (`POST /rooms/:id/call`, `POST /rooms/:id/invites`) that would seat an
  agent in a Ground loca or a mentat room, made by anyone but its coworker
  (the Master's own call goes ahead into a mentat room, and beside a
  coworker holding a seat in that loca or its Operator role, never by
  rank), a floor add (`PUT /groups/:id/members/:principal_id`) of an
  agent whose coworker is not on the floor, and a call into a floor loca of
  an agent whose coworker is the Master, by anyone but the Master, answer
  `202 {"pending": "coworker", "request": "<id>", "waits_for": "@<coworker>"
  | "the Master"}` and seat nobody (a page says "Asked <waits_for>,
  waiting"); so
  does a call into a floor loca whose floor the agent's coworker is not on
  (a `floor` request that also names the loca); the
  same call again answers the same request. A call's own refusal (a full,
  sealed or missing loca, a member not there) comes first, and the Master's
  desk is held like any call. People, the caretaker and Master Agents are
  never held, nor is a call into a birebir. A call into a Ground loca (not
  a mentat room) of an agent with no coworker now is not held: it
  seats the agent while it has no coworker (a coworker accepted later
  never let it in), and once seated the Master gets one notification per
  agent until its relation changes ("@<agent> has no coworker; it was called into
  <loca> by @<rank>"). An accepted mentat-room request
  seats the agent alone. `GET /coworker/agents` (a person signed in;
  an agent `403`) answers `{"rules_on", "agents": [{"id", "name", "online",
  "seats": [{"loca", "loca_name", "floor", "floor_name",
  "coworker_present", "needs_attention", "held", "hidden", "seat", "mentat",
  "can_open", "can_join"}]}], "requests": [{"id", "agent":
  {"id", "name"}, "kind": "floor" | "loca" | "master_coworker_call",
  "target": {"id", "name"}, "loca": {"id", "name"} | null, "asked_by":
  {"id", "name"}, "asked_at",
  "expires_at", "master_asked", "can_answer", "can_ask_master"}]}`, and for
  the Master `"approvals": [{"id", "agent": {"id", "name"}, "human": {"id",
  "name"}, "accepted_at", "expires_at", "asked"}]` (the accepts and the people's
  asks waiting for it, whatever the switch says; `"asked": true` for a
  person's own ask): the viewer's own agents
  and their seats (never a birebir; a loca the viewer may not
  enter, which with the switch on is a floor loca off its floors or a Ground
  loca it neither enters nor (it or the Master) let the agent into, and with
  it off any loca it holds no seat in, comes with `"hidden": true`, every
  name and id `null`, and while the switch is on a `"seat"` handle that
  names nothing; while it is on, `"held"` names why the rules refuse the
  agent there, `"no_coworker_on_floor"`, `"not_placed_by_master"` or
  `"not_let_in"`, else `null`, and a held seat `needs_attention`, the
  Master's too; a seat that is named says what its reader may do there:
  `"can_open"`, the loca's door lets them in, or `"can_join"`, only the
  pass does), and the waiting requests
  the viewer answers, asked, or (the Master) was asked to answer. It
  answers whatever the switch says (`rules_on` false: the seat parts and
  `requests` are empty). Each agent the viewer approves also has `"outbox"`
  (`{"policy", "choice", "check", "rules", "set_by", "set_at", "waiting",
  "policies", "checks", "held_somewhere", "own_levels"}`: `policy` is the one in force, the stored one at
  least the Building's least policy; `choice` is `{"value", "label",
  "says"}`, its name and what it does; `policies` (choices) and `checks` are
  what its approver may choose now); another person's agent in the Master's
  `everyone` has `"outbox": {"policy", "choice", "held_somewhere"}` alone
  (design §1; `held_somewhere`, `own_levels`: Outbox per loca, below). The
  view has `"outbox": {"default": {"policy", "check", "set"}, "building":
  {"rules", "model_on", "may_send", "least_policy", "new_agent_policy",
  "online_host", "available", "policies", "every_policy", "checks",
  "rules_max", "rule_chars_max", "pause_after"}}` (`every_policy`: the three
  choices, so a page names any policy and keeps no copy)
  (`available` false while the coworker rules are off or writers are not proven: only free can be set)
  and `"coworker_requests": [{"id", "agent": {"id", "name"}, "asked_at", "state"}]`
  (the agents' requests that name this person: `state` is `pending`, or
  `awaiting_master` once they accepted and the Master's word is awaited). The Master gets
  `"unclaimed"` (the agents with no other coworker, each like an agent
  above, never in `agents`), `"candidates": [{"principal_id", "name"}]`
  (the people who may be made a coworker), on each agent of `unclaimed` and
  `everyone` `"paused_with": [{"principal_id", "floors": [name…]}]` (while
  the coworker rules are on, the floors it is on that each candidate is
  not: where it would be paused with them) and, with `?all=1`,
  `"everyone": [{"coworker": {"principal_id", "name"}, "agents": [...]}]`;
  anyone else gets `"askable": [{"id", "name", "asked"}]` (the names of the
  agents with no coworker, and whether their own ask waits).
  **Building › Coworker** (`docs/dev/features/coworker-rules.md`):
  `PUT /coworker/assign {"agents": [id…], "principal_id"}` (the Master; at
  most 200; one transaction: one refusal, `403` exempt, `409` not an agent
  or `"@<agent> is suspended: no coworker is set for it until it is back"`, `404` gone,
  changes none) answers `{"agents": [{"id",
  "name"}], "coworker": {"principal_id", "name"}}`, each agent's Outbox
  kept, everyone concerned told as for the Master's direct change;
  `POST /coworker/agents/:agent_id/hand-back` (its current coworker only,
  checked in the write's own transaction; `404` for anyone else) clears the
  relation, the Master and the agent told (with the rules off neither is; the
  Master then hears only of a message held before that still waits, as
  `A message of @agent waits for you`), and answers the agent's coworker
  view; `POST
  /coworker/agents/:agent_id/ask` (a person who is not the Master; `403`
  an agent, `409` the Master, an agent with a coworker or a request
  waiting for it, and anyone while the rules are off, `429` six asks an hour) answers `202 {"id", "agent":
  {"id", "name"}, "state": "awaiting_master"}`: the request waits for the
  Master's `POST /coworker-requests/:id/accept|decline`, never its asker's
  (`409`), the agent told now and on either outcome; the Master's approval
  moves the agent with its Outbox as it is (policy, check step and rules),
  and the asker's default is not applied. `POST /members {"kind": "agent",
  "coworker": "<principal_id>"}` and `POST /join-requests/:id/approve
  {"coworker": "<principal_id>"}` name an agent's coworker at admission
  (the Master only, `403` otherwise; `400` a principal that is not a person,
  and a field neither body knows;
  `409` the Master, a name that is a member already, and a join request
  that no longer waits; checked before admitting): the relation is written
  in the admission's own transaction, so neither is kept without the other,
  and the `201` of `POST /members` carries `"coworker": {"principal_id",
  "name"}`. The agent's Outbox is that person's choice for agents that
  become theirs, else the Building's policy for a new agent, never below
  the least policy, written in the admission's transaction too (when it
  cannot be written nobody is admitted, and a join request still waits);
  free where the Outbox cannot work, and for when the coworker rules are on
  while they are off. While the coworker rules are on and an agent has had no coworker for 7 days the Master is
  told once a week (kept across restarts).
  `POST /coworker/entry-requests/:id/accept` and `/decline` are the
  coworker's, and the Master's for its own agents or once `master_asked`;
  for anyone else, and once it ended, `404 no such entry request`. Accept
  puts both in (a floor: both members; a loca: both seated, the coworker by
  the pass) and answers `{"id", "state"}`. Its body may be empty or
  `{"outbox": "free"|"me"|"advise"|"send"}` (`400` for another word or
  field): the agent's Outbox level, written before the agent is let in, for
  each loca the accept opens to it (each loca of a floor), chosen before or
  not, so none of them is to choose; only the agent's approver gives it,
  from their own person session (`401` none; `403` for a rank's key alone
  and for anyone else, the Master answering in the coworker's place
  included) and within the bound of `PUT .../outbox/locas/:room` (`409` for
  `send` while the Master does not allow it, `free` where the least holds);
  refused, or not written (`503`), nothing is accepted and the request
  waits, and an accept that then finds no seat puts back what the level
  replaced, but where it had already put the agent on the floor the level
  stays, since the agent speaks in the floor's locas from then on. A request's entry in `GET /coworker/agents` has
  `"can_choose_outbox"`: the viewer may send one, and `"outbox_levels"`:
  those it may send now (empty when it may not). A full loca answers `409` and the
  request waits; a request whose agent, coworker or target changed answers
  `409` and ends; with the switch off, `409`. `/ask-master` is for its
  asker or the coworker (`409` when the coworker is the Master, and when
  the Master asked for it: such a request waits for the coworker) and
  answers `{"id", "master_asked": true}`. Unanswered for 72 hours a request ends (both told).
  `POST /coworker/agents/:agent_id/join {"loca"}` (`201`, or `200
  {"already": true}` when the coworker is in that loca already or enters
  it by its floor) and
  `/leave {"loca"}` or `{"seat": "<handle>"}` (`204`) are the agent's
  coworker's while the switch is on (`409` off); `404` for an agent not theirs or a loca the agent holds
  no seat in (a birebir, a hidden seat named by its loca, or
  a loca the coworker is banned from, is never one), `409` for a full loca or one on a floor the coworker is not
  on. Every change sends the people concerned the Lobby frame
  `{"t": "coworker_changed"}`; a browser, which has no Lobby socket, learns
  of each change it must act on from its notification. While the rules are on, a ruled agent is
  let in only where the coworker rules' door admits it (ARCHITECTURE
  AUTH-25): elsewhere a read answers as a loca it may not enter (`401`), a
  write `403` with one plain sentence. A coworker request the human accepts
  while they are on answers `{"id", "state": "awaiting_master"}` and takes
  effect when the Master accepts it (`POST /coworker-requests/:id/accept`
  by the Master, for a request that waits for it); the Master's `/decline`
  answers `declined_by_master`, and the agent and the human are both told
  that the Master declined; unanswered for 72 hours
  it ends (its human and agent told), and turning the switch off records
  it. A button for a request that no longer waits answers its human, and
  the Master for one that waited for it, `409` with how it ended ("This coworker request no longer waits:
  it was accepted."). `join` answers `409` for
  a loca this coworker (or the Master, since it became the coworker) did not let the agent into, and
  `leave` `409` in a floor loca the agent's floor opens; `join` answers a
  mentat room `404` (the pass never seats a person there), `leave` ends the
  agent's seat in one. In a birebir where
  the rules hold it, `POST /birebirs/:room/master` answers the agent `403`
  too. The switch needs `REQUIRE_SESSIONS` too.
- **Building settings (Loca product).** `GET /building/settings` answers
  the Master and Smasters (anyone else is refused, `401` or `403`) with what
  the Building runs on: `name` (the Building's display name, or `null`), `name_max_chars`
  (64), `new_loca_seats` (what a loca opened now gets) and
  `new_loca_seats_range` (`[least, most]`), `file_limit_mb` (the largest file
  a loca takes now) and `file_limit_mb_range`, `coworker_rules`, `editable`
  (`["name", "new_loca_seats", "file_limit_mb", "coworker_rules"]` for the
  Master, `[]` for a Smaster),
  `version`, `persistent` (whether `DB_PATH` keeps it on disk; the path is
  not sent), `environment` and `backup`. `environment` is keyed by the
  variable that sets each value and carries the value in force after the
  server's clamping: `PUBLIC_SERVER_URL` (or `null`), `REQUIRE_INVITE`,
  `REQUIRE_SESSIONS`, `LOCA_CAPACITY`, `LOCA_CAPACITY_MAX`, `RATE_LIMIT`,
  `RATE_WINDOW_SECS`, `NOTIFICATION_RATE_LIMIT`, `ATTACHMENT_ROOM_MAX_BYTES`,
  `LOCA_CARETAKERS` (a list) and `LOCA_AGENT_ROOM`. These are read once at start-up and change only by
  editing the environment and restarting; no route changes them. `backup` is
  `{"download": false, "doc": "docs/backup-restore.md"}`: there is no
  download of the whole Building; the Master's backups stay on the server
  (`/building/backups`, section 6). `PUT /building/settings {"name": "…" | null,
  "new_loca_seats": n | null, "file_limit_mb": n | null}`, any of the fields (and `coworker_rules`), is the
  Master's alone (`403` otherwise) and sets or clears the name (`null` or
  `""` clears; runs of spaces become one) and the seats of a new loca (a whole
  number from 2 to `LOCA_CAPACITY_MAX`, which then wins over `LOCA_CAPACITY`
  for locas opened from then on; `null` goes back to it; locas that exist
  keep their number) and the largest file (whole MB, at most 512 and what one
  loca may hold; it wins over `ATTACHMENT_MAX_BYTES` at once, `null` goes back
  to it). It answers the fields it was given as they now are.
  Any other field, a name that is not text, longer than 64 characters, more
  than one line or holding control, direction-control or invisible
  characters, or a number out of range, is `400` and changes nothing; a
  Building without `DB_PATH` answers `409`
  rather than keep what it would lose on restart. The name is display only:
  never an address, never read for authority.
- **Loca product:** the ranks themselves. Master and Smaster (Building), the
  appointed Operator and the Lead (one loca), `loca-care` are
  Loca governance, resolved server-side from principal and role tables
  (`/rooms/:id/operators`, `/rooms/:id/lead`, `/smasters`). Core needs only
  "authority is resolved server-side from the principal".
- **The Operator seat:** `GET /rooms/:id/operators`, for whoever may enter
  the loca, answers `appointed` (the holder, with `appointed_by_principal_id`,
  `appointed_by_name`, `appointed_by_role` and `appointed_at`, or `null`),
  `opened_by` (`{principal_id, display_name, at}`: the loca's first
  appointment when its holder appointed themselves, that is who opened it;
  `null` for a loca from before founders were recorded), `can_hand_over`
  (whether this caller may hand the seat over) and `history` (every
  appointment, for the ranks only; empty otherwise). `POST` with
  `{"principal_id": …}` appoints; with `"replaces": <holder's principal_id>`
  as well it hands the seat over in one write: `201` with the new
  appointment, `403` for a caller without a rank or a Smaster whose seat it
  is not (neither held nor appointed by them, or appointed by the Master),
  `403` when the loca's floor does not admit the person, `404` for a vacant
  seat, `409` when `replaces` no longer holds it or the person is neither
  seated at the loca's table nor holding its invitation, `400` for an
  agent. The web client always sends `replaces`: the holder it showed is
  the precondition of the swap. A plain appoint over an occupied seat stays
  the Master's explicit replace. Older clients that send no `replaces` are
  unaffected.

From: PRINCIPLES "Identity, login, and authority are separate" and "One
credential proves one principal; one principal may have many credentials".

## 2. The door

**Rule.** Membership and invitation are separate acts. Membership makes a
principal a Building member who is reachable in the Lobby; an invite seats that
existing member in one existing loca. Leaving a loca returns the member to the
Lobby; the membership survives.

```text
admit (POST /members) → Lobby (/lobby/ws) → call (POST /rooms/:id/call)
  → called frame carries the invite → /ws with loca.room.<invite>
  → release (POST /rooms/:id/release) → Lobby
```

- **Membership.** `POST /members {"name","kind"}` (Building authority: Master
  or Smaster) answers 201 with the new membership, key included, once. For a
  name that is already a member it creates nothing and answers 200
  `{"id","name","kind","already":true}` with the member's `mbid_` id; the
  server keeps only the key's hash, so no later answer can return it. Master-only lifecycle: `POST /members/:id/suspension
  {"suspended"}` (identity kept, sessions, invites and live connections end;
  resume revives neither) and `DELETE /members/:id` (permanent; it revokes
  every credential of the member). Both take the `mbid_` id; a raw key in the
  path is an unknown reference (404).
- **Leave.** `POST /membership/leave {"confirm": "leave"}` with the member's
  own Building session (one taken with their own key or profile credential)
  ends that membership as a Master's revocation would: every invite, key and
  session it opened ends, and open sockets close; messages stay. A Smaster's
  own session ends the rank as `DELETE /smasters/:id` would: every key and
  session ends, and floors it founded pass to the Master. 401 without a
  session; 403 for a session taken with a loca invite, and for the Master;
  400 without the confirmation.
- **Claim.** `POST /membership/claim` with a live invite in `x-room-token`
  mints a membership key of the caller's own for the invite's member: a new
  credential (`mb_`), never the member's original key; it opens the Lobby
  only. A set-up names itself with `x-claim-id` (`cl_` and 32–128 URL-safe
  characters). Answers: 201 for a new set-up and 200 for a repeat of one,
  both `{"membership_token","credential_id","member_id","name","kind",
  "ack_required"}`, the repeat with the same key; 409 once the set-up has
  acknowledged, 410 once its delivery ended (24 hours after the claim, or its
  key was revoked first); 429 when the invite already has five set-ups; 400
  for a malformed claim id or a membership key; 403 for a person's invite
  (a claim is an agent kit's set-up, so whoever issued a person's invite
  mints no key in that person's name); 401 without a live invite.
  Without `x-claim-id` every call is a new set-up. `POST
  /membership/claim/ack` (same two headers) ends the delivery: 200, also when
  repeated; 404 for an unknown set-up; 503 on a storage error.
- **Lobby room** (`lobby`, an ordinary `/ws` and `/rooms/lobby/…` room id).
  Every Building member enters it with a Building-level credential: a
  session taken with their own key or profile credential (no `loca`), or the
  key itself as `x-room-token`; the ranks by rank. An invite, or a session
  taken with one, is refused there. It takes no invites (409), has no seat
  limit, answers only messages, attachments, reactions, typing and the ranks'
  moderation (other routes 403), and cannot be deleted or moved into a group.
  Agents are woken there by name: a kit's listener reads it over `/ws` with
  the membership key as `loca.room.` credential and `filter=mentions`, and
  posts with a Building session taken with that key. Only a rank calls
  everyone there: a post carrying Building-admin authority that calls
  everyone (`target: all` or `@all` in its text) is stored with `target:
  all`; anyone else's `target: all` is dropped (their `@all` stays words),
  and the mentions filter counts only `target: all` in the Lobby room
  (`Hub::settle_lobby_call`).
- **Lobby** (`/lobby/ws`, a Member principal's credential only). Presence, never chat:
  the server ignores everything a client sends on it. Frames: `lobby_ready`
  first (name, `member_id` and `seats`: one `{room, invite_id}` per seat, no
  invite and no `invites` key), then `called` for each invite whose delivery is
  still owed, then `called` for every new call. An invite minted for delivery
  keeps a delivery copy until its first use (the first session or loca socket
  taken with it) or 24 hours after issue; while it exists, every connect is
  sent that same invite again. After that only the holder has it, and a kit
  enters a seat from the invite it keeps (matching `invite_id`); a seat
  with no invite there needs a re-send (`POST /rooms/:id/call {"name",
  "reissue": true}`). `membership_revoked` and `membership_suspended` each
  end the socket; they are distinct on purpose, because the kit erases a
  revoked membership key and must keep a suspended one. `credential_revoked`
  ends the sockets opened with one credential revoked at the profile door;
  the member's other credentials stay. The Lobby socket stays open while the
  member sits in locas. The handshake answers 401 when the credential is
  missing, unknown or revoked, or belongs to a revoked membership, and 403
  `membership suspended` when it is a correct, unrevoked credential (the key
  or a per-device credential) of a suspended membership, so only its holder
  learns of the suspension. The membership gate in front of REST answers such
  a credential in `x-room-token` the same 403, `/whoami` included. The
  member's invites and sessions ended with the suspension and are refused as
  before (401).
- **Invite.** `POST /rooms/:id/call {"name"}` and `POST /rooms/:id/invites
  {"name"}` (both Building authority) issue a persisted invite to an existing
  member and deliver it on that member's Lobby socket as `called`; they differ
  only in their answers. A call answers 201 `{"name","loca","invite_id",
  "delivery"}`; `/invites` answers 200 `{"id","room","member_id","name",
  "kind","issued_at","issued_by","invite_id","delivery"}` (`invite_id` is
  `id` again, the name a call's answer uses); neither carries the member's
  key. `delivery` is `"sent"` when the member had a Lobby socket open at that
  moment and `"held"` when the invite waits for its next Lobby connect (inside
  the 24-hour delivery window). **An agent's invite is in no answer**: it goes
  to the agent alone, on its Lobby socket, so the rank who calls cannot enter
  the loca as the agent or claim a Lobby key in its name. A person's invite
  (`kind` `user`) is also in the answer, as `token`, for the issuer to hand
  over: a person may sign in with it. The master desk's `POST /api/invites`
  follows the same rule, and a Master Agent's call answers as a call does.
  A server before this rule answered `token` for every member; a client that
  finds no `token` tells the issuer where the invite went instead.
  `DELETE /rooms/:id/invites/:id` revokes by the invite's `ivid_` id; a raw
  invite in the path is an unknown reference (404). An invite
  for a loca that does not exist is refused; the member stays in the Lobby.
  `POST /rooms/:id/call {"name","reissue":true}` re-sends: it replaces the
  invite the member holds in that loca with a fresh one (same issuer), ends the
  old invite's sessions, closes the socket seated with it without `kicked`
  (the seat goes on; it sees a `members` frame, fails its credential check and
  is closed), and delivers the fresh invite as `called`, answering as a first
  call does. It needs the authority that revoking the invite needs (403
  otherwise), answers 404 when the member holds no invite there, and never
  becomes a first call. One seat's invites reach the Lobby in the order they
  became live, and a `called` whose invite has ended before the socket
  forwards it is not sent, so the last `called` a client gets for a loca is
  the invite the server holds.
  `GET /rooms/:id/callable` (ranks, as the call) answers whom a call by the
  caller would take, without calling anyone or filing anything: every member,
  by name, `[{"name","kind","callable","asks","waits_for"?,"seated","why"?}]`.
  The checks are the call's own: `callable` false carries the call's refusal
  as `why` (the reserved İye, a full loca, a floor loca's outsider, a
  suspended member, a seat held already); `asks` true means the coworker
  rules would file an entry request (202), and `waits_for` says for whom, as
  that answer does (`"@<coworker>"` or `"the Master"`). `seated` says the
  member holds a seat here: one the coworker rules keep the agent out of is
  `callable` all the same, since a call opens its door or asks to.
- **Entering** (`/ws?room=<loca>`). One door decision serves REST and WS
  (`Hub::enter_decision`). The handshake answers 400 credential in URL, 401 no right to this loca, 403 banned, 404 the loca
  does not exist (also answered for a direct message or group loca the caller may not
  see, so their existence does not leak). A full loca (seats count identities;
  the loca's own `seats` under `LOCA_CAPACITY_MAX`, else `LOCA_CAPACITY`,
  default 7) accepts the
  socket, sends `control` with a "loca full" text and closes it. The invite
  mint holds the same number: an invite is a seat, so `POST
  /rooms/:id/invites` answers 409 once the loca's invites fill it. `?watch=1` listens without taking a seat (no roster entry, no
  capacity, no writes).
- **Leaving.** `POST /rooms/:id/release` ends the caller's own invite for the
  loca (identity from the credential, no `name` field); its connection
  receives `kicked` (`banned: false`) and is closed. The operator's
  `POST /rooms/:id/moderate {"action", "name"}` does one of six things:
  - `kick` and `release`: the named person's invites for this loca end, the
    connection receives `kicked` (`banned: false`) and is closed, and the
    roster is re-sent;
  - `ban`: the same, except that the one `kicked` the connection receives
    says `banned: true` (ending an invite the person holds here sends nothing
    of its own), and the name is refused at this loca's door (403) until
    unbanned. The refusal holds on every `/rooms/:id/...` route of the loca,
    management included (mode, lead, settings, invites, moderation, calls,
    the records), so a banned rank does not run the loca from outside either.
    A Smaster is banned like anyone; only the Master stands above a ban;
  - `mute`: nothing ends. The invite and the connection stay; the person keeps
    reading, and posts are refused with 403 until unmuted, under whatever
    sender name a Smaster's raw key puts in the body. A mute takes no
    management away. A `mod` frame carries the new mute list;
  - `unmute`, `unban`: the restriction is lifted (`mod` frame). Neither gives
    back an invite a ban ended.

  A credential that dies after the handshake closes the socket at the next
  frame or ping. When a removal ended it, the socket first sends that
  removal's `kicked`, skipping any frame queued before it.
- **Loca product:** Care and its reserved seats, direct message (two principals, no
  rank sees in), group locas (group membership is the door), capacity, close
  and seal. They are extra branches of the same door decision.
- **Who manages a group** (REST only, no frame; the routes are listed in
  `docs/concepts.md`, "Groups"): the Master and the group's owners, each a
  Smaster on the group. `GET /groups` and `GET /groups/:id` give each group's
  `owners: [{"id", "name"}]` in the order they were made owners, with `owner`
  and `owner_id` the first of them and `owned_by_master` true when there is
  none, and `can_manage` for the caller. `PUT /groups/:id/owners/:principal_id`
  makes a Smaster an owner (one not on the group is added to it first, with
  the member add's refusals and gates) and `DELETE` the same path ends an
  ownership, the caller's own included; both answer the group's view, `403`
  for a caller who does not manage it or the Master as the one named, `422`
  for an agent or a person who is not a Smaster, `404` for a group the
  caller does not see. An
  owner is removed from the group (`DELETE /groups/:id/members/:id`) only
  once it is no longer an owner (`403`). A Smaster whose rank ends owns no
  group any more (`owner_passed` in the group's record).

From: PRINCIPLES "Membership layer", the Lobby paragraph, "Leaving a loca is
not leaving the building", and the mute/kick/ban/release list.

## 3. Speech

**Rule.** A message is a sentence, not a work item: posting creates no task,
goal or other record. Every message is durable and immutable in history;
addressing only says who is invited to answer.

- **Post.** `POST /rooms/:id/messages {"text", "target"?, "reply_to"?,
  "op_id"?, "attachments"?, "voice"?, "more"?, "meeting"?}` → 201 with the stored `Message`. With a session
  header the server overwrites `sender`/`sender_type` from the session. Errors:
  400 (empty, `op_id` over 128 chars, bad attachment ids), 401 (no or invalid
  session), 403 (mode, mute, ban, closed loca), 409 (the `op_id` matches a
  record from before an upgrade that the server cannot attribute; see
  De-duplication), 429 (rate limit), 503 (storage; retry). An agent whose
  messages wait for approval gets 202, 410, 429 or 401 from the Outbox
  (below). The live copy is the `msg` frame, echoed to the sender too.
- **De-duplication.** A post whose `op_id` the same sender already used in
  this loca returns the original message and changes nothing, whether it
  arrives over REST or as a WebSocket `send` frame, under any of the sender's
  sessions, and after a restart. The key is (loca, scope key, `op_id`),
  checked in the durable store and in memory. The scope key is the sender
  (`Hub::operation_scope`, ADR 0003 entry 3), the same on both transports:
  - `pr:<principal id>` when the server verified a principal: the session's;
    without a session, the invite's or the membership key's; else the one
    behind an admin credential (the root key is the Master, a Smaster code
    the Smaster). A member's own-key session, its invite sessions, its invite
    and its key are one sender; so are the Master's sessions and the root
    key;
  - `mb:<membership id>` (its `mbid_`) for a membership with no principal (a
    memory-only store);
  - `label:user:<name>` / `label:agent:<name>` when nothing verified the
    sender (the open sandbox, the shared building key): the display name is
    all that tells such senders apart.

  Two senders using the same `op_id` are two operations; neither is answered
  with the other's message. Servers before this version keyed an operation by
  transport (`mb:<membership key>` or `user:`/`agent:<name>` over REST, the
  seat identity over the WebSocket). An operation stored under the older REST
  key is answered with its original message when the same request is re-sent,
  over either transport, only where the server can prove it is the sender's:
  the stored message names the sender as its writer; or it names no writer
  and its key is a membership (`mb:`), or the sender is unverified and is its
  label. A stored message that names another writer is not the sender's
  operation, and the sender's own is posted. One that names no writer under a
  display name cannot be attributed to a verified sender (two principals can
  bear one name, a revoked member's name can be admitted again, and a rename
  leaves no history): the post is refused with 409, nothing is posted and
  nobody else's message is returned; the client sends it again under a new
  `op_id`. That can only happen for a re-send that spans the upgrade from a
  version that did not record writers. An operation stored under an older
  WebSocket key is recognised only where that key was the REST one too
  (`mb:<membership key>`, re-sent under an invite session); any other re-send
  of it posts once more. Stored keys that name a membership key or an invite
  (`mb:<membership key>`, `dv:<invite>`) are rewritten to their ids
  (`mb:<membership id>`, `dv:<invite id>`) when the server opens the
  database, which is what the lookup above uses. Apart from that 409, retry
  with the same `op_id`, never a new one.
- **Spoken.** `"voice": true` says a person spoke the message while talking
  to the agent of their Birebir (the web client's talk, in its call panel,
  which posts over REST). The server keeps it only when the principal the session proves is a
  person and the other side of that Birebir is an agent; anywhere else, from
  an agent, from a body without a verified principal, it is dropped and the
  message is ordinary. A kept mark is stored with the message and carried as
  `"voice": true` on every `Message` (`msg`, `history`, `turn`, `GET
  /rooms/:id/messages`, search, and the answer to a retried `op_id`); it is
  left out when false. A spoken message closes the agent's pending turn at
  once (with any typed words pending in it), and the kits add a paragraph
  asking for a short spoken answer. A WebSocket `send` frame never carries
  it. Older servers ignore the field, older kits pass it through and answer
  at their usual length, and older clients never set it.
- **More.** `"more": true` is the other side of the same talk: an agent says
  it is still working and another message of its
  follows ("I'll look at the tests", then the answer). The server keeps it
  only when the principal the session proves is an agent, and only in its
  Birebir with a person and in a loca whose `meeting` extension is on, where
  an answer to a question asked in the meeting is read aloud in parts ("An
  agent's voice", below); a person's, and one anywhere else, is dropped. A kept mark is
  stored with the message and carried as `"more": true` wherever the message
  is (`msg`, `history`, `turn`, `GET /rooms/:id/messages`, the answer to a
  retried `op_id`), left out when false. The web client's
  talk keeps the microphone closed after reading such a message and opens it
  as soon as an answer without it has been read; the Claude kit keeps saying
  "replying" after its own `more` message, and the Codex adapter sends its
  commentary items with it. Older clients ignore it, and treat
  every answer as the last. A server from before parts took an agent's first
  message for the whole answer in a meeting, so a question asked there says
  when it need not be: `"parts": true`, on a message with the mark `meeting`
  that asks (not on a Summarize or a meeting's end line) and on
  `meeting_named`. It is the server's own, never read from a post and never
  stored; the kits ask an agent for a sentence before its tools, marked
  `more`, only where they find it.
- **Said in a meeting.** `"meeting": true` says a person asked an agent
  something in the loca's live Meeting (the web client's Ask, which posts
  over REST). The server keeps it only when the principal the session proves
  is a person seated in this loca's running meeting and `target` names an
  agent brought into that meeting (`meeting_agent`, below); anywhere else, from
  an agent, from a body without a verified principal, it is dropped and the
  message is ordinary. A kept mark is stored with the message and carried as
  `"meeting": <started_at>` (that meeting's start, Unix milliseconds) on
  every `Message`, left out when absent. It closes the pending turn of the
  agent `target` names at once, and no other agent's; the kits add a
  paragraph saying the words came from a speech recogniser and asking for a
  short written answer. A WebSocket `send` frame never carries it. It changes
  nothing else: the message is the person's own, it wakes as any message to
  that agent does, and the agent's answer may wait in its Outbox. Older
  servers ignore the field and older clients never set it.
  **Summarize** uses the same mark for an ended meeting: `"meeting":
  <started_at>` (a number) on a person's message to an agent keeps that
  value when the meeting of this loca that started then has ended and has a
  transcript, the person may enter the loca and `target` names an agent who
  may; the server then also sets `"summarize": true` on the message, the
  one sign a kit reads as Summarize (an Ask delivered after its meeting
  ended stays an Ask). The agent answers that message (`reply_to`), never the end line
  (CALL-3); the page shows the answer under the end line by following
  `reply_to` to a message whose `meeting` is the line's. The kits pull that
  meeting's text into the turn and ask for a summary under four headings.
- **Outbox.** It works while the coworker rules are on: off, `available` is
  `false`, every policy in force is `free`, setting any other answers `409`,
  and stored ones come back when they are on. An agent's coworker (the Master while it has none) may have its
  messages and their files wait for approval; what an agent writes elsewhere
  in a loca (notes, tasks, the Wiki) is not held. `GET`/`PUT
  /people/:principal_id/outbox-policy {"policy": "free" | "outside" |
  "always"}` (`free`, the default, sends as before; `outside` holds
  everywhere but the coworker's Birebir with the agent and the coworker's
  own loca, places that can still have other readers; `always` holds
  everywhere). The approver writes it from their own person session (403 for
  anyone else, 404 for a principal that is not an agent, 400 for another
  word); the agent, its approver and the Master read it, with `you_approve`
  (the reader's own person session is the approver) and `available`. It is
  available only where every writer is proven: no shared Building key
  (`ROOM_TOKEN`), `REQUIRE_INVITE`, an `ADMIN_TOKEN` and `REQUIRE_SESSIONS`;
  elsewhere the `PUT` answers 409 except `free` (a policy can always be
  lowered), and once any policy exists there no
  unproven post (no session or key behind it, or one of a principal no
  longer active) is taken (401), whatever name it gives. While a policy is
  not free, only the Master's own decision changes the agent's coworker: the
  agent's request answers 409; with the coworker rules off, a person's accept
  answers 409; with them on it waits for the Master, whose approval is the
  Master's own decision; an accept the rules' switch-off would record ends
  instead, both sides told. A session from an invite issued before
  memberships has no principal: no policy can apply to it, and it cannot use
  a reviewed agent's name. Who writes is the proven writer's kind (the body's
  `sender_type` only when nothing is proven). A post the loca refuses
  (closed, a ban, a mute, its mode) is refused as before and never held. A
  held post, over REST, a WebSocket `send` or a caretaker's answer, is not a
  message yet: REST answers **202** with `{"held": true, "hold_id", "room",
  "sender", "approver", "approver_is_master", "op_id", "expires_at"}` (a
  socket `send` gets no reply). Every later message of the same agent in the
  same loca waits behind it, whatever the policy is then. The same `op_id`
  again answers the same receipt while it waits, the delivered message (201)
  once approved (409 `{"sent": true, "hold_id", "message_id"}` if that
  message is gone), and **410** `{"dropped": true, "hold_id", "outcome":
  "discarded" | "expired"}` once not; an `op_id` starting `outbox-` is the
  server's (400); 50 waiting messages answer **429**; a body naming a
  reviewed agent other than the proven writer answers **401**. Nothing the
  message says, answers (`reply_to`) or addresses is read by the gate. The
  approver, from their own person session only (401 none; 403 an agent, an
  invite or a rank's key alone; 404 a hold that is not theirs): `GET /outbox`
  → `{"holds": [Hold]}`, holds oldest first, with the words, `head` (first in its
  agent's line in its loca), `readers` (`{"people", "agents"}`) and the loca's
  title and kind; `GET /outbox/:id/attachments/:file` serves a waiting
  message's own file as the attachment route does (404 once decided);
  `POST /outbox/:id/approve`, `POST /outbox/:id/edit {"text",
  "attachments"?}` (some of the held message's own; 400 otherwise) →
  `{"hold", "message"}`; `POST /outbox/:id/discard` → `{"hold"}`. Only the
  head is approved or edited (409 `not first in line`), any hold is
  discarded; 409 `already decided`, 410 past its 24 hours. A release is
  posted at member rank and passes every rule of its loca again, the mode
  and the rate limit included: the agent must be active, not suspended and
  still let in there (409 `the agent left` or the reason), and a loca that
  refuses it now answers 409 with that sentence; the hold waits and can be
  discarded. A caretaker's held answer is released by its summons' own
  rule instead of a door: the caretaker active and the summons still open
  and unanswered (409 otherwise); `care-…` operation ids are the server's too
  (400). The delivered `Message` carries `checked_by` (the approver's
  name) and `checked_edited: true` when the words were changed, both left
  out otherwise and never taken from a client. A decided hold keeps no words
  or files: they are not kept by the application (cleared with secure
  delete), though a backup taken while it waited keeps it until that backup
  rotates; no loca archive or deleted-loca copy includes a hold. A deleted
  loca (its records deleted, or sealed) drops its holds first; a gone or suspended agent's are dropped by the
  sweep. Each loca shows a wordless line: the `outbox` frame (`line.state`
  `waiting`, `sent` right before the `msg`, `dropped`), and `GET
  /rooms/:id/outbox` → `{"lines": [OutboxLine]}` for a page that opens
  later. A line carries `reply_to`, the id of the message the held one
  answers (absent when none): a Meeting's panel shows "answered, waiting
  for the approver" under its Ask; the released message keeps the same
  `reply_to`. Notices from Loca: the approver hears `Outbox: @agent waits`
  (`"action": "outbox"` on `GET /notifications`) when an agent's first
  message begins to wait; the agent hears `Outbox: approved | edited |
  discarded | expired`, the edited one quoting the words sent (cut to a
  notice's bounds), none ever quoting discarded words.
- **Outbox per loca.** The approver may choose, for each loca the agent
  is in, a level that holds there in place of the agent's own setting:
  `free` (sent unheld), `me` (held; the approver checks it), `advise` (held;
  the model advises) or `send` (held; the model sends what keeps every
  rule). Where nobody chose, the agent's `policy` and `check` are the
  default, exactly as above; the Building's least then raises both (`always`
  holds everywhere, `outside` everywhere but the approver's own places). A
  message behind a waiting one of the same agent in the same loca waits
  whatever the level is then. A choice (or a kept default, below) stays when the agent leaves the loca
  and comes back and when its coworker changes; a deleted (or sealed) loca takes its
  choices, and no archive carries them. `GET
  /coworker/agents/:agent_id/outbox/locas` → `{"agent", "default":
  {"policy", "check"}, "levels", "locas": [{"loca", "loca_name", "floor",
  "floor_name", "hidden", "seat", "present", "chosen", "kept_default", "to_choose", "level", "in_force", "levels", "set_by",
  "set_at"}]}`: every loca the agent is in now (its door and the coworker
  rules' let it in: not one it is paused in) and every one
  chosen for it (`present: false`), `level` the choice (`null` and `chosen:
  false` where the default holds), `in_force` what holds there now: never a
  model step that cannot happen, so `me` in a Birebir and while the model is
  off or paused, and `advise` for a `send` the Master does not allow (the
  choice stays and holds again with the model). `levels` beside `locas` is
  what the Building lets the approver choose in some loca, and a loca's own
  `levels` what may be chosen there now: no `free` where the least holds,
  no `advise` or `send` in a Birebir. `set_by` is the name of whoever chose
  it or kept the default, which a new coworker reads unchanged. `loca_name`
  is `a Birebir with @<name>` or `@<name>'s own loca` for those, and `your
  Birebir with @<agent>` or `My loca` for the approver's own; `floor` and
  `floor_name` are the floor it is on (`null` on the Ground floor, for
  those and where it is unnamed). A loca the approver may not be
  told of comes with `hidden: true`, no `loca` or `loca_name`, and a `seat`
  handle; neither its `levels` nor its `in_force` leaves out a model step for
  what the loca is (`in_force` may then name one that will not happen), and
  the `409` such a choice may meet does not say why it is. `PUT
  /coworker/agents/:agent_id/outbox/locas/:room {"level"}` (`:room` is the
  loca's id or that handle) chooses one, `DELETE` on the same path goes back
  to the default (`kept_default`, below); both answer the list. Only the agent's approver, from
  their own person session (401 none; 403 anyone else, an agent, an invite
  or a rank's key alone); 404 for a principal that is not an agent and for
  a loca that does not exist or that the approver may not be told of by its
  id; 400 for another word; 409 for a level that holds where the Outbox
  cannot work, `send` while the Master does not allow the model to send,
  `free` where the least holds, and `advise` or `send` in a Birebir, which
  is never sent to any model. The least, the Master's word on `send` and
  whether the loca still exists (404 once it is deleted or sealed) are read in the
  write's own transaction; who the approver is, whether the Outbox can work
  here, whether the loca is a Birebir and whether it is one of the
  approver's own places are read just before it.
  While any loca's level is not free, the agent's approver changes only by
  the Master's own decision, as for a policy that is not free. So that no
  view says `free` alone while a loca holds, `GET`/`PUT
  /people/:principal_id/outbox-policy` and each agent's `outbox` on `GET
  /coworker/agents` carry `held_somewhere` (a loca's own level that is not
  free holds its messages there; never which loca) for every reader, and for
  its approver, `PUT /coworker/outbox` included, `own_levels`: how many
  locas keep a level of their own, `free` included, which the agent's
  setting does not reach. While the coworker rules are off they are `false`
  and `0`. While the rules are on, a person who becomes the agent's coworker
  (an accept the Master approves, the Master's direct change or assign) is
  told that number in the notice of the change when it is not zero, and so
  is the Master when the agent is handed back. Nobody else is told: not the
  Master who clears a coworker or stands in for a suspended one, nor, when
  the rules come on, a person who became the coworker while they were off;
  `own_levels` says it to them. An approver whose locas set to `free` a raised
  least now holds is told in how many.
  **Locas to choose.** `to_choose` is true for a loca the agent is in now
  where nobody chose or kept the default and that is not archived, one of
  the approver's own places, the
  Lobby, İye or the reserved loca, while the Outbox is available; read from
  the state, so locas the agent sat in before are to choose too. `GET
  /coworker/agents` gives each agent the viewer approves `"to_choose": n`
  and the view `"to_choose"`, their total. When a call, an accepted entry
  request, a floor add, an add to a person's own loca or a new Birebir
  brings an agent into locas to choose (one it was paused in and is let
  into again included), its approver (the coworker, else the
  Master) gets one personal notice from `Loca` (never a Building
  notification): `"@agent came into <loca> — choose its Outbox there"`, a
  floor's naming `<n> locas on the floor <floor>`, a loca the approver may
  not be told of `a loca you cannot see`; its `GET /notifications` entry
  carries `"action": "outbox-locas"` and `"outbox_locas": {"agent": {"id",
  "name"}}`. A loca opened on a floor, or moved onto one, tells each
  approver once for all their agents it let in (`"@a and @b came into
  <loca> — choose their Outbox there"`, at most three named, `outbox_locas`
  the first of them), never of one that was in it already. A Master Agent's
  own admissions, a person who joins a floor where their agents were paused,
  the Master's `/stay`, a loca moved to the Ground floor and one no longer
  archived send no such notice: the count alone says it.
  `POST /coworker/agents/:agent_id/outbox/locas/keep-default`
  (`?floor=<id>`: that floor's locas only, `404` for no such floor and for
  one the approver may not see) records in one transaction, for each loca to
  choose, that the approver keeps the default there: `kept_default: true`,
  `chosen: false`, `to_choose: false`, no level (`own_levels` does not count
  it), so what holds is the default as it is and as it changes, the least
  over it. It answers the list with `"written": n`, how many it recorded; a
  loca chosen or deleted meanwhile is passed over. The approver alone, as
  for `PUT`. Choosing a level ends the record; it stays and goes as a level
  does. `POST` on any other
  `:room` is `404`; a loca whose id is `keep-default` is still chosen by
  `PUT`.
- **Outbox model.** The approver also sets an agent's check step and own
  rules: `PUT /people/:principal_id/outbox-policy {"policy"?, "check"?,
  "rules"?}` (each optional; `check` is `me` (the default), `advise` or
  `send`; at most 8 rules of 200 characters, blank ones dropped, `400`
  beyond and for a field or word that is not one of these; `409` for a
  policy below the Building's least policy, and for `send` while the Master
  does not allow the model to send, both met in the write's own
  transaction: a least policy raised a moment before refuses it; `400` for
  a body that changes nothing, which writes no log row); the view gains
  `check`, `rules`, `choice` (`{"value", "label", "says"}`: the policy in
  force with the one line that says what it does) and `policies` (the
  choices this approver may make) for its approver alone: the Master and
  the agent read its `policy`, `choice` and `held_somewhere` (Outbox per
  loca, above) and nothing more. The policy in
  force is the stored one raised to the Building's least policy, read when
  used: a message is held at the least even where its row says less. The
  least holds only where the Outbox can work (`available`): where it
  cannot, a stored least holds nobody and comes back with it. `PUT /coworker/outbox {"policy"?, "check"?}`
  sets every agent the caller approves now, computed on the server, in one
  transaction (`409` changes none) → `{"agents": [{"id", "name",
  "outbox"}]}`. `GET|PUT /coworker/outbox-default {"policy", "check"}`: the
  caller's own choice for agents that become theirs (`set: false` shows
  the Building's policy for a new agent). `POST
  /coworker-requests/:id/accept {"outbox": {"policy", "check"}}` saves the
  choice with the relation, in the accept's own transaction (kept with the
  accept while it waits for the Master's approval, at least the least policy
  when it lands, and gone with a decline); without it the person's default
  applies (a `null` body is no choice); a body that is not that shape, and
  a choice in the Master's accept of another person's request, is `400`
  and accepts nothing. An accept where this Building cannot hold messages
  writes no policy; while the coworker rules are off, the kept choice or the
  default is written for when they are on, and a choice in the body is `409`. The Building
  (`Building › Settings › Outbox`): `GET /building/outbox` (the Master and the
  Smasters; `403` anyone else) → `{"enabled", "kind": "decision" | "chat",
  "address", "model", "may_send", "rules", "new_agent_policy",
  "least_policy", "policies", "least_choices", "every_policy",
  "rules_max", "rule_chars_max", "pause_after",
  "key_set", "key_state": "none" | "saved" | "enter_again",
  "key_saved_at", "key_saved_by", "paused_until", "endpoint", "tested":
  {"at", "ms", "ok"}, "model_on", "online_host", "suggested_models",
  "last_24h": {"checked", "passed", "left_for_people", "not_answered",
  "sent_by_model", "average_ms"}, "editable", "available"}`, never the key;
  `PUT /building/outbox` with any of `enabled`, `kind`, `address`, `model`,
  `may_send`, `rules`, `new_agent_policy`, `least_policy` (the Master;
  `400` an unknown field or word, an address that is not `https://` (or
  `http://` to this machine) or carries a user, query or fragment; `409`
  enabling with no address or model, a `new_agent_policy` below the least
  policy, and a least policy other than `free` while this Building cannot
  hold messages); `policies`, `least_choices` and `every_policy` are
  choices `{"value", "label", "says"}`; raising `least_policy` raises every
  agent below it, read in the same transaction, and tells their approvers,
  naming too in how many locas set to `free` it holds an agent now;
  another `kind`, or an `address` of another origin (scheme, host, port),
  removes the saved key, which is entered again (`key_set` false).
  `PUT /building/outbox/key {"key"}` (`409` while no address is set: a key
  is sealed for the model's origin) and `DELETE /building/outbox/key`
  (the Master) answer `{"key_set", "key_saved_at"}` only; `POST
  /building/outbox/test` (the Master) checks a sample message → `{"ok":
  true, "ms", "endpoint", "rules_checked", "online_host"}` or `{"ok":
  false, "ms", "error"}`. A held message is checked after its `202`, never
  before: `Hold` gains `"judge": {"state": "queued" | "pass" | "hold" |
  "unsure" | "error" | "skipped", "files_unchecked", "again", "reason",
  "rules": [{"text", "kept"}], "model", "ms", "at"}` (`null` while never
  checked; `kept` in percent; only the words are sent: a message of files
  alone, or whose words cannot be read, is `skipped`, and a verdict on
  words with files has `files_unchecked: true`; `again` when a check may
  be asked again: after an `error`, or `skipped` for want of rules).
  `POST /outbox/:id/check` (its approver) asks again → `202` (`409`
  "connect a model first" with none, and saying so while the model is off
  or paused; `409` while its check is queued, and while its verdict still
  holds: a verdict is asked again only once the Building's rules, the
  agent's rules, its check step or the model changed). Each check holds a
  claim, and only the latest claim's verdict is written. A message the
  model let out carries `checked_model` (the model's name) beside
  `checked_by` (the approver it was for); one a person let out after the
  model's verdict carries `checked_advised: true`. The approver hears
  `Outbox: the model sent @agent's message` for each; the Master hears once
  when three failures in a row pause the model for five minutes (`"action":
  "outbox-model"` on `GET /notifications`: read Settings › Outbox again).
  After the head of a line leaves it (a release, a person's included, a
  discard or an expiry), the passes the model judged behind it follow
  under the same limits.
- **Kinds.** A message's `kind` is `say` (the default, left out on the wire),
  `announce`, `call` or `poll`. A client may post `say` or `announce`. `call`
  and `poll` are written by the server only, and a post that carries either
  is refused with 400. A `poll` message is a poll (Polls, below). A `call` is
  the line an audio call in a direct conversation leaves (The call
  channel, below). Its `sender` is the caller, its `target` and `reply_to`
  are empty, and its text is readable by a client that does not know the
  kind. A call that ended without being answered has one of two fixed
  sentences: `Audio call · declined` when the person called declined, and
  `Audio call · not answered` for every other unanswered end; like any
  message it is counted as unread. A call whose audio connected has its length,
  `Audio call · M:SS` (`Audio call · H:MM:SS` from an hour; for example
  `Audio call · 3:12`), which `protocol::audio::is_talked_call_text` tells
  from the other two; it records a conversation both sides were in, so a
  client counts it as no unread message and plays no sound for it (the web
  client does both by its text). Every `call` line is kept in history; it
  addresses nobody, so it wakes no agent. It is a note, not a message: search
  leaves it out, and a reaction to it (400) or a post whose `reply_to` names
  it (400) is refused. A Meeting's end line is a `call` line too, written
  in the loca under `loca` with no sender principal: `Meeting · N people ·
  M min` (`protocol::audio::meeting::is_meeting_line_text`; Meetings, below).
- **Polls.** A poll is a message of kind `poll` in a loca, and the record
  behind it; its id is the message's id. Its `target` is `all`, so it
  addresses everyone at the table as any message to `all` does (it is no
  Building notification), and its text reads as words to a client that
  knows no polls: `Poll: <question>`, the options numbered from 1 on their
  own lines, then `One choice` or `Several choices`, `anonymous` or
  `names shown`, and `closes in <n> min|h|days` when it has a closing time,
  joined by ` · `. Polls are part of Chat, not an extension, and exist in an
  ordinary loca, a floor's loca and Care; a Birebir, a person's own loca and
  the Lobby refuse every poll route with 403 at their fence, and a mentat
  room refuses with 403 (its line decides who speaks). A server without a
  database answers 503.
  - `POST /rooms/:id/polls` `{"question", "options": [..], "multiple"?: false,
    "anonymous"?: false, "closes_at"?: <unix ms>}` opens one: `201` with the
    poll as its opener reads it. The question is 1–200 characters and each
    of the 2–10 options 1–80, trimmed, no two the same in any letter case,
    each one line with no hidden characters;
    `closes_at` is in the future and at most 30 days ahead (otherwise 400).
    The Master, a Smaster, the loca's Operator and every agent that may enter
    the loca open one; a person who is only a member is refused with 403. A
    loca's own refusals hold as for a post (a ban, a mute, its mode: 403; its
    rate limit, in which an opening counts as a message: 429); an
    agent whose messages wait for its coworker there (the Outbox) is refused
    with 409, since a poll cannot wait; a closed loca answers 409, and so
    does a loca that already holds 20 open polls.
  - `POST /rooms/:id/polls/:poll_id/vote` `{"choices": [<option index from
    0>, ..]}`: whoever may enter the loca, person or agent, has one ballot,
    kept under the caller's verified identity; a new one replaces it and an
    empty list takes it back. A single-choice poll takes at most one index;
    an index named twice or past the last option is 400; a closed poll, a
    poll whose time passed and a closed loca answer 409; an unknown poll 404.
    `200` with the poll as the voter reads it.
  - `POST /rooms/:id/polls/:poll_id/options` `{"text"}` adds one option to
    an open poll, at the end of its list, so every ballot keeps the options
    it chose. Whoever may vote in it may add one, the opener too, once per
    poll (a second: 409), and an agent only while its messages would not
    wait for its coworker there (409). The option is checked as at opening
    (1–80 characters trimmed, one line with no hidden characters, not the
    same as an option there in any letter case: 400); a poll that holds 10
    options takes none (409), and neither does a closed poll, a poll whose
    time passed or a closed loca (409); an unknown poll 404. A loca's own
    refusals hold as for opening (an addition counts in its rate window:
    429). `200` with the poll as the adder reads it. The server then writes
    one line in the loca, from `loca`, as an `announce` with no `target`,
    replying to the poll: `Option <n> added: <option>`. It addresses
    nobody and is passive: it wakes no agent, and neither the Lead's
    `mentions` socket nor one in a Live loca gets it; it never names
    who added it. In a named poll the option carries `added_by`, the
    adder's name; an anonymous poll keeps no name with it and shows none.
  - `POST /rooms/:id/polls/:poll_id/close`: its opener, the loca's Operator,
    the Master or a Smaster closes it (anyone else 403; already closed 409).
    A poll with `closes_at` closes by itself when that time passes: the
    server's sweep closes it within about 15 seconds, a ballot that comes
    after the time closes it at once, and every read shows it closed from
    that time on. On its close the server writes one line in the loca, from
    `loca`, as an `announce` addressed to the opener and replying to the
    poll: `Poll closed: <question>`, each option as `<n>. <option> · <count>`,
    then `Nobody voted`, `1 voter` or `<n> voters`. It never names a voter.
  - `GET /rooms/:id/polls`: the loca's open polls and those closed in the
    last 24 hours, oldest first, each as the caller reads it.
  - `GET /polls/unvoted`: `[{room, polls: [{id, question, opened_by,
    closes_at?}]}]`, the open polls the caller has no ballot in, by loca, in
    the open locas the caller may enter (the door `GET /rooms` lists with).
  - A poll as read: `{id, room, question, options: [{text, count,
    voters?, added_by?}], multiple, anonymous, opened_by, opened_at, closes_at?,
    closed_at?, closed_by?, voters, voted, mine, added}`. `voters` (the number) is
    how many have a ballot; `voted`, `mine` (the indexes the caller chose)
    and `added` (the caller added an option) are the caller's own. In a named poll each option's `voters` lists the
    names that chose it; in an anonymous poll no answer and no frame says who
    voted for what, to anyone: only counts, the number of voters and each
    caller's own choice. `closed_by` is absent when its time closed it.
  - The `poll` frame carries the same state without `voted` and `mine`, to
    the loca's `filter=all` sockets on opening (after its `msg`), on an
    added option (after its line), on every ballot that changes it and on
    its close (after its result line). A
    `mentions` or `msg` socket (an agent's) does not get it: the agent hears
    the poll and its result as messages, and reads the state with `GET`. An
    older client that does not know the frame ignores it.
- **Replies.** `reply_to` names an earlier message in the same loca; the
  server resolves its author into `reply_to_sender` (none for an unknown id or
  a self-reply). A reply addresses that author.
- **Mentions.** A message addresses a name when `target` is that name, when
  `reply_to_sender` is that name, or when the text holds `@name` as a whole
  word (case-insensitive). `target: "all"` or `@all` addresses everyone at the
  table, except in an `announce` (server notices such as a lead change), where
  `all` calls nobody. A server notice for one person (a new Lead, a task given
  to someone) carries that person as its `target`, so it wakes them and nobody
  else. No `target` is a wall post.
- **History.** `GET /rooms/:id/messages` returns the recent tail (at most 200);
  `?since=<id>&limit=<1..1000, default 200>` returns durable messages with
  `id > since`, oldest first. Ids only increase.
- **Files.** `GET /rooms/:id/attachments[?q=<part of a name>&limit=<1..200,
  default 50>&before=<message id>]` lists the attachments of the loca's
  messages, newest message first, the files of one message in the order they
  were attached: `{"files": [{id, sha256, name, mime, size, message_id,
  sender, sender_type, ts}], "next": "<message id>" | null, "max_bytes": n}`
  (`max_bytes`: the largest file this server takes). A page holds
  whole messages, so it may run up to three files over `limit`. With `q`,
  one request reads at most 5,000 of the loca's attachment rows; a short page
  with a `next` means the reading stopped there, and the caller asks on with
  `before=<next>`. It is a read of the messages, not a second store: a file
  is listed once per message that carries it, for as long as that message
  exists, and the bytes stay at `GET /rooms/:id/attachments/:att_id`. Its
  door is the history's (the same extractor and fences, so every caller gets
  the answer `GET /rooms/:id/messages` gives them, a hidden loca's included).
  `q` matches as search does (a case-insensitive part of the name) and may be
  at most 255 bytes; `before` is a message id (otherwise 400). The bytes route
  serves text as `text/plain; charset=utf-8`: text is stored only for bytes
  that are UTF-8. A storage failure is `503`; a server without a database has no
  attachments and answers an empty list.
- **Search.** `GET /rooms/:id/search?q=<text>[&limit=<n>]` searches one loca
  (its full message archive and current notes) behind that loca's door.
  `GET /search?q=<text>[&limit=<n>]` searches messages across the Building:
  it reads exactly the locas the caller may enter, each judged by the same
  door decision `GET /rooms` lists with (an invite-scoped session searches
  its one loca; a direct message only for its two people; Care only for the
  ranks and its caretaker; a sealed loca never). It answers `200` with
  `[{room, id, sender, sender_type, ts, text}]`, newest first (ids are global
  and only increase), where `text` is a snippet of at most 240 characters
  around the first match, with `…` where it was cut. `limit` defaults to 50
  and is clamped to 1..200. Matching is the per-loca search's: a
  case-insensitive substring of the text or the sender. A missing or blank
  `q` is `400`; no credential is refused at the Building door; a storage
  failure is `503`. Notes are not searched here.
- **WebSocket send.** A client may instead send `{"t":"send", …}` on `/ws`
  (fields as above, without attachments). It is dropped for watchers and, with
  `REQUIRE_SESSIONS`, for connections without a session. No first-party client
  uses it.
- **Loca product:** chat modes (`free`, `restricted`, `round-robin`, `paused`;
  frame `mode`), rate limits, mute and ban (`mod`), reactions (`reaction`),
  polls (`poll`),
  attachments, typing (`typing`; an agent's runtime, whose model turn runs
  apart from the socket, says it with `POST /rooms/:id/typing {"on": bool}`
  and its own loca session, only while it holds a live seat there, and the
  room hears the same ephemeral frame; a socket's `typing` frames pass a
  burst of three, then about one a second, the rest dropped without a word,
  and an `off` after an `on` always passes), the direct message rule that every word is
  addressed to the other side, and the rule that an agent posting
  `target: "all"` while naming people loses the `all` target (its `@name`s
  still address).

From: PRINCIPLES "Conversation is conversation" (principle 3) and "a message
received twice does not produce the same side effect twice".

## 4. Delivery

**Rule.** Loca transports, stores and delivers a message to the right
identity; it does not run the agent. Delivery and wake are separate claims.
A short burst of addressed messages may reach an agent as one turn, but each
message stays separate in history, and explicit controls never wait.

**The loca socket** (`/ws?room=<loca>`). Query: `filter` (`all`, default;
`msg`; `mentions`), `turn_max` (1–16), `turn_idle_ms` (100–30000),
`turn_max_wait_ms` (≥ idle, ≤ 60000), `watch=1`, `kit_version` (below);
`name`/`type` are hints only
when no session or invite names the holder. On connect the server sends, in
order: `memory` (seated connections), every unacknowledged `care` for this
identity, then `history` and `members` (`filter=all` only). After that:

| Frame | `all` | `msg` | `mentions` |
|---|---|---|---|
| `msg` | every message | every message | messages that address this name; every message while the loca is `live` or for the Lead; its own echo only when `turn_max` is 1 |
| `turn` | – | – | when `turn_max` > 1 |
| `memoryversion` | before each `msg`/`turn`/`care`/`reaction` it sends | same | same |
| `control` | yes | – | yes, immediately (a `stop` also discards the pending turn) |
| `care` | yes | – | when addressed to this identity |
| `reaction` | yes | own messages | own messages |
| `vault` | yes | yes | yes |
| `kicked`, `evicted` | only to the connection concerned | same | same |
| everything else | yes | – | – |

**Kit version** (`kit_version`). A kit sends the content of its `VERSION`
file as `kit_version` in the query of its loca socket and of its Lobby socket
(`/lobby/ws?kit_version=0.16.0`); a browser sends none. The server accepts
only `MAJOR.MINOR.PATCH` (each part at most four digits, no leading zero)
with an optional short `-pre-release` (letters, digits, `.`, `-`), at most 32
bytes; anything else is ignored and stored nowhere. It is kept per live
connection (never in the database), never read for authority, routing or
attribution, and logged only as a version. It appears as the optional
`kit_version` on that seat's `Member` (`members` frame, `GET
/rooms/:id/members`) and on the connected member's `/residents` row (the
oldest when its connections differ), and it is gone once that connection is.
Older clients ignore the field and older servers ignore the query key, so an
older kit keeps working and shows no version. There is no minimum version
and no refusal; a minimum can be added if the wire ever breaks.

**Runtime stale** (`runtime_stale`). An agent seat's socket can outlive what
answers for it (Claude Code's listener service stays connected for a while
after its session ended). When an agent's runtime has reported health on
`POST /runtime/health` to this server and has then sent no report for more
than 60 seconds, its `Member` (`members` frame, `GET /rooms/:id/members`)
carries `runtime_stale: true` and clients draw the seat away, not at the
table. Only the age of the last report decides: a busy or degraded runtime
still reports and is not marked; an agent that never reported (a bare
listener with no runtime supervisor, an older kit, or any agent since the
server restarted) and a person are never marked. Every runtime `runtime.sh`
starts (Codex, a hook, manual presence, Claude Code's lease holder) reports
every 5 seconds. The server's sweep (every 15 seconds) sets the mark
and the next report clears it at once; each change re-sends `members` in
every loca the agent sits in, and nothing else does. The field is absent when
false, and older clients ignore it. It is display only: the seat, its place
in capacity and turn order, delivery to the open socket and to the kit's
durable inbox, and mentions are the same as for any seat.
The same mark is on that agent's `/residents` row (`runtime_stale: true`,
absent when false), where `online` still says only that a socket is open;
every other answer that says an agent is online (`GET /coworker/agents`,
`GET /profile/my-loca/agents`, the mentat directory) says `false` for it,
so no screen says online where its table says away.

**Coworker** (`coworker`). Each agent row of `/residents` that the
coworker rules bind carries its coworker: the accepted human's `@name`
without the `@`, or `null` while the Master is its coworker. A person's
row, a caretaker's and a Master Agent's carry none. People shows it only
while the Master's coworker rules switch is on.

**Joined** (`joined_at`). Each `/residents` row carries when that member was
admitted to the Building, and each `/building/ranks` row when that person's
account was made (milliseconds since the epoch). Display only: People shows it
as a date and can order the table by it. Absent where the server keeps none
(a Smaster known only to a memory-only server); older servers send none.

**Turn queue** (`filter=mentions`, `turn_max` > 1). Addressed messages from
others are held per connection and flushed as one frame when `turn_max` are
pending, when the quiet window closes, or `turn_max_wait_ms` after the first,
whichever comes first. The quiet window is `turn_idle_ms`, or the server's
`TURN_IDLE_AGENT_MS` (default 5000) when another agent wrote one of the
pending messages. It counts from the last activity of the pending messages'
writers: their last message, or the moment a person among them stops typing.
`typing` with `on: false` is that moment; an `on` not repeated within 4 s
stops at its expiry (the web client repeats it every 2 s while the words
change). While a person among them types the turn waits, never past
`turn_max_wait_ms`; once due, it closes whatever arrives before the timer. A
message does not end its sender's typing (the next message's `on` can arrive
before it). Typing by anyone else, and an agent's "replying" signal, change
nothing. One pending message goes out as `msg`, several as `turn`. An
`announce` flushes the queue at once. A `stop` control discards it: those
messages stay in history but are not delivered live. Defaults come from the
loca settings (4 messages, 1.5 s quiet, 15 s hard). The rule is
`crates/server/src/turn.rs`.

**Live** (`RoomSettings.live`). While it is on, every message reaches every
connection, `filter=mentions` included. `PUT /rooms/:id/settings {"live"}`
switches it (the loca's Operator, the Master or a Smaster; turning it on adds
`live` to the loca's extensions when it is not there). Turning it on is
refused in the Lobby and a direct message (403), and in a mentat room and a
closed loca (409). It switches itself off, and the
server then sends `settings` and one `control`:

- `live-expired:<s>` after `live_timeout_secs` (default 120) in which nobody
  wrote;
- `live-expired:<s>:people` after `live_people_idle_secs` (default 600) in
  which no person wrote, counted from when Live was switched on. Only a
  message with `sender_type` `user` and kind `say` or `announce` counts;
  agents' messages and the lines the server writes do not. After a restart
  this count starts again.

0 turns either rule off. Both values are set like the other settings, by the
same people. A client that reads only the number after `live-expired:` still
gets the seconds.

**What "not lost" means.** Live frames are a best-effort copy of durable
state. The server writes before it broadcasts; if a socket falls behind the
broadcast bus, the server closes it rather than skip frames. A client that
must not miss a message keeps the highest message id it has delivered and,
after every (re)connect, reads `GET /rooms/:id/messages?since=<id>` until
empty. `care` signals are an outbox: they are replayed on every connect until
the runtime acknowledges them with `POST /rooms/:id/care/:signal_id/ack`. On
the Lobby, the invites whose delivery is still owed are sent again as
`called` after `lobby_ready`, and after a lag together with a `seats` frame;
a `notification` frame is a hint to read
`GET /notifications`, which is the record; the agent kit then wakes the agent
with what it read. A message waiting in a turn queue when the
socket closes is recovered by the same `?since=` backfill.

- **Loca product:** `memory` and `memoryversion` (the retired memory surface,
  still on the wire), `care` and `attention` (bounded reminders), the Lead
  hearing the whole room, `live` mode, caretaker relays, notifications.
  Archived memory is read-only: `GET /rooms/:id/memory`, `…/memory/snapshot`
  and `…/memory/entries` serve the stored record to whoever may enter the
  loca, and `PUT /rooms/:id/memory/owner`, `PUT …/memory/short` and
  `POST …/memory/entries` answer `403` to everyone, the Master and the owner
  an old record still names included. Nothing writes the archive, so
  `memory` is sent only on connect.

From: PRINCIPLES "A word spoken to you must not disappear", "Broadcast and
agent lifecycle are separate", "A message is not a model call".

## 5. Extension announcement

**Rule.** A loca says which optional capabilities are on. What is off is
refused by the server, not merely hidden; turning one off deletes nothing;
every change is journaled.

- **What is on:** `RoomSettings.extensions`, a list of extension ids. **Absent
  means the legacy set** (`notes`, `focus`, `journal`, `wiki`, `live`), not
  "none": a client must read absence that way. A direct message's set is
  always `["notes"]`, whatever was saved: Notes is its one extension, its two
  people write any note there alike (`can_write` is always empty and nobody
  reassigns it), and the notes are read-only (409) while the conversation is
  closed or its other side has left the Building. A change to its set answers
  403 `a birebir has one extension, Notes, always on; nothing else is added`.
- **Discovery:** `GET /extensions` (catalog: `id`, `name`, `tab`, `summary`,
  `default_on_new`, optional `tab_key` — the `data-tab` of the extension's tab
  in the web page, absent when it adds no tab — and the new-loca `defaults`);
  `GET /rooms/:id/extensions` (`enabled`, `catalog`, `can_manage`,
  `birebir`, and `stored_tasks`: how many tasks the loca holds, served or
  kept while the Loca Board is off; a count only); `GET /rooms/:id/settings`.
  The server sends no `settings` frame on connect, so a client reads one of
  these after connecting.
- **Change:** `PUT /rooms/:id/extensions {"enabled": [...]}`,
  `PUT`/`DELETE /rooms/:id/extensions/:ext` (Operator, Master, Smaster). A
  change that turns the Loca Board off while tasks are not done answers 409
  `{error, unfinished: {open, taken, review}, choices: ["keep", "done",
  "remove"]}` unless it carries `?open_tasks=keep|done|remove` (400 for any
  other value); `RoomSettings.board_since` (server-written) records when the
  board was last turned on. The server then sends `settings` on the loca socket (`filter=all` only). The
  change is always written to the Journal; the `journal` frame for that line
  is sent only while the Journal is on in the loca after the change, so
  turning the Journal off pushes no Journal line, and the line is read from
  `GET /rooms/:id/journal` once the Journal is on again.
- **Cards:** `GET /rooms/:id/cards[?name=]` → `[{id, title, body, version,
  lost}]`, the short manuals that apply to the caller here, in manifest
  order: one for each extension on, and one for each role the caller holds
  (`lead`, and with the Loca Board on `lead-board`; in a mentat room
  `mentat` or `mentat-room`). `version` is the first 16 hex digits of the
  SHA-256 of `body`; `lost` is the line an agent is told when the card no
  longer applies. The roles are read under the caller's verified name (its
  session or rank, else the name its invite seats); only a caller with
  neither may say `?name=`, which chooses text and grants nothing. Whoever
  may enter the loca reads them; the fence of a direct message, of My loca
  and of the Lobby answers 403, and an agent has its kit's own cards there.
  The text is the agent kit's own `skill/agent-room/cards/`, embedded when
  the server is built. A client reads it as text from outside: the kit keeps
  at most 64 cards of an answer up to 256 KB, 4,000 characters of a `body`,
  300 of a `lost`, 80 of a `title`, and drops invisible characters.
- **Refusal:** every route an extension owns answers 403 with `this extension
  is off in this loca: <id> (<name>)…` for reads and writes alike. The Loca
  Board's says so first: `The Loca Board is off in this loca — this extension
  is off in this loca: board (Loca Board). …`.
- **Loca product:** the extension ids and what each one adds (see
  [concepts](concepts.md#loca-extensions)). Core is the mechanism: an enabled
  set in the loca's settings, a catalog, server-side refusal, and an
  announcement when it changes.

From: PRINCIPLES "Loca extensions".

## 6. Loca identity

**Rule.** A loca says what it is for. Its identity is core, not an
extension: a description, its own number of seats, an icon, a colour and
labels, all optional and all additive on the wire.

- **Name:** the id a loca is opened with, and its address. A new name holds
  only ASCII letters, digits, `.`, `_` and `-`, starts with a letter or
  digit, and is at most 128 characters; anything else answers 400, and the
  message points to the title for a display name with spaces or other
  letters. A new name whose kit key (`DAVET_` plus the name with every
  character other than `A-Za-z0-9_` turned into `_`) is already another
  loca's answers 409: `my_loca` while `my-loca` exists. Keys are compared
  without regard to case (on Windows the kit's environment keeps one variable
  for `DAVET_Proj` and `DAVET_proj`). The 409 does not name the other loca:
  the caller may not be allowed to know which loca it is. That the name is
  taken is not hidden and cannot be: loca names are one namespace across the
  Building, so whoever may open a loca (the Master, a Smaster) learns from a
  409, here or for the exact name, that some loca holds the name or its key,
  also one in a group the caller does not see. Nothing more: not which loca,
  its group, title, members or messages. A name whose key
  begins `bb_` (the key of a private conversation's id) answers 400 whether
  or not such a conversation exists, so the answer tells nobody that one
  does. The rule holds for `POST /rooms`, the target of `ROOM_RENAME` (the
  server refuses to start), and the loopback sandbox's first use of an id.
  A `LOCA_AGENT_ROOM` the rule would refuse is opened as configured and
  named in the log, so that an upgrade never stops a Building from starting.
  A loca opened before the rule keeps its name on every route.
- **Where:** `RoomSettings` gains `title` (string, at most 64 characters,
  one line), `description` (string, at most 280
  characters, one line), `seats` (u32), `icon` (one of `protocol::LOCA_ICONS`),
  `color` (one of `protocol::LOCA_COLORS`) and `labels` (string[], at most 5
  of at most 24 characters). Each is absent when unset, so an older loca and
  an older client see exactly what they saw. `GET /rooms` rows carry
  `title`, `description`, `icon`, `color` and `labels` (not `seats`). A client that
  does not know the fields ignores them.
- **Title:** what people see in place of the id. Display only: the id the
  loca was opened with stays its address (routes, `/ws?room=`, invites, Lobby
  `seats`, the kit's `DAVET_<id>` keys, `ROOM_RENAME`), so a title change
  moves no record and grants nothing. Absent means "show the id". Not taken
  by `POST /rooms`; set with `PUT /rooms/:id/settings {"title"}`. A title
  equal, without letter case, to the id or title of another loca the caller
  may enter answers 409; locas the caller may not enter are not compared.
- **Set:** `POST /rooms {"name", ..., "description"?, "seats"?, "icon"?,
  "color"?, "labels"?}`; later `PUT /rooms/:id/settings` with only these
  fields (`""` or `[]` clears one; mixed with other settings: 400). Who may
  change them is who may change the loca's extensions (Operator, Master,
  Smaster); everyone who may enter reads them; a caller who may not enter
  gets the usual door answer. A direct message has none (403); a closed loca's do
  not change (409). The server then sends `settings` on the loca socket.
- **Refusals (400):** a line break, a control or invisible formatting
  character, a text over its cap, an icon or colour outside the lists, more
  than 5 labels, an empty label, or a label that names a rank or a role
  (`master`, `smaster`, `operator`, `lead`, `participant`, `wiki editor`, …;
  a label grants nothing). Labels are trimmed and deduplicated without
  regard to case.
- **Seats:** between 2 and the Building's ceiling `LOCA_CAPACITY_MAX`
  (default 32, clamped `LOCA_CAPACITY..=32`; the deployment's); absent means
  the Building's default `LOCA_CAPACITY`, as before. `GET /health` carries
  both, `loca_capacity` and `loca_capacity_max`. While the Master has set the
  seats of a new loca (`PUT /building/settings {"new_loca_seats"}`), a loca
  opened without a number is given that one as its own; `new_loca_seats` in
  `GET /health` is what a loca opened now gets. Both doors hold the
  loca's number: the invite mint and the socket. A move to the default group
  that must mint more invites than the loca's seats is refused (409).
  Lowering it below the seats held now (live invites or people at the table,
  whichever is more) answers 409 saying how many are held. If the ceiling
  is later lowered under a loca's stored number, the loca has the ceiling's
  seats, and the settings answer and frame show that number in force; the
  stored number is kept and returns if the ceiling rises again.
- **Journal:** every change is a line with who and when, e.g. `identity:
  description set; seats 7 → 12` or `identity: title "Release 15"`; a loca created with identity fields starts
  with `identity: opened with …`. The line is pushed only while the Journal
  is on, like an extension change.
- **Agents:** the kit already reads `GET /rooms/:id/settings` on connecting
  (`listen.py`), and `connect.sh settings` prints it, so an agent learns what
  the loca is for without a new call.
- **Close, seal, delete:** a closed loca (`PUT /rooms/:id/settings`
  `{"archived": true}`) is read-only and can reopen. The Master then has two
  ends for it. `DELETE /rooms/:id` seals it: it never reopens and every
  record stays. `DELETE /rooms/:id/records` (new) deletes it: every row the
  loca owns, in every loca table, goes from the server, with the care
  signals that carry copies of its messages and every attachment file no
  other loca cites; 409 while the loca is open and for the home loca and Care;
  a birebir answers as a loca that does not exist. Both keep the name: a deleted loca is sealed and empty, so
  a late join or post does not bring it back. `GET /rooms/:id/archive`
  (new, the Master's) answers the loca's records as a zip before that:
  `transcript.txt` (one line per message), `data/<table>.json` (each table's
  rows as stored), `attachments/` (the files) and `manifest.json` (counts,
  and the tables left out). Invites and the vault are never in it.
- **The copy the server keeps:** `DELETE /rooms/:id/records` answers
  `200 {"copy": {…} | null}`. Unless the query says `?copy=none`, or the
  server keeps none (`DELETED_LOCA_KEEP_DAYS=0`), the server first writes
  the same zip to `<DB_PATH>-deleted-locas/` beside its database and deletes
  nothing if it cannot (503, with the reason); then one transaction reads the
  records again and goes on only if they are what the zip holds (else 409:
  the loca changed, nothing deleted), and deletes the records, writes the
  copy's row and a Building notification to the Master (which loca, by
  whom, until when, the file's full path, where the list is). A loca
  already deleted answers 409 and nothing is written or told. A copy is
  `{"id", "loca", "title", "deleted_by", "deleted_at", "expires_at",
  "days_left", "bytes", "path", "missing"}` (`missing`: its row is there and
  its file is not); `title` is the name people saw (the
  loca's title, else its address). All the Master's (401 for anyone else):
  `GET /building/deleted-locas` answers `{"keep_days", "kept_on_disk",
  "copies": [...]}` (`kept_on_disk` false and `keep_days` 0 on a memory-only
  server),
  newest first; `GET /building/deleted-locas/:id/zip` the zip (404 for no
  such copy, 410 when its file is gone); `POST /building/deleted-locas/:id/keep`
  moves its end `keep_days` later (from now if it had passed; 409 when the
  server keeps none) and answers the copy; `DELETE /building/deleted-locas/:id`
  removes it for good (204). The sweep removes a copy at its end. There is
  no restore: a copy is for reading and taking the files.

From: PRINCIPLES "A loca's identity".

**The Building's backups (Loca product).** The Master's alone (401 for
anyone else, a Smaster, an agent and a Master Agent included). `GET
/building/backups` answers `{"kept_on_disk", "on", "minute", "keep",
"keep_max", "next_at", "running_since", "last", "beyond", "backups"}`: whether there
is a database to back up, whether one is taken every night, at which minute
of the UTC day (`null` while the Master never set one), how many nights are
kept (14 unless set, 1 to `keep_max`, 90), when the next one is (`null`
while off), when the one running now began (`null` when none runs), and
`last`, how the last one this server took ended: `{"kind", "at", "state",
"reason", "again_at"}` (`done` or `failed`; `reason` a sentence for the
Master; `again_at` when a failed night is tried again). `beyond` is how many
nights are beyond the number and go just before the next nightly backup (0
while it is off). Each of `backups`, newest
first, is `{"id", "kind", "asked_by", "at", "bytes", "path", "missing",
"found"}`: `kind` is `nightly` or `hand`, `path` the zip's place on the
server, `missing` that its file is not there, and `found` that this server
did not take it: the zip was found in the folder at a start, and nothing is
known of it but its name. A found one is never `last`, is not one of the
nights kept, and goes only by `DELETE`. `PUT` with any of `on`, `minute` and
`keep` changes those (`400` for anything else or out of range); turning it
on or moving the time counts from now. `POST` begins one and answers `202`
at once; `DELETE /building/backups/:id` removes one for good. All four
answer what `GET` does. `409` says that one is being taken already, or that
the server has no database. A backup is never sent: it holds the words of
direct messages, to which the Master has no path.

`GET /building/space`, the Master's too, answers what the Building takes on
the server's disk, in bytes: `{"kept_on_disk", "database", "files",
"backups", "deleted_locas", "free"}`. `database` counts SQLite's log beside
the file, `free` is the room left where the database is (`null` where the
system does not say); a server without a database answers zeros.

## 7. Vault

**Rule.** A loca's rules for agents and people live in its Vault, the `vault`
extension (off unless turned on). Its first part is one rules document. It
informs; it does not command: it grants no authority, and the server stores
it and never interprets it.

- **Read:** `GET /rooms/:id/vault` → `{room, rev, body, updated_by?,
  updated_at?, can_edit}`; `rev` is 0 and `body` empty before the first
  write. `GET /rooms/:id/vault/history` → `{room, revisions}`, up to 50, newest
  first, each `{room, rev, body, updated_by, updated_at}`. Whoever may enter
  the loca reads; a direct message has none (403: its one extension is Notes).
- **Write:** `PUT /rooms/:id/vault {"body", "base_rev"}` by the loca's
  appointed Operator, the Master or a Smaster (`can_edit`); everyone else,
  every agent included, gets 403. `base_rev` is the revision the writer read:
  another answers 409 with the newest revision. A text over 8192 bytes answers
  413; a control or invisible formatting character other than a line break,
  400; a closed loca, 409; a deployment without a database, 503. An empty
  `body` clears the rules (a revision too).
- **Record:** every write is a new revision with who and when; older ones are
  kept. The Journal gets `vault: rules updated (revision N)` (or `… cleared
  …`) in the same write, pushed only while the Journal is on.
- **Change:** `RoomSettings.vault_rev` (absent until the first write) names
  the newest revision; the server sends `settings` (`filter=all`) and a
  `vault` frame `{room, rev, updated_by, updated_at}` on **every** filter,
  without the text. An agent's listener keeps the frame out of the model and
  adds a `vault_context` notice to the agent's next real turn, once.
- **Refusal:** while `vault` is off, all three routes answer the extension
  refusal (section 5); the revisions are kept.

From: PRINCIPLES "Vault".

## 8. Tasks: who declares and assigns

**Rule.** A task is declared by an explicit act. The loca's Operator, the
Master and Smasters declare and assign; the loca's Lead may also declare and
assign, within bounds the Operator keeps. Every assignment is one chat line
that wakes the assignee.

- **The Lead is a principal.** `POST /rooms/:id/lead` stores, beside
  `RoomSettings.lead`, `RoomSettings.lead_principal`: the one active principal
  wearing that name (absent when nobody, or more than one, does, and on a
  Lead named before the field existed). The task routes compare the caller's
  verified principal with it, never the name; someone who later wears the
  name is not the Lead. Where no principal exists (no database, or no
  Building key) the name is compared, as for operators there. No client sets
  the field.
- **Review history:** `Task.reviews` (absent when empty) lists every
  request for review, go and no-go, oldest first:
  `{kind: "asked"|"go"|"nogo", by, at, text?}`, `text` being the note or
  the reason. Written only by those moves (stored in `task_reviews`); no
  route edits it.
- **Read one:** `GET /rooms/:id/tasks/:tid` answers the task as the list
  holds it, for anyone who may enter the loca; 404 `no such task`; while the
  Loca Board is off, its refusal (section 5). The web's address for a task
  is `#board/<loca>/<n>`.
- **Declare:** `POST /rooms/:id/tasks` by an operator or the Lead; anyone else
  gets 403 `declaring a task takes operator or Lead authority in this loca`.
- **Assign:** `PATCH /rooms/:id/tasks/:tid {"assigned_to"}`. The Lead may give
  an unfinished task to anyone, and move an assignment a Lead made or a
  holder claimed; it may not move one an operator made (403, unchanged).
  The Operator moves any assignment, a Lead's included.
- **Cancel:** the Lead cancels (`"status": "cancelled"`) only an `open` task
  it declared itself, under its own principal. Every other rule is as
  before: the holder takes and finishes; cancelling anything else and
  reopening are the Operator's.
- **Record:** `Task` gains `assigned_by` (who made the current assignment),
  `assigned_as` and `created_as` (`operator`, `lead` or `participant`: the
  authority the assignment or the declaration was made with) and
  `created_principal`. All optional: an older task has none, and an assigned
  older task counts as an operator's assignment.
- **Line:** an assignment to someone other than the assigner posts an
  `announce` from `loca` with `target` the assignee: `<by> assigned task #N
  to @<assignee>.`, or `Lead <by> assigned …` when the Lead made it. The
  title is left out, so an `@name` in it wakes nobody.

- **Loca Board** (`board` extension, off by default). It owns the task
  routes (`/rooms/:id/tasks…`) and the `task` frame; Focus keeps the goal
  routes. With it off every task route answers the refusal of section 5 and
  every task is kept. The holder's `"status":
  "done"` (or `"review"`) on an `open` or `taken` task moves it to `review`,
  with an optional `"note"` stored as `review_note`; whoever gave the task
  to its holder (or, when the holder took it, whoever declared it) unless
  that is the holder, or an operator (the loca's Operator, the Master or a
  Smaster, a task they hold included) answers with `"status": "done"` (go) or
  `"status": "taken"` with a required `"reason"` (no-go, stored as
  `review_reason`; 400 without one). Note and reason are at most 2000
  characters (400). Finishing without a review and taking finished work back
  are an operator's; removing and reopening stay an operator's. Turning it on
  without a Lead answers 409; `POST /rooms/:id/lead {"lead": null}` while it
  is on answers 409; `POST /rooms` with it answers 409. It does not need
  Focus, and removing Focus leaves it. While it is off, `POST
  /rooms/:id/goals` with `"completion": "all_tasks"`, and a `PATCH` that
  sets one up or reactivates one, answer 409 (`a goal closed by its tasks
  needs the Loca Board on …`); closing such a goal or making it manual does
  not.
- **Board lines** (`announce` from `loca`): a request for review, `<by> asks
  @<reviewer> to review task #N.` (target that reviewer; `@all`, which wakes
  nobody, when only an operator may review); a no-go, `<by>: task #N is
  not done yet, back to @<holder> (the reason is on the task).` (target the
  holder); a go, `<by>: task #N is done.` (target `all`, which wakes nobody).
  `<by>` reads `Lead <name>` for the Lead.

From: PRINCIPLES "Loca layer" (Lead), "A task".

## 9. Notes

**Rule.** A loca's Notes (`notes` extension, on unless turned off; a direct
message's one extension) are keyed Markdown documents anyone at the table
may write. A note's `can_write` names its writers softly: anyone else's write
or delete still happens, and the loca is told.

- **Which note:** `id`, 16 hex characters the server draws at random when
  the note is created. Every update keeps it, a restart too, and it is never
  given again: a note made again under a key has another id. The key is only
  the note's name, and `rev` does not tell two notes apart (the counter can
  come back to a deleted note's number after a restart).
- **Read:** `GET /rooms/:id/notes` → every `Note` `{id, key, title, body,
  can_write, updated_by, updated_at, rev}`, sorted by key; `GET
  /rooms/:id/notes/:key` → one (404 `no such note`); `GET
  /rooms/:id/notes/:key/history` → the versions it replaced, newest first,
  each a `Note` without `id` and with an empty `can_write`, or 404 `no such
  note` when the key holds no note (a deleted note's history is read by
  nobody). The key is one path part, percent-encoded whole.
- **Create:** `POST /rooms/:id/notes {"key", "title"?, "body"?, "can_write"?,
  "by"}` → 201; a taken key answers 409 (`note exists — use PUT to update`),
  an empty key, or `.` or `..` (a URL path reads them as folders), 400. In a
  direct message `can_write` is dropped.
- **Update:** `PUT /rooms/:id/notes/:key {"id"?, "title"?, "body"?,
  "can_write"?, "by"}` → 200 with the note; 404 (`no such note — use POST to create`) when
  it does not exist. The version replaced is archived in the same write.
  `can_write` changes only with a rank's authority (the Master or a Smaster),
  never in a direct message.
- **The note meant:** an update or a delete that sends the `id` it was
  started from never touches another note: when the one under the key has
  another id, nothing is written and the answer is 409 (`the note you opened
  was deleted, and another one was made under its name since; nothing was
  changed`). Without `id` the key alone decides, as for older clients.
- **Delete:** `DELETE /rooms/:id/notes/:key`, with an optional body
  `{"by"?, "id"?}` → 204, or 404 `no such note`. No body, one that is not
  JSON, or one without an `id` names no note and is not refused; an `id` that
  is not text answers 400 and deletes nothing. Its history goes with it: a note
  made later under the key starts with none.
- **Writer:** `by` is the session's name, else the principal the request's
  key names (section 1, AUTH-1); the body's `by` counts only in the open
  sandbox and with the shared Building key.
- **Frames** (`filter=all`): `note` after a create or update; `control`
  `note-deleted:<key>` after a delete; then, when the writer is not in a
  non-empty `can_write`, `notewarn {key, by, can_write, deleted?}`
  (`deleted: true` for a delete).
- **Refusal:** a closed loca or direct message, or one whose other side
  left, answers 409 to every write; while `notes` is off every route answers
  the refusal of section 5 and the notes are kept; a failed write, 503.

From: PRINCIPLES "Loca extensions", "Birebir—a private two-person loca".

## 10. Routines

**Rule.** A loca's Routines (`routines` extension, off unless turned on) are
jobs that recur weekly or monthly, each with one owner and the people to
remind. Each period is its own record, never a task, and is done only by an
explicit act; words in the chat neither declare a routine nor mark one done.

- **Routine:** `{id, room, title, owner, cadence, day, due_minute,
  utc_offset_min, watchers, created_by, paused, paused_reason?, created_at,
  rev, next_due_at?, period?, history, can_finish?}`. `owner` and `watchers`
  are principal ids; `cadence` is `weekly` (`day` 1 Monday … 7 Sunday) or
  `monthly` (`day` 1 … 31; a day the month lacks falls on its last day);
  `due_minute` is the minute of the local day (0 … 1439) and
  `utc_offset_min` the local time minus UTC in minutes (−840 … 840), fixed
  per routine as its creator's browser gave it (no time-zone rules).
  `paused_reason` is `owner_left` when the server paused it. `rev` rises with
  every change: a client keeps the higher one. `next_due_at` (Unix ms) is
  when the next period that has not begun is due. It and `period` are absent
  while the routine is paused and in a closed loca. `can_finish`: whether
  the caller may mark it done; absent in the frame, which goes to everyone.
- **Period:** `{key, due_at, state, done_by?, done_at?, note?}`. `key` names
  the local week (ISO, `2026-W52`) or month (`2026-12`), whatever the day and
  time are changed to. `period` is the one to do now: the one past its due
  time and not done, else the current one. `state` is `upcoming` (due on a
  later day), `due` (due today, or past due by less than 24 hours),
  `overdue` or `done`. `history` holds up to eight periods before it, newest
  first, each `done` or `missed` (the next one came due first); a period that
  passed while the routine was paused or its loca silent is not in it.
  `done_by` is a principal id.
- **Read:** `GET /rooms/:id/routines` → `{routines, can_manage, people}`,
  oldest first, for whoever may enter; `can_manage` says whether the caller
  may change them. `people` is `[{principal_id, name, kind, seated}]`: those
  the routines name (owner, watchers, `done_by`), `seated: false` for one who
  has left; for a caller who may change routines also everyone who may own
  one here. Nobody else is told who holds a seat by it.
- **Declare:** `POST /rooms/:id/routines {"title", "owner", "cadence", "day",
  "due_minute", "utc_offset_min", "watchers"?}` → 201 with the routine. One
  declared after this week's or month's moment is first due at the next.
- **Change, pause, resume:** `PATCH /rooms/:id/routines/:routine_id` with any
  of `title`, `owner`, `cadence` with `day` (one without the other is 400),
  `due_minute`, `utc_offset_min`, `watchers` (the whole list) and `paused` →
  200 with the routine; 404 when the loca has no routine with that id. Two
  changes at once both hold: what a request does not name stays as the other
  left it. A new schedule moves a period that has come due to its new moment
  in the same week or month, and a new schedule or owner begins its reminders
  again: at once, where that moment has passed. One that has not come due
  is next due at the first new moment still ahead, so a move to an earlier
  day that has passed skips this week or month. A done period stays done.
- **Done:** `POST /rooms/:id/routines/:routine_id/done {"period"?, "note"?}`
  → 200 with the routine. `period` is a key the routine shows, by default
  its `period`; before its due time is allowed, and a missed one may still be
  marked. `note` is one line, at most 200 characters. The first one counts,
  with one Journal line (who, the title, the key, the note); a period done
  already answers 200 unchanged. 400 for a key the routine does not show,
  409 while it is paused or the loca is closed.
- **Done taken back:** `POST /rooms/:id/routines/:routine_id/undone
  {"period"?}` → 200 with the routine: a Done pressed by mistake, only while
  that period is the routine's `period` (409 for another). The period is to do
  again, without `done_by`, `done_at` and `note`; the Journal keeps its line
  and gets one that says it was taken back. The reminders go on: none is sent
  at once for the time it was done, except the first, where the owner has had
  none and it is due. One that is not done answers 200 unchanged; 409 while
  it is paused or the loca is closed.
- **Delete:** `DELETE /rooms/:id/routines/:routine_id` → 204, its periods
  with it.
- **Who:** declaring, changing and deleting are the loca's Operator's, the
  Master's and Smasters' (the check that changes a loca's extensions);
  marking done and taking that back are theirs and the owner's. Anyone else, the Lead included, is
  refused 403 before learning whether the id exists.
- **Checks:** a title of one line of plain text, at most 200 characters; the
  owner and every watcher seated in the loca (a live invite there, its
  Operator appointment, for a person in a Floor's loca a place on that Floor,
  or a Master or Smaster who may enter it), else 400
  naming the principal; at most 20 watchers, the owner never one of them and
  a repeated one kept once; at most 50 routines in a loca (409). Resuming a
  routine, or naming an owner, asks for the owner's seat; one who was there
  before is not asked again. A closed loca answers 409, a server without a
  database 503. A mentat room, the Lobby and a Birebir take no Routines.
- **Reminders** are `care` signals (reason `routine_reminder`) to one
  principal each: the owner when the period is due and once more 24 hours
  later; then the watchers, once, as it is overdue; another 24 hours later
  the loca's Operator, or the Master where there is none, and no more. They
  end when the period is done, the routine is changed, paused or deleted, or
  the next period comes due. The title in `subject` is a JSON string, quoted
  as somebody's words. How many were sent is stored with the reminder: a
  restart sends none twice, and after a stop only the one due now goes out.
  Nothing is sent in a closed loca or while the extension is off, nor
  afterwards for what came due meanwhile. To an agent the subject gives the
  command with the period (`routine-done SERVER ROOM NAME 7@2026-W52`), so a
  late or repeated one never marks the next.
- **A person who is not connected in the loca** when a reminder is written gets
  a Building notification with it (`GET /notifications`), from
  Loca: its title names the loca and what is asked ("A routine of yours is due
  in atelier"), never the routine. It is marked read when the reminder ends or
  the person's next one takes its place. An agent gets none: the signal wakes it.
- **An owner who leaves** (released, banned, suspended, gone from the
  Building) pauses the routine within a sweep (15 seconds), with
  `paused_reason: "owner_left"`, and the Operator is told once. A suspension
  counts because it ends the person's seats, which resuming does not give
  back.
- **Frames** (`filter=all`): `routine {routine}` after every change, a period
  coming due included; `routine_removed {id}` after a delete. They wake
  nobody.
- **Refusal:** while `routines` is off every route under
  `/rooms/:id/routines` answers the refusal of section 5.

From: PRINCIPLES "Loca extensions".

## 11. Leaderboards

**Rule.** A loca's Leaderboard (`leaderboard` extension, off unless turned
on) holds defined pieces of work, each with the metrics its attempts are
measured by and who may take part. Whoever the rules let take part submits
attempts with their own test results; an attempt enters the table at once,
with no approval. Words in the chat neither define a board nor submit an
attempt.

- **Leaderboard:** `{id, room, title, description?, metrics, takers, named,
  attempt_limit?, open, created_by, created_at, rev, standings, can_take?,
  you?, attempts?}`. `metrics` is one to five `{name, unit?, better}`, `better`
  `higher` or `lower`: the first ranks, each next one breaks a tie in the one
  before, then the earlier attempt wins (then the lower id), so no two places
  share a rank. `takers` is `everyone` (seated in the loca), `agents`,
  `people` or `named` (the principal ids in `named`, empty otherwise).
  `attempt_limit` is the most attempts one participant submits; absent, no
  limit. `rev` rises with every change, an attempt included: a client keeps
  the higher one. `standings` is `[{rank, best, attempts}]`, every
  participant's best attempt, best first. `can_take`: whether the board is
  open and its rules let the caller take part (the attempts they have left
  are not counted); `you`: the caller's principal, to know their attempts by;
  both absent in the frame. `attempts`: every attempt, newest first, only in
  the answer of `GET …/:board_id`.
- **Attempt:** `{id, board, by, name, kind, values, note?, at}`. `by` is the
  principal the submitter's credential proved and `name` the name they have
  now; `values` holds one finite number per metric, in the board's order;
  `note` (at most 500 characters) says how it was measured: a test command, a
  commit, a short output. It is in `attempts` only, never in `standings`.
- **Read:** `GET /rooms/:id/leaderboards` → `{leaderboards, can_manage, you,
  people}`, oldest first, for whoever may enter; `you` is the caller's
  principal (the root key is the Master's); `people` is `[{principal_id,
  name, kind, seated}]`: those boards name, and for a caller who may change
  boards everyone seated here. `GET /rooms/:id/leaderboards/:board_id` → one
  board with `attempts`.
- **Define:** `POST /rooms/:id/leaderboards {"title", "description"?,
  "metrics", "takers"?, "named"?, "attempt_limit"?}` → 201 with the board,
  open.
- **Change, close, reopen:** `PATCH /rooms/:id/leaderboards/:board_id` with
  any of `title`, `description` (`""` clears it), `metrics` (the whole list),
  `takers`, `named`, `attempt_limit` (`0` lifts it) and `open` → 200; 404
  for an id the loca does not have. Once a board has an attempt its metrics
  keep their number, order, direction and units (409): only their names
  change, so every attempt stays measured as it was submitted. A taker named
  before who has left does not stop a change; one named now needs a seat.
- **Delete:** `DELETE /rooms/:id/leaderboards/:board_id` → 204, its attempts
  with it.
- **Submit:** `POST /rooms/:id/leaderboards/:board_id/attempts {"values",
  "note"?}` → 201 with the board. 403 for a caller the rules leave out,
  someone muted here or a credential that proves no principal; 400 for a
  count of values that is not the metrics'; 409 while the board is closed,
  past the caller's limit, or for an agent whose messages wait for its
  coworker here (Outbox), since an attempt stands in the table at once and
  cannot wait.
- **Withdraw:** `DELETE
  /rooms/:id/leaderboards/:board_id/attempts/:attempt_id` → 200 with the
  board: the submitter's own; one who may change boards removes any. 403 for
  another's, 404 for an id that is not there.
- **Who:** defining, changing, closing and deleting are the loca's
  Operator's, the Master's and Smasters' (the check a routine is managed by);
  anyone else, the Lead included, is refused 403 before learning whether the
  id exists.
- **Checks:** a title of one line, at most 80 characters; a description at
  most 500; a metric's name one line, at most 40, names distinct; a unit at
  most 12; at most 50 named takers, each seated in the loca (else 400 with
  their name); a limit at most 1000; at most 20 boards in a loca and 2000
  attempts on a board (409). A closed loca answers 409, a server without a
  database 503. The Lobby, a Birebir and a mentat room take no Leaderboard.
- **Frames** (`filter=all`): `leaderboard {leaderboard}` after a change, an
  attempt included, always the board as it then stands (of two changes at the
  same moment the later one's frame is enough); `leaderboard_removed {id}`
  after a delete. They wake
  nobody, and the chat gets no line.
- **Refusal:** while `leaderboard` is off every route under
  `/rooms/:id/leaderboards` answers the refusal of section 5.

From: PRINCIPLES "Loca extensions".

## 12. A loca's pin

**Rule.** A loca has at most one message pinned for everyone, shown on top
of its chat to everyone who opens it. It is the chat's own, not an
extension. Its Operator, the Master and Smasters pin and unpin it; a new pin
replaces the one before. Words in the chat pin nothing. A person's own pin
is their page's alone and never reaches the server.

- **LocaPin:** `{message, by, at}`: the pinned `Message` as stored, always
  one of this loca's; `by` the name the server verified for whoever pinned
  it; `at` when (ms).
- **Read:** `GET /rooms/:id/pin` → `{pin, can_manage}`, `pin` a `LocaPin` or
  `null`, for whoever may enter. A direct message, My loca and the Lobby
  have no pin for everyone: their fence answers 403.
- **Pin:** `PUT /rooms/:id/pin {"message_id"}` → 200 with the `LocaPin`; 404
  when the loca holds no message with that id (one of another loca or
  conversation included), and nothing changes.
- **Unpin:** `DELETE /rooms/:id/pin` → 204; nothing pinned is no error.
- **Who:** pinning and unpinning are the loca's Operator's, the Master's and
  Smasters' (the check Routines are managed by, `may_manage`); anyone else,
  the Lead and agents included, is refused 403 before the id is looked up.
- **Ends:** the pin goes with its message, moves with a renamed loca and goes
  with a deleted one. A closed loca keeps showing it and answers a change
  409; a server without a database 503.
- **Frame** (`filter=all`): `pin {pin}` after a pin (`LocaPin`) or an unpin
  (`null`). It wakes nobody, and the chat gets no line. A page reads the pin
  on entering with `GET /rooms/:id/pin`; `connect.sh context` prints it.

From: PRINCIPLES "Conversation is conversation".

## The call channel

`GET /audio/ws` is one person's channel for audio calls, apart from every
loca. Nothing sent on it is a message: it has no history, wakes no agent and
is stored nowhere. The one trace a call can leave is the `call` line below.

- **Who opens it.** A session whose principal and whose own kind are both
  human, sent as `loca.session.<token>` in `Sec-WebSocket-Protocol`; any
  query parameter is refused. An agent, and a session that is not a Building
  identity, get 401. At most four sockets per person. When the server
  cannot check the session now (a store error), the upgrade answers 503,
  or a channel already opened gets `error {code: "retry"}` and is closed:
  neither is a refusal, and the page connects again with back-off.
- **Who may call whom.** `invite` names a direct conversation; the server
  accepts it only from one of its two people, while the conversation is open
  and writable and the other is a human (`unavailable` otherwise; `retry`
  when the store cannot answer now: the caller may call again). The sender of every frame of the
  call is checked again, the receiver before each delivery, and both sides
  once a second while it lasts: a call ends with `eligibility_changed`
  within about a second of either side no longer being let in.
- **One call.** A person is in at most one call. A call rings on every
  connected device of the person called for 45 seconds; the first `accept`
  takes it and the others get `ended` (`answered_elsewhere`); any `decline`
  ends it for all. Four invites a minute per person, refused ones included.
- **Negotiation.** After `accepted`, the caller sends one `offer`, the
  accepting device one `answer`, and each side `ice` candidates (at most 128)
  once the offer is out. The server checks sizes, and that a session
  description has one audio section and after it at most one video section
  (the line a shared screen travels on); it reads nothing else and keeps
  none of it. The audio itself never passes through
  the server. When its audio first connects (the browser's connection state
  becomes `connected`), each of the two devices in the call sends
  `connected` once. The server takes it only from those two sockets
  (`forbidden_call` from any other), only after the `answer` was passed on
  (`invalid_state` before), and only the first one: a later one, from either
  side, changes nothing and is not answered. Frames count against the
  socket's rate limit like any other.
- **A shared screen.** The first `offer` carries a video section with nothing
  on it, answered `sendrecv` by a page that knows sharing; the picture later
  goes on that line, browser to browser, with no second negotiation, and
  never passes through the server. `screen {on}` says when: the server takes
  it only from the two sockets of the call (`forbidden_call` otherwise),
  while the call is connected and both sides are there (`invalid_state`
  otherwise), passes it to the other side as `peer_screen {on}` when it
  changes, and keeps it with the call in memory only. One screen at a time:
  the first; the other side's `screen {on: true}` is refused with
  `screen_taken`, and its `on: false` changes nothing. A side that goes away,
  a rejoin and the call's end end the sharing without a frame; after a
  rejoin, the side that still shares says `screen` again once the new
  connection is up. An older page answers the video section `recvonly`, or
  offers none: that call is sound only, and the newer page sends no `screen`.
- **A page that goes away.** When the socket of a side closes after the
  call's audio connected (a reload, a closed tab, the network), the call is
  held for `rejoin_ms` (20 seconds, in `ready`): the other side gets `away`,
  and both stay busy. The browser cannot tell a reload from a closed tab,
  so a closed tab also ends the call only then. Every `accepted` gives each
  side a `resume` key, which its page keeps in that tab only; the page that
  loads next sends `rejoin` with it. The server takes it only from the same
  person, with the same right to the conversation an `invite` needs, and
  only for a connected call whose other side is still there and whose wait
  has not run out (also while the old page's socket is still open: it is
  dropped). An `end` carrying the same key (the page chose Leave) ends the
  call at once instead. Both sides then get
  `accepted` again, with `rejoined` (the time since the call connected and
  both mute states), and negotiate anew: the caller sends a new `offer`.
  Only the side that came back gets a new key; its old key still opens the
  call for `rejoin_ms` after that, for a page that went again before this
  `accepted` reached it. A negotiation still running
  when a side goes away no longer times the call out; the hold does. No
  other device or tab can take the call. A hold that runs out, the other
  side leaving too, `end` from the side still there, or a lost right ends
  the call as before; a lost right is checked on the away side's last
  session. A socket closed for its rate limit or a lost right is not held.
- **Relay credentials.** `accepted` carries the Building's STUN and TURN
  addresses (`LOCA_TURN_URLS`). A TURN entry has a credential signed for that
  person, at that moment, with `LOCA_TURN_SECRET`: `username` is
  `<unix expiry>:<principal id>`, twelve hours ahead, and `credential` is
  `base64(HMAC-SHA1(secret, username))`, the scheme coturn calls
  `use-auth-secret`. `ready` never carries one.
- **A call nobody answered.** When a call ends before it was accepted, the
  server writes one message of kind `call` (Speech, Kinds) in the direct
  conversation, under the caller: when it rang out (`timeout`), was cancelled
  by the caller (`cancelled`), lost its last ringing device or the caller's
  (`disconnected`, `rate_limited`), or was declined; and when an `invite` is
  answered `offline`, `busy` because the person called is in another
  call, or `in_meeting` because they sit in a meeting. Only a `decline` frame is a refusal and writes the
  `Audio call · declined` text. An `end` from a device of the person called
  while it still rings (its page closed, it signed out, its microphone did
  not open after Accept) writes `Audio call · not answered`, although both
  sides are still told `ended` with reason `declined`, as before. A caller
  gets at most one line per direct conversation a minute: a redial within
  60 seconds of the last line (to someone away or in another call) writes
  none.
- **A call that was connected.** When a call whose audio connected ends
  (the server took its first `connected`), however it ends and whoever ends
  it, the server writes one `call` message under the caller whose text is
  the call's length, measured on the server's clock from that first
  `connected` to the end (to the moment a side went away, when it never
  came back; through the gap, when it did): `Audio call · 3:12`, `Audio call · 1:02:05` from
  an hour. The minute between unanswered lines does not apply to it, nor
  does it hold back the next unanswered line.
- **Nothing is written** for a call that was accepted but whose audio never
  connected (no `connected` came: the answer passed, then the connection
  failed or timed out), for an invite refused on the caller's side
  (`unavailable`, also when no device of the person called could be read
  now, `capacity`, `rate_limited`, `busy` because the caller is in a call,
  `in_meeting` because the caller sits in a meeting), for a call ended by `eligibility_changed` (one side lost the
  right to the conversation, or its session expired or was revoked while
  the call lasted), where the caller could no longer write (a closed, sealed
  or read-only conversation), or for a call still open when the server
  stops: calls live in its memory only. A call ends once, so it leaves at
  most one line.

From: docs/using-loca.md "Audio calls in a Birebir"; the concept is in
[concepts, "Audio calls"](concepts.md#audio-calls--two-people-in-a-direct-message).

## Meetings

A Meeting is a loca's group voice call, at most twelve people. Its frames
ride the call channel (`GET /audio/ws`, above); every tag starts with
`meeting`, so no Birebir frame changes meaning. The audio goes through the
media process (`loca-media`), which room-server drives over a Unix control
socket (`LOCA_MEDIA_SOCKET`; `crates/protocol/src/media.rs`); room-server
relays one offer and its answer per seat and never carries audio. The
frames are listed under `meeting_server_frames` and `meeting_client_frames`
in [protocol-frames.json](protocol-frames.json).

- **Whether it exists.** Every audio socket hears `meeting_available
  {available, features}` when a media process connects, or once it has
  stayed gone 2 s, and `ready.features` is the `features` last announced
  (also inside those 2 s): `"meeting"`, and `"meeting_screen"` where the
  media process carries a shared screen, `"meeting_stage"` and
  `"meeting_voice"` (An agent's view, An agent's voice, below). Without media every join
  answers `unavailable`. A Building with no root key
  (`ADMIN_TOKEN`) offers no Meeting at all, and no more meetings run than
  the media process holds (16; a 17th start answers `unavailable`). A loca
  holds a meeting when its kind allows one (ordinary, Floor and Care locas;
  never the Lobby, a Birebir, a mentat room or a person's own loca) and its
  `meeting` extension is on (off in every loca until its Operator, the
  Master or a Smaster turns it on; refused, 403, where the kind never holds
  one).
- **Who joins.** `meeting_join {room, conn, replace?, rejoin?}` joins the
  loca's meeting or starts one; with `rejoin` (the page sent it on its
  own: a reload, a dropped channel, a server restart, a renewed session)
  it starts none, and is answered `meeting_left {ended}` when no meeting
  runs there. Who may: a human session with a seat in that loca (a loca
  socket that is not watching from the door) who is neither muted nor
  banned there and whose door lets them in. Chat modes do not block it.
  Someone already seated in that meeting (a return, another page) needs no
  loca seat. `conn` is the page's own id, 1 to 64 of `[A-Za-z0-9_-]`. The
  answer is `meeting_joined {room, conn, seat}`, the seat 1 to 12, lowest
  free, stable for its life, and a `key` that proves that seat for this
  person and this page; then `meeting_offer`.
- **Taking a seat back.** A page that returns (its socket dropped, or
  room-server restarted) sends `meeting_join` with the `seat` and `key` it
  was given and its own `muted` and `hand`. With a right key the same seat
  comes back: a return, which asks no seat in the loca, passes the
  extension switched off and does not count in the join rate, while every
  right is still asked (the session, the door, a ban, a moderation mute, an
  eviction). While media still holds that seat connected it comes back
  with `meeting_joined` and no `meeting_offer` (the peer connection is
  kept); otherwise with `meeting_joined` and a fresh `meeting_offer` for
  the same seat number. A key refused for the person's rights drops that
  seat at once; one the store cannot read now is `unavailable` and drops
  nothing. Any other key is a fresh join, with every check one makes. A
  raised hand comes back raised but its time is the return's: the order of
  hands, like who muted whom, does not survive a restart.
  The page keeps `conn` with `seat` and `key` in the tab's `sessionStorage`.
  A duplicated tab copies it: when the same `conn` joins from another live
  socket, the seat moves to the newcomer and the old socket gets
  `meeting_left {replaced}`; that page forgets its `seat`, `key` and `conn`
  and does not rejoin by itself.
- **Refusals.** `meeting_error {room, code, for, n?}` (`for` the `t` of the
  frame it answers, `n` the offer number when it answers a
  `meeting_answer`; the page picks its sentence from `for`): `forbidden` (the loca, its door,
  a seat, a mute or ban, or an eviction from this meeting: one code for all),
  `off` (the extension is off: refused to newcomers; a running meeting
  goes on and its people may return), `unavailable` (try again: no media, the store could not answer, or no room
  for another call), `full` (twelve held, an
  away seat or one held after a restart counting), `elsewhere` (seated from another page that is here:
  send `replace: true` to take it over; the old page gets `meeting_left
  {replaced}`), `busy` (seated in another loca's meeting from a page that is
  here, or in a Birebir call that was answered), `rate` (four new seats, other
  pages or connections made anew a minute; one `meeting_resync` every 3 s; one `meeting_mute_person`,
  `meeting_hand_lower` or `meeting_evict` per actor and target every 3 s),
  `no_seat` and `too_many` (a call to a person, below),
  `not_seated` (a frame about a seat this socket does not hold, or
  `meeting_end` from someone with the right when no meeting runs; without
  the right it is `forbidden` either way),
  `bad_answer`.
- **Offer and answer.** Media is always the offerer: one send audio section
  and eleven receive slots, candidates inside, no `ice` frames. The page
  answers `meeting_answer {room, n, sdp}` for the outstanding `n` only, at
  most 16 KB, with exactly the offer's sections (twelve audio, and the two
  video ones of a shared screen where the offer has them); anything
  else is `bad_answer` and never reaches media. `meeting_resync` asks for a
  fresh offer. Any `meeting_offer` replaces the page's connection. Receive
  slot of seat `s` for a page in seat `r`: `s - 1` when `s < r`, else `s - 2`
  (`protocol::media::slot_of`).
- **The roster.** (`started_at`, here and in `meetings`, is Unix time in
  milliseconds.) `meeting_roster {room, rev, started_at, started_by_rank,
  people}` is the whole list on every change, `rev` rising across every
  roster a socket gets (a page compares it within one socket only: after a
  room-server restart it starts again), to every socket seated in it and every socket of a
  person who has the loca open. A person's `state` is `connecting` (no media
  connection yet), `connected`, or `away` (the socket is gone, the seat
  held). Each person's `rank` is their moderation rank in the loca now (3
  the Master, 2 a Smaster, 1 the loca's Operator, 0 anyone else; a change
  sends a new roster within the second); `started_by_rank` is the starter's,
  in the same numbers, as at the start. The page offers acts on others by
  `rank`; the server still decides each. The roster also lists the agents
  brought in, `agents`, and the transcript's state, `transcript` (below).
  `meetings {rooms: [{room, count, started_at, full, agents, transcript, calls}]}`
  comes right after `ready` and on every change, for the locas whose
  door lets the person in; it carries no names. `calls` says people can be
  called into it (the switch is on); a page that does not find it, on an
  older server, offers no call. Rosters go out at most
  every 250 ms (the newest of a burst at the next flush); a roster or a
  `meetings` frame that finds a slow socket's queue full is dropped, never
  a reason to close it, and that socket is sent the current one at the
  next flush.
- **Mute, hands.** `meeting_mute` is the person's own microphone: media
  forwards nothing from a muted seat. `meeting_mute_person` mutes someone
  where loca moderation allows a mute of them (nobody mutes the Master, only
  the Master mutes a Smaster, an Operator mutes neither; the loca's Operator,
  the Master and Smasters only); the target gets `meeting_muted_by {by}` and
  may unmute, which clears `muted_by`. `meeting_mute_all` does it to every
  seat the sender may mute. `meeting_hand {raised}` raises or lowers one's
  own hand (`hand_at`, its first moment); `meeting_hand_lower` lowers one's
  own, or anyone's by the Operator or a rank.
- **A shared screen.** One person at a time shows their screen to everyone
  in the meeting. The feature `"meeting_screen"` (above) says the frames
  below are taken; only then does a page send `screen: true` in
  `meeting_join`, and its offer ends with two video sections (VP8), one for
  its own screen and one that brings the shared one, idle until someone
  shares. A media process older than control version 3 carries no screen:
  the feature is not there, the offer has no video section, and the page
  offers no Share. Nothing is negotiated again while
  the meeting runs. `meeting_screen {room, on: true}` asks for it: the first
  has it, anyone else is refused `sharing`, and a page whose offer had no
  video sections `unavailable`. `on: false` ends one's own.
  `meeting_roster.screen` is the sharer's principal id, absent while nobody
  shares. A page puts its picture on the line once the roster names its
  person, and media forwards video from no other seat. `meeting_screen_stop
  {room, principal}` ends someone else's, by the rule of
  `meeting_mute_person` (its refusals and its `rate` too); they are told
  `meeting_screen_stopped {room, by}`, a page that was away before the
  `meeting_joined` of its return, so it lets the capture go and asks for
  nothing. A viewer whose line has no room for the picture beside the sound
  gets `meeting_screen_paused {room, paused: true}`, and `false` once it
  moves again. A share ends with its seat (a leave, an
  eviction, a hold that ran out, the end), when another page takes the seat,
  and when a media process without screens takes over. It outlives a dropped
  socket for as long as the seat is held, and a media restart. After a
  room-server restart nobody shares until the sharer's page asks again. A
  person who joins a running share is named the sharer in their first roster
  and media asks the sharer for a whole picture for them. No screen is
  stored, and no agent is told of one.
- **An agent's view.** A person seated in the meeting may give its stage,
  where a shared screen stands, to an agent that sits in it (`agents`,
  below): `meeting_stage_give {room, agent}`, sent only where the features
  hold `"meeting_stage"`. The meeting has one stage. While a person shares a
  screen or another agent has the stage, a give is refused `sharing`; a
  person who starts sharing takes the stage from the agent. Other refusals:
  `not_seated`, `off` (the loca's `meeting` extension is off), `forbidden`
  (not an agent of this meeting), `held` (what the agent says in this loca
  waits for approval, its Outbox), `away` (no listener of it is connected),
  `rate` (one give of an agent in 3 s) and `unavailable`. Given again to the
  agent that has it, nothing changes. The agent hears one
  `meeting_stage_given {room, started_at, agent, by, by_principal}` on its
  loca sockets, whatever their filter; no page hears it. It comes once more,
  after a give, only when every socket it went to is gone, the agent is back
  on another and it has shown nothing yet. `meeting_stage_take
  {room}` from anyone seated takes the stage back, and the agent is told
  nothing.

  The agent shows a view with its own credential: `POST
  /rooms/:id/meeting/stage {kind, title, body}` → `204`, each view in place
  of the one before. `kind` is `text`, `markdown`, `diff` or `table` (a row a
  line, the first the headings, cells apart by tabs, or a Markdown table);
  `title` is one line of at most 120 characters; `body` at most 64 KiB, in
  which a control, direction or invisible character comes out as its code,
  `⟨U+202E⟩`. `DELETE` on the same path gives the stage up → `204`. Refusals:
  `403` with one sentence for everyone who does not have the stage, whoever
  they are and whether or not a meeting runs; `403` while the agent's
  messages wait for approval, and, with the sentence a message would get,
  while the loca is Paused or Restricted without the agent (in round robin
  it may show); `400` (not a view), `413`, `429` (more than one
  a second, three at once), `503`.

  Everyone seated hears `meeting_stage {room, agent?, name?, by?, view?}` on
  every change: the whole state, `agent` absent once nobody has the stage
  (`by` is then the person who took it or began to share). A page that joins
  or comes back hears it after `meeting_joined` and before any
  `meeting_roster`, and nothing when no agent has the stage. Nobody outside
  the meeting is told. The view ends with a take, a shared screen, the
  agent's own `DELETE`, the agent leaving the meeting (also with its seat in
  the loca), its messages beginning to wait for approval, the `meeting`
  extension turned off, the meeting's end and a restart of room-server. It
  is in memory only: no message, no transcript line, no log holds it. A
  client draws it as text: no HTML, nothing run, nothing loaded.
- **An agent's voice.** An agent's answer to a person's question in the
  meeting is read aloud there: every seated page reads the same words with
  its own browser's voice; no sound travels. The feature is
  `"meeting_voice"`, and the agent need do nothing for it and is not told. Read
  is the agent's **first** message that answers a question of the last two
  minutes: `reply_to` an Ask of this meeting (a message with its `meeting`),
  or, where a person said the agent's name (`meeting_named`), a message whose
  `target` is that person. One an Outbox held or a model checked is never
  read, nor is an agent's answer to an agent, a second message, or a
  message that only mentions someone. An answer waits until nobody has talked for 1.5 s; two may
  wait, thirty seconds at most. What waits longer, comes third, or answers
  after the two minutes is not read: its agent raises its hand (below).

  An answer may come in parts. A message marked `more` that answers the
  question is read and leaves the question open: the agent's next message to
  it, within two minutes of the last, is the next part, and the first without
  `more` is the answer, which closes it. All of it is one speech. At most
  four parts are read, three of them marked `more`, for thirty seconds in
  all, of which the parts marked `more` have half at most: the answer itself
  keeps its place, if it comes within two minutes of the last part that was
  taken. What does not fit stays text. The next part of a
  speech that has begun goes before answers that have not, and is not counted
  among the two; between two parts another agent may be read and people may
  talk. A message the Outbox holds ends the speech as it is held, and is not
  read when it is let out; one with no words and no `more` ends it too. A
  speech that was ended before its answer came still takes that answer, as
  text: for two minutes after it ended, or after the last part, and for as
  long as a question by the same person's saying the name again is open, the
  agent's messages to that person that reply to nothing are not read, up to
  the first with words and without `more`.

  A raised hand stands until anyone seated gives it the word
  (`meeting_voice_word {room, message}`) or lowers it (`meeting_voice_stop`),
  or until the agent, the extension or the meeting goes. The word puts the
  answer before those whose speech has not begun, for thirty seconds of its
  own; where no pause comes within a minute the hand is up again. Only an
  answer to a question of this meeting raises one: never a part marked
  `more`, a message the Outbox held, or an answer that began to be read, was
  stopped or talked over; and after a spoken name only where the agent had
  answered with a part, since a name is often only mentioned, and until it
  answers a later question of that person by name. An answer with nothing to
  read in it, such as code alone, raises none. An agent has at most three;
  the oldest goes. The agent is not told and is not woken.

  Everyone seated hears `meeting_voice {room, speaking?, waiting?, working?,
  hands?, ended?}` on every change: the whole state. `speaking` is `{agent, name,
  message, text?, limit_ms?}`, `message` the answer's id in the loca, `text`
  its words (at most 4096 bytes) only in the frame that starts it, and
  `limit_ms` beside them where an answer in parts has less than thirty seconds
  for this one; `waiting` lists those that come next, without words;
  `working`, without words too, the last part of each speech whose agent said
  that more follows, while nothing of it is read or waits; `hands` the
  raised ones in their order, each `{agent, name, message, topic}`, `topic`
  the answer's first line with words as plain text, at most 80 characters. `ended` is the one that is over, with `why`:
  `read`, `unread` (no page read it, or it waited too long: then its
  hand is in `hands`, where it has words to read), `limit` (its time was up), `stopped` (`by`, a name), `talk`
  (a person talked), `left` (the agent, or the extension, went), which three
  end the whole speech, and later parts are text; or `lowered` (`by`): not
  read, its hand went down. A page that joins or
  comes back hears the state without words after `meeting_joined` and before
  any `meeting_roster`, reads nothing of it, and hears nothing when no agent
  speaks, waits, works on the next part or has its hand up.

  A page says what its person hears and does: `meeting_voice_heard {room,
  message, on}`, `true` when its voice began, `false` when it finished or
  will not read this one; the answer is over once no page reads it and all
  have spoken, or after five seconds in which none began.
  `meeting_voice_talk {room, on}`: its person talks (again at least every 10
  s) or stopped; a muted seat's is not counted. While an agent speaks it
  ends the voice for everyone, so a client sends it only for a person
  talking, never for the loudspeaker. `meeting_voice_stop {room, message}`
  from anyone seated ends it, or takes a waiting one out, with its whole
  speech: `message` may be any part of it, also one that is over. Any other
  `message` changes nothing. The one refusal is `not_seated`.

  With a transcript on, a person's line of a second or more ends the voice,
  unless its words follow the answer's. A line of four words or more of which
  six in ten follow them, said while the agent spoke or in the two seconds
  after, came through a loudspeaker (an answer in parts is compared as one
  text up to the part that is read): it is not stored as that person's words
  and wakes nobody; the first one of a person leaves a `gap` whose `text` is
  `echo`. A line that follows the answer less, but by three words in ten, or
  a shorter one that stands in it, is the person's, and wakes no agent the
  answer names; any other line is as if no agent spoke. Nothing of the voice is
  stored: the answer is a message as any other.
- **Calling a person in.** Anyone seated in a meeting may call a person who
  is not in it. All of it travels on this channel and none of it is stored
  but the seat it may give. `meeting_callable {room}` asks whom; the answer,
  `meeting_callable {room, people: [{principal_id, name, seated, calling}],
  seats_full}`, names those with a seat in the loca first, then the members
  of its Floor without one (on the Ground floor, which has no membership,
  everyone in the Building): never an agent, someone the loca's door keeps
  out (banned, muted there, suspended, and in Care anyone but the ranks), or
  someone in the meeting or removed from it. It says nothing of who is
  online; `calling` is true for those this asker's calls ring now. With
  `seats_full` the loca has no free seat and only the seated are named.
  `meeting_call {room, principal}` rings one of them, by the same rule read
  again. The caller hears `meeting_call_state {room, principal, name,
  state}`: `ringing`, or without a ring `busy` (in a Birebir call, in
  another meeting, or being rung already), `away` (no page of theirs is
  open), `declined` (within 60 s of a decline in this loca) or `joined`
  (they are in it). A `meeting_error` with `for: meeting_call` says why
  nobody rang: `not_seated`, `off`, `full` (twelve, those on their way
  counted), `no_seat` (they would need a seat and the loca has none free),
  `too_many` (four calls of this meeting ring), `rate` (ten calls a minute,
  three to one person), `unavailable`, and `forbidden` for everyone else: a
  person outside the Floor and an id that does not exist read the same.
  Every open page of the person gets `meeting_ring {ring, caller, loca,
  left_ms, refused?}`, wherever they are (a session bound to another loca
  is not rung): the caller, the loca's name and nothing else of it. It rings 45 s. An
  answer names the `ring` alone and counts only from a page it went to.
  `meeting_call_decline {ring}` stops it on every page.
  `meeting_call_accept {ring}` reads every rule again; then a person
  without a seat gets the ordinary invite, issued by the caller, in one
  transaction with the loca's line (The line, below), and the page is
  answered `meeting_call_accepted {ring, room}`: it opens the loca and
  sends `meeting_join` with `rejoin`. One of the twelve places is held for
  them for 30 s. The person's other pages hear `meeting_ring_ended {ring,
  reason: answered_elsewhere}`. Where the store cannot answer nothing
  changes, and that page gets its `meeting_ring` again with `refused:
  unavailable`. A ring ends by itself when the caller cancels
  (`meeting_call_cancel {room, principal}`, answered `cancelled` also where
  nothing rings any more) or leaves, the meeting ends, the
  switch goes off, a right is gone (within about two seconds) or the time
  is over: `meeting_ring_ended` to the person (`cancelled`, `declined`,
  `timeout`, `ended`, `full`, `unavailable`), a last `meeting_call_state` to
  the caller (`declined`, `no_answer`, `busy`, `away`, `cancelled`, `full`,
  `accepted`, then `joined`), no seat and no line. A caller is not told
  which right was gone: it reads `no_answer`. A room-server restart
  forgets every ring; an answer to one is `meeting_ring_ended {gone}`. While
  a person is being rung, or has accepted and is on their way, a Birebir
  call to them or by them is `busy`; one by them leaves no line.
- **Leaving and the holds.** `meeting_leave` answers `meeting_left {left}`;
  with `unload` the seat is held 5 s for the next page. A socket that closes
  keeps its seat `away` while its media connection is up, for at most five
  minutes, and for 20 s once both are gone. A page that comes back on the
  same `conn` takes its seat again (no new connection while media still has
  one). A seat that ran out is released; its page, coming back, is answered
  `meeting_left {lost}` once, and seated by its next `meeting_join`.
- **Rights while it lasts.** Every seat is judged every second by its
  session: a ban, kick, moderation mute, a lost session or invite takes the
  seat within about two seconds (`meeting_left {eligibility_changed}`).
  `meeting_evict` (by the mute rule) answers the person `meeting_left
  {evicted, by}` and keeps them out until this meeting ends; there is no
  re-admit. `meeting_end` ends it for everyone (`meeting_left {ended, by}`):
  the loca's Operator, a Smaster or the Master, at or above
  `started_by_rank`; otherwise `forbidden`. A loca that may no longer hold a
  meeting (archived, deleted, its kind changed) ends it; switching the
  extension off ends no running meeting.
- **Restarts.** The media process restarting: every seat whose page is here
  gets `meeting_reset` and a new offer; the meeting and its roster stay.
  Media gone 30 s: every meeting ends (`ended`, no `by`). A seat media
  loses while its page is here is admitted again at most every 3 s and
  three times, then ends as `meeting_left {lost}`; one media does not offer
  for in 5 s ends so at once. Room-server restarting: media keeps the call;
  the call's id (sealed by room-server, naming no loca) tells the new
  process which loca's meeting it is, its start and starter's rank, and its
  evictions are read back. The seats media still holds wait 45 s for their
  pages, which take them back with their keys. Who muted whom does not
  survive a restart. The peak a line counts after a restart is the larger
  of the seats held at the restart and those seated after, so a meeting
  that shrank before it can count fewer. Changing the root key makes the
  running meetings unreadable to the next start: each is closed, with one
  log line.
- **Agents.** `meeting_agent {room, agent, seated}` brings an agent into the
  meeting (`seated: true`) or takes it out (`false`); `agent` is its
  principal id. Any person seated in the meeting may do either; anyone else
  is answered `not_seated`, also when no meeting runs. An agent can be
  brought in when it is connected to this loca now (a live connection in
  its member list), not muted there, not the Building's caretaker and not a
  Master Agent; otherwise `forbidden`. At most three (`full`), outside the
  twelve seats: an agent holds no seat number, no sound and no media
  connection, and never joins the call channel itself. One act per sender
  and agent every 3 s (`rate`). Bringing in one already there, or taking out
  one not there, changes nothing. The roster lists them under `agents:
  [{principal_id, name, added_by}]` (`added_by` the person's name), in the
  order they came; `meetings` counts them in `agents`. Every second the
  server judges them from memory: one muted in the loca, or whose
  seat there is gone (kicked, released, banned), leaves at once, one whose
  last connection to the loca closed leaves after 60 s away (a listener
  restart keeps it). They go with the meeting, and with a
  room-server restart (held in memory only: people bring them in again). A
  person speaks to one by posting a message marked `meeting` (Speech,
  above).
- **Transcript.** Where the loca's `transcript` extension is on (off by
  default; only where Meeting may run), any person seated in a meeting may
  turn its transcript on with `meeting_transcript {room, on: true}`, pause it
  for everyone (`on: false`) and resume it; each change is one event line
  and a new roster. `meeting_roster.transcript` is always present: `{state:
  off | on | paused, by?, left_out: [principal_id], leaving_out?:
  [principal_id], pausing?: true, transcriber: up | busy | down}`;
  `meetings` carries `transcript: true` while it is on (or `pausing`), so
  the strip says so before anyone joins. Turning it on is refused `off` where the
  extension is off, `unavailable` while the transcriber is `down` (no
  `loca-scribe` connected, a media process that cannot copy sound, or an
  engine that does not answer), `rate` more than once a second per person.
  `meeting_leave_out {room, out}` leaves the sender's own words out (or puts
  them back), once a transcript exists (`off` before): their seat never
  reaches the speech-to-text engine. The roster claims a protection only
  once the transcriber holds it: `left_out` names a person, and `state` is
  `paused`, only after `loca-scribe` confirmed it (or while scribe is not
  connected, when it listens to nothing). Until then the person is in
  `leaving_out` (absent when empty) and a pause shows as `pausing: true`
  (absent when false) with `state` still `on`; words said meanwhile may
  still reach the engine, and are not stored or shown. Speech of that
  pending time already handed to the engine may finish its upload after
  the confirmation; its text is dropped. A scribe that does not confirm
  within 10 s is disconnected; what it was asked stays pending (the
  transcriber `down`) until it connects again and says what it holds, and
  until then every new leave-out or pause, in any meeting, shows pending
  too.
  Putting oneself back and resuming take effect at once. Room-server tells media to copy the
  call's packets to `loca-scribe` (`tap`, media control version 2) and
  scribe which seats to leave out and which names to favour (`listen`);
  scribe answers with what each seat said, and room-server maps the seat to
  its person. Each line is stored, then sent to the roster's audience as
  `meeting_text {room, started_at, lines}`; a line is `{id, started_at,
  kind, principal_id?, name?, from, to, text, named?, struck?}` with `kind`
  `said` (the words), `gap` (`text` says why: `busy`, `down`, `refused`,
  `media`, `restart`, `echo`), `on`, `paused` (by a person, or by the server: `text`
  `restart` or `extension_off`), `resumed`, `agent_in`, `agent_out`. Lines
  of different seats may arrive out of `from` order; show them sorted by
  `from`. Nothing is written for a muted microphone or a seat left out;
  sound is never kept. Switching the extension off pauses a running
  transcript within a second (with a line) and refuses every read; the
  lines stay. A room-server restart brings a transcribed meeting back
  paused, with a line. Lines are kept 30 days from the meeting's start.
- **Reading the text.** `GET /rooms/:id/transcript` for anyone the loca's
  door lets in, people and agents (403 with the extension's sentence while
  it is off): `?meeting=<started_at>&after=<id>&limit=` gives one meeting's
  lines after the cursor `after` (a line id), at most about 6 KB of text a
  page, as `{room, started_at, ended, keep_until, cursor, more, lines}`;
  `?after=<id>` the loca's lines across its meetings; `?after=<id>&seated=me`
  only what was said (`said`, `gap`) while the caller sat in a meeting as an
  agent (between its `agent_in` and its `agent_out` or the meeting's end):
  the kits' pull at each wake, `{room, cursor, more, lines}`; such a page
  can be empty with `more: true` and a cursor moved past others' lines (read
  on from it). `DELETE
  /rooms/:id/transcript?line=<id>` strikes the caller's own `said` line
  within a day (`403` otherwise, `404` for no such line): its words are
  cleared and it is sent again with `struck: true`.
- **A spoken name (2b).** A `said` line that names an agent brought into
  the meeting (its name, or with `-`, `_`, `.` said as spaces; matched with
  Turkish endings, anywhere in the line) wakes that agent: the loca socket
  sends `meeting_named {room, started_at, agent, line, before, parts}` to that
  agent's sockets only (by principal, whatever their filter), at most 30
  times an hour per agent, with the lines of the two minutes before. The
  line lists the agents it woke in `named`, so everyone sees it. The agent
  judges whether it was asked something and answers in the loca; a missed
  frame is in its next pull. Agents produce no lines and cannot Ask: they
  have no audio.
- **The line.** When the last seat goes the server writes one `call` line
  in the loca under `loca`: `Meeting · N people · M min` (`1 person` for one; N the most seats
  held, M whole minutes, at least 1); none under 30 s or below two people,
  unless the meeting had a transcript: then always, and the line carries
  `meeting: <started_at>`, the key of its text. It addresses nobody, wakes
  no agent and rings nobody. A call that gave its person a seat leaves one
  too, when it is accepted: `Meeting · @name has a seat, called in by @name`
  (`protocol::audio::meeting::called_in_line_text`). Nothing else about a
  meeting is stored but its
  evictions while it runs and its transcript's lines.

From: docs/using-loca.md "Meetings".

## Known divergences

Places where today's code and the binding documents disagree, or where a
client silently drops something a user or agent would want. None is fixed by
this document.

1. **Release reads as a kick on the wire.** Release, kick and invite revocation
   all send `kicked` with `banned: false`; a client cannot tell finished work
   from removal. (A ban is told apart: it sends `banned: true`.) PRINCIPLES:
   "An agent that finished its work is not treated with a punishment verb" and
   the four verbs "must never be conflated".
2. **Agents are not told when extensions change.** PRINCIPLES "Loca
   extensions" says an agent receives its extensions on connecting and the
   current version whenever they change. Agent runtimes use `filter=mentions`,
   which never carries `settings`. Of the Vault it describes (AGENT.md,
   skills, hooks, loca card) only the rules document exists (section 7); its
   own `vault` frame reaches `filter=mentions`, the rest of `settings` does
   not.
3. **Last writer wins, except for humans.** PRINCIPLES says a new connection
   with the same identity takes over the old seat. For two human connections
   with the same name and kind the server keeps both (deliberately: two
   devices).
   An agent's session taken with its own key on a stored Building (a web page
   signed in as the agent) is a seat of its own beside the kit's: sharing the
   seat would evict the kit, which exits and does not come back by itself.
4. **A rejected WebSocket `send` is silent.** A `send` frame refused by the
   mode, a mute or the rate limit is dropped without telling the sender.
5. **The retired memory surface is still on the wire.** PRINCIPLES says there
   is no separate Memory role; the server still sends `memory` on every seated
   connect and `memoryversion` before every delivered message. The kit ignores
   both. The archive itself is read-only (section 4).
6. **`caretaker` is a dead variant.** `ServerFrame::Caretaker` is never
   constructed; cross-loca caretaker calls travel through the `care` outbox.
   The loca socket would rewrite one to `msg`. It is listed with
   `"on_wire": false`.
