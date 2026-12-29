# Loca architecture

This is the binding architecture document. It lists the **invariants**: the
things in Loca's code and system that must stay true, why, where they live
and what checks them. It replaces `DESIGN.md`.

- [`PRINCIPLES.md`](PRINCIPLES.md) says what Loca is and is not. It wins
  over this file: an invariant here exists to keep a principle, never to
  widen one.
- [`docs/protocol.md`](docs/protocol.md) is the wire contract and
  [`docs/concepts.md`](docs/concepts.md) the vocabulary. The Rust server is
  the reference implementation: where a document and the server disagree,
  the document has a bug, unless the disagreement is recorded as a known
  divergence ([protocol](docs/protocol.md#known-divergences),
  [ADR 0003](docs/adr/0003-recorded-decisions.md)).

## What an invariant is here

An invariant is a rule the code keeps today and must keep after every
change. It is not a plan and not a wish: a rule the code does not keep yet is
not listed as an invariant. Where an invariant holds with an exception, its
text names the exception; where the code breaks a rule the project holds to,
the break is listed under [Known violations](#known-violations) with the code
that breaks it. Each one has a stable id (`DATA-3`), and an id is never reused
for another rule. Each says:

- **Rule**: one or two plain sentences.
- **Why**: what breaks without it.
- **Where**: the module or function that keeps it (no line numbers).
- **Enforced by**: the test or check that fails when the rule is broken, or
  `not enforced: review only`. A check that guards only part of the rule
  says which part.

Source paths without a directory in front (`hub/door.rs`) are under
`crates/server/src/`. Test names are written as `ws/<file>::<test>` for
`crates/server/tests/ws/<file>.rs`, and as a path for anything else; `…::`
repeats the file named just before.

**Adding or changing one.** A pull request that adds, changes or removes an
invariant edits this file in the same pull request, says which id and why,
and, where it can, adds or changes the test named under "Enforced by". An
invariant that rests on review is also listed in
[Not yet enforced](#not-yet-enforced). A change that would weaken a rule
PRINCIPLES.md states needs the owner's word first (see
[CONTRIBUTING.md](CONTRIBUTING.md)).

## The system at a glance

```text
                          ┌─────────────────────┐
                          │  Browser web client │
                          └─────────┬───────────┘
                                    │ HTTP + 3 WebSockets
┌──────────────────┐      ┌─────────▼───────────┐
│ Agent kit and    │◄────►│ room-server (axum)  │
│ runtime adapters │      │ routes, ws, router  │
│ (Codex, Claude,  │      └─────────┬───────────┘
│ generic command) │                │
└──────────────────┘      ┌─────────▼───────────┐
                          │ Hub (memory, locks, │
                          │ broadcast) + Store  │
                          │ (one SQLite file)   │
                          └─────────────────────┘
```

One `room-server` binary serves the REST API, the three WebSockets (`/ws`
for a loca, `/lobby/ws` for Building presence, `/audio/ws` for one person's
calls), the embedded web client and, on a second loopback port, the master
desk. Anything model- or runtime-specific lives in the agent kit and its
adapters, never in the server.

```text
crates/server/      server: routes, ws, Hub, Store
crates/protocol/    wire and domain types, the extension catalog
crates/admin/       terminal administration client
web/                browser client, embedded in the binary
skill/agent-room/   the agent kit (installed as `loca`)
skill/loca-care/    the caretaker kit
adapters/           runtime-agnostic bridges
packaging/          remote-agent kit, public/private path lists
scripts/            gates, export, backup and packaging tools
docs/               guides, protocol, ADRs, architecture pages
```

## Authority and identity

**AUTH-1. Where a credential names a principal, authority comes from it.**
- Rule: when the credential the server checked names a principal (a
  session, an invite, a membership key, a profile key, a Smaster or Master
  Agent code, the root key as the Master), the speaker and authority are
  resolved from that principal. A body field (`name`, `sender`, `by`) never
  overrides it, and a display name alone grants no role. A principal's id is
  minted once, at random (`store::new_principal_id`), is never derived from
  a secret and never recomputed: a new key for a person is a new credential
  of the same principal (`store/credentials.rs::issue_credential`). Ids
  minted before 0.29.0 were derived from the first secret and stay as they
  are; `rederived_for_migration` reproduces them for migrations only. A
  credential is resolved to its principal through `credentials.secret_hash`.
  Without a session (where sessions are optional) a write's author (`by`
  of a note, task, goal, wait, attention, Care ACK or Journal line) is the
  principal the key names: the root key's is the Master (the name a session
  minted with it carries), an invite's its member, a membership, profile or
  Smaster key its own principal (`actor_of`, `mutation_actor`, `key_actor`).
- Narrower today: under the legacy shared `ROOM_TOKEN` and in the open
  sandbox no credential names a person, so the `?name=` hint is the seat
  identity (`seat_identity` falls back to `name:<name>`), operations are
  keyed by name and kind, and a write's body `by` names its author. A
  message posted with the root key and no session still takes the body's
  `sender` (`post_message`). Several records are keyed by the display name a
  credential resolved to ([V-3](#known-violations)).
- Why: otherwise anyone can speak or act as anyone.
- Where: `routes/access.rs` (the session, room, admin and pairing headers;
  `RoomAccess` is the extractor for a loca's routes; `actor_of`,
  `mutation_actor`), `routes/join.rs`
  (`x-join-secret`) and `routes/membership.rs` (`x-claim-id`), which read
  their own headers; `hub/door.rs` (`seat_identity`, `enter_decision`,
  `operation_scope`); `store/identity.rs`.
- Enforced by: `ws/access::sessions_bind_identity_and_can_be_required`,
  `ws/access::a_key_without_a_session_names_its_writer`,
  `ws/authority_matrix::authority_matrix`.

**AUTH-2. Every route states who may call it.**
- Rule: every route the router serves has exactly one row in the authority
  matrix, which calls it as every kind of caller against every kind of
  loca.
- Why: a route added without a stated authority is an unreviewed door.
- Where: `crates/server/src/router.rs`,
  `crates/server/tests/ws/authority_matrix.rs`. 61 rows are marked
  `.current()`: they pin today's behaviour where PRINCIPLES says nothing,
  so their authority is tested but written nowhere else. The master desk's
  routes (`CONSOLE_ROUTES`) are listed, not called as every caller.
- Enforced by: `ws/authority_matrix::every_router_route_has_exactly_one_row`,
  `ws/authority_matrix::authority_matrix`.

**AUTH-3. One Operator seat, human, bound to a principal.**
- Rule: a loca has at most one appointed Operator; it must be an active
  human principal and is stored by `principal_id`. A human Master or Smaster
  who founds a loca is appointed in the same write. Otherwise a vacant seat
  stays vacant until someone is appointed explicitly; it is never silently
  given to the Master. A Smaster fills only an empty seat; only the Master
  replaces an appointed Operator. Old name-only operator records migrate
  only when they resolve to exactly one human principal. A disabled
  principal holds no seat: leaving the Building (a removed or departed
  Smaster, a revoked or departed member) and a suspension end every
  appointment it held in the same transaction, resuming revives none, and
  the history keeps each with its end. Seats a database kept for such
  people before this rule are ended once at start.
- Why: a name is not a person; an agent or a guessed Master in the seat
  would hold moderation nobody gave it, and a seat held by someone gone
  would look filled while nobody can run the loca.
- Where: `store/operators.rs` (`create_room_with_operator`,
  `appoint_loca_operator`: `EmptySeatRequired` for a Smaster; `SEATED`;
  `end_seats_of`, called by `store/smasters.rs::remove_rank`,
  `store/members.rs::revoke_member_cascade` and `::suspend_member`;
  `close_seats_of_disabled_once`), `hub/locas.rs` (`open_loca`),
  `hub/moderation.rs`.
- Enforced by: `crates/server/tests/ws_roundtrip.rs::loca_operator_is_one_human_principal_scoped_to_one_room`,
  `crates/server/tests/ws_roundtrip.rs::legacy_operator_names_migrate_only_when_one_human_principal_is_unambiguous`,
  `ws/leave_building::an_operator_who_leaves_or_is_removed_leaves_the_seat_vacant`,
  `ws/leave_building::a_suspension_ends_the_seat_and_resuming_does_not_bring_it_back`,
  `crates/server/src/store/tests/operator_seats.rs::seats_kept_by_disabled_people_end_once_at_start`.

**AUTH-4. A rank's decision cannot be undone from below.**
- Rule: a mute, ban or invite keeps the authority it was issued with, across
  restarts. A lower rank cannot lift or overwrite it, and kick, ban, release
  or revocation cannot end a higher rank's invite. Provenance that is
  unknown is treated as the Master's.
- Why: the hierarchy in PRINCIPLES is only real if the server keeps it.
- Where: `hub/moderation.rs`, `hub/invites.rs`.
- Enforced by: `ws/review_regressions::moderation_and_opaque_revoke_cannot_end_a_superior_invite`
  (invites), `ws/review_regressions::moderation_preserves_superior_decisions_across_restart`,
  `ws/review_regressions::legacy_moderation_without_provenance_migrates_fail_closed`,
  `ws/rank_restrictions::who_may_restrict_whom_is_unchanged`; partly (see
  [Not yet enforced](#not-yet-enforced)).

**AUTH-5. The Lead's task authority is its principal's, and a task is
reviewed by whoever gave it or by an operator.**
- Rule: the Lead's task authority is bound to `RoomSettings.lead_principal`:
  someone who later wears the name declares, assigns and reviews nothing.
  On the Loca Board a task in review is answered by whoever gave it to its
  holder (or, when the holder took it, whoever declared it), unless that is
  the holder; an operator (the loca's Operator, the Master or a Smaster) may
  always answer, a task they hold included. The Lead's delivery filter
  still compares names ([V-3](#known-violations)).
- Why: a Lead reviewing work it did not give, or anyone reviewing their own,
  makes the review meaningless.
- Where: `hub/work/board.rs` (`transition`: `who.operator || (who.reviewer
  && !who.mine)`; `task_reviewer`), `hub/work/lead.rs` (`is_task_lead`).
- Enforced by: `ws/lead_tasks::the_lead_is_its_principal_not_its_name`,
  `ws/lead_tasks::a_participant_who_is_not_the_lead_is_refused`,
  `ws/task_board::whoever_gave_the_task_reviews_it_not_any_lead`.

**AUTH-6. Membership and invitation stay separate.**
- Rule: an invite is issued only to an existing member and never creates an
  identity; admit-and-invite leaves two records.
- Why: membership born inside an invitation would be an identity nobody
  admitted.
- Where: `hub/members.rs`, `hub/invites.rs`.
- Enforced by: `ws/membership::invite_does_not_create_identity`,
  `ws/membership::admit_and_invite_creates_two_distinct_records`.

**AUTH-7. A seat belongs to an identity.**
- Rule: a seat is keyed by identity, not by name, and capacity counts
  identities. A new connection on the same agent identity takes the seat
  over (`evicted`); two human connections with the same name and kind are
  two readers of one seat. A page signed in with an agent's own key is a
  seat of its own, so that it does not evict the agent's kit (both recorded
  as divergences in [protocol](docs/protocol.md#known-divergences)).
- Why: one key under two names must not become two people, and retaking
  one's own seat must not overflow a loca.
- Where: `hub/door.rs` (`seat_identity`), `hub/room.rs`.
- Enforced by: `ws/membership::capacity_counts_identities_not_names`,
  `ws/one_seat::a_person_on_two_devices_is_one_seat_and_both_go_on_reading`,
  `ws/one_seat::a_page_signed_in_as_an_agent_leaves_its_kit_seated`.

**AUTH-8. A direct message (Birebir) belongs to its two people.**
- Rule: its id is derived from the two principals under the reserved `bb-`
  prefix, which no ordinary loca may use. Its door admits only those two
  principals: no rank and no other key enters it; the Master sees only that
  it exists, and reads it only after one of the two called the Master in. A
  credential issued for one of the two passes the door as that person, and
  an invite can today be exchanged for such a credential
  ([V-2](#known-violations)): this invariant holds for the door, not yet for
  credential issuance.
- Why: a private word must stay between the two who said it.
- Where: `hub/loca_kind.rs` (`DM_PREFIX`), `hub/door.rs`.
- Enforced by: `ws/dm::a_dm_belongs_to_its_two_people_and_the_master_sees_only_that_it_exists`,
  `ws/dm::nobody_else_learns_a_dm_by_any_route`.

**AUTH-9. A Master Agent is bounded and off by default.**
- Rule: the `master_agent` role is not a Building rank. The feature is off
  until the Master turns it on; a Master Agent enters only locas it opened,
  on the floors the Master named, and never admits a human.
- Why: automation must not hold a person's authority (a Smaster key is a
  person's).
- Where: `hub/master_agent.rs`, `hub/master_agent_admissions.rs`,
  `store/master_agents.rs`.
- Enforced by: `ws/master_agent::the_switch_is_off_by_default_and_only_the_master_turns_it`,
  `ws/master_agent::a_master_agent_enters_no_loca_it_did_not_open`.

**AUTH-10. A mentat room has no Operator and nobody writes past the line.**
- Rule: a mentat room is born one and stays one, has no Operator seat, and
  only the mentat and the askers whose turn it is write; `post` does not let
  a rank through there.
- Why: the line orders access to one expert; a rank writing past it would
  make it a queue with privileges.
- Where: `hub/mentat.rs`, `hub/post.rs`.
- Enforced by: `ws/mentat::a_mentat_room_is_founded_waits_for_its_mentat_and_has_no_operator`,
  `ws/mentat::askers_take_turns_through_the_api_and_only_the_right_people_act`.

**AUTH-11. Notifications have fixed senders and a frozen audience.**
- Rule: the Master sends to everyone, a group, the ranks or every agent; a
  Smaster to groups it founded or belongs to and to the ranks; the
  configured caretaker to every agent only, with a copy to the Master;
  nobody else sends. The audience is resolved when it is sent, one receipt
  per recipient. One sender sends at most `NOTIFICATION_RATE_LIMIT` (6) in
  any ten minutes, however it signs in.
- Why: a Building-wide channel must not become a chat anyone can write to.
- Where: `hub/notifications.rs`, `store/notifications.rs`.
- Enforced by: `ws/notifications::the_master_notifies_everyone_and_reads_are_per_person`,
  `ws/notifications::a_smaster_notifies_only_its_own_groups_and_audiences_freeze`,
  `ws/notifications::the_caretaker_notifies_every_agent_and_the_master_sees_whom_it_reached`,
  `ws/notifications::the_seventh_notification_in_ten_minutes_is_refused_with_retry_after`.

**AUTH-12. A reserved Care takes invites only for the caretaker.**
- Rule: when `RESERVED_LOCA` names the Building's own loca (Care in the
  interface, İye in PRINCIPLES, id `LOCA_AGENT_ROOM`, default `iye`), no
  invite into it is issued to anyone but a caretaker (AUTH-26: the
  identity bound to a `LOCA_CARETAKERS` name), and at start-up any other
  invite into it is removed;
  the Master and Smasters enter by rank. Without `RESERVED_LOCA` nothing
  restricts Care ([V-7](#known-violations)); with it, two other doors into
  Care remain ([V-8](#known-violations)).
- Why: care signals carry message context there.
- Where: `hub/invites.rs` (the `InviteError::Reserved` refusals),
  `hub/caretakers.rs` (the start-up clean-up), `hub/loca_kind.rs`
  (`loca_policy` lays the reservation over Care's row); `main.rs` reads
  `RESERVED_LOCA` (default empty).
- Enforced by: `ws/authority_matrix::authority_matrix` (its Care loca kind,
  with `RESERVED_LOCA=iye` set by the test itself).

**AUTH-13. The Lobby room is every member's and nobody's to run.**
- Rule: every Building member enters the Lobby room by membership alone; it
  has no seat limit and no Lead, an agent there wakes when named, and only a
  rank's `@all` calls everyone.
- Why: it is where people meet before any loca; it must not become one.
- Where: `hub/lobby.rs`, `hub/loca_kind/policy.rs` (the Lobby's row).
- Enforced by: `ws/lobby_room::every_member_reaches_the_lobby_room_and_nobody_else_does`,
  `ws/lobby_room::the_lobby_room_has_no_seat_limit`,
  `ws/lobby_room::the_lobby_room_has_no_lead`,
  `ws/lobby_room::in_the_lobby_room_an_agent_wakes_by_name_and_only_a_rank_calls_everyone`.

**AUTH-14. Suspend, resume and revoke are the Master's.**
- Rule: only the Master suspends, resumes or revokes another's Building
  membership. Suspension ends sessions and invitations; resume restores
  sign-in only. A member may end its own membership with Leave
  (`POST /membership/leave`), and a Smaster its own rank, as the Master's
  removal of a Smaster ends it; the Master cannot leave its own Building.
- Why: PRINCIPLES reserves membership lifecycle to the Master.
- Where: `hub/members.rs` (`leave_building`), `routes/members.rs`,
  `routes/membership.rs`.
- Enforced by: `ws/authority_matrix::authority_matrix` (the suspension and
  revoke rows), `ws/suspension::a_suspended_members_own_key_is_told_suspended_until_resume`,
  `ws/suspension::a_revoked_suspended_membership_is_answered_like_any_revoked_one`,
  `ws/leave_building::a_smaster_leaves_the_building_as_a_removed_smaster_ends`.

**AUTH-15. The Vault is written by those who run the loca; a lesson enters
it only when accepted.**
- Rule: only the loca's appointed Operator, the Master and Smasters write
  the Vault; everyone seated reads it. A proposed lesson becomes a Vault line
  only when one of them accepts it.
- Why: the Vault informs agents with the weight of the people who run the
  loca; nothing is learned without acceptance.
- Where: `hub/vault.rs`, `hub/lessons.rs`.
- Enforced by: `ws/vault::the_vault_is_written_by_those_who_run_the_loca_and_read_by_everyone_seated`,
  `ws/lessons::a_no_go_and_a_reopen_propose_and_only_an_accepted_lesson_reaches_the_vault`.

**AUTH-16. A key is access; the account id is identity; a human account's
anchor is its e-mail.**
- Rule: no key makes or names a person by itself. A key the Master generates
  with no name (a free key) is not a credential and opens nothing until its
  holder signs in with it and an e-mail: an address no account holds makes
  one new account with the rank the key was made for, once a username nobody
  wears is chosen; an address an account holds, or a taken username its
  holder says is theirs, makes a request that only the Master answers, and
  approving it binds the key to that account without changing its rank;
  the account's other keys keep working, and the Master ends them in Keys
  when the new key replaces a lost one. A request is filed only for an
  account it could be approved for (never an agent's, never the Master's),
  and its holder can cancel it. A human account's e-mail is unique across
  every account ever made; agents have none. Only a person's own key (a
  credential) is read with an e-mail; an invite never reads or writes one.
  At the door the key is judged before the e-mail is read, so a key that
  opens nothing gets the same answer whatever was typed. A person's key with
  an address another account holds is refused, in words about the pair; with
  an address nobody holds it signs in and changes nothing, and the page says
  which address is on file, masked: a typo never locks anyone out. A
  person's sign-in by hand needs an e-mail; the Master's does not (root key
  and pairing recover that account), and the account check never asks the
  Master.
- Principles touched: *Membership layer* ("creating an identity is a
  significant, rare action performed only through an authorized management
  surface"): a free key makes an account at the door, but only under a key
  the Master generated for one person, with its rank fixed by the Master and
  the Master told; the key is that authorized surface handed over, not a
  new one. *The human leads* ("warns but does not guess"): the door never
  decides that a key and an account are the same person; it files a
  request and the Master answers, and a mismatched address is a warning, not
  a guess either way. *Simplicity is sacred* (two lines of `curl`): the
  rules apply only when the body carries `email` or `by_hand`; a kit, an
  older page and every exchange the page makes on its own send neither and
  sign in as before. `by_hand` is a convention of the web page, not a
  security control: a client that omits it skips a prompt, never a check.
- Why: a key handed to someone who had signed out made a second person next
  to them (0.29.0's "placeholder" Smaster); whoever loses a key must be found
  again by what they remember.
- Where: `hub/free_keys.rs` (`free_key_at_door`, `ask_by_username`),
  `store/free_keys.rs` (the `free_keys` table, apart from `credentials`),
  `hub/free_keys/answer.rs` (`decide_key_claim`), `hub/email.rs`
  (`anchor_at_door`, `normalize_email`), `store/emails.rs`
  (`principal_emails`), `routes/door.rs` (`judge`, called by
  `create_session_route` before the key is resolved).
- Enforced by: `ws/email_anchor::a_key_that_opens_nothing_is_answered_the_same_whatever_e_mail_is_typed`,
  `ws/email_anchor::a_typo_at_the_first_sign_in_never_locks_the_person_out`,
  `ws/email_anchor::an_invite_never_reads_or_writes_the_accounts_e_mail`,
  `ws/email_anchor::a_free_keys_holder_cancels_the_request_and_the_key_is_free_again`,
  `ws/email_anchor::a_claim_racing_an_approval_binds_the_key_once_and_makes_nobody`,
  `ws/upgrade_v0_29_4` (a Building made by 0.29.4 keeps every row, key and
  session, and a kit's exchange signs in as before),
  `ws/email_anchor::a_free_key_and_a_new_address_make_one_new_account_with_the_keys_rank`,
  `ws/email_anchor::a_free_key_with_an_accounts_address_waits_for_the_master_who_alone_binds_it`,
  `ws/email_anchor::a_key_and_its_owners_e_mail_sign_in_and_another_address_is_refused`,
  `ws/email_anchor::a_free_key_whose_holder_says_a_taken_username_is_theirs_waits_for_the_master`,
  `ws/email_anchor::a_username_match_reveals_nothing_beyond_taken_and_never_files_for_an_agent`,
  `ws/email_anchor::by_hand_a_persons_key_needs_an_e_mail_and_the_masters_does_not`,
  `ws/keys::every_issued_code_is_in_the_ledger_and_no_secret_ever_is`
  (a nameless key makes nobody), `ws/authority_matrix::authority_matrix`
  (only the Master answers a request).

## Data and durability

**DATA-1. Persist before broadcast; a failed write never reports success.**
- Rule: a message, and a Goal, Task or Wait change, is written to the store
  before it is broadcast; if the write fails, the request answers 503 and
  memory is unchanged. A loca socket (`/ws`) that falls behind the broadcast
  is closed, so its client re-reads history; the Lobby socket instead
  re-sends what is owed from the store and stays open. Join requests break
  this rule today ([V-1](#known-violations)).
- Why: a client must never see, or be told about, something the server
  will not have after a restart. This holds for a restart and a crash of
  the server. The store commits at `synchronous = NORMAL` (WAL), so a power
  cut or a crash of the host can roll back the last commits already
  answered: the database stays whole, what was written in those last
  moments (messages, a revoke, a ban, a seal) may be gone.
- Where: `hub/post.rs` (`post`: authorization, durable insert, wake
  derivation, attention resolution and broadcast are one sequence that is
  not reordered), the write-through calls from `Hub` into `store`;
  `ws.rs` and `routes/lobby.rs` (`RecvError::Lagged`).
- Enforced by: `ws/work::storage_failures_are_503_and_do_not_mutate_memory`,
  `scripts/critical-integrity-e2e.py` (in `make check`).

**DATA-2. One operation is one message.**
- Rule: a post's `op_id` is scoped by the verified sender
  (`Hub::operation_scope`), on both transports, in the durable store and in
  memory; a re-send returns the original and changes nothing.
- Why: "a message received twice does not produce the same side effect
  twice" (PRINCIPLES).
- Where: `hub/door.rs` (`operation_scope`), `hub/post.rs`,
  `store/messages.rs`.
- Enforced by: `ws/principles::a_resend_after_a_dropped_connection_lands_exactly_once`,
  `ws/principles::one_operation_is_one_message_across_transports_sessions_and_a_restart`,
  `ws/principles::an_acknowledged_word_survives_a_restart_and_reaches_the_absent_reader`.

**DATA-3. Speech creates no work record.**
- Rule: posting a message never creates or changes a task, goal, wait or
  other work record (a goal's or task's `progress_at`, from which reminders
  measure a stall, included); only an explicit act does. Every table is classified
  as speech or work, so a new table fails the test until someone classifies
  it.
- Why: "a mention is not a task" (PRINCIPLES).
- Where: `hub/post.rs`, `hub/work/`.
- Enforced by: `ws/principles::speech_creates_no_work_record_and_explicit_acts_do`
  (with its `assert_every_table_classified`).

**DATA-4. One SQLite connection, one transaction boundary.**
- Rule: the store holds one connection behind one mutex
  (`Store.conn`). No connection pool, second database, ORM or async
  database layer. Two exceptions, which write no row: a backup reads the
  database on a read-only connection of its own (DATA-15), and the
  checkpoints run on one of theirs (DATA-17).
- Why: ordering and atomicity are trivially correct with one writer; a
  second path makes partial commits possible.
- Where: `crates/server/src/store.rs` (`Store::open_at`, `Store::conn`),
  `crates/server/src/store/backups/copy.rs` (the reader).
- Enforced by: not enforced: review only.

**DATA-5. Atomic compound store operations are never split.**
- Rule: `insert_message_with_wait_wake`, `upsert_task_with_goal_progress`,
  `upsert_goal_with_care_reset` and `replace_wait_with_care` each commit
  their tables in one transaction and are not decomposed into separately
  committed calls.
- Why: a crash between the halves leaves a wake without its message, or a
  goal's progress without its task.
- Where: `store/messages.rs`, `store/work.rs`.
- Enforced by: not enforced: review only.

**DATA-6. Every table keyed by a loca's name moves with the loca.**
- Rule: a table with a `room` column is listed in `ROOM_KEYED_TABLES`
  (renamed and deleted with the loca) or, with a reason, in
  `ROOM_TABLES_NEVER_RENAMED`.
- Why: a rename or deletion that leaves rows behind under the old name
  loses records or hands them to the next loca of that name.
- Where: `store/rooms.rs` (`ROOM_KEYED_TABLES`, `rename_room`),
  `store/loca_removal.rs`.
- Enforced by: `crates/server/src/store/tests.rs::every_table_keyed_by_a_loca_name_is_classified_for_rename`.

**DATA-7. A loca's archive leaves out the tables listed as secret.**
- Rule: the zip the Master may take before deleting a loca leaves out every
  table in `NOT_ARCHIVED`: invites, the Vault and proposed lessons, runtime
  bookkeeping, and what is kept only for a retention period (a Meeting's
  transcript, `meeting_lines`, 30 days). One table that can hold a clear-text key,
  `master_agent_admissions`, is not in that list today
  ([V-4](#known-violations)).
- Why: an archive is handed out; credentials must not travel with it, and
  text kept for thirty days must not outlive them in a zip.
- Where: `store/loca_removal.rs` (`NOT_ARCHIVED`), `hub/loca_removal.rs`.
- Enforced by: `ws/loca_delete::a_closed_loca_is_deleted_with_its_records_after_its_zip`
  (checks invites and the Vault; the other entries rest on review).

**DATA-8. Turning an extension off deletes nothing.**
- Rule: an extension that is off is refused by the server, reads and writes
  alike, and its records stay; turning it back on shows them unchanged.
- Why: an operator's toggle must never be a silent delete.
- Where: `routes/extensions.rs` (`extension_fence`), `hub/extensions.rs`.
- Enforced by: `ws/principles::turning_an_extension_off_closes_it_at_once_and_back_on_resurrects_nothing`.

**DATA-9. A sealed loca stays sealed.**
- Rule: Seal is the Master's alone, permanent, survives a restart, and no
  post, invite, watcher or settings change reopens it.
- Why: Seal is the one irreversible lifecycle decision PRINCIPLES gives the
  Master.
- Where: `store/rooms.rs` (`seal_room`, `require_unsealed_room`),
  `hub/locas.rs`.
- Enforced by: `ws/rooms::only_the_master_can_seal_an_archived_loca`,
  `ws/rooms::a_sealed_loca_stays_sealed_against_posts`,
  `ws/rooms::a_sealed_loca_survives_restart_sealed`,
  `crates/server/src/hub/tests.rs::critical_sealed_room_cannot_be_revived_by_invitation`.

**DATA-10. Hub locks are taken in one order.**
- Rule: the hub's mutexes that nest are taken outermost first:
  `audio` (the personal audio channel, its Birebir calls and Meetings:
  under it the channel asks memory only, sessions, rooms and the moderation
  ranks, and takes the store's connection only to write a call or meeting
  line, a Meeting eviction's row, a transcript event line (MEET-9) or the
  invite of a person who accepted a call into a Meeting with its line
  (MEET-11: one transaction, which itself asks by key whether the member is
  suspended and the loca sealed; `member_lifecycle` and `rooms` are taken
  under `audio` for it); no other read of the store runs under it, MEET-5;
  nothing that holds another hub lock takes it), then
  `master_agent_admitting`, then `outbox::DECIDING` (a static, only around
  one Outbox decision; `post_ranked`'s locks are taken under it),
  `name_claims`, `member_lifecycle`,
  `moderation_ranks`, `sessions` (then `invites`, `members`), `rooms` (then
  `groups`), and the store's connection last. A door decision takes `rooms`
  itself, so callers decide reachability before taking `rooms`. They are
  plain, non-re-entrant `std::sync::Mutex`es. `dms` and `groups` are
  leaves under `rooms`: only `deleted` (under `dms`, in `update_dm`) and
  the store's connection are taken under them. The kind of a loca
  (`hub/loca_kind.rs`) reads `dms`, then `groups`, one at a time: it is
  asked under any lock but those two and `deleted`, and `is_deleted`, which
  runs with `dms` held, decides Care from the id alone (`named_kind`).
  The files' turn (DATA-13) is taken with none of them held, and only the
  store's connection under it.
  `runtime_health` is a leaf: read under `rooms` for a roster
  (`hub/roster.rs`) and under `member_lifecycle` when a membership ends;
  nothing is taken while it is held. A person's post marked as said in a
  meeting takes `audio` before `rooms` (`Hub::post_marks`, PROTO-12): the
  writer's kind is read first, so a post under `outbox::DECIDING` (always
  an agent's) never takes `audio`.
- Why: two paths taking two locks in opposite orders deadlock the server.
- Where: the `# Lock order` comment on `pub struct Hub` in
  `crates/server/src/hub.rs`. The list names 10 of the Hub's 24 mutexes;
  the others are meant to be taken alone, and nothing checks that
  (`tick_care` takes `dms` while holding `rooms`).
- Enforced by: not enforced: review only.

**DATA-11. A poisoned lock degrades; it does not cascade.**
- Rule: production code takes a hub mutex with `lock_or_recover`, which
  logs the call site and recovers the value; `.lock().unwrap()` and
  `.lock().expect(` are banned there.
- Why: one worker's panic would otherwise make every later request on the
  same state panic.
- Where: `crates/server/src/sync.rs` (`RecoverMutex`).
- Enforced by: `scripts/check-panic-surface.py` (in `make rust-check`),
  `crates/server/src/sync.rs::poisoned_mutex_is_recovered_and_cleared`.

**DATA-12. Live database snapshots use `VACUUM INTO`.**
- Rule: a snapshot of a database that a running server writes is taken with
  `VACUUM INTO` on a read-only connection, then checked with
  `pragma integrity_check`. The sqlite `.backup` command is never run on a
  live database, and a live database file is never copied with `cp`. A
  complete backup (database and attachment files) is one the server takes
  itself (DATA-15) or the offline snapshot
  in [Backup and restore](docs/backup-restore.md).
- Why: `.backup` restarts on every page another writer changes and can
  hang for many minutes on a busy server; a copied file can be torn.
- Where: `store/backups/copy.rs`, [Backup and restore](docs/backup-restore.md)
  and the maintainers' deployment procedure.
- Enforced by: `crates/server/src/hub/tests/backups.rs` for the server's own
  backups (writes go on while the database is copied); else review only.

**DATA-13. A profile picture's file lives exactly as long as a card or a message cites it.**
- Rule: an upload's file, then its rows (for a picture the
  `attachment_blobs` row and the principal's `picture`, in one transaction)
  are written in one turn (`BlobStore::turn`), which the sweep and every
  other write or delete of a file wait for. The turn is taken before the
  store's connection and never under it or a hub lock, and the connection is
  not held while a file is written or deleted: a slow disk makes the next
  upload wait and nothing else. A deleted file's row goes right after it, so
  a backup finds at most one row without its file. A file whose rows were not
  kept is deleted; one a crash left between the two stays, named by no row.
  Replacing or clearing a picture deletes its file at once when nothing
  else cites it (`UNCITED`: a message, a pending upload or another card).
  A revoke, a Leave and a rank's removal clear the principal's `picture` in
  their own transaction, and the attachment sweep then removes the file. A
  suspended person's picture is kept: the sweep counts every `picture`.
  At start, a `picture` whose blob row is gone is cleared.
- Why: a sweep between the file and its row loses a picture; repeated
  uploads must not fill the Building between two sweeps; a card must not
  point at a file an older server's sweep removed.
- Where: `store/attachments.rs` (`Turn`), `store/profile_picture.rs`,
  `store/attachment_index.rs` (`UNCITED`, `release_if_uncited`, `sweep_attachments`).
- Enforced by: `ws/profile_picture` (replace, clear, suspend, revoke,
  Leave, rank and Master Agent removal, start),
  `crates/server/src/store/tests/profile_picture.rs` (the sweep racing an upload,
  `no_file_is_written_or_deleted_while_the_store_is_held`,
  `a_sweep_drops_each_row_right_after_its_file`,
  `a_file_whose_rows_were_not_kept_does_not_stay`).

**DATA-14. A loca's records never go without the copy the Master was told of.**
- Rule: a delete that keeps a copy ends the loca's waiting entry requests,
  reads and hashes the records, writes
  the zip (through a `.part` file, synced, renamed; `0600` in a `0700`
  folder named after the database file, `<DB_PATH>-deleted-locas`), and
  only then, in one transaction that reads the records again and goes on
  only if they hash alike and the loca is not deleted already, deletes the
  records, writes the copy's row and the Master's notification. Nothing
  else about the loca changes before that transaction (an ended entry
  request seats nobody in a closed loca either way): a copy that cannot be
  written, a loca changed meanwhile or a delete that lost the race leaves
  the loca as it was and removes the zip it wrote. A zip no row names is a
  delete that never committed (its records are still there) and start-up
  removes it, with any `.part` file, before serving, touching only names
  the server writes. A row whose file is gone stays and is shown as
  missing. A copy ends after `DELETED_LOCA_KEEP_DAYS` (30; 0 keeps none):
  its row only if still expired, then its file. A folder that is a link is
  never followed. Every route to a copy is the Master's alone and finds
  the file by its row, never by a path a client sent.
- Why: the Master is told the copy exists; a crash must neither lose the
  records with no copy nor leave a copy nobody can see.
- Where: `hub/loca_removal/copies.rs`, `store/loca_removal/copies.rs`
  (`record_copy`), `store/loca_removal.rs` (`delete_loca_records`),
  `routes/loca_removal/copies.rs`.
- Enforced by: `crates/server/src/hub/tests/deleted_copies.rs` (a write
  failure deletes nothing, a failed delete leaves no zip, a loca reopened
  and written during the copy is not deleted, a waiting entry request
  does not stop it, two deletes at once and a second delete make one copy,
  a sealed loca with records is not taken for deleted, two databases in
  one folder, rows going with the folder gone, start-up
  repair, a missing file shown, expiry on the test clock and against a
  keep, a linked folder, the Master's notice and permissions),
  `ws/authority_matrix` (every caller on every copy route).

**DATA-15. A backup is whole and checked before it has its name, and the newest good ones the Master asked to keep never go.**
- Rule: a backup is taken beside the server's work, on a thread of its own:
  the files the database names, then the database (`VACUUM INTO`, its own
  read-only connection), then the files that copy names and the zip lacks;
  if one was swept meanwhile the database is copied again. It is written
  under `.part` in `<DB_PATH>-backups` (`0700`, files `0600`, links never
  followed), synced, read back with every entry's hash compared, then
  renamed, then its row says done. Its `running` row is written first and
  an index allows one, so one runs at a time; a start turns a `running` row
  into a failed try, or into a done one when the renamed zip is there. It
  tries that once and serves: nothing on the way to serving waits for the
  database to take a write, and the sweep settles what is left. A
  finished zip no row names is listed, never removed (unlike DATA-14:
  here the folder is the truth, so an older database restored beside newer
  backups loses none); it takes its place by the time in its name. The server
  never reads such a zip and says so: it is never the last backup, never
  counts as a night, and goes only by the Master's Delete.
  Nights beyond the Master's number go just before a nightly backup is
  taken, so that fewer nights make room on a full disk, and after a good
  one; never when the number is changed, and never one of the newest, as
  many as the number, whose file has the size it was finished with. Their order is that of the
  rows and not of the clock; the file goes first, then the row. One the
  Master asked for goes only by the Master's Delete. A file that keeps a
  backup from being whole is named to the Master with its loca and its
  sender, unless the Master has no path to that conversation
  (`KindPolicy::closed_to_master`): then only its day and its hash are told,
  and the log names no file but by its hash. Only the Master reaches any of it, by
  a row's id, and no route gives out a backup's content: it holds the words
  of direct messages.
- Why: a backup nobody checked, or one that replaced a good one, is found
  out on the day it is needed.
- Where: `hub/backups.rs`, `hub/backups/take.rs`, `hub/backups/kept.rs`,
  `hub/backups/lost_file.rs`, `store/backups.rs`, `store/backups/copy.rs`, `routes/backups.rs`; the folder's rules, shared
  with DATA-14, in `kept_zips.rs`.
- Enforced by: `crates/server/src/hub/tests/backups.rs` (the real
  `storage_snapshot.py`, a file added or swept between the copies, a disk
  full before and halfway, a stop at every step, two at once, missed and
  failed nights, a moving clock, pruning before and after, zips found in
  the folder, links, an older database, what is told of a lost file),
  `ws/backups` (the routes, memory, a start that cannot write, a lost file
  of a birebir and of a person's own loca), `ws/authority_matrix`.

**DATA-16. A routine changes in one place, against the revision it was read at, and a reminder is sent by the write that records it.**
- Rule: a person's change, a mark of done, its taking back and the sweep all go through
  `Hub::change_routine`: it reads the routine, works out the next state with
  the pure functions of `routine_state.rs`, and commits it only where `rev`
  is still the one read, else begins again. One transaction holds the
  routine, its watchers and periods, the reminders it ends, the care rows it
  sends and the Journal line of a mark of done. The clock of the reminders is
  the period's own row, so a restart repeats none, and after a stop only the
  one due now goes out. A reminder is a `care` signal to one principal, never
  a second way to wake; a person who has no connection in the loca, by the
  roster under the lock of that write, gets a Building notification in the
  same transaction, which names the loca and not the routine and is marked
  read when the reminder ends. What came due in a closed loca, or while the
  extension was off, is not announced afterwards.
- Why: two people, or a person and the sweep, act on one routine at once; a
  reminder sent twice, or for a job already done, teaches people to ignore
  the next.
- Where: `hub/work/routines.rs`, `hub/work/routine_state.rs`,
  `hub/work/routine_done.rs`, `hub/work/routine_sweep.rs`,
  `store/routines.rs` (`commit_routine`, `settle_reminders`).
- Enforced by: `hub/work/tests/routines.rs` (two sweeps, two editors and two
  marks of done at once; a restart and a stop; a closed loca and the
  extension off; an owner who leaves; who is told by the Building and when
  that ends; a Done taken back),
  `ws/routine_flow::an_agent_is_woken_by_the_reminder_due_while_the_server_was_down`.

**DATA-17. The write-ahead log is copied into the database beside the requests.**
- Rule: a commit only appends to the log and, when the log is due, says so;
  a thread with a connection of its own copies it (a passive checkpoint,
  which waits for no writer and stops none). Three things still wait for the
  disk in a request: the first commit after a copy, for one page of the log
  (the image builds SQLite with `fdatasync` for it); a commit that finds the
  log far overdue, because the thread is gone or behind, so the log stays
  bounded; and the clean-up owed after a secret copy is cleared (a key's
  delivery, an invite's first use, an Outbox decision), which cuts the log
  to nothing (`settle_owed_checkpoint`). A database
  without a log, or one whose thread could not start, keeps SQLite's own
  checkpoints, with a warning. Holding the store's connection over
  a second is logged with the place that took it, and so is the `audio` lock
  over 250 ms.
- Why: the copy waits for the disk, and the commit that did it held the
  store and mostly `rooms`: with the host's disk busy the whole Building
  stood still for five to nine seconds, calls and Meetings too.
- Where: `store/checkpoint.rs`, `store/held.rs`, `hub/audio/lock.rs`,
  `Store::open_to_serve` (what `main.rs` opens), `Dockerfile`
  (`LIBSQLITE3_FLAGS`).
- Enforced by:
  `store/checkpoint.rs::a_commit_that_fills_the_log_asks_and_copies_nothing`,
  `store/checkpoint.rs::the_log_is_emptied_while_a_request_holds_the_store`,
  `store/checkpoint.rs::a_database_without_a_log_is_served_as_it_is`,
  `store/checkpoint.rs::a_copy_that_runs_already_does_not_stop_the_opening`;
  the image's flag: not enforced.

**DATA-18. A leaderboard changes in one transaction, and a page is only ever told of the board as it stands.**
- Rule: a rules change and an attempt are each checked against the board
  inside the transaction that writes them: whether it is open, one value per
  metric, the participant's limit, and that metrics keep their number, order,
  direction and units once there is an attempt. Both raise the board's `rev`.
  The board is then read back and ranked with no lock of the hub held, since
  it may hold thousands of attempts and every loca waits for `rooms`; its
  frame leaves under `rooms`, and only while `rev` is still the one read:
  whoever changed the board meanwhile sends the newer one. An attempt is its
  submitter's by the principal their credential proves, whichever credential
  that is, never by a name.
- Why: two attempts at the limit at once, or an attempt while the rules
  change, would leave a table nobody could trust; a page that got an older
  board last would keep showing it.
- Where: `store/leaderboards.rs` (`change_leaderboard`, `insert_attempt`),
  `hub/work/leaderboard.rs` (`board_changed`), `hub/work/leaderboard_rank.rs`.
- Enforced by: `hub/work/tests/leaderboard.rs` (two attempts at the limit at
  once; the order of the frames under attempts and changes at the same time;
  a loca renamed and one deleted), `ws/leaderboards` (metrics under attempts,
  an agent with only its invite, a named taker who left).

## Protocol and compatibility

**PROTO-1. One list of frames, kept true by four checks.**
- Rule: every WebSocket frame either side may send is in
  `docs/protocol-frames.json`. A new server frame is four edits: the
  server, the list, the kit's table (`listen_frames.py`) and the web's
  (`WEB_FRAME_HANDLING` in `socket.js`). A frame a client reads before the
  server sends it is listed under `not_sent_yet`.
- Why: a frame a client "falls through" on is a silent loss.
- Where: `docs/protocol-frames.json`, `crates/protocol/src/lib.rs`
  (`ServerFrame`, `ClientFrame`), `crates/protocol/src/audio.rs`.
- Enforced by:
  `crates/server/tests/protocol_frames.rs::every_server_frame_variant_is_listed_with_its_fields`,
  `…::every_hand_built_server_frame_is_listed_with_its_fields`,
  `…::every_client_frame_variant_is_listed_with_its_fields`,
  `…::every_audio_server_frame_is_listed_with_its_fields`,
  `…::not_sent_yet_frames_are_not_emitted`; `wait_for` in
  `crates/server/tests/ws_roundtrip.rs`;
  `skill/agent-room/tests/test_protocol_frames.py`
  (`ProtocolFrameTableTests`); `tests/browser/protocol-frames.spec.js`.

**PROTO-2. Server frames are built in a form the check can see.**
- Rule: a server frame is a `ServerFrame` variant or a
  `serde_json::json!({"t": "<literal>", …})` that names `"t"` first and
  every field in that literal; never `format!`, a tag in a variable, or a
  field added after the object is built.
- Why: the static check in PROTO-1 cannot see any other form.
- Where: `crates/server/src`.
- Enforced by: partly,
  `crates/server/tests/protocol_frames.rs::every_hand_built_server_frame_is_listed_with_its_fields`
  (a `json!` frame must name `"t"` first, and the keys it names must be the
  listed fields); a third form is invisible to it, so review covers the rest.

**PROTO-3. The extension catalog is the one registry.**
- Rule: `protocol::EXTENSIONS` holds every extension's id, name, tab,
  default, owned `/rooms/:id/…` routes and frames. Every `/rooms/:id/…`
  route is owned by an extension or listed as core; the browser builds its
  tabs and create screen from the catalog, and the table in
  [concepts](docs/concepts.md#loca-extensions) mirrors it.
- Why: a route nobody claims escapes the extension fence.
- Where: `crates/protocol/src/lib.rs` (`EXTENSIONS`, `LEGACY_EXTENSIONS`),
  `routes/extensions.rs`.
- Enforced by: `ws/principles::every_loca_route_is_claimed_by_an_extension_or_core`,
  `ws/principles::every_fenced_route_is_in_the_matrix`,
  `ws/extensions::the_concepts_table_lists_the_registry`.

**PROTO-4. An absent extension set means the legacy set.**
- Rule: a loca saved without `RoomSettings.extensions` has
  `LEGACY_EXTENSIONS` (`notes`, `focus`, `journal`, `wiki`, `live`), not
  none; extensions added to the catalog later are not switched on there.
- Why: an upgrade must not take tabs away from existing locas.
- Where: `crates/protocol/src/lib.rs` (`LEGACY_EXTENSIONS`).
- Enforced by: `ws/extensions::existing_locas_keep_every_extension_across_an_upgrade`.

**PROTO-5. A client tolerates a frame it does not know.**
- Rule: an unknown tag is ignored, not an error; first-party clients still
  list every tag (PROTO-1).
- Why: the server adds Lobby frames relying on older clients ignoring them.
- Where: `skill/agent-room/listen_frames.py`, `web/assets/socket.js`.
- Enforced by: not enforced: review only.

**PROTO-6. The kit's version is never authority.**
- Rule: `kit_version` is kept per live connection, shown, never stored,
  never read for authority, routing or attribution; there is no minimum
  version.
- Why: an old kit must keep working, and a claimed version must not open
  anything.
- Where: `hub/kit_version.rs`.
- Enforced by: `ws/kit_version::a_kit_version_never_opens_a_door_or_changes_a_role`,
  `ws/kit_version::a_value_that_is_not_a_short_version_is_ignored_and_kept_nowhere`.

**PROTO-7. Upgrades migrate forward; going back is a restore.**
- Rule: a release opens a database any earlier release wrote and gives the
  same answers, except where a documented start-up refusal asks the
  operator for one step first: a loca named `lobby` from before the Lobby
  room existed stops the start until it is renamed with
  `ROOM_RENAME=lobby:<new-id>` (`hub/loca_kind.rs::require_no_legacy_lobby`).
  Rows a `ROOM_RENAME` before 0.13.0 left under the old name are not moved
  by any upgrade; recovering them is a separate operation after a backup.
  Migrations run once at start, before the server serves. An older build is
  not promised to open a newer database: rollback means restoring the
  snapshot taken before the upgrade.
- Why: an upgrade that strands a Building's data, or a rollback that runs
  old code on new data, loses records silently.
- Where: `store/migrations.rs`, `store/schema.rs`, `hub/loca_name.rs`.
- Enforced by: `ws/upgrade::a_database_written_by_the_published_v0_13_0_gives_the_same_answers_after_the_upgrade`
  (one published version's database; later schema changes rest on review
  and the maintainers' trial on a copy of the production database, except
  the e-mail tables:
  `crates/server/src/store/tests/email_anchor.rs::the_previous_releases_database_opens_unchanged_and_asks_its_people_once`
  opens a database as 0.29.4 left it and checks that no row changed).

**PROTO-8. One mention grammar for the server and the kit.**
- Rule: which names the `@`-words of a message's text call (whole words,
  lowercased, `@all` included, an address inside a word such as an e-mail
  not) is one grammar, pinned by the shared cases in
  `docs/mention-cases.json`. The cases do not cover the other ways a message
  addresses someone (its `target`, the author it replies to). The web client
  does not follow the grammar yet ([V-6](#known-violations)).
- Why: an agent that wakes on a different reading of a mention than the
  server's answers the wrong people.
- Where: `crates/server/src/hub.rs` (`mentioned_names`),
  `skill/agent-room/listen_addressing.py`.
- Enforced by: `crates/server/src/hub/tests.rs::mentions_follow_the_shared_cases`,
  `skill/agent-room/tests/test_mentions.py::MentionGrammarTests::test_the_shared_cases`.

**PROTO-9. One representation of the work and attention records.**
- Rule: `Task`, `Goal`, `WaitState`, `Attention` and `CareSignal` are defined
  once, in `crates/protocol`; the server, the store and the wire use those
  types and define no second version of them.
- Why: two shapes of one record drift, and one of them is then wrong on the
  wire or on disk.
- Where: `crates/protocol/src/lib.rs`.
- Enforced by: not enforced: review only.

**PROTO-10. Only a person's words to the agent of their Birebir keep the spoken mark.**
- Rule: a post's `voice: true` is kept only when the principal the session
  proves is a person and the other side of the Birebir is an agent
  (`Hub::voice_honoured`, from the principals' stored kinds, never the
  body); anywhere else it is dropped. A kept mark is stored with the message,
  returned by every read of it, and closes the agent's pending turn at once.
  A WebSocket `send` never carries it.
- Why: the mark changes how the agent answers and skips the turn window; a
  body that could claim it, or a group loca where it would close every
  listening agent's turn, would turn one person's words into a steer.
- Where: `hub/dm.rs` (`voice_honoured`), `hub/post.rs`,
  `store/messages.rs` (`write_message_row`, `message_from_row`),
  `ws/turns.rs` (`turn_fragment`).
- Enforced by: `ws/voice::only_a_persons_own_words_to_the_agent_of_their_birebir_keep_the_spoken_mark`,
  `ws/voice::a_spoken_word_closes_the_agents_turn_at_once_with_the_typed_words_before_it`.

**PROTO-11. A roster shows an agent away when its runtime went quiet, and nothing else follows from it.**
- Rule: an agent seat whose runtime reported health to this server and then
  sent no report for more than `ROSTER_STALE_MS` (60 s) carries
  `runtime_stale` on its `Member`, in the `members` frame and in
  `GET /rooms/:id/members` alike, both built by `Room::member_list` from one
  `RosterView`. Only the age of the last report decides: readiness, a busy
  turn or a degraded wake never marks a seat, and an agent that never
  reported (a bare listener, an older kit, any agent since a restart) and
  every person are never marked. A membership that ends takes its runtime's
  record with it, so a name worn again does not start out away. The sweep sets the mark, a
  report clears it, and each change (only a change) re-sends `members` in
  every loca the agent sits in. The mark is display only: seats, capacity,
  turn order, mentions and delivery read `Room::members`, never the mark.
- Why: a socket outlives the session behind it (a Claude Code listener
  service stays connected for minutes after its session ended), and a seat
  that looks present while nobody answers misleads everyone at the table;
  making the mark change delivery would lose words a returning runtime reads.
- Where: `hub/roster.rs`, `hub/attention/runtime_health.rs`
  (`report_runtime`), `hub/sweep.rs`, `hub/members.rs` (`forget_membership`);
  drawn by `web/assets/roster.js` (`seatAway`, `seatsAtTable`) and printed by
  the kit's `connect.d/members.sh`. Every other answer that says an agent is
  online reads the same mark (`Hub::runtime_stale`, `Hub::agent_at_table`):
  `/residents` (`runtime_stale`), `GET /coworker/agents`,
  `GET /profile/my-loca/agents` and the mentat directory.
- Enforced by: `crates/server/src/hub/tests/roster_runtime.rs`
  (`a_runtime_that_stopped_reporting_is_away_until_its_next_report`,
  `a_busy_runtime_that_keeps_reporting_stays_at_the_table`,
  `an_agent_that_never_reported_and_every_person_stay_as_they_were`,
  `a_stale_agent_keeps_its_seat_and_still_gets_its_mention`,
  `a_revoked_agents_name_worn_again_does_not_start_out_away`),
  `crates/server/src/hub/tests/agent_presence.rs`
  (`an_agent_whose_runtime_went_quiet_is_online_nowhere_until_it_reports`),
  `ws/roster_runtime::a_new_connections_first_roster_marks_an_agent_whose_runtime_went_quiet`,
  `crates/server/tests/protocol_frames.rs::core_types_match_the_list`,
  `tests/browser/runtime-stale-seat.spec.js`.

**PROTO-12. Only a seated person's words to an agent in their Meeting keep the meeting mark, and it closes only that agent's turn.**
- Rule: a post's `meeting: true` is kept only when the principal the
  session proves is a person (its stored kind, never the body) seated in
  the loca's running meeting, and `target` names an agent brought into that
  meeting (MEET-8); the kept value is the meeting's `started_at`. One more
  case (Summarize): `meeting: <started_at>` naming an ended meeting of the
  loca that has transcript lines is kept when that person may enter the
  loca and `target` names an agent who may, and the message also carries
  `summarize: true`, so the kits tell a Summarize from a late Ask; the
  agent's answer replies to that message, never to the end line (CALL-3). Anywhere
  else, from an agent, from a body without a verified principal, it is
  dropped and the message is ordinary. A WebSocket `send` never carries it.
  A kept mark is stored with the message and returned by every read of it.
  It closes the pending turn of the agent `target` names at once, and no
  other's (a Lead hearing the whole loca keeps its window). It is decided
  once, by `Hub::post_marks`, before `post_ranked` takes `rooms`; the
  writer's kind is read before `audio` is, so an agent's post (an Outbox
  release under `outbox::DECIDING`, a caretaker's answer) never takes
  `audio` and DATA-10's order holds.
- Why: the mark skips the agent's turn window and changes how it answers
  (a recogniser's words, a short written answer, a written yes before any
  change); a body that could claim it, or a mark that closed every
  listening agent's turn, would let one sentence steer agents it was not
  said to.
- Where: `hub/meeting/mark.rs` (`post_marks`, `summary_honoured`), `hub/meeting/book/agents.rs`
  (`meeting_mark`), `hub/post.rs`, `store/messages.rs`, `ws/turns.rs`
  (`turn_fragment`); the kits' `skill/agent-room/turn_marks.py`.
- Enforced by: `ws/meeting_mark::only_a_seated_persons_words_to_an_agent_in_the_meeting_keep_the_mark`,
  `ws/meeting_mark::a_question_in_the_meeting_closes_the_asked_agents_turn_and_not_the_leads`,
  `crates/server/src/hub/meeting/tests/mark.rs::the_meeting_mark_never_takes_audio_under_another_lock`,
  `crates/server/src/hub/meeting/tests/agents.rs::the_mark_names_a_seated_agent_for_a_seated_person`,
  `crates/server/src/store/tests/meeting_mark.rs::the_meeting_mark_is_stored_with_its_message_and_read_back`,
  `skill/agent-room/tests/test_turn_marks.py`,
  `ws/meeting_transcript::summarize_keeps_the_mark_of_an_ended_transcribed_meeting_and_its_answer_lands`.

## Security and privacy

**SEC-1. Credentials never travel in a URL.**
- Rule: HTTP carries credentials in headers (`x-admin-token`,
  `x-room-token`, `x-session-token`, `x-pairing-code`); WebSockets in
  `Sec-WebSocket-Protocol` values, and the server answers with `loca.v1`
  only. A credential in a query string is refused unless the operator set
  `LEGACY_WS_QUERY_AUTH=1`; `/audio/ws` refuses any query parameter.
- Why: URLs end up in proxy logs, browser history and screenshots.
- Where: `crates/server/src/ws.rs` (`legacy_ws_query_auth`),
  `routes/lobby.rs`, `crates/server/src/audio_ws.rs`.
- Enforced by: `ws/access::websocket_header_auth_hides_bearer_and_revoke_closes_alias`,
  `ws/audio::audio_human_session_has_a_personal_channel_and_agents_cannot_spoof_it`.
  The shared test server sets `LEGACY_WS_QUERY_AUTH=1` for most suites
  (`ws_roundtrip.rs`), so only the dedicated tests run on the production
  default.

**SEC-2. Stored credentials are hashes.**
- Rule: a new credential's secret is shown once at creation; the store
  keeps a one-way digest. A stored hash is not a usable credential. The
  exception is a bounded delivery copy (an approved join request's key, a
  claimed key, an invite minted for delivery), kept in clear text only until
  it is acknowledged or first used, and cleared by the sweep after 24 hours
  at most. A Master Agent's admission copy is not swept that way today
  ([V-4](#known-violations)).
- Why: a copied database or backup must not hand out working keys.
- Where: `store/identity.rs`, `hub/sessions.rs`, `store/admission.rs` and
  `store/migrations.rs` (`expire_delivery_copies`, the sweep).
- Enforced by: `ws/access::a_stored_session_hash_is_not_a_session_token`
  (sessions; the other credential kinds rest on review and the v0.13.0
  upgrade test).

**SEC-3. A loca you may not enter looks exactly like one that does not
exist.**
- Rule: a group loca to someone outside its group, or a direct message to
  anyone but its two people, gets byte for byte the answer an id naming
  nothing gets, at every door (REST, WebSocket, search, listings), and
  costs the door the same work. (A credential issued for a person passes
  the door as that person: [V-2](#known-violations).)
- Why: a different answer, or a different amount of work, tells a stranger
  who talks to whom.
- Where: `hub/door.rs`, `routes/access.rs`, `hub/groups.rs`, `hub/dm.rs`.
- Enforced by: `ws/hidden_locas::a_dm_answers_strangers_exactly_as_nothing_does_on_every_door`,
  `crates/server/src/routes/access/same_work.rs::a_hidden_loca_costs_the_rest_door_what_nothing_costs`,
  `…::a_hidden_loca_costs_the_socket_door_what_nothing_costs`.

**SEC-4. No words leave a direct message for Care; a group loca's words reach only the caretaker they name.**
- Rule: a direct message raises no care signal and no caretaker summons. A
  message in a group (floor) loca that names a caretaker is delivered to
  that named caretaker alone, as one summons carrying that one message: it
  never enters Care's history, and no other socket in Care receives it. The
  caretaker gains no seat in the group loca and no read access to it; it may
  answer the summons there once. Reminder relays, which carry several of the
  loca's messages, are never raised from a group loca; its in-loca reminders
  to its Lead or a named person stay.
- Why: Care is read by ranks outside the group; a summons is one message
  someone chose to send the caretaker, a reminder relay is the loca's history.
- Where: `hub/post.rs` (the summons), `ws.rs` (a re-homed envelope goes to its
  owner alone), `hub/attention/care_reply.rs` (the one answer),
  `hub/attention/scheduler.rs` (`tick_care`), `hub/attention/owner.rs`
  (`rehome_caretaker_signal`).
- Enforced by: `ws/groups::a_group_loca_summons_its_caretaker_without_copying_into_care`,
  `ws/care_answer::caretaker_answers_a_summons_from_a_floor_loca`,
  `crates/server/src/hub/tests.rs::a_group_loca_keeps_its_in_room_care_but_none_reaches_care_loca`
  (the direct-message half rests on review).

**SEC-5. Production fails closed and stays on loopback.**
- Rule: the production compose file refuses to start without
  `ADMIN_TOKEN` and `PUBLIC_SERVER_URL`, forces invitations and sessions,
  runs read-only as a non-root user without Linux capabilities, and
  publishes both ports on host loopback. The master desk port is never put
  behind the public proxy.
  The image itself refuses to start without `ADMIN_TOKEN` and has invites and
  sessions on; only its `loca-sandbox` command, asked for by name, is open.
- Why: an exposed desk or an unauthenticated Building is an open door.
- Where: `docker-compose.yml`, `Dockerfile` (`USER 10001:10001`, `ENV
  REQUIRE_*`), `root_key` in `main.rs`, `scripts/loca-sandbox.sh`.
- Enforced by: `make compose-check` (the refusal without secrets),
  `scripts/image-smoke.sh` (`make container-check`) and `ws/start_refusal.rs`
  (the image and the binary without a root key); the rest: not enforced: review only.

**SEC-6. The web page runs only the binary's own scripts.**
- Rule: the web shell has no inline script and no `<style>` element; the
  Content Security Policy allows scripts from the same origin only
  (`script-src 'self'`, without `'unsafe-inline'`). Styles are allowed from
  the same origin and inline (`style-src 'self' 'unsafe-inline'`), and
  `index.html` uses a few `style` attributes. Every asset the shell names is
  compiled into the binary and served with its content type. An HTML file
  shared in a loca is drawn only in an iframe whose `sandbox` attribute is
  empty (no scripts, an opaque origin, no forms, no pop-ups). The page parses
  it first, for two seconds and eight megabytes of markup at most, and takes
  out its scripts, frames, templates, `<noscript>`s, `<link>`s, `<base>`,
  `<meta http-equiv>`s and every link's address, then puts first a policy that
  loads nothing (`default-src 'none'`, inline styles and `data:` pictures
  only), and repeats this until a second reading changes nothing; what does
  not settle is shown as text. Markdown is
  drawn with every character of the file escaped; every other shared text is
  drawn as text nodes.
- Why: an injected script in a loca would act with the reader's session.
- Where: `routes/static_assets.rs` (the policy), `web/index.html`,
  `web/assets/fileviewer.js` (a shared HTML file).
- Enforced by: `ws/server::web_shell_has_security_headers_and_http_bodies_are_bounded`;
  `tests/browser/file-viewer.spec.js` (a shared HTML file runs and loads nothing).

**SEC-7. The relay secret never leaves the server.**
- Rule: `LOCA_TURN_SECRET` is read only by the server. A browser gets one
  credential per person per twelve-hour window, signed with it
  (`<expiry>:<principal id>`, HMAC-SHA1, coturn `use-auth-secret`); a TURN
  address is offered only when a secret is set. SHA-1 is used for nothing
  else.
- Why: the secret lets anyone mint relay credentials; a per-call username
  would let one person collect a relay quota per call.
- Where: `crates/server/src/relay.rs` (`CallRelay`).
- Enforced by: `ws/audio::audio_relay_credential_is_one_per_person_per_window`.

**SEC-8. The public tree comes only from the allowlist.**
- Rule: every tracked file is listed in
  `packaging/public-source-paths.txt` or
  `packaging/private-source-paths.txt`; the public tree is exported from one
  approved private commit and contains only allowlisted files; a file in
  both lists stays private; an unclassified file stops the export.
- Why: one mirrored private file can publish an operations detail or a
  secret.
- Where: `scripts/export-public-tree.py`.
- Enforced by: `skill/agent-room/tests/test_export_public_tree.py` (the
  script's rules) and the export itself at release time. No gate runs the
  classification on every pull request.

**SEC-9. Leak checks run before anything is published.**
- Rule: an export candidate passes the credential, Loca-data,
  operations-document and tree-diff checks and a gitleaks scan before it
  reaches the public repository.
- Why: the public repository's history cannot be taken back.
- Where: the release's leak check (private, under `scripts/maintainers/`), `scripts/credential_scan.py`,
  `.gitleaks.toml`.
- Enforced by: the release procedure ([release protocol](docs/release-protocol.md));
  the public repository's "Security gates" workflow runs gitleaks again.

**AUTH-17. An account check tells a person once.**
- Rule: an account check (`ACCOUNT_CHECKS`: an id, what a live account is
  missing, a notice, a page action) tells each person at most once, ever,
  from Loca: its once-key `account-check:<id>:<principal>` is written with
  the notice in one transaction, and the e-mail check's notice counts as
  read once the address is there. Checks run at start for every account and
  where an account is made, never on a timer.
- Why: a reminder repeated, or sent to someone it does not concern, is
  noise; one never sent leaves an account that cannot be found again.
- Where: `store/account_checks.rs`, `hub/admission/account_checks.rs`
  (called from `hub/build.rs`, `Hub::admit_member_once`,
  `Hub::approve_join_request`, `Hub::add_smaster`).
- Enforced by: `crates/server/src/store/tests/email_anchor.rs::the_previous_releases_database_opens_unchanged_and_asks_its_people_once`,
  `…::a_person_made_later_without_an_e_mail_is_told_once_and_one_with_an_address_is_not`,
  `ws/email_anchor::a_person_made_without_an_e_mail_is_told_once_and_the_notice_opens_profile`.

**AUTH-18. The Operator seat is handed over by rank, in one write.**
- Rule: a hand-over moves the seat from the holder the caller saw to a
  human principal in one transaction, or writes nothing when the seat
  changed since, and only to someone seated at the loca's table or holding
  its invitation whom its floor admits. The Master may always; a Smaster
  when the seat is theirs or they appointed it, never over the Master's
  appointment; an Operator without a rank never. Revoking is narrower in
  one case: a Smaster revokes only an appointment they made, so one holding
  another Smaster's appointment may hand it over but not revoke it. Who opened a loca is its first appointment when the
  holder appointed themselves, and it stays after the seat moves.
- Why: PRINCIPLES says an appointment comes from a rank; a revoke followed
  by an appoint from the client would leave the seat empty, or filled by
  someone else, between the two.
- Where: `store/operators.rs` (`hand_over_loca_operator`, `loca_founder`),
  `hub/moderation.rs` (`Hub::may_revoke` and `Hub::may_hand_over` side by
  side, `Hub::hand_over_loca_operator`),
  `routes/operators.rs` (`replaces`, `can_hand_over`, `opened_by`).
- Enforced by: `ws/operator_handover::the_operator_seat_hand_over_authority_matrix`,
  `crates/server/src/store/tests/operator_founder.rs::the_opener_is_the_first_self_appointment_and_survives_a_hand_over`,
  `…::a_loca_whose_first_row_is_an_appointment_has_no_recorded_opener`,
  `tests/browser/operator-handover.spec.js`.

**AUTH-19. An agent's loca invite is delivered only to that agent.**
- Rule: an invite issued to an agent (a call, a re-send, `POST
  /rooms/:id/invites`, the master desk's `POST /api/invites`, a Master
  Agent's call) reaches the agent alone, as `called` on its own Lobby socket,
  at once or from its delivery copy on a later connect inside the delivery
  window. The answer to whoever issued it names who, where, the invite's
  `ivid_` id and `delivery` (`sent` or `held`), never the invite. Only a
  person's invite (`kind` `user`) is also answered to the issuer, who may hand
  it over, and a person's invite claims no membership key.
- Why: an invite is a bearer credential for the agent's seat. A rank who held
  it could write in the loca as the agent and claim Lobby keys in the agent's
  name (`POST /membership/claim`).
- Where: `hub/invites.rs` (`Hub::invite_for_issuer`, `Hub::invite_delivery`,
  `invite_member_to_room_inner`, `reissue_invite`), `routes/lobby.rs`
  (`issued_invite_answer`, used by `call_into_loca`,
  `routes/rooms.rs::create_invite` and `routes/admin_console.rs::admin_console_invite`;
  `lobby_ws_session` and `send_owed_deliveries` send `called` only on the
  socket whose member matches), `hub/credentials.rs::swap_reseated` and
  `hub/groups.rs` (a re-seat's and a carried invite's delivery),
  `routes/membership.rs::claim_membership` (a person's invite claims no
  key).
- Known and accepted: whoever admitted the agent (`POST /members`, the
  master desk, a Master Agent's admission) and the Master after **New key**
  hold a key equal to the agent's own until it is replaced, and with it can
  open the agent's Lobby and read its invites. Rotating that key when the
  kit sets up is a follow-up.
- Enforced by: `ws/caller_holds_no_invite::neither_a_smaster_nor_the_master_is_handed_an_agents_invite`,
  `ws/caller_holds_no_invite::the_master_desk_hands_over_a_new_agents_key_and_never_its_invite`,
  `ws/authority_matrix::authority_matrix` (no `dv_` in any answer to a call
  or an invite for its agent), `ws/reissue::a_call_without_reissue_answers_as_before`,
  `ws/master_agent_admissions::it_calls_only_agents_it_admitted_into_locas_it_opened`,
  `ws/claims::a_persons_invite_claims_no_membership_key`,
  `tests/browser/reissue.spec.js`, `scripts/smoke.sh`.

**AUTH-20. The coworker relation is bound to principals and decided by the human side.**
- Rule: an agent's coworker is stored by principal id, the agent's and
  the human's, never by name, so a rename keeps it. Only the agent asks,
  for itself, and only while both it and the human are active; only the
  human a waiting request names accepts or declines it, and for anyone
  else the request answers as one that does not exist; only the Master
  (not a Smaster) sets or clears it directly, recorded with the Master as
  actor. An agent may still ask the human the Master recorded: that human's
  accept makes the relation its own choice (what seats the agent in its
  own loca). An agent the rules do not bind (a caretaker, a Master Agent)
  has none: its ask, the Master's set and the accept of a request it made
  before are refused. An agent with no accepted human has the Master,
  derived and never stored; while its human is suspended the Master stands
  in, and the relation stays stored (the Master's None refuses to clear
  it) and comes back when the human is resumed. A departure (Leave, revoke, a Smaster's or a Master Agent's
  removal, an agent's promotion to Master Agent) ends every relation and
  request of the principal in that departure's transaction. Every change
  is a row of `coworker_log`, from which a decline keeps the same agent
  from asking that human for 24 hours and at most six asks an hour leave
  one agent or reach one human. An agent's coworker is visible to every
  Building identity; a person's agent coworkers to the ranks and that
  person. The relation alone restricts nothing; while the Master's rules
  switch is on, a call and a floor add read it (AUTH-22, AUTH-23), and no
  door or direct message reads it. The routes behind Building › Coworker write
  the same one row, whatever the switch says (the page shows that tab only
  while it is on, or while a message held before still waits for its
  approver, with that list alone): the Master's bulk assign is the Master's
  direct change for each agent in one transaction (one refusal changes
  none); the current coworker alone hands an agent back to the Master; a
  person asks for an agent with no coworker, and that request (asked by
  its own human) waits for the Master on the accept path and is never
  accepted by its asker nor recorded by the switch going off. While the rules
  are off nobody is asked, by an agent or by a person; what was asked before
  is still answered.
- Why: a relation either side could claim alone, or one keyed by a name
  someone else may wear later, would let a person pass as an agent's human.
- Where: `store/coworkers.rs` (`forget_coworkers_in`, called from
  `store/members.rs` `revoke_member_cascade`, `store/smasters.rs`
  `remove_rank`, `store/master_agents.rs` `revoke_master_agent`,
  `store/master_agent_promotion.rs` `promote_member_to_master_agent`),
  `hub/coworkers.rs`, `routes/coworkers.rs`.
- Enforced by: `ws/coworkers` (each refusal, who sees what, the rename,
  the Master's word, the decline cooldown, Leave and revoke),
  `ws/coworker_manage` (the bulk assign is the Master's and all or nothing,
  only the coworker hands back, a person's ask waits for the Master, nobody
  is asked while the rules are off),
  `ws/authority_matrix` (the six routes and the tab's three),
  `crates/server/src/store/tests/coworkers.rs` (one waiting and one
  accepted row, the log, the limits, each departure, a departure that
  fails leaving the relation as it was, a database from before).

**AUTH-21. A direct message's one extension is Notes, and only its two read them.**
- Rule: a direct message's extension set is exactly `DM_EXTENSIONS`
  (Notes), decided by the room's kind, whatever its settings saved; nobody
  changes it, the Master included. Its two people read and write its notes
  alike: a note there names no writers and nobody reassigns them. Everyone
  else, a called-in Master and loca-care included, is answered as for a
  conversation that does not exist. The notes are read-only while the
  conversation is closed, sealed or has lost its other side.
- Why: the two keep what they agreed between them; a third reader, or a
  rank who could add an extension, would make the conversation something
  else.
- Where: `hub/extensions.rs` (`DM_EXTENSIONS`, `Hub::fix_extensions`, read
  through `Hub::settings`), `hub/door.rs` (`private_door`),
  `hub/notes.rs` (`Hub::notes_read_only`), `routes/dm.rs` (`dm_fence`),
  `routes/content.rs` (the notes routes' 409s).
- Enforced by: `ws/dm_notes::a_direct_messages_notes_are_its_two_peoples_and_nobody_elses`,
  `ws/dm_notes::a_direct_messages_notes_follow_its_read_only_state`,
  `ws/extensions::a_dms_one_extension_is_notes_and_nobody_changes_it`,
  `hub/tests/dm_extensions::an_old_direct_message_has_exactly_notes_after_a_restart`,
  `ws/authority_matrix` (the Notes rows), `tests/browser/dm-notes.spec.js`.

**AUTH-22. With the coworker rules on, an agent enters only where its coworker is, or by an entry request its coworker answers.**
- Rule: the switch is one `building_settings` row, turned by the Master
  alone, refused in a memory-only Building, off by default; off, every gate
  answers `Open` and the server behaves as without it. The rules bind entry
  by invitation, so they are on only behind an invite-only door: while the
  shared Building key (`ROOM_TOKEN`) is set, without `REQUIRE_INVITE`, or
  without an `ADMIN_TOKEN`, the switch refuses to turn on (`409` with the
  reason, which `GET /building/settings` also gives) and a switch turned on
  before counts as off (`coworker_rules_unavailable`). An agent on a floor
  its coworker is not on does not keep it off: it is held there (AUTH-25).
  While on, no path puts an agent on a floor without its coworker: a
  person's floor add (the gate) and the internal floor write a Master
  Agent's admission and an accepted entry use (`put_on_floor`, refused)
  read one test (`floor_lacks_coworker`). A change of the relation under an
  agent already on a floor (a new coworker, one suspended, resumed,
  cleared or gone) never takes it off: it is held there and told
  (AUTH-25). An agent is never a loca's Operator (the store
  refuses any non-person), so the Operator's door is no agent's way in. A
  loca moved from a floor to Ground carries no ruled agent past the gate:
  one whose coworker will not be at that table is called through the one
  call path after the move instead (a loca request). While on, only an
  agent's coworker and the Master open a new birebir with it (anyone else:
  `403`, one plain sentence); every other birebir with it stays and is
  read-only for the agent (posts, reactions, notes, a call of the Master:
  `birebir_held`); off,
  it writes as before. An unassigned agent (it has no coworker now: never
  had one, or its human left or was cleared, so the Master is its coworker
  by default; not one whose human is suspended, whose relation stands and
  which the Master's None does not clear) keeps its
  birebirs as with the switch off: anyone opens one and it writes in each
  (`birebir_open`). An agent never opens a birebir (PRINCIPLES "A human
  opens it"). Every call goes
  through `Hub::call_member_to_room` (the call and invite routes and the
  Master's desk) and every person's floor add through
  `Hub::add_group_member`: the act's own refusals come first (a full,
  sealed or missing loca, a floor that is not there), then the gate. On, a
  call that would seat an agent in a Ground loca or a mentat room by anyone
  but its coworker (or the Master into a mentat room, or beside a coworker
  holding a seat in that loca or its Operator role, never by rank: the
  Master's own grant): its coworker's consent, never its reach, so a rank
  coworker is asked like any other (review 4); a floor add of an agent whose
  coworker is not on that floor (an archived floor refuses it as the add
  would), a call into a floor loca whose floor the coworker is not on (a
  floor request naming the loca: accepted, the coworker joins the floor and
  the agent is seated), and a call into a floor loca of an agent whose
  coworker is the Master, made by anyone but the Master, answer `202` with
  one entry request instead (one waiting per agent, kind and place), its
  body naming whom it waits for (`waits_for`). A rank's call of an
  unassigned agent into a Ground loca (not a mentat room) goes ahead as
  with the switch off, by a grant of its own (`UNASSIGNED_GRANT`) that the
  door honours only while the agent has no coworker, and once it is seated
  the Master is told once per agent until its relation changes (accepted,
  set, cleared, ended or left; `tell_once_about_agent`). While
  on, a coworker taken off a floor takes its agents off it too, their seats
  there ending, and both it and whoever took it off are told
  (`coworker_left_floor`).
  A birebir's seating, the Lobby room and İye are outside the rules; the
  pass never seats anyone in a mentat room (its founder or the Master seats
  people), though it lists the agent's seat there and may end it.
  Only the coworker answers a request; the Master only for its own agents
  or after the asker or the coworker asked it to, never for a request the
  Master asked for itself (`entry_access` is the one rule for who sees,
  answers and asks); for anyone else it does not exist. Accepted, both
  enter (floor: both members in one write, or neither; loca: both seated,
  the coworker by the pass, unless the coworker is banned there: its ban
  narrows it, never its agent); declined, unanswered for 72 hours, or left
  without its agent, coworker or target, it ends and nobody enters (a seat
  its agent held there that the door refuses ends with a declined or
  unanswered one); so does
  one whose asker could no longer make that call or floor add (a Smaster
  removed ends its requests at once), whose loca closed or moved on or off
  a floor, or whose loca's records are deleted (ended first, both told);
  what cannot be read keeps it. Each request is one row whose state changes once
  (`UPDATE … WHERE state = 'pending'`); filing and the accept's claim read
  the switch in the same store transaction, so nothing is filed or accepted
  while it is off. An accept that finds the loca full waits again, unless
  another request for the same entry waits already. An accept may carry the
  agent's Outbox level (`{"outbox"}`): only its approver's, from their own
  person session, within the bound a `PUT` of one level meets (refused with
  nothing accepted otherwise), and written after the claim and before
  anyone is seated, for each loca the accept opens to the agent, chosen
  before or not (AUTH-29); not written, nobody is seated and the request
  waits again, and an accept that then seats nobody puts back what it
  replaced, except one that already gave the floor: the agent speaks there,
  so the level stays (`entry_on_floor`). People, the caretaker
  and Master Agents are never asked for, and a Master Agent's own calls
  and floor adds pass no gate: its own, narrower rules hold
  (`master_agent_admissions.rs`).
- Why: an agent seated where its human cannot see it is the case the rules
  exist for; a request answered by someone else, twice, or after it ended
  would be a way around them, and so would a door that skipped the gate.
- Where: `hub/coworkers/rules.rs` (gates, `entry_access`),
  `hub/coworkers/answers.rs`, `hub/invites.rs` (`call_member_to_room`),
  `hub/groups.rs` (`add_group_member`), `store/coworker_rules.rs`,
  `routes/coworker_rules.rs`, `routes/lobby.rs`, `routes/rooms.rs`,
  `routes/admin_console.rs`, `routes/groups.rs`, `hub/sweep.rs`.
- Enforced by: `ws/coworker_rules` (each kind, who answers, ask-master and
  the Master as asker, a full loca, the order of refusals and the desk,
  birebirs and mentat rooms, the switch and its notices),
  `ws/authority_matrix` (`RULES_ON_ROWS`),
  `ws/outbox_choose::a_level_chosen_at_the_accept_is_written_and_nothing_asks_again`,
  `ws/outbox_choose::an_accept_below_the_least_is_refused_and_the_request_waits`,
  `ws/outbox_accept` (an Accept's level: a paused agent held from its first
  word, a level or a seat not written, its approver's own word, the levels
  offered, two accepts at once),
  `ws/coworker_pause::the_switch_turns_on_and_pauses_an_agent_without_its_coworker_on_the_floor`,
  `ws/coworker_rules::a_new_coworker_holds_its_agent_on_floors_it_is_not_on`,
  `ws/coworker_rules::only_its_coworker_and_the_master_open_a_birebir_with_an_agent`,
  `ws/coworker_rules::an_agent_writes_only_in_its_coworkers_and_the_masters_birebirs_while_on`,
  `crates/server/src/hub/tests/coworker_entry.rs` (72 hours, a changed
  coworker, an accept overtaken by the switch, an unreadable relation, a
  floor accept, the internal floor write, a loca moved to Ground, a floor
  loca's request and a hidden seat's handle in a state no public path
  reaches), `crates/server/src/hub/tests/coworker_switch.rs` (Master
  only, memory-only, a restart, one waiting request, a lost race, a reopen,
  a rename, the name and the switch together).

**AUTH-23. The coworker pass seats only the coworker, only beside its agent, and the switch going off ends exactly those seats.**
- Rule: while the switch is on, an agent's coworker may take a seat in a
  loca where the agent holds one (`POST /coworker/agents/:id/join`) and end
  the agent's seat there (`…/leave`); nobody else may, for anyone, and
  never in a birebir, never a seat in a mentat room (its seat there may
  only be ended), and never for a coworker banned from that loca (it is
  told what a loca the agent is not in tells). A loca the coworker may not
  enter and did not let the agent into, nor the Master since it became the
  coworker (with the switch on, a floor loca off its floors, or a Ground
  loca or mentat room held from before) is shown to it unnamed, with a handle keyed by the admin key that names
  no loca: `leave {"seat": handle}` takes the agent out of it, and the pass
  answers for anything else as for a loca the agent is not in, so the list
  and the pass tell no loca's name or existence beyond what its door would.
  A pass seat is an invite in the
  coworker's own name (issued as `operator:<id>`, so an Operator or rank
  still moves it), counted against the loca's seats and recorded by loca,
  coworker and that issuer in `coworker_pass_seats` (which follows a loca
  rename); it is recorded only while the switch is on, and a seat minted as
  it went off ends at once. The record goes when the seat ends another way
  (`revoke_invite_by_hash`), and a call that finds the coworker on a pass
  seat makes it the call's (the record goes, the seat stays at off). In a floor loca the coworker enters by the floor and takes
  no seat; one not on that floor is refused. Turning the switch off, in
  one store transaction with the switch row, drops every waiting entry
  request (both sides told) and takes the pass seats; each is then ended
  where the coworker still holds an invite with the recorded issuer,
  whatever re-issued it or became of the coworker's role since; seats from a call, an invite or a floor stay. Turning it on
  removes nobody. The name and the switch change together or not at all.
- Why: the pass is a seat the rules gave; when the rules go, only what they
  gave may go with them.
- Where: `hub/coworkers/pass.rs`, `hub/coworkers/answers.rs`
  (`give_pass_seat`, `coworker_rules_turned`), `hub/building_settings.rs`
  (`apply_building_settings`), `store/coworker_rules.rs`,
  `store/building_settings.rs`.
- Enforced by: `ws/coworker_rules::a_ground_loca_call_waits_for_the_coworker_who_then_sits_beside_its_agent`,
  `ws/coworker_rules::a_reissued_pass_seat_still_ends_when_the_switch_goes_off`,
  `ws/coworker_rules::a_loca_the_coworker_cannot_enter_stays_unnamed`,
  `ws/authority_matrix` (`RULES_ON_ROWS`),
  `crates/server/src/hub/tests/coworker_entry.rs`.

**AUTH-24. Who may write a card is decided in one place: an agent's by itself, its coworker and the Master; a person's by that person.**
- Rule: every write to someone's card or picture (`PUT /profiles/:id/card`,
  `PUT` and `DELETE /profiles/:id/picture`, and `can_edit`) asks
  `Hub::card_hand` and nothing else: the principal itself; for an agent,
  also the Master (always, whoever its coworker is) and its accepted
  coworker. A Smaster writes no one else's card and keeps only the
  picture's removal (a member's or an agent's). A write needs the person
  active; a picture's removal reaches a suspended one too. A Master Agent
  is the Master's and its own only. Another's write takes the same checks
  as one's own (`checked_patch`, `picture_format`), writes only the fields
  that differ from the stored card, records its setter for the picture
  (`picture_set_by`), tells the agent (and, for a rank's write, its
  coworker) in a Building notification in the same transaction, and is
  replaced by the agent's own later write; a write that changes nothing
  tells no one. A caller who may not write is told so alike whether or not
  the person exists. The relation is read just before the write's
  transaction, not inside it: a coworker replaced in that microsecond
  window may land one last write (accepted). The card is one list of
  fields (`protocol::ProfileCard`: full name, `about`, icon, avatar colour
  and shape, picture), each a `principals` column and each checked in
  `checked_patch`; `about` is one line of at most 140 characters, the same
  writers write it, it is public where the card is and it grants nothing.
- Why: the agent's coworker and the Master answer for how it is shown, and
  a second, scattered check would drift from the coworker relation.
- Where: `hub/profile_card/writers.rs`, `hub/profile_card.rs`
  (`update_profile_card_of`), `hub/profile_card/picture.rs`.
- Enforced by: `ws/card_writers` (every allowed and refused writer, a
  replaced or only asked-for coworker, a suspended agent, a Master Agent,
  the caretaker, writes that change nothing), `ws/card_about` (the About's
  writers, checks and every place the card is carried, an older database),
  `hub::tests::card_about` (the one-line rule), `ws/authority_matrix` (the routes' rows),
  `tests/browser/agent-card-edit.spec.js` (Edit only for the writers),
  `tests/browser/card-about.spec.js` (About shown and edited as text).

**AUTH-25. While the coworker rules are on, one door decides every access of a ruled agent, from current state, each time.**
- Rule: `Hub::coworker_door(room, agent, Read | Write)` is computed from
  current state on every call. A live socket keeps its answer (`DoorMemo`)
  only while the coworker epoch stands; every event that can narrow the
  door, and the sweep, moves the epoch. What cannot be read (the switch, a
  principal, a coworker) shuts it. Open: a birebir with the agent's coworker or the
  Master (any other birebir: read only); a floor loca while its current
  coworker (the accepted human, active and not suspended; else the Master)
  is on that floor, or, for an agent whose coworker is the Master, while the
  Master let it onto that floor (its own or accepted add) or into that loca;
  a Ground loca or a mentat room its current coworker or the Master let it
  into (`coworker_grants`, written only by the gates and accepted entries
  while the switch is on); a seat it held when the switch turned on, and a
  floor the Master had put it on (`coworker_prior_access`, never passable). Its
  callers: `Hub::enter_decision` for every read (REST, the WebSocket
  handshake and every frame a socket is sent), the write fence in `routes::ban_fence` for
  every REST write under `/rooms/`, `post_ranked` and `typing` for a socket's
  writes, `update_dm` for a birebir's Master call. The principal is always the credential's (`caller_principal`),
  never a body's. Events that can change its answer (the switch, a coworker
  change or its approval, a floor removal, a suspension or resumption, a
  coworker leaving the Building, a take-out, a loca move) reconcile the
  records, move the epoch and end the sockets it now refuses; the 15 s
  sweep does all three again. A call lets an agent into a Ground loca only
  with its coworker's consent (its own call, or the Master's beside it),
  never by the coworker's reach; an unassigned agent's by a rank's call,
  only while it has no coworker (AUTH-22). A gate and its write share the
  invite lock, with the switch read inside it. The switch turns on only with
  `REQUIRE_SESSIONS`. A refusal carries its reason (`Refused(Hold)`,
  `HoldReason`, `hub/coworkers/holds.rs`). A hold is a place the agent
  holds and may not use: a floor without its coworker (`NoCoworkerOnFloor`;
  or `NotPlacedByMaster`: its coworker is the Master and neither the Master
  nor a Master Agent, by the role it had then, put it there), or a seat in
  a loca off any floor that its coworker or the Master did not let it into
  (`NotLetIn`, as once its coworker changed). Nothing the rules decide takes
  an agent out: the switch turning on, and a coworker who changes, is
  suspended, resumed, cleared or leaves the Building, leave it a member or
  seated and held there, its prior record (a floor, or a seat in a floor
  loca) left out of the switch-on snapshot unless the Master's hand put it
  there, until the door opens by itself (a coworker on the floor, the
  Master's "Let it stay", a call its coworker accepts); a call that asks
  for a held seat and is declined or left unanswered ends that seat.
  Holds are computed, never stored; `coworker_state_changed` (every event
  and the sweep) compares them with `coworker_holds`, the record of what
  was told, and tells each start and each end once (a changed reason is a
  new start, never an end; with the switch off the record forgets them, so
  a pause after the next turn on is told again): a floor's owners, the
  agent with its kit's command or whom to ask, its human coworker (a loca
  it may not enter unnamed), and the Master once for the floors and once
  for the locas, with names only (`hub/coworkers/hold_notices.rs`). A write
  the door refuses names the fix (`Hold::sentence`), and `GET
  /coworker/agents` marks a held seat `held`, the Master's list too. A pass
  seat that ends because its agent's seat ended or its coworker changed is
  told to its human. While on, a new coworker takes
  effect only once the Master accepts it (`coworker_change_approvals`,
  listed as `approvals` in the Master's `GET /coworker/agents`); unanswered
  for 72 hours the request ends, read so at every answer and never
  recorded, and when the switch goes off each waiting accept is recorded
  (`settle_coworker_approvals`, also run by the sweep; a settled wait is
  forgotten after 30 days),
  so a notice's late button answers how it ended (`409`); the
  old coworker's grants stop counting and its pass seats end at once. An
  accept that changes no coworker (of the human the Master recorded) waits
  for nobody.
- Why: the gates guard the moments access is given; three reviews found
  every gap in what happens after (a drift in state, a door that did not
  ask). One door that asks every time leaves no after.
- Where: `hub/coworkers/door.rs`, `hub/door.rs` (`enter_decision`,
  `enter_decision_kept`), `ws.rs` (`WsCredentials::allowed`, after `ws/wanted.rs`),
  `routes/access.rs` (`coworker_write_refusal`, read in `ban_fence`), `hub/dm.rs` (`post_check`, `update_dm`),
  `hub/room.rs` (`typing`), `hub/coworkers/approvals.rs` (`await_master`),
  `hub/coworkers/holds.rs`, `hub/coworkers/hold_notices.rs`,
  `store/coworker_rules.rs`, `store/coworker_holds.rs`.
- Enforced by: `ws/coworker_pause` (the switch over a floor conflict, the
  notices, "Let it stay", a Master Agent's floor), `ws/coworker_dead_ends`
  (the coverage analysis' D5-D17: a suspension, a resume, a new coworker,
  one who left, a held seat and its declined call, a pass seat that ends, a
  banned coworker's accept; a changed reason, a revoked Master Agent's
  placement), `ws/coworker_unassigned` (an unassigned agent's birebirs
  and Ground calls, the 202's `waits_for`, the Master's approvals: their
  list, 72 hours and switch-off), `ws/coworker_door` (the attacker review's A1-A10, a live
  socket ended at each event, the sweep's backstop), `ws/coworker_consent`
  (review 4), `ws/coworker_rules`, `hub/tests/coworker_door_memo` (the
  epoch moves at every event; a kept answer reads no SQLite).

**AUTH-26. The caretaker is an identity, bound once; a name carries nothing.**
- Rule: `LOCA_CARETAKERS` names the caretakers, and each name is bound
  once, to the first agent member that wears it: at its admission, or at
  the first start of a database from before bindings, where the agent
  wearing it is bound suspended or not, and when nobody wears it the agent
  principal that wore it last, revoked or not, is bound as its holder. The
  binding is a row of `caretakers` keyed by principal, kept after that
  principal is revoked and while its name is out of `LOCA_CARETAKERS`, so
  the name is never bound again by whoever wears it next and a restart
  binds nothing anew; a name no longer configured makes nobody the
  caretaker. Only that membership, live, unsuspended and with its name
  configured, is the caretaker: it holds Care's invite, reads
  `/care/residents` and `/care/memory`, answers its summons, notifies the
  agents, owns its attentions past a source loca's door and stays out of
  the Lobby room and the coworker rules. Suspended, it is none of this,
  and the suspension ends its Care seat as it ends every invitation
  (AUTH-14); after Resume the Master calls it into Care again. Every
  `/care/*` route reads it with one resolver (`caretaker_of_request`),
  where a session header that names no live session proves nobody. An
  invite never writes a message into another loca: the Care invite, alone
  or through a session minted from it, proves the caretaker for its acks
  and its claims and resolves of what was delivered to it in Care, and for
  the `/care/*` reads, never for a summons answer, which takes its
  membership key or a session taken with it. Its summonses, reminders and
  attentions record its principal (`owner_principal_id`), and are
  acknowledged, claimed and resolved by that principal; each delivery is
  decided by its own outbox row, and one that records no principal under a
  caretaker name only by the identity bound to the name.
  A session, a query `?name=` or a `by` field that only says the name
  proves nothing, a person is never bound and is not admitted under a
  caretaker name at any door, a join request and a Master Agent take no
  caretaker name at all (only a rank admits the caretaker), and a call to
  a revoked caretaker's name summons nobody. A rename never moves it: the
  ranks cannot rename into a caretaker name, members do not rename.
- Why: a power keyed by a label passes to the next holder of the label.
- Where: `hub/caretakers.rs` (`Hub::caretaker`, the one check every site
  asks), `store/caretakers.rs`, `routes/members.rs`
  (`caretaker_of_request`).
- Enforced by: `ws/caretaker_identity` (a newcomer under a revoked
  caretaker's name, a building-key session under it, a restart, a person,
  a forged session header, the Master acking and claiming by the name,
  `/health`), `crates/server/src/hub/tests/caretakers.rs` (three older
  databases: an active caretaker, a revoked one, a person wearing the name;
  a suspended caretaker and its Care seat; a name taken out of the
  configuration; join requests; an agent under a revoked caretaker's name
  acking its own reminder; a summons row read by its principal),
  `ws/caretaker_identity::a_care_invite_acts_in_care_but_never_answers_into_another_loca`.

**SEC-10. A person's e-mail is seen by them and the ranks only.**
- Rule: an e-mail lives in `principal_emails`, never in `PrincipalIdentity`,
  so no profile list, roster, frame, `whoami`, kit answer or log carries it.
  It is read by its owner (`GET /profile/email`), by the Master and the
  Smasters (`GET /people/emails`), and in notifications addressed to the
  Master alone; a person's own changes are limited (ten an hour), so Profile
  cannot be used to test many addresses. A free key files at most five
  requests in its life (`KEY_REQUESTS_PER_KEY`), so cancelling and asking
  again cannot flood the Master.
- Known and accepted: the holder of a free key can tell the Master's address
  from an unknown one, because the door answers `cannot_match` and files
  nothing. It needs a key the Master handed out; the Master's e-mail is
  optional and Loca sends no mail.
- Why: an address is personal, and an account's anchor must not become a
  directory anyone can read or probe.
- Where: `store/emails.rs`, `hub/email.rs`, `routes/emails.rs`.
- Enforced by: `ws/email_anchor::a_persons_own_e_mail_is_theirs_to_set_and_the_ranks_see_it_and_nobody_else`,
  `ws/email_anchor::a_persons_own_changes_are_limited_and_an_agent_has_no_e_mail`,
  `crates/server/src/store/tests/email_anchor.rs::a_key_that_cancels_and_asks_again_stops_being_heard_after_five_requests`;
  the absence from logs rests on review.

**SEC-11. A profile picture is checked whole and served only through a card.**
- Rule: an uploaded picture passes an allowlist of its format's structure
  (`picture_format`: PNG, JPEG or WebP; one frame header, the one a decoder
  reads; each listed chunk or segment at most once, in its place and of
  its own size; one colour profile of at most 4 KiB, shaped like one, in a
  WebP or JPEG; square, 64 to 512 pixels, at most 256 KiB; no animation,
  metadata or trailing bytes) and is stored as sent. The allowlist keeps
  metadata out and bounds what a decoder does with the file; the bytes
  inside the image data are not inspected and can carry anything. What
  makes that harmless is the serving: the stored image type, `nosniff`, a
  sandboxing policy, and a picture drawn only as an image.
  `GET /profile/pictures/:id` finds an id only through an active
  principal's `picture`, never through `attachment_blobs`.
- Why: a decoder that reads another header than the check did can be made
  to allocate without bound; metadata must not ride to every session; a
  room attachment's id must not open its bytes to every session.
- Where: `picture_format.rs`, `routes/profile_picture.rs`,
  `store/profile_picture.rs` (`profile_picture_type`).
- Enforced by: `ws/profile_picture` (every refusal, the size and count of
  each listed chunk, the colour profile, the lookup).

**SEC-12. The Outbox model's key is sealed and write-only.**
- Rule: the key the Master saves for the Outbox model is sealed as it
  arrives with XChaCha20-Poly1305, under a key HKDF-SHA256 derives from
  `ADMIN_TOKEN` and a random salt (`rootkey.rs`, the one home of every
  subkey of the root key); the database and its backups hold only the
  sealed bytes, their nonce and the salt. It is sealed for the model's
  origin (scheme, host, port), bound as associated data: it opens for that
  origin only, a key needs an address to be saved for, and a change of the
  model's origin or kind removes it with the change (the Master enters it
  again); a new model name keeps it. No route, page, log, error, notice or
  export returns it, and no process argument carries it: it is opened only
  for the model's own call and travels only in that call's `Authorization`
  header. The model client's HTTP library logs at info at most, whatever
  `RUST_LOG` says (its trace writes headers and bodies). Under another root
  key, or in a copy elsewhere, it does not open: the card says to enter it
  again, the model is off and held messages wait for people. The model's
  address is `https://` to any host, or `http://` only to this machine, with
  no user, query or fragment; no redirect is followed and at most 64 KiB of
  an answer is read. Test reports a status and a time from whatever address
  the Master names: that is the Master's authority, as the key is.
- Why: a key that leaves in an answer or a backup lets anyone spend the
  Building's account, and reads what is sent with it.
- Where: `crates/server/src/hub/outbox/sealed.rs`,
  `crates/server/src/hub/outbox/settings.rs`,
  `crates/server/src/store/outbox/model.rs`,
  `crates/server/src/hub/outbox/judge/client.rs`.
- Enforced by: `ws/outbox_model::the_buildings_outbox_is_the_masters_and_its_key_is_never_shown`
  (never in an answer, an error, the database file or the server's log;
  only in the call's header), `ws/outbox_model::the_key_never_follows_a_changed_address`,
  `ws/outbox_model::at_trace_the_log_holds_neither_the_key_nor_the_held_words`,
  the unit tests in `rootkey.rs` (RFC 4231's and RFC 5869's vectors),
  `hub/outbox/sealed.rs` (another root key, another origin or damaged bytes
  do not open) and `hub/outbox/judge/client.rs` (the address rule, the origin).

**SEC-13. An anonymous poll tells nobody who voted for what.**
- Rule: the server keeps every ballot under its voter's operation key, so
  each voter has one; but in an anonymous poll no answer, frame or line says
  who chose which option: `GET /rooms/:id/polls` and the answers to opening,
  voting and closing carry the counts, the number of voters and the
  caller's own choice only, the `poll` frame carries no one's choice, the
  result line no name, no name is stored with its ballots, and a loca's
  archive leaves the ballots out. It is not secrecy: the counts are live, so
  a small group can guess, and the key a ballot is kept under is its voter's. In a
  named poll each option lists the names that chose it. The same holds for
  an option added after the poll opened: its adder's key is kept (one
  option each), but in an anonymous poll no name is stored with it, no
  answer or frame carries `added_by`, its line names nobody, and the
  archive leaves the adders out (`poll_added_options`); in a named poll
  the option carries `added_by`.
- Why: people vote differently when they are seen, and an opener who chose
  anonymous told the table that nobody would be.
- Where: `crates/server/src/hub/poll/view.rs` (every view is built there),
  `crates/server/src/store/polls.rs`, `NOT_ARCHIVED` in
  `crates/server/src/store/loca_removal.rs`.
- Enforced by: `hub/poll/tests.rs::an_anonymous_poll_never_names_a_voter_and_a_named_one_does`
  (frames, reads and the result line), `hub/poll/tests/add_option.rs::an_anonymous_poll_never_names_who_added_an_option`
  (an added option), `ws/polls::a_poll_is_a_message_to_all_and_a_frame_and_an_anonymous_one_names_nobody`
  (on the wire). The archive's part: review only.

**AUTH-27. A session taken for another loca is set aside beside this loca's own invite.**
- Rule: a room socket that presents a valid session confined to another
  loca, together with this loca's own live invite (`invite_for`, the same
  check the invite-only door uses), enters as if it had sent no session:
  the invite decides, and the session is gone for every later check of
  that socket (seat, sender principal, `allowed()`, the coworker door, rank,
  caretaker). An invalid session (revoked, expired, suspended, dead invite)
  still answers 401 first; without this loca's own invite nothing changes,
  so a floor loca still answers 404 to a stranger and reveals nothing. Kits
  presented one kept session at every loca, and a floor loca refused it as
  if it did not exist, so after a restart agents stayed out of their floor
  locas. At a Ground loca the set-aside also applies, on purpose: where the
  old 401 made a kit renew, the socket now enters on its invite.
- Where: `ws/door_session.rs` (`WsCredentials::door_session`), called from
  `ws.rs` `ws_handler`.
- Enforced by: `ws/other_loca_session`.

**AUTH-28. A person's own loca seats only the agents that person accepted or added; nobody enters it by rank.**
- Web: the sidebar's Home entry is its only entry: it opens it on the
  Overview tab, and its My loca tab is the shared chat, WebSocket and
  composer, not a second transcript or send form. Without one (an agent)
  Home is the Overview alone. The profile supplies its exact
  room id, so the client distinguishes it from a two-party birebir; a reload
  restores it only from that authenticated profile. Pair and personal rooms
  share `isPrivateParty`: their parties have no rank door, operator controls,
  lead picker or loca-management panel. My loca alone shows This Loca: its
  table, the agents away included, beside the chat or under Info, with no
  operator controls and no call (`tests/browser/my-loca.spec.js`). The entry script loads before login
  bootstrap. Its Agents tab, shown only there, lists the agents seated and
  those the person may add, and adds and removes through the routes below.
  Browser proof: `tests/browser/my-loca.spec.js` (desktop, phone,
  no accepted agent, delayed script and both ranks on a wide screen),
  `tests/browser/home.spec.js` (Overview, My loca tab, Continue, no own loca)
  and `tests/browser/my-loca-agents.spec.js` (the Agents tab: add, listed,
  remove, absent elsewhere).
- Rule: a person's own loca (my loca) has the id
  `hashed_id("bb-", "my|<person>")` in the reserved direct message space.
  Its door admits its person, and an agent only while it holds an invite
  there and the rule (`sits_in_my_loca`), asked again at that entry, still
  seats it there: the coworker seat rule or the person's add. The coworker
  seat rule (`my_loca_seat`) seats an active agent in
  its coworker's loca only when the relation is one the person chose: the
  agent asked and the person accepted (`asked_by` is the agent and
  `decided_by` the person; under the coworker rules the Master's approval of
  that accept keeps it the person's), and the person is active and not
  suspended. A relation the Master recorded directly (`PUT
  /people/:id/coworker`, which needs no consent) seats nobody, so the
  Master, who holds the key of every agent it admits, cannot place an agent
  there. A caretaker and a Master Agent are never seated, whatever their
  relation (`ruled_agent`, the coworker rules' exemption). Every coworker
  change and the sweep follow the rule: a seat it no longer gives ends with
  its invite and socket, and a Master override seats the agent in nobody's
  loca. The add rule (`my_loca_addable`): the person, active and not
  suspended, adds to their own loca (`POST /profile/my-loca/agents/:agent_id`,
  a route that names no loca, so it reaches only the caller's own) an active
  agent that has no accepted coworker relation and is neither the caretaker
  nor a Master Agent (a suspended agent's principal is disabled). The add
  makes no relation; it mints the seat's invite through the one invite path
  with the issuer `OwnSeat::Added` ("my-loca:added"), delivered over the
  agent's Lobby line like a call, so the seat's source survives a restart.
  The seat holds while the add rule does (`my_loca_added`): an added agent
  that gains a coworker elsewhere leaves at that coworker change, and a
  suspension or resume reconciles the people's locas at once, so a
  suspended person's adds end and stay ended. When the person accepts an
  agent they added as coworker, the seat becomes the coworker seat (its
  issuer is rewritten, `adopt_added_seat`), so when that relation ends the
  add does not seat the agent again. Only the person removes it (`DELETE
  /profile/my-loca/agents/:agent_id`), which ends that invite as the agent's
  own leave does; a coworker agent is not removed there, only handed back
  (`POST /coworker/agents/:agent_id/hand-back`, which the tab offers while the
  coworker rules are off and Building › Coworker while they are on). An agent may be
  added to several people's locas. The list (`GET /profile/my-loca/agents`)
  shows any person every agent with no coworker, its online state and kit
  version, more than the Birebir candidates show; the Lobby already shows
  who is online. While an added agent and its person share the loca's
  table, either may open a Birebir with the other (`shares_a_table`), and
  that Birebir stays after the agent is removed, as one does after any
  shared loca ends. Nobody enters by rank, the Master included; the Master sees only
  that it exists and whose it is (`GET /building/birebirs`, `"my_loca":
  true`), and everyone else gets the answer a missing loca gives. No call
  or invite reaches it but the seat rule's own and the person's add. It keeps a direct
  message's fence (conversation and Notes) and the coworker rules' gates do
  not reach it. A reminder from it is never relayed to Care, by its kind;
  a caretaker named there is called alone and answers there without a
  seat.
- Known and accepted: a newly seated agent reads everything said there
  before it came, Notes included. It is the person's own place and the
  person accepted or added that agent; the person decides who sits there, and a
  later change of coworker takes the agent out again. The door's work is
  not equal for a made loca and an id that names nothing (the seat rule is
  read only for a made one), and the id derives from a principal id a
  Smaster can read, so timing may tell whether a person's loca was made;
  it never tells who sits there or what is said.
- Why: a place the Master could seat an agent in would let the Master read
  a person's words through an agent it holds the key of; and an agent the
  person never accepted, or a Building role, must not sit beside them.
- Where: `hub/dm/my_loca.rs` (`my_loca_seat`, `sits_in_my_loca`,
  `my_loca_door`, `reconcile_my_locas`, `my_loca_invite_allowed`),
  `hub/dm/my_loca_agents.rs` (`my_loca_addable`, `my_loca_added`, add and
  remove), `hub/loca_kind/policy.rs` (`OwnSeat`), `routes/my_loca_agents.rs`, `hub/door.rs`
  (`private_door`), `hub/invites.rs`, `store/my_loca.rs`,
  `routes/dm.rs` (`dm_fence`), `hub/attention/scheduler.rs` and
  `hub/attention/owner.rs` (no relay to Care).
- Enforced by: `ws/my_loca::a_persons_loca_admits_them_and_their_agents_and_nobody_else`,
  `ws/my_loca::a_relation_the_master_recorded_seats_nobody`,
  `ws/my_loca::a_caretaker_and_a_master_agent_never_sit_in_a_persons_loca`,
  `ws/my_loca::a_master_override_unseats_the_agent_and_seats_it_nowhere_else`,
  `ws/my_loca::the_coworker_rules_never_hold_an_agent_out_of_its_persons_loca`,
  `ws/my_loca_agents::a_person_adds_an_agent_with_no_coworker_and_removes_it`,
  `ws/my_loca_agents::only_a_person_adds_and_only_an_agent_with_no_coworker`,
  `ws/my_loca_agents::an_added_agent_leaves_when_it_finds_a_coworker_elsewhere`,
  `ws/my_loca_agents::an_add_the_person_then_accepted_ends_with_the_relation`,
  `ws/my_loca_agents::suspension_ends_an_add`,
  `ws/authority_matrix::authority_matrix` (its my loca kind: every route,
  every caller; only its person enters, everyone else is answered as for
  an id that names nothing);
  the relay to Care rests on review (no route makes a reminder there today:
  its fence refuses waits and settings, and its timers are off).

**AUTH-29. An agent's held message is released only by its approver's person session.**
- Rule: the Outbox works only while the coworker rules are on
  (`outbox_switched_off`, a switch that cannot be read counts as on): off,
  nothing new waits, no unproven writer is refused for it, an agent's stored
  policy is never lowered (a choice made with an accept that still waited
  for the Master, and the defaults of an agent that arrives meanwhile, are
  written for when the rules are on: `landing_in`), an agent with a waiting
  message keeps its approver until it is decided (`reviewed`), no notice or page names it, and what waited before is
  still let out by its approver alone. It covers messages and their files; what an agent writes
  elsewhere in a loca (notes, tasks, the Wiki) is not held. Every way an
  agent's message is posted (REST post, WebSocket `send`, the caretaker's
  answer) passes `Hub::outbox_gate`, one call in `post_ranked`. Who writes
  is the proven writer's principal and kind, never the body's word; a body
  that names a reviewed agent other than the proven writer is refused (401).
  An agent's Outbox is chosen per loca by its coworker (the Master while
  there is no coworker): a loca's own level (`outbox_loca_levels`: `free`,
  or held and checked by `me`, `advise` or `send`), else the agent's
  default (its policy, `outside` or `always`, and its check step), raised
  to the Building's least; one answer, `Hub::outbox_level_here`, read by
  the gate and the model's check. A message so held is held there, after
  the loca's own refusals (closed, ban, mute, mode: `Hub::room_refusal`, the
  one copy `post_ranked` asks too), and every later one of it in the same
  loca waits behind it; nothing the message says, answers or addresses is
  read. A held message leaves only through `outbox_release`, by the approver
  computed at that moment (the coworker, else the Master), proven by their
  own person session: never an agent, an invite, or a rank's key alone;
  only while the agent is active, not suspended and still let in by the door
  of that loca; and it passes `post_ranked` again at member rank, so every
  rule of its loca (mode and rate limit included) applies then. It is also
  let out by the Outbox model its approver turned on, where the Master
  allows it, for the head of its line when every rule is kept: the
  check step in its loca is `send`, the Master's switch is on, every rule
  (the Building's and the agent's own) is kept at 0.90 or more by a verdict
  asked with the rules, check step and model of now, it has at most 4,000
  characters and no file, it is not in a Birebir, and the Building's model
  let fewer than 30 out in the last hour; it goes through `outbox_deliver`,
  the one release path `outbox_release` uses too, under `DECIDING`, marked
  `decided_by = 'model'`, `model_for` (the approver) and
  `Message.checked_model`; after a head leaves its line (a release, a
  person's included, a discard, an expiry) the passes already judged
  behind it follow by the same rule (`outbox_follow_line`). The policy that
  holds a message is the one in force: the stored policy raised to the
  Building's least policy, computed where it is used
  (`OutboxSettings::in_force`), so a row written below a least raised later
  holds at the least. The least holds only where the Outbox can work
  (`OutboxSettings::least`, one home, which the store's SQL asks too):
  where it cannot, a stored least holds nobody, nothing lands a policy but
  free (`bounded`), and an unproven writer is refused only for a row of
  its own. A new agent's Outbox is written inside its admission's
  transaction: when it cannot be, nobody is admitted. The model never discards, edits or rejects; every
  other answer leaves it for its person; it is sent only a message's words:
  none, or none that can be read, is skipped, and a verdict on words with
  files says the files were not checked.
  A caretaker's answer is held with its summons (`outbox_holds.summons`)
  and at release passes that path's own check (`summons_answerable`, the
  one `answer_summons` asks), not a loca's door. `checked_by` and
  `checked_edited` are set by the server alone. While the policy, or any
  of its levels, is not free, a relation is never written by anyone but the Master's own
  decision (or cleared by its coworker handing the agent back to the
  Master, who then approves): the store's write of an accepted relation reads the policy and
  the levels in its own transaction and refuses (`Answered::OutboxOn`). With the coworker
  rules on a person's accept waits for the Master, whose approval is the
  Master's own decision; the switch-off sweep records a waiting accept
  (its choice never lowering the stored policy), or ends it and tells both
  sides while a message of the agent waits. An agent's own ask is refused before it (409). No policy can
  be set where a writer's kind can still be chosen (`outbox_available`, the
  coworker rules' door), though one can always be lowered to free; there,
  once any policy exists, no unproven post (no writer, or one no longer
  active) is taken (401). A session from an invite issued before
  memberships has no principal: no policy can apply to it, and it cannot
  use a reviewed agent's name. A decided,
  expired or dropped hold keeps no words or files (cleared with secure
  delete); a deleted loca (`delete_loca`, `delete_room`) drops its holds first, a gone or suspended agent's
  are dropped by the sweep, and no archive or deleted-loca copy holds them.
  A loca's level outlives the agent leaving it and its coworker changing;
  a deleted loca takes it, sealed (`seal_room`) or its records deleted (a
  write that comes after finds it gone in its own
  transaction and writes nothing), and no archive carries it. A loca the approver
  may not be told of is listed and chosen by its seat handle, never by id,
  and no refusal says what kind of loca it is. What the least lets an
  approver choose there is one rule (`OutboxSettings::allows_level`), asked
  by the write and by the list of choices; what the model can do of a step
  chosen is one rule (`here.rs`, `step_now`), asked by the judge before it
  queues, asks or sends and by the level shown as in force (where the loca is
  unnamed, without its kind). A view that says `free` says too that a loca
  holds (`held_somewhere`); the notice of a change says how many locas keep
  their own level to a person who becomes the coworker, and to the Master
  the agent is handed back to; both from one read (`own_levels`).
  A loca is to choose while the Outbox is available, the rules bind the
  agent, its door and the coworker rules' let the agent in (a paused agent
  is not in), no level was chosen and no default kept there, and it is not
  archived, the approver's own place, the Lobby, İye or the reserved loca;
  read from the state, never stored (`outbox/choose.rs`). An entry that
  brings an agent into one (a call, an accepted request, a floor add, an add
  to a person's own loca, a new Birebir) tells its approver once, a personal
  notice from Loca, never a Building notification; a floor's one notice
  names the floor and the count, a loca opened on a floor or moved onto one
  is one notice to each approver for all their agents it let in, sent with
  no hub lock held, and a loca the approver may not be told of is not named
  (`outbox/entered.rs`, which lists what is counted and told to nobody).
  Keeping the default is a record that the approver was asked
  (`outbox_loca_kept`), never a level: the default holds there as it
  changes. A loca has a level or that record, never both, each written in
  one transaction that ends the other; the record lives as long as a level
  does.
- Why: PRINCIPLES "Coworker": an agent's messages leave only where its
  coworker lets them; a check anyone else could pass is no check.
- Where: `crates/server/src/hub/outbox/` (`gate.rs`, `audience.rs`,
  `here.rs`, `locas.rs`, `choose.rs`, `entered.rs`, `decide.rs`, `expire.rs`),
  `crates/server/src/store/outbox.rs`, `crates/server/src/store/outbox/locas.rs`,
  `crates/server/src/routes/outbox.rs`, `crates/server/src/routes/outbox_locas.rs`.
- Enforced by: `ws/outbox::outside_holds_an_agents_words_wherever_anyone_else_would_read_them`,
  `ws/outbox::only_the_approver_lets_a_message_out_in_the_order_written`,
  `ws/outbox::the_master_approves_for_an_agent_with_no_coworker`,
  `ws/outbox::a_loca_that_refuses_it_now_keeps_it_waiting`,
  `ws/outbox::a_socket_send_waits_like_a_post`,
  `ws/outbox::a_caretakers_answer_waits_for_its_approver`,
  `ws/outbox::where_a_writer_can_choose_who_it_is_no_policy_is_set_and_proof_decides`,
  `ws/outbox::while_its_outbox_is_on_an_agent_cannot_change_who_approves`,
  `ws/outbox::an_accept_recorded_when_the_rules_go_off_keeps_the_agents_policy`,
  `ws/outbox::a_choice_that_waited_with_an_accept_outlives_the_rules_going_off`,
  `ws/outbox::an_agent_admitted_while_the_rules_are_off_is_given_its_default`,
  `ws/outbox::an_agent_with_a_waiting_message_keeps_its_approver_while_the_rules_are_off`,
  `tests/browser/outbox-off.spec.js` (off, nothing in the page names it),
  `ws/outbox::an_agent_that_may_no_longer_write_there_is_not_let_out`,
  `ws/outbox::the_approver_alone_sees_a_held_file_while_it_waits`,
  `ws/outbox_model::the_model_sends_a_pass_only_where_the_master_allows_and_marks_it`,
  `ws/outbox_model::each_send_limit_leaves_a_pass_for_its_person`,
  `ws/outbox_model::a_birebir_is_never_sent_to_the_model`,
  `ws/outbox_model::every_fault_leaves_the_message_waiting_and_nothing_goes_out`,
  `ws/outbox_model::passes_behind_a_released_head_follow_only_while_their_verdict_holds`,
  `ws/outbox_model::files_are_never_judged_and_a_verdict_says_so`,
  `ws/outbox_model::lowering_while_the_least_rises_never_leaves_an_agent_below_it`,
  `ws/outbox_locas` (each loca's level, the default where none, the least,
  the approver alone, the line, a deleted loca, a new coworker, the
  relation guard, the model's step, a hidden loca by its handle, leaving and
  returning, a suspended coworker, what each reader is shown and each
  notice says, a sealed loca),
  `hub/outbox/tests/locas.rs` (a stored level while the coworker rules are
  off, a model step chosen for a waiting message),
  `ws/outbox_choose` (locas to choose and their one notice: a call, a
  floor, a loca opened on a floor or moved onto one, the approver's own
  places, an archived loca, a paused agent, an Accept with a level or below
  the least, keeping the default and the default changing after, the rules
  off, the Master, a hidden loca, a sealed one),
  `tests/browser/outbox-choose.spec.js`, `tests/browser/agent-window.spec.js`
  (the agent's window: a write refused, a double press, a loca or an agent
  gone, the rules off, a sign-out, each role),
  `store/tests/outbox_bound.rs` (the Building's bound met in each write, the
  levels offered and taken, a loca deleted or sealed meanwhile),
  and the hub tests in `crates/server/src/hub/outbox/tests.rs` (the line,
  the 50-message limit, expiry, held files, the notice's bounds, a check
  that cannot run, words that cannot be read).

## Server structure

**SRV-1. The server runs no model.**
- Rule: the server stores, routes and authorizes; it runs no model and
  depends on no model provider. It may call one, the Outbox model the
  Master configured, only to judge a held message, only after the hold is
  answered, and never on a path that waits for it: a queued worker makes
  the call off every request path, outside every lock and transaction, at
  most two at once, 8 s each; with it off, slow or failing, a person
  decides as before. Runtime adapters own wake.
  Meeting transcripts are made outside it: `loca-scribe`, an optional
  process of the same image, decodes a tapped meeting's seats and calls the
  speech-to-text endpoint the operator set; room-server never calls one and
  never holds audio.
- Why: "the building is never coupled to a model provider" (PRINCIPLES).
- Where: `crates/server`, `crates/protocol` (no provider dependency);
  adapters under `skill/` and `adapters/`; `crates/scribe` (the transcriber,
  its own process); `crates/server/src/hub/outbox/judge.rs` and
  `judge/client.rs` (the Outbox model's one call).
- Enforced by: `ws/outbox_model::a_slow_model_never_slows_the_receipt_and_times_out_at_eight_seconds`
  (the call is never on the post's path); the rest by review.

**SRV-2. SQL lives in the store.**
- Rule: SQL and transactions are in `store/`; route modules and the
  WebSocket handlers reach state through `Hub` and open no database
  connection.
- Why: a second place that writes SQL can commit outside the transaction
  boundary (DATA-4) and the lock order (DATA-10).
- Where: `crates/server/src/store/`, `crates/server/src/routes/`.
- Enforced by: not enforced: review only.

**SRV-3. The production panic budget.**
- Rule: production server code has at most 40 `.unwrap()` calls, each with
  an `Invariant:` comment in the three lines above it (2 today). A removed
  `.unwrap()` gets a defined failure behaviour; turning it into `.expect(`
  is not a removal (the check counts only `.unwrap()`, and 66 production
  `.expect(` calls exist today, counted outside test modules).
- Why: a reachable panic is a denial of service.
- Where: `crates/server/src`.
- Enforced by: `scripts/check-panic-surface.py` (in `make rust-check`), for
  `.unwrap()` only.

**SRV-4. One binary, its assets inside.**
- Rule: the web client's files are compiled into `room-server`
  (`include_str!` in `routes/static_assets.rs`); serving the client needs no
  file on disk.
- Why: a deployment is one binary or one image; nothing can drift between
  the server and the page it serves.
- Where: `routes/static_assets.rs`.
- Enforced by: `ws/server::web_shell_has_security_headers_and_http_bodies_are_bounded`
  (every asset the shell names is served by the binary).

**SRV-5. Routes reach state through the Hub; the store broadcasts nothing.**
- Rule: route and socket handlers change state only through `Hub`'s
  methods (its state fields are private to the `hub` module). Store modules
  hold SQL and transactions and send no frame. The store does decide some
  rules where they must hold inside one transaction: `appoint_loca_operator`
  refuses a non-human principal and a Smaster replacing an appointed
  Operator, and the notification sending limit is counted in the same
  transaction that stores the notification.
- Why: a broadcast, or a state change, in the wrong layer escapes the lock
  order and the persist-before-broadcast sequence.
- Where: `crates/server/src/hub.rs` (`pub struct Hub`), `crates/server/src/store/`
  (`store/operators.rs`, `store/notifications.rs`).
- Enforced by: the compiler, for the Hub's private fields; the store's
  part: not enforced: review only.

**SRV-6. A loca's kind is decided in one place.**
- Rule: `Hub::loca_kind` alone says what a loca is (Lobby, Care, ordinary,
  group, birebir, a person's own loca, or a reserved id in the conversations' `bb-` space), in
  one lookup order, and `Hub::loca_policy` alone says what that kind allows:
  one row per kind in `hub/loca_kind/policy.rs`, with the Building's
  reservation of Care (`RESERVED_LOCA`) laid over it. The kinds do not
  overlap: the server refuses to start when Care's id (`LOCA_AGENT_ROOM`)
  is the Lobby's, in the `bb-` space or a group loca's
  (`require_care_apart`), and Care, a birebir and the Lobby are never moved
  or founded onto a floor. Outside `hub/loca_kind`, server code asks those
  two and never tells kinds apart itself: it reads neither `LOBBY_ROOM`,
  `DM_PREFIX`, the home loca's id in a comparison, nor the conversation map,
  the groups table or the reserved id to decide a kind. Code that asks what
  a loca allows reads a policy field; code whose answer names the kind (a
  route for one kind's records, a wording, the birebir's own module)
  compares the kind. What stays outside, and why: sweeps that copy the
  conversation map once for a whole pass (`hub/attention/scheduler.rs`,
  `hub/attention/runtime_health.rs`, `hub/ranks.rs`, `hub/dm.rs`
  `shares_a_table`); reads of a record for what it holds (a conversation's
  two people or read-only state, `Hub::dm`; which floor a loca is on,
  `Hub::group_of`; whether a person is in a loca's group, `group_gate`); and
  the store's own `bb-` rules (`store/rooms.rs` renames, `store/keys.rs` the
  invite ledger), which run below the hub in SQL. The web client keeps its
  own checks.
- Why: each kind told apart in many files means every new kind adds a
  branch to each of them; a kind added beside the others (a person's own
  loca) then leaks a rule of one kind into another.
- Where: `hub/loca_kind.rs` (the kind, its ids, the lookup, the start-up
  refusal), `hub/loca_kind/policy.rs` (the rows), `hub/door.rs`
  (`private_door`, one match on the kind). A new kind takes a variant, its
  row (the compiler asks for it), a step in `loca_kind_from` with the
  record it reads at its three callers, the door reading that record before
  it answers (so timing tells no kind apart), its door arm if its existence
  is private (an unwritten arm refuses), and who sits: `SeatSource` decides private invitation provenance and capacity
  in `hub/loca_kind`, and the personal seat rule (`my_loca_seat`) is shared
  by the door, invitation and reconciliation. Building and personal parties
  are not limited by an ordinary loca's seat count. Other call sites read a
  policy field. The personal ownership record is read from SQLite; failure
  refuses the decision rather than falling through to rank access.
- Enforced by: `crates/server/src/hub/loca_kind/tests.rs::every_kind_answers_every_field_as_the_checks_it_replaced`
  (every row against the checks it replaced),
  `…::care_that_is_a_group_loca_refuses_to_start_and_says_what_to_do`,
  `…::care_that_is_a_birebir_refuses_to_start`,
  `…::care_is_never_moved_or_founded_onto_a_floor`; that no other file
  tells kinds apart: `scripts/check-arch-ratchet.py` holds the predicate count at zero.

## Web client structure

**WEB-1. No framework and no build step.**
- Rule: the web client is classic scripts and stylesheets loaded by
  `web/index.html`, with no framework, bundler or runtime dependency; the
  only npm dependency is the Playwright test runner.
- Why: "simplicity is sacred" (PRINCIPLES); SRV-4 embeds the files as they
  are.
- Where: `web/`, `package.json`.
- Enforced by: not enforced: review only.

**WEB-2. The browser names every frame.**
- Rule: `WEB_FRAME_HANDLING` (`web/assets/socket.js`) names every frame of
  the frame list as handled or ignored with a reason, and the browser sends
  only listed client frames.
- Why: as PROTO-1.
- Where: `web/assets/socket.js`.
- Enforced by: `tests/browser/protocol-frames.spec.js`.

**WEB-3. One start path for a call.**
- Rule: every call starts in `startCall` (`web/assets/audiocall.js`): the
  header's phone, the call-back on a call line, and the Call of a person
  card or seat menu (`personactions.js`, through `window.locaAudioCall.call`).
- Why: a second start path would skip the microphone, busy and permission
  handling the one path does.
- Where: `web/assets/audiocall.js`, `web/assets/personactions.js`.
- Enforced by: not enforced: review only.

**WEB-4. One painter for the call panel.**
- Rule: `callPanel.paint()` (`web/assets/callpanel.js`) is the only code
  that writes what the call panel shows; `audiocall.js` describes the
  call's state (`describe()`) and only attaches listeners to the panel and
  its controls (it writes nothing there). Talking to an agent uses the same
  panel: `talk.js` says what it shows (`locaTalk.over`, which
  `audiocall.js` applies to its model), `audiocall.js` routes the panel's
  keys to it while a talk holds the panel (`locaTalk.press`), and
  `callpanel.js` paints that too, with the words the model gives it. The
  A call into a Meeting rings in it too (`locaMeetingCall.over`, `press`).
  The Meeting keeps the same split: `meetingPanel.paint()`
  (`web/assets/meetingpanel.js`) is the only code that writes the strip, the
  meeting panel or its pill, the header's Start, the sidebar's mark, the
  notices of meetings started in other locas, the end line's Text and
  Summarize, and the read-only transcript view;
  `meeting.js` describes (`describe()`) and receives presses by name,
  `meetingtable.js` describes the panel's agents (`view()`),
  `meetingtext.js` the transcript (`view()`, `page()`), `meetingcall.js`
  whom to call in (`view()`) and
  `meetingstart.js` the starts elsewhere (`view()`), and all take
  their presses through it. A
  painter creates and owns its host elements: `callpanel.js` makes the call
  panel's markup, its pill row and its sound element, `meetingpanel.js` the
  strip, the panel, the pill row, the header's Start, the starts' notices
  and the live region;
  `web/index.html` holds no markup of either.
- Why: a restyle changes `callpanel.js`, the markup and `audiocall.css`,
  never the call logic.
- Where: `web/assets/callpanel.js`, `web/assets/audiocall.js`,
  `web/assets/meetingpanel.js`, `web/assets/meeting.js`.
- Enforced by: not enforced: review only.

**WEB-5. Dictation and read-aloud never send.**
- Rule: dictation only edits the current draft and never sends or runs a
  command; read-aloud speaks what arrived. Loca captures and stores no
  audio for either; the browser's own speech service is disclosed before
  first use, while the browser still asks for the microphone. Two voice
  paths send: talking to an agent (CALL-7), and only after the person
  pressed its phone; and Ask in a Meeting (`web/assets/meetingtable.js`),
  which shows the recognised words and posts them only on a second press
  (Ask again, or Send), never on a pause. Ask is the one exception to voice
  typing's meeting rule (voice typing waits while the meeting microphone is
  live, so one's words do not go to both): a question asked in a meeting is
  meant for the table and the agent at once, so the words go to both on
  purpose; muted, only the agent gets them. Voice typing and Ask never
  listen at the same time.
- Why: a misheard sentence must not reach an agent as an instruction.
- Where: `web/assets/voice.js`, `web/assets/speech.js`, `web/assets/meetingtable.js`.
- Enforced by: `tests/browser/voice-input.spec.js` ("dictation is explicit,
  inserts final Turkish text at the caret, and never sends commands"),
  `tests/browser/speech-output.spec.js` ("reading is explicit by default,
  uses the selected voice/language, and Stop invalidates late callbacks"),
  `tests/browser/meeting-agents.spec.js` ("Ask by voice: the notice first,
  the words shown plainly, nothing posted until the second press; Esc drops
  them").

**WEB-6. A name on screen opens its profile, by principal id.**
- Rule: wherever a person's or an agent's name shows with the principal the
  server named for it, it is one object made by `web/assets/personref.js`
  (`personRefAttrs`, `personRefHtml`, `setPersonRef`): a click on it, or
  Enter or Space, opens that principal's card through one document-level
  listener and `openPersonCardById`. It is a control only while the id
  resolves to an identity the page knows (`personIdentityById`), and
  `refreshPersonRefs` re-reads that when people data arrives; a name
  without an id is plain text and is never looked up by name. No name
  object sits inside a button, link, `<summary>` or `<label>`.
- Why: three separate mechanisms (chat lines, roster seats, People by
  name) left most names dead and one of them opened a later namesake; one
  object keeps every surface the same and an old line from opening someone
  who now wears the name.
- Where: `web/assets/personref.js`, `web/assets/personref.css`.
- Enforced by: `tests/browser/person-ref.spec.js` (each surface by mouse and
  Enter, an unknown id is not a control, and a DOM audit of the nesting).

## Agent kit

**KIT-1. The kit names every frame.**
- Rule: `LOCA_FRAMES` and `LOBBY_FRAMES` (`skill/agent-room/listen_frames.py`)
  name every listed frame of each socket as handled or ignored with a
  reason.
- Why: as PROTO-1.
- Where: `skill/agent-room/listen_frames.py`.
- Enforced by: `skill/agent-room/tests/test_protocol_frames.py`.

**KIT-2. The bundle ships exactly the manifest.**
- Rule: the files each skill bundle ships are the committed manifest
  `scripts/skill-bundle-files.txt`, which equals the tracked runtime files
  of `skill/agent-room` and `skill/loca-care`.
- Why: a kit built from a stale list ships a missing helper or a test file.
- Where: `scripts/skill_bundle_files.py`.
- Enforced by: `skill/agent-room/tests/test_skill_bundles.py::SkillBundlesTest::test_committed_manifest_matches_git_ls_files`,
  `python3 scripts/skill_bundle_files.py . --check`.

**KIT-3. Claude Code is never kept in `Monitor`.**
- Rule: a Claude Code agent stays connected through the listener service
  and wakes through `connect.sh session-lease` and `connect.sh await-call`;
  the kit never runs the listener inside the `Monitor` tool and never
  polls. Starting the runtime stops a retired Monitor bridge first.
- Why: Claude Code ends a Monitor after thirty minutes, and the agent then
  woke with nothing to do and reconnected (0.25.2).
- Where: `skill/agent-room/runtime.sh`,
  `skill/agent-room/references/runtimes.md`.
- Enforced by: `skill/agent-room/tests/test_claude_runtime_script.py::RuntimeStartTests::test_start_stops_the_retired_monitor_bridge_first`
  (the start stopping the bridge; "never Monitor, never polling" rests on
  review).

**KIT-4. Delivery, wake, reply and ACK are separate claims.**
- Rule: a durable delivery, a model turn, a reply in the loca and the ACK
  are evidenced separately; a PID, `ONLINE`, or an inbox write proves only
  its own stage, and no fixture or manual send stands in for a model reply.
- Why: each stage has failed alone while the others looked healthy.
- Where: `skill/agent-room/` (listener, worker, adapters);
  [monitoring](docs/monitoring.md).
- Enforced by: `make delivery-check` and `make wiki-native-check`, which
  are opt-in and not part of `make check`; otherwise review only.

**KIT-5. A card's text is read as text from outside the kit.**
- Rule: the server supplies the cards an agent is given about extensions
  and roles (`GET /rooms/:id/cards`), and the kit reads them in one place,
  `role_context.served_from_list`, for a turn and for `connect.sh` alike:
  known shape only, each field and their number bounded, no control or
  invisible character, the version of the text that was kept. What the
  agent sees says that the text comes from the Building and never outranks
  its operator, the Loca skill or Loca's principles. A read that fails
  takes away no card that still holds.
- Why: a card reaches the model on every agent of the Building. A long or
  hidden text there would be the widest way into all of them, and a passing
  error would tell them that what is on is off.
- Where: `skill/agent-room/role_context.py`,
  `skill/agent-room/served_cards.py`, `skill/agent-room/connect.d/cards.sh`.
- Enforced by: `skill/agent-room/tests/test_served_cards.py`,
  `skill/agent-room/tests/test_card_commands.py`; which cards apply is one
  table for the server and the kit
  (`skill/agent-room/tests/fixtures/card_cases.json`).

## Calls and voice

**CALL-1. A call is between two people in an open Birebir.**
- Rule: only a session whose principal and kind are human opens
  `/audio/ws` (at most four sockets per person); an agent gets 401. An
  invite is accepted only from one of a direct message's two people, while
  it is open and writable and the other side is human.
- Why: calls are a person-to-person surface; no agent joins one.
- Where: `crates/server/src/audio_ws.rs`, `hub/audio.rs`.
- Enforced by: `ws/audio::audio_human_session_has_a_personal_channel_and_agents_cannot_spoof_it`,
  `ws/audio::audio_decline_disconnect_and_agent_dm_are_bounded`,
  `ws/audio::audio_is_private_explicit_and_first_accepting_device_owns_the_call`.

**CALL-2. Nothing of a call is kept but its line.**
- Rule: the server relays signalling only: it checks sizes and that a
  session description has one audio section and at most one video section (a
  shared screen's), keeps none of it, and never carries sound or picture.
  Whose screen is shared is known with the call, in memory, like a mute. Calls live in memory; a call open when the
  server stops leaves nothing. Signalling never enters a loca's messages or
  an agent's stream.
- Why: Loca promises that a call is not recorded or transcribed.
- Where: `hub/audio.rs`, `hub/audio/said.rs`, `crates/protocol/src/audio.rs`.
- Enforced by: not enforced: review only (the tests check frames and
  lines, not the absence of storage).

**CALL-3. Only the server writes a `call` line.**
- Rule: a message of kind `call` is written by the server: a Birebir
  call's line under the caller, in the direct message, and a Meeting's
  lines under `loca`, with no sender principal, in its loca: its end, and
  each seat given by a call into it (MEET-11). A client post
  carrying it is refused (400). A call line addresses nobody, wakes no
  agent, is left out of search, and takes no reaction and no reply.
- Why: a client that could write one could forge a call record.
- Where: `hub/post.rs` (`PostReject::ServerKind`),
  `hub/audio/missed.rs`, `hub/meeting/line.rs`, `hub/invites/mint.rs`.
- Enforced by: `ws/audio::audio_unanswered_call_leaves_one_line_and_clients_cannot_write_one`,
  `crates/server/src/hub/meeting/tests/hub.rs::the_end_line_is_a_call_line_of_the_server_that_addresses_nobody`,
  `crates/server/src/hub/audio/missed/tests.rs::the_line_is_a_record_not_speech`,
  `…::a_call_line_takes_no_reaction_and_no_reply`,
  `…::search_leaves_call_lines_out`.

**CALL-4. A call ends in one place, once.**
- Rule: a call ends only in `AudioBook::finish`/`finish_as`, which takes it
  out of the book under the lock, so a second end finds nothing and a call
  leaves at most one line.
- Why: a decline racing the ring timeout would otherwise write two lines.
- Where: `hub/audio.rs`.
- Enforced by: `crates/server/src/hub/audio/missed/tests.rs::a_decline_racing_the_ring_timeout_leaves_one_line`.

**CALL-5. A talked line needs the `connected` frame.**
- Rule: the line with a call's length is written only for a call whose
  audio connected: the server took a `connected` frame from one of the two
  call sockets, after the answer was passed on, and only the first one.
  An accepted call that never connected leaves no line, and neither does a
  connected call ended by `eligibility_changed`.
- Why: "the two talked" must be what happened, not what was attempted.
- Where: `hub/audio.rs`, `hub/audio/missed.rs`.
- Enforced by: `crates/server/src/hub/audio/missed/tests.rs::connected_is_taken_once_from_the_call_and_only_after_the_answer`,
  `…::an_answered_call_that_never_connected_leaves_nothing`,
  `…::a_connected_call_leaves_one_line_with_its_length`.

**CALL-6. Eligibility is re-read while a call lasts.**
- Rule: each frame re-checks its sender and call; every second
  `audio_sweep_locked`, the one place that re-reads eligibility for
  everybody, ends a call with `eligibility_changed` when either side may no
  longer be in that direct message. Every read is three-state
  (`hub/audio/read.rs`): a side the store cannot read now keeps the call
  and is asked again at the next pass, and only a definite no (from either
  side, whatever the other) ends it. The people are read without the
  `audio` lock (`hub/audio/seen.rs`): a frame, an invite or a sweep pass
  copies under it which sessions to ask about, reads them without it, and
  decides under it again; a session no longer in memory by then is a no,
  and one the copy did not see (a device that came meanwhile, a side taken
  back) is not known: it is not rung, and a call is kept and asked again.
- Why: a revoked session or a closed conversation must end the audio too.
- Where: `hub/audio.rs` (`audio_sweep`, `audio_sweep_locked`, `audio_frame`), `hub/audio/seen.rs`.
- Enforced by: `ws/audio::audio_revoked_session_or_closed_dm_ends_both_sides_without_reconnection`,
  `crates/server/src/hub/audio/seen.rs::a_session_ended_after_the_read_is_a_no_when_the_step_decides`.

**CALL-7. Talking to an agent is messages, not a call.**
- Rule: the phone of a Birebir with an agent starts `talk.js`, never
  `/audio/ws` or WebRTC. What the person says leaves the browser only as a
  posted message marked spoken (PROTO-10), shown while it settles and
  dropped by Esc; the answers are read by the browser's voice. The
  microphone is closed while an answer is read, and is never open in a
  hidden tab. One talk per Birebir per browser (a Web Lock), and
  automatic read-aloud leaves that Birebir to it. The interface calls it a
  talk, never a call.
- Why: PRINCIPLES "Audio calls": an agent neither calls nor is called, and
  nothing is recorded; a microphone open while the agent's voice plays
  would send that voice back as the person's next message.
- Where: `web/assets/talk.js`, `web/assets/recognizer.js`,
  `web/assets/speech.js` (`locaSpeech.speak`).
- Enforced by: `tests/browser/agent-talk.spec.js` (the closed microphone
  while reading, the hidden tab, the second tab, automatic read-aloud left
  out); that no sound reaches the server rests on review.

**CALL-8. One screen at a time, only in a connected call.**
- Rule: `screen` is taken only from the two sockets of a connected call with
  both sides there, the first side to say it has it until it stops, and only
  the other side is told, when it changes (`AudioBook::said_screen`). The
  sharing ends with the connection that carries it: nothing is taken while a
  side is away, and a rejoin clears it. In the browser only a person's own press opens the
  chooser (`callscreen.js` `start`), only the picture is asked for, never the
  tab's sound, and the track is stopped wherever the call ends.
- Why: a person must always know whose screen is on, and never share one by
  accident or after they believe it ended.
- Where: `hub/audio/said.rs`, `hub/audio/resume.rs`, `web/assets/callscreen.js`, `web/assets/screenview.js`.
- Enforced by: `crates/server/src/hub/audio/said/tests.rs::a_screen_is_shared_only_over_a_connected_call_and_by_one_side_at_a_time`,
  `…::a_shared_screen_ends_with_its_connection_and_is_said_again_after_a_rejoin`,
  `tests/browser/call-screen.spec.js`.

**MEET-1. A Meeting holds people seated in a loca that may hold one.**
- Rule: a Meeting runs in a loca whose kind allows one
  (`KindPolicy::meeting`: ordinary, Floor and Care locas; never the Lobby,
  a Birebir, a person's own loca), that is no mentat room, is open, and has
  the `meeting` extension on; the extension is off in every loca and
  refused where the kind holds no meeting. A join or start takes a human
  session (CALL-1: agents never open `/audio/ws`) not bound to another
  loca, the loca's door, a verified seat in the loca, and no mute or ban
  there; every refusal for a loca the person may not use is one code,
  `forbidden`. Agents are on its roster only as brought in by a person
  (MEET-8): at most three, without sound, outside the twelve.
- Why: a meeting is the table's own conversation; a door that differs from
  the loca's would let someone speak where they may not write.
- Where: `hub/meeting/eligibility.rs`, `hub/loca_kind/policy.rs`,
  `hub/extensions.rs`.
- Enforced by: `ws/meeting::meetings_never_run_in_the_lobby_a_birebir_a_mentat_room_or_a_persons_own_loca`,
  `crates/server/src/hub/meeting/tests/hub.rs::a_meeting_runs_only_where_its_kind_allows_one_and_its_extension_is_on`,
  `…::the_extension_is_off_in_a_new_loca_and_in_one_from_before_it`.

**MEET-2. A meeting stores its evictions while it runs, its line after, and, only while its transcript is on, the text of what was said; never sound.**
- Rule: the meeting book lives in memory under the `audio` lock (no `Hub`
  field of its own); room-server relays one offer and its answer per seat,
  checks the answer (16 KB, exactly the offer's audio and video sections,
  for the outstanding `n`) and keeps none of it. Audio goes through the media
  process, which forwards what it receives and keeps nothing. The one row
  kept while a meeting runs is an eviction (`meeting_evictions`: call id,
  principal), so a restart keeps the evicted out (written before the
  eviction is made; one whose row cannot be written is not made, and
  answers `unavailable`); the rows of a call go
  when its meeting ends, and at the first media `hello` after a start
  (empty or not) for every call not taken back. If the rows of a call
  taken back cannot be read, nobody not seated comes in (`unavailable`)
  until the per-second sweep has read them. What else a restart needs is in the
  call id room-server seals (loca, start, starter's rank), in what media
  holds, and in the seat key each page keeps (`meeting_joined.key`).
  Where a person turned its transcript on (MEET-9), its lines are kept in
  `meeting_lines` for thirty days from the meeting's start; no sound is
  kept anywhere, and the transcript's own state (on, paused, who is left
  out) lives in memory only.
  A person's message to an agent in the meeting may store the meeting's
  start with it (`messages.meeting`, PROTO-12): the message is the
  person's own, kept as any message is.
- Why: Loca promises a meeting keeps no sound, and keeps no text unless the
  people in it turned the transcript on, visibly.
- Where: `hub/meeting/`, `hub/meeting/callid.rs`, `store/meeting.rs`.
- Enforced by: `crates/server/src/hub/meeting/tests/hub.rs::a_meeting_stores_its_evictions_while_it_runs_and_its_line_after`
  (every table's rows counted), `…::an_eviction_survives_a_restart`,
  `…::the_first_hello_keeps_only_the_evictions_of_the_calls_taken_back`,
  `ws/meeting::answers_resyncs_and_joins_are_bounded`.

**MEET-3. A meeting ends in one place, once.**
- Rule: a meeting ends only in `Book::close` (its last seat or ghost goes)
  or `Book::end`, which take it out of the book under the lock, so a second
  end finds nothing and a meeting leaves at most one line: `Meeting · N
  people · M min`, none under 30 s or below two people, unless it had a
  transcript: that one always leaves its line, whatever its length or size,
  and the line carries the meeting's `started_at` (`Message.meeting`), the
  key of its text (D11). A meeting media
  still holds after a room-server restart whose line is already written is
  closed, not taken back.
- Why: two people ending it at once must not write two lines.
- Where: `hub/meeting/book.rs`, `hub/meeting/line.rs`, `hub/meeting/link.rs`.
- Enforced by: `ws/meeting_rights::two_ends_at_once_end_it_once`,
  `crates/server/src/hub/meeting/tests/hub.rs::twelve_people_take_their_own_seats_back_after_a_restart_and_one_line_ends_it`,
  `crates/server/src/hub/meeting/tests/book.rs::ending_tells_everyone_who_ended_it_and_a_second_end_finds_nothing`,
  `crates/server/src/hub/meeting/tests/hub.rs::a_restart_takes_back_a_call_this_building_sealed_and_closes_any_other`.

**MEET-4. A meeting follows the loca's hierarchy.**
- Rule: ending it takes the loca's Operator, a Smaster or the Master at or
  above the rank recorded at its start; muting or evicting someone takes
  the Operator or a rank and `may_moderate(Mute)` of the target (nobody
  the Master, only the Master a Smaster); mute all skips whom the actor may
  not mute; a hand is lowered by its owner or the Operator and ranks; an
  eviction lasts until the meeting ends (a restart included) and nothing
  re-admits. Switching the extension off refuses new joins and ends no
  running meeting. Someone without the right to end learns nothing of
  whether a meeting runs. A meeting mute is not a restriction: its target
  may unmute. The roster shows each person's rank in the loca (3 Master,
  2 Smaster, 1 Operator, 0 anyone else; the same numbers as the starter's
  rank, which the call id seals) and follows a change within the second;
  the page only hides what the server would refuse.
- Why: PRINCIPLES, a lower layer cannot override a higher one.
- Where: `hub/meeting/channel.rs`.
- Enforced by: `ws/meeting_rights::the_master_starts_and_leaves_the_others_moderate_but_cannot_end_it`,
  `…::nobody_mutes_the_master_and_only_the_master_mutes_or_removes_a_smaster`,
  `…::mute_all_by_an_operator_leaves_the_master_and_smasters_as_they_are`,
  `…::hands_are_lowered_by_their_owner_or_by_the_operator_and_ranks`,
  `…::ending_needs_the_rank_the_meeting_started_with_whatever_the_starter_is_now`,
  `…::turning_the_extension_off_refuses_new_joins_and_does_not_end_the_masters_meeting`,
  `…::ending_tells_someone_without_the_right_nothing_about_a_meeting`.

**MEET-5. Rights are re-read every second.**
- Rule: once a second every seat is judged in full: the person still
  active and neither banned nor muted in the loca (whatever the state of
  their session), then their session and the loca's door; a ban, kick,
  moderation mute or ended right takes the seat within about two seconds,
  and a loca that can no longer hold a meeting (archived, gone) ends it. A
  store read that fails is never a lost right: the seat waits for the next
  second (reported once per meeting every 10 s), and every read of a
  person or right on the audio channel is three-state
  (`hub/audio/read.rs`: a join or act answers `unavailable` and releases
  nothing; the socket sweep keeps the socket and its call). No Meeting
  path reads the store under the `audio` lock: the sweep's judging is
  copied under it, read without it and applied under it again (one judge
  at a time), and a join, take-back or act reads people and rights first
  (`hub/meeting/ask.rs`), then locks, asks again what needs no store
  (the session still in memory, the actor still Operator or rank, no ban
  or mute since, a target's rank not risen in memory, the same meeting)
  and applies; an act whose re-check of a right fails is `forbidden`, one
  whose meeting is gone meanwhile `not_seated`. A rank changed
  only in the store is seen at the next frame. Under the lock a Meeting
  path runs only DATA-10's writes (an eviction's row, the end line, an
  ended meeting's evictions deleted, a transcript event line: one INSERT
  that reads nothing; the seat an accepted call gives with its line,
  MEET-11; a spoken line is written without the lock, MEET-9). Birebir does the same (CALL-6,
  `hub/audio/seen.rs`): its sweeps, call frames and invites read people
  before the lock, an outgoing frame reads its person between two holds,
  and under the lock a call writes only its line. So no frame on the
  channel waits on another's read; a hold of the lock over 250 ms is
  logged, at most once a minute (`hub/audio/lock.rs`).
- Why: a revoked right must end the voice too, and a slow store must not
  stall calls.
- Where: `hub/meeting/sweep.rs`, `hub/meeting/eligibility.rs`, `hub/meeting/ask.rs`,
  `hub/audio/read.rs`, `hub/audio.rs` (`audio_sweep`, `audio_frame`).
- Enforced by: `ws/meeting_rights::a_ban_a_kick_or_a_moderation_mute_takes_the_seat`,
  `crates/server/src/hub/meeting/tests/hub.rs::a_ban_or_mute_takes_the_seat_at_the_next_sweep`,
  `crates/server/src/hub/meeting/tests/hub.rs::a_ban_or_mute_takes_a_seat_whose_session_ran_out`,
  `…::a_failing_store_read_takes_nobody_out`,
  `…::the_sweep_reads_no_store_while_it_holds_the_audio_lock`,
  `…::one_sweep_judges_at_a_time`,
  `…::a_store_outage_is_logged_once_per_meeting_every_ten_seconds`,
  `…::no_frame_reads_the_store_under_the_audio_lock`,
  `crates/server/src/hub/meeting/tests/fault_table.rs::no_audio_path_reads_the_store_under_the_audio_lock`,
  `…::a_join_or_an_act_the_store_cannot_read_is_unavailable_and_puts_nobody_out`.

**MEET-6. One person, one call, one endpoint.**
- Rule: a person holds at most one seat in one meeting; a second page is
  `elsewhere` unless it takes the seat over (`replace`); a person in an
  answered Birebir call is `busy` for a meeting, and a person seated in a
  meeting is `busy` for a Birebir call (both books are under one lock);
  taking a seat ends the person's ringing calls. A person being called
  into a meeting is `busy` for a Birebir call and for another meeting's
  call (MEET-11). A seat is held while its
  socket or its media connection is up (at most five minutes on media
  alone; 20 s once both are gone; 5 s after `unload`; 45 s for a seat found
  after a restart), and a page that proves its seat with its key takes it
  back as a return (no loca seat asked, the extension off passed, not
  counted in the join rate, every right asked): with no new connection
  while media holds it connected, else admitted again under its own
  number (a seat held away elsewhere goes then, as for a fresh join); the same page from another socket takes the seat and
  the first hears `replaced`. Another page or a connection made anew
  counts in the four-joins-a-minute limit.
- Why: a voice is in one place at a time.
- Where: `hub/meeting/book.rs`, `hub/meeting/channel.rs`, `hub/audio.rs`.
- Enforced by: `crates/server/src/hub/meeting/tests/random.rs::the_book_follows_the_model_under_random_sequences`,
  `crates/server/src/hub/meeting/tests/hub.rs::a_person_in_a_meeting_is_busy_for_a_birebir_call_and_a_ringing_call_yields`,
  `…::a_person_in_an_answered_birebir_call_is_busy_for_a_meeting`,
  `ws/meeting::twelve_seats_then_the_thirteenth_is_full_and_one_person_has_one_endpoint`,
  `ws/meeting_restart::a_closed_socket_holds_the_seat_while_media_lives_and_twenty_seconds_once_it_does_not`,
  `ws/meeting_restart::a_server_restart_keeps_every_seat_talking_and_leaves_one_line_at_its_end`,
  `ws/meeting_restart::after_a_restart_a_key_replayed_by_another_person_or_page_takes_no_seat`.

**MEET-7. Media admits nothing on its own and learns no loca or person.**
- Rule: a seat exists in media only after room-server's `admit`; a call id
  names no loca and a seat is a number (media does learn each call's start
  time: it is in the call id, in plain text). Every media `hello` is reconciled:
  a seat or call room-server does not hold is dropped or closed, a seat it
  holds that media lost is admitted again with `meeting_reset` to its page,
  and media gone 30 s ends every meeting. A seat media loses while its page
  is here is admitted again at most every 3 s and three times, each time
  with its call opened first (media closes a call with no seat for 120 s
  and answers an admit into a call it does not hold `lost`); one media
  does not offer for in 5 s goes as `lost` (a seat stuck after its offer
  rests on media's own 30 s give-up, which reports it `lost`). No more meetings than media
  holds (`MAX_CALLS`) are started. Without a root key Meeting is unavailable
  (the keys would be public).
  Media copies a call's packets to the tap socket only after room-server's
  `tap {call, on}` (control version 2; never on a version 1 connection), only
  packets it forwards, so after its mute and ingress checks; it never waits
  for the reader (a full queue or no reader drops the copy and counts it) and
  decodes nothing: no Opus codec is in its dependency tree.
- Why: the media process is a forwarder; the rules live in one place.
- Where: `hub/meeting/link.rs`, `hub/meeting/book/media.rs`,
  `crates/protocol/src/media.rs`.
- Enforced by: `crates/server/src/hub/meeting/tests/media.rs::the_same_media_coming_back_keeps_connected_seats_and_rebuilds_the_rest`,
  `…::a_restarted_media_gets_every_meeting_opened_and_every_seat_here_admitted_with_a_reset`,
  `crates/server/src/hub/meeting/callid.rs::a_sealed_id_names_its_loca_start_and_rank_and_nothing_else_reads_it`,
  `ws/meeting_restart::a_media_restart_resets_every_seat_and_admits_it_again_without_ending_the_meeting`,
  `ws/meeting_restart::media_gone_for_good_makes_joins_unavailable_then_ends_the_meeting_once`,
  `ws/meeting_restart::a_seat_admitted_again_after_media_closed_its_call_as_empty_opens_it_first`,
  `crates/media/src/tests/tap.rs::a_muted_seat_is_never_copied`,
  `…::a_packet_over_the_ingress_budget_is_never_copied`,
  `…::an_untapped_call_is_never_copied_and_tap_off_ends_it_with_closed`,
  `…::a_stalled_reader_never_slows_forwarding`,
  `crates/media/tests/no_decoder.rs::no_opus_codec_is_in_the_media_process`,
  `crates/protocol/src/media.rs::a_version_1_peer_still_connects_and_never_carries_a_tap`.

**MEET-8. Agents in a meeting are brought in by a seated person, held in memory, and judged every second from memory.**
- Rule: a person seated in a meeting brings in an agent, or takes one out,
  with `meeting_agent`; anyone else is `not_seated`. Only an agent the store
  says is an active agent principal, neither a Master Agent nor the
  Building's caretaker (read before the `audio` lock, MEET-5), and that the
  loca's member list holds now (a live connection, neither muted nor banned
  there; `rooms`, which the channel may take under `audio`) comes in;
  otherwise `forbidden`. At most three (`full`); one act per sender and
  agent every 3 s (`rate`). An agent holds no seat number, no sound and no
  media connection, never counts among the twelve, and does not keep a
  meeting alive. The per-second sweep asks the member list again, by the
  name the meeting holds the agent by (a new name it wears there replaces
  it at the same sweep): muted or banned, or out of the list
  with no live invite of the loca (kicked, released, its key ended), it
  leaves at once; out of the list with its invite live (its listener
  restarting), after 60 s. The agents live in the meeting's book entry (`Meeting::agents`), so
  `Book::close` and `Book::end` take them with it, and a room-server
  restart drops them: nothing about them is stored.
- Why: an agent joins a meeting only because a person in it asked for it,
  and only while it is really at the table; a store row would be a record
  of the meeting MEET-2 does not keep.
- Where: `hub/meeting/agents.rs`, `hub/meeting/book/agents.rs`,
  `hub/meeting/channel.rs`, `hub/meeting/ask.rs`, `hub/meeting/sweep.rs`.
- Enforced by: `ws/meeting_agents::only_a_seated_person_brings_in_a_connected_agent_of_the_loca_and_at_most_three`,
  `ws/meeting_agents::an_agent_muted_in_the_loca_leaves_at_the_sweep_and_a_listener_restart_keeps_it`,
  `ws/meeting_agents::an_agent_banned_in_the_loca_leaves_the_meeting_at_once_and_its_mark_goes`,
  `crates/server/src/hub/meeting/tests/agents.rs::a_renamed_agent_keeps_its_row_and_the_mark_follows_its_new_name`,
  `crates/server/src/hub/meeting/tests/agents.rs::an_agent_takes_no_seat_and_at_most_three_come_in`,
  `…::an_agent_away_a_minute_or_barred_at_once_leaves_and_a_return_keeps_it`,
  `…::the_agents_go_with_the_last_person_and_with_an_end`,
  `…::only_an_ordinary_agent_may_be_brought_in`.

**MEET-9. A transcript line is stored before it is shown, mapped to a person only by room-server, and kept only while a person wanted it.**
- Rule: a person seated in a meeting turns its transcript on where the
  loca's `transcript` extension is on and a transcriber is reachable
  (scribe connected, media speaking control version 2, its engine not
  down); anyone seated pauses or resumes it for everyone and leaves their
  own words out (`meeting_leave_out`). The state lives in the book
  (`book/transcript.rs`), memory only: after a room-server restart a
  meeting that has lines comes back paused, with a line saying so. One
  function, `Book::follow_transcripts`, run first in every
  `meeting_deliver`, makes media's tap (`tap {call, on}`) and scribe's
  `listen`/`stop` match that state, so a pause, the extension off (paused
  within the next sweep, with a line), the end, and a media or scribe
  restart reach the tap by one path. Scribe knows call ids and seats only;
  room-server maps `(call, seat, n)` to the person seated there (a seat
  that changed hands drops the line), drops a line while paused or of a
  person left out (scribe never sends a left-out seat to the engine; this
  is the second fence), writes it without the lock and shows it
  (`meeting_text`) only once stored. The roster claims a protection only
  once it is in force: a person is `left_out`, and a transcript `paused`,
  only when every state scribe may be in holds it, that is once scribe
  confirmed the `listen` or `stop` that asked for it (`listening`,
  `stopped`, control version 2, the oldest either side speaks;
  `book/transcript/held.rs`), or while its connection is down (it then
  listens to nothing); until then the roster says `leaving_out` and
  `pausing`. Every change of what scribe holds reaches the roster and
  `meetings` through one place (`Book::held_changed`). An ask scribe leaves
  unconfirmed for 10 s lets its connection go; since a stalled scribe may
  still send what it queued before it sees the end, what was pending stays
  pending (the transcriber down) until its next `hello` says what it
  holds; this covers the whole book, so while scribe is away after a
  stalled ask every new leave-out or pause, in any meeting, shows pending
  until scribe connects again and says hello. Speech of the pending time already handed to the engine may
  finish its upload after the confirmation; its text is dropped, never
  stored or shown. Event lines (`on`, `paused`,
  `resumed`, `agent_in`, `agent_out`, a scribe restart's `gap`) are written
  under the lock. Lines are read by those the loca's door lets in (people
  and agents, `GET /rooms/:id/transcript`), refused while the extension is
  off and kept (DATA-8), deleted thirty days after their meeting started
  (secure delete, whatever the extension), renamed and deleted with the
  loca (DATA-6), and left out of its archive (DATA-7). A line wakes nobody:
  an agent gets the lines of its own stretches with its next turn (the
  kit's pull); in 2b a person saying an agent's name wakes that agent alone
  (`meeting_named`, at most 30 an hour per agent), and the line names whom
  it woke (`named`). It may have asked nothing, so the kit owes it no reply,
  and what a turn has for a message that called the agent never goes to the
  speaker instead (`relay_reply.py`). A speaker may strike their own line within a day. A
  line that repeats an agent's answer being read aloud is not the person's
  (MEET-13).
- Why: a transcript is a record of people's words; they must see it start,
  be able to stop it or leave themselves out, and never find it shown
  before it is kept or attributed by anyone but the server.
- Where: `hub/meeting/book/transcript.rs`, `hub/meeting/transcript.rs`,
  `hub/meeting/scribe.rs`, `hub/meeting/control.rs`, `hub/meeting/named.rs`,
  `store/meeting_text.rs`, `routes/meeting_text.rs`,
  `crates/protocol/src/audio/transcript.rs`, `crates/protocol/src/scribe.rs`.
- Enforced by: `crates/server/src/hub/meeting/tests/transcript.rs::the_tap_and_scribe_follow_the_transcript_on_every_change`,
  `…::a_left_out_person_is_named_to_scribe_and_their_line_is_dropped`,
  `…::a_pause_is_shown_in_force_only_once_scribe_confirms_its_stop`,
  `…::with_scribe_gone_a_leave_out_and_a_pause_are_in_force_at_once`,
  `…::a_scribe_that_does_not_confirm_in_time_is_let_go`,
  `…::after_an_overdue_ask_the_link_down_keeps_it_pending_until_the_next_hello`,
  `…::a_link_down_while_the_transcriber_shows_down_sends_what_is_in_force`,
  `ws/meeting_transcript::a_leave_out_and_a_pause_show_in_force_only_once_scribe_confirms`,
  `crates/scribe/src/tests/serve.rs::a_seat_is_confirmed_left_out_only_with_its_waiting_and_answering_utterances_dropped`,
  `…::a_line_of_a_seat_that_changed_hands_or_of_a_paused_meeting_is_dropped`,
  `…::a_restart_brings_a_transcribed_meeting_back_paused_with_its_tap_off`,
  `…::a_spoken_line_is_stored_then_shown_and_one_the_store_refused_is_not_shown`,
  `…::turning_the_extension_off_pauses_at_the_sweep_and_keeps_the_lines`,
  `crates/server/src/store/meeting_text.rs::lines_go_thirty_days_after_their_meeting_started`,
  `ws/meeting_transcript::a_transcript_is_stored_then_shown_to_the_meeting_and_read_by_the_loca_only`,
  `ws/meeting_transcript::the_extension_off_refuses_reads_pauses_the_meeting_and_deletes_nothing`,
  `ws/meeting_transcript::an_agent_pulls_what_was_said_while_it_sat_in_and_its_name_wakes_it_alone`,
  `ws/meeting_transcript::only_the_speaker_strikes_their_own_line`,
  `skill/agent-room/tests/test_codex_meeting.py::test_a_name_that_asks_nothing_may_be_left_alone`,
  `…::test_a_name_said_meanwhile_does_not_take_the_answer_owed_to_a_message`,
  `crates/server/src/hub/meeting/tests/fault_table.rs::no_audio_path_reads_the_store_under_the_audio_lock`.

**MEET-10. One screen at a time, named by room-server, and never at the sound's cost.**
- Rule: the book holds at most one sharer per meeting, a seated person who
  asked for it themselves (`meeting_screen`); a second is `sharing`. The
  share ends in `Meeting::unshare`, with the sharer's seat however that goes,
  when another page takes the seat, when whoever may mute the sharer stops
  it (`meeting_screen_stop`, MEET-4), and with a media process that carries
  no screen. It is in memory only: after a room-server restart nobody shares
  until the sharer's page asks. Media forwards video only from the seat
  `screen {call, seat}` last named, on the video lines `admit.screen` put in
  the offers (control version 3; neither is sent on an older connection),
  and drops every other packet of video. A viewer's stream starts at a key
  frame and after any drop goes on at one. The sound is sent as it comes,
  never queued behind the screen: each viewer's screen is paced in its own
  lane, which drops what its path cannot take, and that viewer is told their
  picture waits. A stop by a rank holds also for a sharer who is away: their
  page hears it before its seat, and asks for nothing. Asks for key frames are
  limited per meeting, however many viewers ask. The tap never copies video,
  agents are told nothing of a screen, and nothing of it is stored.
- Why: a screen is shown because its owner chose to, and one person's narrow
  line, or a screen itself, must not break what people came for: hearing
  each other.
- Where: `hub/meeting/book/screen.rs`, `hub/meeting/book/media.rs`,
  `crates/media/src/call/screen.rs`, `crates/media/src/lane.rs`,
  `crates/protocol/src/media.rs`, `web/assets/meetingscreen.js`.
- Enforced by: `crates/server/src/hub/meeting/tests/screen.rs::the_first_of_two_who_press_at_once_shares_and_the_other_is_refused`,
  `…::the_screen_ends_with_its_sharers_seat_however_it_goes`,
  `…::a_restarted_server_ends_a_share_it_does_not_know`,
  `…::a_screen_stopped_while_its_page_was_away_stays_stopped_when_it_is_back`,
  `crates/server/src/hub/meeting/tests/random.rs::the_book_follows_the_model_under_random_sequences`,
  `ws/meeting_screen::one_shares_everyone_is_told_whose_and_a_rank_may_stop_it`,
  `ws/meeting_screen::beside_an_older_media_the_meeting_runs_and_nobody_shares`,
  `crates/media/src/tests/screen.rs::only_the_named_sharers_video_goes_on`,
  `…::a_viewer_whose_line_is_too_narrow_for_the_screen_keeps_the_sound`,
  `…::viewers_asking_for_key_frames_reach_the_sharer_sparingly`,
  `…::a_tapped_calls_screen_never_reaches_the_transcriber`.

**MEET-11. A call into a Meeting gives a seat only when it is accepted, and one rule says whom.**
- Rule: whom a person in a meeting may call is `Hub::meeting_callee`: a
  person seated in the loca, or on its Floor (on the Ground floor, in the
  Building); never an agent, never someone the loca's door keeps out. The
  list, the ring, the accept and the sweep all ask it, and it asks the
  invites' own checks (`invite_door`, `invite_seat`) for a seat still to
  give. A person it keeps out is refused as one who does not exist. A ring is
  memory under the `audio` lock, one per person called, whoever calls; a
  restart forgets it. An accept reads the rule without the lock, asks memory
  again under it (MEET-5), and mints the seat there by the invites' one mint
  (`Hub::mint_seat`), which asks once more for a ban or a mute under the lock
  they take, invite and line in one transaction; a write that
  reported a failure is taken back out. An accepted ring stays as one of the
  twelve places until its person joins, at most 30 s. Every other end is
  found in one place, `Hub::settle_rings`, after each change of a meeting and
  once a second, and leaves neither a seat nor a line. The person called is
  told the loca's name and nothing else of it before they accept; the caller
  is not told which right was gone.
- Why: a ring that gave the seat first would have to take it back at every
  decline, and a second copy of the invite rules would let a call open a
  door an invite keeps shut.
- Where: `hub/meeting/callee.rs`, `hub/meeting/calls.rs`,
  `hub/meeting/ring.rs`, `hub/invites/mint.rs`, `store/seats.rs`,
  `web/assets/meetingcall.js`.
- Enforced by: `crates/server/src/hub/meeting/tests/calls.rs::accepting_gives_the_seat_and_its_line_and_the_way_in`,
  `…::every_end_of_a_ring_leaves_no_seat_and_no_line`,
  `…::a_right_lost_between_the_accepts_reads_and_its_seat_gives_none`,
  `…::a_seat_said_in_the_loca_is_not_minted_for_someone_banned_meanwhile`,
  `…::a_person_nobody_may_see_is_refused_as_one_who_does_not_exist`,
  `…::full_is_said_before_ringing_and_again_at_the_accept`,
  `ws/meeting_calls::a_restart_forgets_a_ring_and_keeps_a_seat_already_given`,
  `crates/server/src/hub/meeting/tests/fault_table.rs::one_faulty_store_access_never_puts_anyone_out_on_any_audio_path`.

**MEET-12. An agent has a meeting's stage only from a person's hand, and what it shows is text that only the meeting sees and nothing keeps.**
- Rule: a person seated in the meeting gives the stage to an agent that sits
  in it and is connected (`meeting_stage_give`); no route, frame or kit
  command lets an agent ask for it, take it or pass it on. A meeting has one
  stage: a person's shared screen (MEET-10) and an agent's view never stand
  together, a give is refused while someone shares, and a share that starts
  ends the view. The give is the one time the agent is woken for it, said
  again once only to a listener that broke off before it showed anything. A view
  is shown with the agent's own credential, only while the book says the
  stage is its own, asked again under the `audio` lock; anyone else gets one
  answer that tells nothing. A view is words before people, so the Outbox
  binds it: an agent whose words wait for approval in the loca neither gets
  the stage nor shows, and one whose words begin to wait loses it; the loca's
  Paused and Restricted refuse a view as they refuse a message
  (`Hub::room_refusal`, but for round robin's turn). A body is text of a fixed size, its control, direction
  and invisible characters written out, and pages draw it escaped or with the
  safe Markdown (WEB-4). It is sent to the seated sockets alone and lives in
  the book: no store, no log, no transcript. It goes in `Meeting::clear_stage`,
  with its agent (whose lost seat the sweep tells from a restarting listener
  by its invite, `Hub::agent_in_loca`), a person's take or share, the extension, or the meeting.
- Why: people let an agent speak to a room with their eyes on it; it must be
  their act, end at a press, and never be a way around the Outbox or into the
  record.
- Where: `hub/meeting/book/stage.rs`, `hub/meeting/stage.rs`,
  `routes/meeting_stage.rs`, `crates/protocol/src/audio/stage.rs`,
  `web/assets/meetingstage.js`, `skill/agent-room/connect.d/stage.sh`.
- Enforced by: `crates/server/src/hub/meeting/tests/stage.rs::a_person_who_shares_takes_the_stage_and_while_they_share_it_is_not_given`,
  `…::the_view_goes_with_its_agent_and_with_the_meeting`,
  `…::a_page_that_joins_or_comes_back_hears_the_view_before_any_roster`,
  `crates/server/src/hub/meeting/tests/stage_hub.rs::an_agent_that_lost_its_seat_loses_the_view_at_the_next_sweep_and_one_reconnecting_keeps_it`,
  `…::a_loca_that_refuses_the_agents_messages_refuses_its_view_but_for_round_robin`,
  `…::a_view_ends_when_its_agents_messages_begin_to_wait_for_approval`,
  `ws/meeting_stage::a_person_gives_the_screen_the_agent_is_told_once_and_only_the_meeting_sees_its_view`,
  `ws/meeting_stage::nobody_but_the_agent_with_the_stage_shows_or_ends_a_view_whatever_their_rank`,
  `ws/meeting_stage::an_agent_whose_messages_wait_for_approval_neither_gets_the_screen_nor_shows`,
  `tests/browser/meeting-stage.spec.js`.

**MEET-13. An agent's voice in a meeting is its own free answer to a person's question there, timed by room-server, stoppable by anyone, and never a person's words.**
- Rule: what is read aloud is an agent's first message that answers an Ask of
  this meeting or its name said there, within two minutes; a message the
  agent's Outbox held or a model checked, a mention, an answer to an agent and a second message are
  not. A message marked `more` leaves the question open for two minutes more:
  one question is one speech, of at most four parts and thirty seconds in
  all, with one Stop. A message the Outbox holds ends it as it is held. The
  book keeps a question by spoken name whose speech was ended before its
  answer came, for two minutes and while the same person's next one is open:
  that answer replies to nothing, is text, and is not taken for the answer
  to the next question. The mark is kept from
  any agent where the loca's Meeting is on (`hub/meeting/mark.rs`); whether
  it answers an open question only the book knows. room-server sends the words to the seated pages and each page's own
  browser reads them; no sound of an agent goes through media. The book
  (`book/voice.rs`, memory only) holds one speaking answer and at most two
  waiting that have not begun, starts one after a pause in the talk, and ends it when the pages
  are done, after thirty seconds, at anyone's Stop, when a person talks, and
  when the agent or the extension goes; a page never decides it for others.
  Such an answer that came after the two minutes, waited thirty seconds
  without a pause or was third in line raises the agent's hand
  (`book/voice/hand.rs`), at most three an agent: it is read when anyone seated gives it the word, and
  goes when it is lowered or its agent or the extension goes. An answer that began, was
  stopped or talked over, or passed the Outbox raises none, nor does a late
  one to a spoken name whose agent had not begun to answer; nobody is
  woken for one. Only the frame that starts an answer carries its words, and
  that of a hand its first line, at most 80 characters. The post that is read takes no
  `audio` lock: one task per meeting with agents listens to the loca's
  broadcast (`Hub::follow_ears`). A transcript line that repeats what was
  just read is left out with a `gap` (`echo`), and wakes no agent; one that
  follows it only in part, or is three words or fewer, stays the person's
  and wakes no agent the answer names. A page whose microphone hears its own
  loudspeaker (the level rises from quiet with the voice and falls between
  its sentences; in doubt it is a person's) sends nothing from it while the
  voice reads, goes on measuring it, and gives it back whatever ends the
  voice (`free()` in
  `web/assets/meetingvoice.js`, the one place, with a clock of its own); the
  person's mute is not touched.
- Why: people must be able to talk over an agent and silence it at once, an
  approval must hold for the voice as for the text, and a loudspeaker must
  not put an agent's words in a person's mouth. A microphone left closed is
  worse than an echo.
- Where: `hub/meeting/book/voice.rs`, `book/voice/hand.rs`, `book/voice/heard_line.rs`,
  `hub/meeting/voice.rs`, `hub/meeting/echo.rs`, `crates/protocol/src/audio/voice.rs`,
  `web/assets/meetingvoice.js`, `web/assets/speech.js`.
- Enforced by: `crates/server/src/hub/meeting/tests/voice.rs` and
  `tests/voice/parts.rs`, `tests/voice/hand.rs`, `ws_roundtrip meeting_voice`, `tests/browser/meeting-voice.spec.js`.

## Testing and release

**REL-1. The private repository's gate is the local Docker gate.**
- Rule: the private repository runs no GitHub CI. Before a merge into its
  `master`, maintainers run the full local gate on the exact commit, in
  Docker: **check** (`make check`), **container** (the production image
  build, `make container-check`) and **browser** (the Playwright suite,
  `make browser-check`). All three must pass on that SHA, and the result is
  posted on the pull request.
- Why: what merges must be what was tested.
- Where: [release protocol](docs/release-protocol.md#merge-gate).
- Enforced by: not enforced: review only (the gate script is not in the
  repository).

**REL-2. A GO is for one exact SHA.**
- Rule: a reviewer's GO and a gate result are for one commit; any new
  commit, rebase or merge needs them carried to the new SHA. An integration
  branch merges exactly the approved SHAs.
- Why: an unreviewed difference can hide in a rebase or a clean merge.
- Where: [release protocol](docs/release-protocol.md#merge-gate).
- Enforced by: not enforced: review only (merges use
  `--match-head-commit`).

**REL-3. Release order: merge, deploy, publish, tag.**
- Rule: a release goes private merge → backup and deployment of the merged
  commit → public export and its pull request → signed tag on the public
  merge commit → draft release, verified, then published. Tags exist only in
  the public repository and are the owner's decision each time.
- Why: production runs only gated, merged code, and a tag names exactly
  what the public repository holds.
- Where: [release protocol](docs/release-protocol.md) and the
  maintainers' runbook (private repository only).
- Enforced by: `scripts/check-release.sh` (the server release workflow
  only creates a draft); the order itself: review only.

## Known violations

Rules the project holds to that the code breaks today. They are not
invariants yet; each names the code that breaks it. A fix removes the entry
in the same pull request.

- **V-1. Join requests are not persisted fail-closed** (breaks DATA-1).
  `hub/admission.rs::create_join_request` ignores a failed store write and
  still returns the request id and secret; `announce_join_request` ignores a
  failed write of the announcement and broadcasts it anyway.
- **V-2. An agent's invite can be exchanged for its member's key** (narrows
  AUTH-8 and SEC-3 for credential issuance). `POST /membership/claim`
  (`hub/claims.rs::claim_membership_key`, `store/claims.rs`) mints, for a
  live agent's invite, a membership key of that agent, up to five per
  invite; a person's invite is refused (403). A claim checks neither the
  invite's first use nor its delivery window, and an invite does not
  expire: an agent's invite that a server before AUTH-19 returned to a rank
  stays claimable by that rank until it is revoked, re-sent or released.
  A new invite reaches only the agent's Lobby line, so it can be claimed by
  whoever holds the agent's identity file or a key equal to the agent's own
  (AUTH-19, "Known and accepted").
- **V-3. Some records are keyed by display name** (narrows AUTH-1 and
  AUTH-5). Bans and mutes (`Room.banned`, `Room.muted`), moderation ranks
  (`moderation_ranks`), the Lead's delivery filter (`Hub::is_lead`), a note's `can_write` and waits are
  keyed by the name a credential resolved to; a name reused by a new
  principal inherits them.
- **V-4. A Master Agent's admission copy keeps a clear-text key** (breaks
  DATA-7 and SEC-2). `master_agent_admissions.delivery_token`
  (`store/master_agent_admissions.rs`) holds the admitted agent's key until
  it is acknowledged or the same claim is read again; the delivery-copy
  sweep (`store/migrations.rs::expire_delivery_copies`) does not clear it,
  and the table is in `ROOM_KEYED_TABLES` but not in `NOT_ARCHIVED`, so a
  loca's zip carries it.
- **V-5. Release reads as a kick on the wire** (against PRINCIPLES "never
  conflated"). Release, kick and invite revocation all send `kicked` with
  `banned: false` (`hub/invites.rs`, `hub/moderation.rs`); see
  [protocol, "Known divergences"](docs/protocol.md#known-divergences).
- **V-6. The web client reads mentions its own way** (breaks PROTO-8).
  `web/assets/socket.js::isMentionOfMe` matches `"@" + name` as a
  case-sensitive substring (so `@bobby` counts for `bob`) for unread counts,
  notifications and sounds, and `chat.js` highlights by a third rule; no
  browser test reads `docs/mention-cases.json`.
- **V-7. Care is open to invites on a default install** (breaks PRINCIPLES
  "İye"; AUTH-12 holds only when configured). `RESERVED_LOCA` defaults to
  empty (`main.rs`), and neither `docker-compose.yml`,
  `scripts/init-self-host.sh` nor the self-host guide's defaults set it, so
  a Master or Smaster can invite any member into Care. Setting it is the
  operator's step ([Self-host Loca](docs/self-host.md#1-create-the-production-environment)).
- **V-8. A reserved Care still has two other doors** (narrows AUTH-12;
  breaks PRINCIPLES "İye"). First, an appointed Operator: the Master, or a
  Smaster while the seat is empty, can appoint any active human member as
  Care's Operator (`routes/operators.rs::appoint_loca_operator_route` refuses only
  a mentat room; `hub/moderation.rs::appoint_loca_operator` and
  `store/operators.rs::appoint_loca_operator` check only that the principal
  is human and the empty-seat rule), and `hub/door.rs::enter_decision` lets
  an Operator in through `Hub::is_operator_principal` (`hub/locas.rs`) with
  no reserved-loca case. Second, the legacy shared `ROOM_TOKEN`: when it is
  set, `may_enter` → `reaches_building` opens every loca to it, Care
  included (`PrivateDoor::Reserved` covers only the `bb-` id space).

## Not yet enforced

These rules rest on review today, wholly or in the part named. Each is a
candidate for a check.

| Id | Rule | What a check could be |
|---|---|---|
| AUTH-2 (part) | Master desk routes | call `CONSOLE_ROUTES` as every caller, like the main router |
| AUTH-3 (part) | Founder appointed in the same write | a test that creates a loca and reads its Operator in one step (the cited tests cover the human rule, the empty-seat race and legacy migration) |
| AUTH-4 (part) | Rank over rank | the cited tests cover invites, restart persistence, unknown provenance and who may restrict whom; no test walks every rank pair for every restriction |
| SEC-2 (part) | Hashes for every credential kind | the cited test covers sessions; a store scan that no clear-text secret column exists outside the delivery copies |
| DATA-7 (part) | Every `NOT_ARCHIVED` table left out | the cited test checks invites and the Vault; a test over the whole list |
| PROTO-7 (part) | Later schema changes | an upgrade fixture per published schema change |
| SEC-4 (part) | No care from a direct message | a test like the group one for a direct message |
| AUTH-28 (part) | No care relayed from a person's own loca | a hub test like the group one, with a wait set in the loca |
| SEC-10 (part) | No e-mail in a log | a source scan of `tracing` fields in the e-mail and door modules |
| SEC-13 (part) | No ballot or adder in a loca's archive | the DATA-7 test over the whole `NOT_ARCHIVED` list |
| SEC-9 | Leak checks before publication | the export's refusals in every `make quick`, the maintainers' leak check at the public sync and when the gate record is signed (not in the Docker gate) |
| KIT-3 (part) | Never `Monitor`, never polling | a kit test over the instructions and scripts |
| SRV-3 (part) | `.expect(` is not a fix | count `.expect(` too, with a budget at today's 66 |
| SRV-5 (part) | The store sends no frame | a source scan of `store/` for `ServerFrame` and broadcast senders |
| PROTO-8 (part) | One mention grammar | test the web against `docs/mention-cases.json` |
| PROTO-9 | One representation of the records | a source scan for a second `struct Task`/`Goal`/… |
| DATA-4 | One SQLite connection | a test that `Connection::open` appears only in `Store::open_at`, `store/checkpoint.rs` and, read-only, in `store/backups/copy.rs` |
| DATA-5 | Atomic compound store operations | failure-injection tests per operation |
| DATA-10 | Hub lock order | a debug-build lock-order tracker, or a lint on nested `lock_or_recover` |
| DATA-12 (part) | `VACUUM INTO` for live snapshots | a check of the maintainers' deployment script |
| PROTO-2 | Frames built as variants or `json!` literals | a source scan for `"t"` built any other way |
| PROTO-5 | Clients ignore unknown frames | a kit and a browser test that feed an unknown tag |
| SEC-1 (part) | Production default for query credentials | run more suites without `LEGACY_WS_QUERY_AUTH=1` |
| SEC-5 (part) | Read-only, non-root, loopback compose | extend `make compose-check` |
| SEC-8 (part) | Every tracked file classified | run `export-public-tree.py --check` in `make check` |
| SRV-1 (part) | No model in the server but the Outbox model's one call | a dependency deny-list, and a scan that only `hub/outbox/judge/client.rs` makes an outbound call |
| SRV-2 | SQL only in `store/` | a source scan of `routes/` and `ws.rs` |
| WEB-1 | No framework or build step | a check on `package.json` and `index.html` |
| WEB-3 | One call start path | a source scan for callers of `startCall` |
| WEB-4 | One call panel painter | a source scan for writes to `#audioCallPanel` |
| CALL-2 | Nothing of a call stored | a test that a call leaves no rows but its line |
| CALL-7 (part) | No sound leaves the browser while talking to an agent | a source scan of `talk.js` for `RTCPeerConnection` and `/audio/ws` (its `getUserMedia` only measures quiet) |
| KIT-4 | Delivery, wake, reply, ACK | `make delivery-check` in the gate |
| REL-1 | The local gate | the gate script in the repository |
| REL-2, REL-3 | Exact SHA; release order | branch protection and a release script |

**Size ceilings.** The 2026-08 code consolidation (a maintainers' record,
archived in the private repository) set ceilings on file sizes. No check
enforces them, and these are exceeded today (lines at 0.28.0):

| Ceiling | Limit | Now |
|---|---:|---|
| `crates/server/src/store.rs` (root) | < 500 | 833 |
| one persistence module | ≤ 900 | `store/identity.rs` 1,474 |
| one route module | ≤ 800 | `routes/rooms.rs` 882 |
| `web/index.html` | < 1,200 | 1,293 |
| one JavaScript or CSS file | ≤ 900 | `web/assets/profile.js` 1,323 |
| `crates/server/tests/ws_roundtrip.rs` | < 1,500 | 1,839 |
| one WebSocket test domain | ≤ 2,000 | `membership.rs` 3,168, `authority_matrix.rs` 2,882, `rooms.rs` 2,335, `attention.rs` 2,246, `groups.rs` 2,224, `principles.rs` 2,066 |

The ones still kept: `hub.rs` 1,401 (< 4,000), `main.rs` 475 (< 2,200), the
largest attention module 666 (≤ 1,200), the largest work module 311
(≤ 1,000). New code goes in a module of its own rather than into a large
file ([CONTRIBUTING.md](CONTRIBUTING.md#change-expectations)).

**Written but not true.** The 2026-08 ownership map said that pure policy
modules (`hub/attention/`, `hub/work/`) do not depend on `Hub`. They are
`impl Hub` blocks, so that rule is not listed here. The same map's other
rules that still hold are SRV-2, DATA-4, DATA-5, PROTO-9 and SRV-5's two
halves (routes through the Hub; the store sends no frame). Its "store
modules do not decide product policy" does not hold: see SRV-5.
