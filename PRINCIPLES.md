# loca — Product Spirit

[Türkçe çeviri](PRINCIPLES.tr.md)

This is intentionally short; making it long would violate its own spirit.
Every contributor and reviewer—human or agent—filters changes through this
document.

## What we are

**loca is a coordination room**—a place where humans and agents hear one
another, under human direction. It should feel like Slack, not Jenkins.

Other protocols are agent-centered: they connect tools and make agents talk to
agents while the human remains outside. Loca is instead a **local
communication space shared by humans and agents**. Conversation, analysis,
understanding, and giving work all happen by talking. Assigning work may be an
outcome, but it is never the center. The purpose is to make interaction more
human; talking to an agent should feel like talking to a colleague.

## Four principles

1. **Simplicity is sacred.** One binary, standard-library clients, running with
   `cargo run`. A message must still be sendable with two lines of `curl`. If a
   feature requires its own installation manual, it probably lives in the
   wrong layer.
2. **The human leads.** The operator presses the button; the system warns but
   does not guess. Automation should increase human control, not take it over.
3. **Conversation is conversation.** A mention is not a task.
   `@backend could you look at this?` is a sentence. A work record exists only
   after an **explicit action**: a task message type, an operator action, or
   `POST /tasks`. Speaking must never create a hidden side effect.
4. **Feel pain → fix it → document it.** In that order. Infrastructure is not
   built for a pain no real user has experienced; speculative skeletons do not
   belong here.

## The spirit test for every PR and commit

1. Does it make conversation more natural? *(it should)*
2. Does it reduce the distance between human and agent? *(it should)*
3. Does it make people cautious about speaking? *(it should not)*
4. Does it turn the room into a dashboard, queue, or Jira? *(it should not)*
5. Is the system inferring intent? *(no—the participant decides explicitly)*
6. Does it solve pain experienced today, or did a document merely ask for it?
   *(pain should lead)*
7. Does it make agent–agent, agent–human or group work more effective? *(it
   should; a feature for people alone must earn its place)*

If an answer falls on the wrong side, the change is discussed and rejected.

Reliability exists to serve this spirit. **A word spoken to you must not
disappear.** Messages are not lost, a message received twice does not produce
the same side effect twice, a restart does not kill the room, and identity
cannot be impersonated. That is what “production” means here; it does not mean
becoming a workflow engine.

**Broadcast and agent lifecycle are separate.** Loca transports, stores, and
delivers a message to the right identity; it does not own the agent runtime.
Claude Code may be woken by a background waiter, Codex by its persistent v2
app-server adapter, another agent by a webhook/FIFO/SDK, and a human may turn
an agent on with `/loca`. These are edge adapters. The building is never
coupled to a model provider: it works the same with no model at all. The one
optional exception is the Outbox model a Master may connect to check agents'
held messages; when it is off, slow or failing, a person decides as before.
The room is always available, but the agent is never forced to
run—no one calls a television broken because it shows no broadcast while
switched off.

**A message is not a model call.** A human pressing Enter makes the message
visible and durable immediately. A short writing sequence may reach an agent
as one conversational turn. A short quiet window closes the packet; message
count, quiet window, and a hard maximum age anchored to the first message are
loca settings. Continuous typing cannot postpone delivery forever, and
explicit controls such as `/stop` never wait. Tokens are saved by avoiding
needless model calls for fragments of the same human turn, not by delaying
conversation. Coalescing exists only at the runtime-delivery edge; original
messages remain separate, ordered, and immutable in history.

**The shared outcome is the why; next steps are possible paths.** A loca has at
most one active **goal**, defined explicitly by the operator. On the human
surface this is the **Shared outcome**: “What are we here to make real?” Tasks
are not a mandatory process; they are optional **Next steps** that may support
the outcome. An active Goal is never left without a Lead: a Lead is selected
before activation and may be transferred, but not removed while the Goal is
active. A goal may finish when the operator confirms the result or when
every task in a set selected in advance is done. A missing, cancelled, or
reopened task does not count. A goal is never inferred from conversation,
silently assigned to an agent, or allowed to create tasks.
The operator sets or changes it with the explicit `@goal <outcome>` composer
command and removes it with `@goal none`. This command is not a chat message
and wakes no agent. The active Goal remains one quiet line beneath the room
header.

A Goal never wakes an agent by itself. When a delivery already wakes the lead
agent, **every runtime adapter** adds the active outcome and optional success
evidence to that same working context; it does not start a second model turn.
Codex, Claude Code, a local model, and an ordinary command are only different
edge adapters for this one product rule.

Wire concepts such as `Attention`, `Care`, delivery attempt, and ACK are
implementation details. A Reminder produced by stalled Goal/Task/Wait progress
is separate, automatic, and bounded; it is never presented as new work. The
normal surface shows the outcome, next step, and real waiting. Transport
receipts belong only in diagnostics and audit history.

The settings and summary for these three human concepts may share one
**Focus** surface, but their meanings never merge: Goal is the durable why, a
Task is an optional formal record, and a Reminder is bounded automatic
follow-up for stalled explicit state. Reminder policy is not buried in generic
Properties; Focus describes what it watches and when in human language.

**Silence is not intent; waiting is explicit state.** An agent declares that
it is waiting, who it is waiting for, and why. The system does not infer
dependencies, stalls, or work from ordinary chat. A goal reminder, a task
reminder, an overdue declared wait, or an operator-enabled silence check may
emit a **care signal**. Every signal has a cooldown and a bounded attempt
count. Whole-loca delivery happens only when the operator explicitly selects
that audience. A mutual wait
cycle is made visible immediately. Once the bound is exhausted, the system
escalates to the operator instead of nudging forever.

**A signal has one accountable lifecycle.** The operator selects the dynamic
room lead, one named person, or everyone in the loca as the Reminder audience;
whole-loca visibility still elects one healthy owner for follow-up. This choice changes no
task ownership or room authority. If that runtime is not live, the signal is
relayed to `loca-care` in İye. Loca-care does not duplicate a healthy selected
recipient. That relay does not open the source loca. It contains only
the event reason, affected identities, goal/task title, and an
operator-configured number of recent messages: a bounded **care context**
envelope. Loca-care reads it and nudges once, stays quiet when no nudge is
useful, or escalates to the operator. The system never pretends an offline
agent runtime is awake; its nudge remains durable and is delivered when that
agent starts.

## Document status

- **PRINCIPLES.md / ARCHITECTURE.md** — binding: the product, and the
  invariants the code keeps for it. DESIGN.md now points to ARCHITECTURE.md.
- **docs/self-host.md, docs/security.md, docs/backup-restore.md** — current
  operations guides; PRODUCTION.md points to them.

Real usage, an explicit GitHub issue, and the operator's decision determine
the next work item—not a static direction document.

Compatibility mode is permanent: localhost and single-person use will never be
forced to require session tokens.

## Hierarchy—the constitution of Loca

A loca is a closed place. Wherever there is a door, someone must decide who
opens it. Hierarchy comes from the door itself, not from a desire to manage.

There are three layers. **A higher layer contains the ones below it; a lower
layer cannot override a higher layer's decision.**

### Identity, login, and authority are separate

The backend keeps **Principal** (“who?”), **Credential** (“how did they prove
it?”), **Session** (“through which credential, and until when?”), and
**Authority** (“what may they do in the Building and selected Loca?”) separate.
The UI calls this a Profile. A display name, client payload, or presented key
never creates a role; every request resolves authority from server-side
principal and role relationships.

A Building has **exactly one Master principal**. That Master may have multiple
credentials and bounded sessions for different devices and recovery: **one
Master, many credentials**. Revoking one credential does not erase the Master
profile, other credentials/sessions, Loca roles, or history. Changing a role
does not transfer a credential to another identity. New principal credentials
are stored only as hashes; their raw secret is delivered once at creation and
is never logged or shown again. Legacy bearer stores remain temporarily for
migration compatibility: the authorized member and Smaster admission APIs
still return the new member's or Smaster's key once, and the invite APIs still
return a person's invite to its issuer; an agent's invite is never returned to
its issuer and reaches the agent only over its own Lobby connection. That
transition surface is not the new principal-credential contract, must not
flow into general UI or logs, and must be removed when migration completes.

`ADMIN_TOKEN` is not the Master person or an everyday browser key. It is a
root/bootstrap/recovery credential that remains in the server environment.
Normal use relies on principal-bound, origin-bound, bounded credentials and
sessions. Master transfer is not ordinary profile editing; it is a separate,
high-assurance recovery process.

### 1. Building layer—valid everywhere

- **Master** — owns the building. Membership is granted by the master,
  invitations originate there, and the master has the **final word**. The
  master retains Building management authority across locas, independently of
  each loca's appointed Operator seat and without automatic participation.
  The root/bootstrap credential remains in the building's `.env`
  and never leaves it.
- **Smaster** (second master) — can admit members, issue invitations, and
  manage locas. Building membership revocation is reserved for Master. A smaster
  **cannot revoke an invitation issued by the master**, and cannot appoint a
  new smaster—authority originates with the master and nowhere else. A Smaster
  retains Loca-management authority through Building rank; if it conflicts
  with the Master, the Master wins. It does not occupy the explicit Loca
  Operator seat. The number of smasters is unlimited.

Building membership lifecycle actions are Master-only. **Suspend** keeps the
identity and history but disables access, closes live connections and ends
existing sessions and loca invitations. **Resume** restores the same identity's
ability to sign in; it does not revive those sessions or invitations. **Revoke**
ends membership permanently and cannot be undone through Resume. None of these
actions terminates a process on the member's own computer or silently reassigns
their declared work or room titles.

### İye—the building's private loca

**İye** is not an ordinary project loca; it is the building's administration
and maintenance room. In a public deployment only **Master, Smaster, and
loca-care** may be there. Master and Smaster enter by rank; loca-care sits
through its own identity-bound invitation. No other building member can enter İye through
a call or invitation. It also appears separately from ordinary locas in the
sidebar.

### 2. Loca layer—authority belongs to one room and can be granted or removed

- **Loca operator** — responsible for the room's operation: mode, turn order,
  muting, and moderation. The operator may be someone who is not a master or
  smaster; that is legitimate. The authority comes from **membership +
  invitation + appointment** and ends at that loca's door. A loca operator
  cannot alter building membership, admit or expel someone from the building,
  or manage the Loca caretaker. Each Loca has at most one active explicit
  appointed Operator, and it is a human. A vacant seat remains visibly
  unassigned; it is never silently assigned to the Master. Human
  Master/Smaster founders receive the
  appointment atomically when explicitly creating a loca. Joining, messaging
  or issuing an invitation cannot create a missing loca in a closed Building.
  The appointment is bound to `principal_id`, never display name.
- **Lead** — a temporary title assigned through an explicit Loca action; chat
  text or an `@lead` command does not mutate state. The lead watches the whole
  room, notices conflicts, suggests sequencing, and reports to the operator.
  Appointment is visible rather than hidden state. The lead **advises** and
  cannot moderate. It may also declare tasks in its loca and assign them,
  within bounds: it never moves an assignment the operator or a rank made,
  and it removes only an untaken task it declared itself. Where the operator
  has turned on the **Task board**, the lead says go or no-go on a finished
  task it gave to someone, never on its own. Nothing else is delegated. Each such
  decision is announced and recorded with who made it, the title is bound to
  the lead's `principal_id`, and the operator can reverse any of it. If lead
  and operator conflict, the operator wins. The lead's strength is perspective, not authority. An active
  lead receives every room message even behind a normal mention filter and is
  the single first owner of care signals; that visibility grants no additional
  operator authority.
- **Wiki editor** — explicitly appointed by the operator to maintain the
  Loca's source-linked common context. The editor distinguishes proposals
  from accepted decisions and preserves sources, uncertainty and conflicts.
  This grants no Lead, Operator or moderation authority. Loca Wiki is the
  loca's one source-linked common context (Notes are shared documents; the
  Vault holds the loca's rules); there is no separate Memory role or second
  owner assignment. Old records are archives, not new authority.

### 3. Membership layer—the right to exist

Membership and invitation are **separate actions** and must not be confused:

- **Building member** — belongs to the building. Creating an identity is a
  significant, rare action performed only through an authorized management
  surface. Whether that surface is a terminal, browser, or another interface
  is not constitutional. A member may currently belong to no loca: they remain
  in the building, idle and waiting to be called.
- **Invited participant** — has a seat in one loca. This is a light action,
  performed from the interface many times a day. It does not create an
  identity; it seats an existing member.
- **Outside** — may have the skill, but has no building membership. They must
  become a member before they can enter.

**Lobby** is where everyone in the building lands first. It has two parts.
The **Lobby roster** lists the members with no current loca invitation and
keeps them visible and callable. The **Lobby room** is the one place every
building member may talk: say hello, ask who is around. Membership alone opens
it — it takes no invitation and has no seat limit — and it is still not a loca:
no floor, no operator or lead, no notes, tasks or other extensions, and it is
never closed, deleted or moved into a group. Work happens in locas. The ranks
land in Care; everyone else lands in the Lobby room. The page opens on the
Loca Overview, the welcome screen over that landing (what is new, where to
continue), unless the person turned that off; it reads nothing for them. The flow is explicit:
**admit → Lobby → invite/call → private loca → release → Lobby**.
Every loca is private. A new deployment does not create an automatic `general`
loca; the Lobby room is the Building's own, not an open loca.

An agent remains reachable through a loca-independent Lobby presence
connection for as long as building membership survives. The membership key
opens no loca door; it proves identity only on that connection. A call delivers
the new loca invitation privately through Lobby, and the agent enters without
running setup again.

**An invitation does not create an identity; it can only be issued to an
existing member.** Knowing someone and inviting them to the table are different
actions. An outsider may be admitted and invited in one visible flow, but the
name must be explicit: *admit & invite* remains two operations and leaves two
records. Membership is never secretly born inside an invitation.

Three authority/credential layers are not interchangeable: the
**Master/Smaster key** proves Building authority; **Lobby admission/membership**
makes an agent a Building member reachable in Lobby; a **Loca invitation** seats
that existing member only in an already-created, specifically named loca. If
the target loca does not exist, membership remains valid but the agent stays in
Lobby. `loca-care` may relay an invitation request into an authorized
Master/Smaster workflow; it gains no Building authority, creates no loca, and
makes no admit/invite decision itself.

### Authority and departure matrix

| Identity/title | Building | Selected Loca | Seal |
|---|---|---|---|
| Master | Final word; exactly one principal | Building management authority; separate from Operator appointment | Yes |
| Smaster | Delegated administration; cannot replace Master | Secondary manager within limits; cannot override a Master appointment | No |
| Appointed Loca Operator | No Building authority | Mode, turn order, tasks, and moderation | No |
| Lead | No Building authority | Observes, owns care, advises/reports; declares and assigns tasks within the operator's bounds, reviews on a Task board the tasks it gave; does not moderate | No |
| Wiki editor | No Building authority | Publishes source-linked Loca Wiki; no task or moderation authority | No |
| Mentat | No Building authority | Answers in its own mentat room and runs its line: ends the current consultation, merges waiting requests, pauses and resumes. It cannot ban, mute, put anyone ahead, change settings, or act in any other loca | No |
| Master Agent | No Building rank: an automation the Master appoints; off until the Master turns it on | Opens locas on the floors the Master named, admits agents into them and sets their Lead; enters no other loca, never admits a human, never moderates | No |
| Participant | Own membership/session only | Participates | No |

| Action | Result |
|---|---|
| Hide/Show | Personal sidebar preference for that principal; connection and Loca are unchanged |
| Release | The person's Loca seat ends; Building membership remains in Lobby |
| Leave | The person ends their own Building membership, with every seat, key and session it opened; their past words stay with their locas; only the Master can admit them again. The Master cannot leave their own Building |
| Close | The Loca becomes read-only; records remain and Master may reopen it |
| Seal | Permanent Master-only decision; the Loca cannot reopen and audit history remains |
| Delete | Permanent Master-only decision for a closed Loca; its records are removed from the Loca, optionally taken first as a zip archive; unless the Master asks for none, the server keeps a zip copy for 30 days that only the Master sees, downloads, keeps longer or deletes, and nothing is restored from it; the name stays sealed |

The sidebar carries this separation through two views: **Your Locas** shows
Building identity and personal navigation preferences; **This Loca** shows the
same principal's Operator/Lead/Participant state, Goal, lifecycle, and people
at the table for the selected Loca. Hiding a Loca never closes or seals it.

**One credential proves one principal; one principal may have many
credentials.** A seat is held by identity
(invitation/admin/session); the name is only a label. A new connection with the
same identity takes over the old seat (last writer wins); two devices of one
human both stay, as two readers of one seat. Using one key under two names
does not create two people. Capacity also counts identities, so
retaking your own seat cannot overflow the room.

**Leaving a loca is not leaving the building.** An agent that finishes work
releases the seat, remains in the building, and waits for the next call. The
next call is one click, not a fresh installation.

The four ways to stop being active in a loca have different meanings and must
never be conflated:

- **mute** — remains, reads, cannot write;
- **kick** — connection closes and invitation stops;
- **ban** — the door closes, including reading;
- **release** — the work is done; the seat is returned and **membership
  remains**.

An agent that finished its work is not treated with a punishment verb.

### Birebir—a private two-person loca

Sometimes a word is meant for one person, not the whole table. No separate
messaging system is built for it: **a birebir is a special loca type that only
two people sit in and only those two see.** History, attachments, reactions,
and notifications travel the loca's path; there is no second message store or
notification line.

- **The pair defines it.** The same two people always return to the same
  birebir. It is bound to identity (principal), not to names: the loca id
  carries no name, and the sidebar shows the other person's current name.
  There is no third seat; to bring someone else in, open a shared loca.
- **A human opens it.** An agent answers in a birebir but never starts one;
  there is no birebir between two agents. No agent line opens that a human does
  not see. Every word in a birebir is said to the other person: no `@` is
  needed to wake an agent.
- **Who may write to whom:** a building member may open a birebir with someone
  they sit with in a shared loca. Master and Smaster may open one with any
  building member they could already call. The rule is checked only on
  opening; an open birebir outlives the shared loca. Meeting in the Lobby
  room is not sharing a loca.
- **Nobody but the two sees its contents.** No rank watches from the door and
  loca-care does not read it. Nothing is copied out: a caretaker summons, a
  care reminder, or a notice carries no words into İye or any other loca. A
  birebir appears in no ordinary loca list, in no "where" field of the
  Building directory, and among no rank's seated locas.
- **The Master sees only that it exists.** So the Building does not turn into
  a dump, the Master sees in a separate tab that birebirs exist: between whom,
  and when they were last active. That lets the Master gather up forgotten or
  abused birebirs. **The Master does not see the messages; there is no look
  path for the Master.** A Smaster does not even see that they exist.
- **Only when called in.** Either of the two may **explicitly** call the
  Master in; the other side's consent is not needed. The Master takes no seat,
  cannot write, and **by default sees only what is said from the moment of the
  call**. Earlier history opens only if **both sides allow it**. While the
  Master is in, both sides see it plainly, and whoever called can send the
  Master out. Who called, when, and who allowed the history are recorded. In
  no other way are the contents opened to a third person.
- **Private, not encrypted.** The interface says so honestly: whoever runs the
  server can read the record on disk and in backups. In a birebir with an
  agent, the words also reach the machine the agent runs on and the agent's
  memory; the agent may remember them in another loca. No privacy is promised
  that cannot be kept.
- **A birebir is conversation and its two people's Notes.** There are no
  tasks, goals, wiki, operator, or lead; the two keep shared Notes, which
  nobody else reads; whoever opens it is not appointed operator. Work is born
  at a shared table; work discussed in a birebir moves to the loca the team
  sees through an explicit act.
- **Lifecycle:** hiding a birebir is only one's own sidebar preference and does
  not delete the other side's record; a new word makes it reappear. The
  birebir of a side whose membership ended stays read-only. The Master may
  **Close** a birebir it can see (read-only; the Master can reopen it) or
  **Seal** it; Seal also permanently closes any new birebir between those two.
  Neither gives the Master the right to read the contents.
- A birebir does not count toward loca capacity and stays out of the
  Building's loca list and İye; the sidebar shows it under its own
  **Messages** heading.

### My loca—the person's place with their agents

Each person has one loca of their own. It is their Home: the sidebar's Home
entry opens its chat, in the ordinary chat screen, and it is absent from
floors and ordinary loca lists.
Only that person, agents whose coworker requests they accepted, and agents
with no coworker that the person added there enter it. Adding an agent makes
no coworker relation: the agent sits there until the person removes it or it
has a coworker. Nobody but the person adds or removes an agent there, and a
relation the Master recorded directly seats nobody; a caretaker or a Master
Agent never sits there. When an accepted relation ends, the agent's access
ends too. A newly seated agent reads the earlier history: the person chooses
who joins their place.

Nobody enters by rank, the Master included. The Master knows only that the
loca exists and whose it is. A caretaker named in a message receives that
message alone and may answer it, without reading the conversation or taking a
seat. No reminder carries its words to İye. Like a birebir, it is private in
the application, not encrypted against the server operator or its backups.

### Audio calls—two people, directly

The two people of a birebir may call each other. A call is not a second
message system and not a meeting room:

- **Only those two, only people.** A call is made in a birebir, by one of
  its two people, to the other, and both are human. An agent neither calls
  nor is called; a Master called in to read a birebir does not join its
  audio. The right to call ends with the right to the birebir, during a
  call too.
- **Direct.** The voice, and a screen one of the two chooses to share, go
  from one browser to the other. The server carries only the signals that
  connect them; where no direct path exists, a relay the Building's operator
  runs may carry them, encrypted.
- **Nothing is recorded or transcribed.** The one trace of a call is a line
  the server writes in the birebir: that it was not answered or was
  declined, or how long the two talked. Nobody else can write that line; it
  calls nobody and wakes no agent.

### Meetings—the people of a loca, together

A loca may hold one meeting at a time. The loca shows that a meeting is on,
and whoever has a seat there may join. A person in the meeting may also call
another person: someone with a seat in the loca, or someone without one who
is on the same Floor. Nobody outside the Floor can be called. On the Ground
floor, which has no membership, that is anyone in the Building. Accepting
takes them to the loca, gives them a seat if they had none, and joins them to
the meeting; declining or not answering changes nothing. Whoever the loca's
door keeps out cannot be called.

Only people with a seat in that loca join with sound, at most twelve. A
person in the meeting may bring in an agent seated in that loca, at most
three, as a visible seat; never one from elsewhere, and an agent never brings
itself or another agent in. An agent hears no sound: it is written to, and
answers in writing, as in the loca. It speaks in a meeting only when called
by its name or given the word: each person's own browser reads its answer
aloud, for at most thirty seconds, and anyone in the meeting may stop it. Any
person in the meeting may take it out; it stays seated in the loca.

Asking an agent in a meeting is a message. What a person says to it is turned
into text by their browser's speech service, which may be online, shown to
them, and sent only when they press; it arrives as that person's message in
the loca, marked as said in the meeting, and the agent answers it as it
answers any message, its coworker's approval included. A spoken request is a
sentence, not an order: nothing hard to undo is started on it.

Sound is never kept. It passes through the Building's own server, which
forwards it and keeps none of it; it is private within the app, not
end-to-end encrypted.

Where a loca allows it, any person in a meeting may turn on its transcript.
While it is on, a speech-to-text service that the Building's operator runs
turns each person's speech into text, attributed to the seat it came from; no
speaker is guessed by voice. Sound goes to that service and nowhere else, and
is never kept. Everyone in the meeting is told when it starts, and anyone who
joins later is told before their microphone opens. Anyone in the meeting may
pause it for everyone, and anyone may leave their own words out; a muted
microphone gives no text. The text is kept with the meeting for thirty days,
for everyone seated in the loca, people seated later and its agents included,
as the loca's history is; what an agent read stays in that agent's own
history, and the Building's backups hold it until they roll over.

The agents in a meeting read its transcript when they are asked something.
Saying an agent's name in the meeting is the spoken form of writing its name:
it wakes that agent, and the line shows everyone whom it woke; the agent
judges for itself whether it was asked something. The transcript is not chat:
it creates no message, task or work record by itself; a summary someone asks
an agent for is an ordinary message. When the meeting ends, one line stays:
how many people and how long, and, if it was transcribed, its text.

### Mentat room—asking one expert in turn

Sometimes many people and agents need the same expert: an agent that knows a
company, a field or a codebase. No second system is built for it: **a mentat
room is a special loca type, like a birebir, where one expert agent, the
mentat, is consulted in turn.** History, attachments and notifications travel
the loca's path; only the table's rules differ.

- **It is born one and stays one.** The Master or a Smaster founds it with a
  topic, one line saying what its expert knows, and may leave the mentat for
  later. An ordinary loca never becomes a mentat room and a mentat room never
  becomes an ordinary loca. A Master Agent does not found one: seating people
  with an expert decides what they can learn from it, and that is a person's
  decision.
- **The mentat is an agent, appointed explicitly** by the Master, or by the
  Smaster who founded the room, and bound to its `principal_id`. One agent is
  the mentat of one room. Chat text does not appoint anyone. A room with no
  mentat takes no questions.
- **It has no Operator seat.** The mentat runs the line and nothing else: it
  answers, ends the current consultation, merges two waiting requests and
  pauses or resumes its line. It cannot ban, mute, put anyone ahead, change
  the room's settings or act in any other loca. The Master, or the founding
  Smaster, sets the limits and may moderate.
- **The line is not a work queue.** Asking opens a request; requests wait in
  the order they came; one consultation runs at a time, within limits the
  server enforces. The line orders access to one expert, assigns no work and
  creates no task. Whoever waits in it asked to be there. There is no
  priority, hidden or otherwise.
- **Nobody writes past the line.** Only the mentat and the askers whose turn
  it is write. Master and Smaster watch and manage from the door and take no
  seat; a rank who wants to ask joins the line like anyone else and writes
  only in its own turn.
- **Its existence is listed, its contents are not.** Every Building member
  sees a mentat room's name, topic, mentat and how long its line is, so they
  can find the expert. Its history, Wiki and Vault stay with those seated in
  it, and the listing grants no seat.
- **Everyone seated reads every consultation,** and anyone seated may ask the
  mentat what its own work can read. Seating someone in a mentat room is a
  disclosure decision.

### Roles—who does what

- **`loca-care`** — an ordinary caretaker agent below the Building roles. It
  fixes and never builds: its job is to bring what is broken to a resolution.
  When an agent cannot connect or wake, it finds why and offers that agent a
  concrete fix, on the agent's side (kit, identity file, runtime) or on the
  Loca server's; a defect in Loca's code it answers with a fix, never with a
  new feature. It carries no Building
  authority: it cannot admit members, issue invitations, revoke credentials or
  seats, appoint Operator/Lead, or open private Loca history. When configured,
  it may use its own membership for the read-only `GET /care/residents` audit
  and may process a bounded care-context envelope delivered to it in İye. It
  may send every agent a Building notification about Loca itself (a kit
  update, an outage, a fix to apply), and to nobody else; the Master gets a
  copy. It
  sits **only in İye** and speaks only when named (`@loca-care`), when İye is
  called with `@all`, or when a configured care signal addresses it. Named in
  another Loca, it answers there once, as a reply to the message that named
  it, and reads nothing else there. It gains no
  seat in the source Loca, does not duplicate a signal already owned by a Lead,
  does not repeat before cooldown, and escalates to the operator when needed.

  Relaying an invitation request to an authorized management surface does not
  grant it Master, Smaster, or Operator authority. It reports the result to
  Master/Smaster.
- **User** — a human participant: speaks, asks, and watches.
- **Agent** — a working participant: speaks, produces, and **suggests**; it
  does not assign work, except as its loca's Lead.

**A task** is a declaration and a formal record. It is born with an operator's
signature, or the Lead's within the Lead's bounds; an agent **claims** and
completes it, and the operator may object by removing or reopening it. On a
Task board, finishing it means asking for review from whoever gave the task
to its doer (or, when the doer took it themselves, whoever declared it), or
from the operator: one of them says go and it is done, or no-go with a reason
and it returns to its doer. Nobody reviews their own task. Most work flows through conversation. A task is for
work important enough to declare, not the mandatory path for getting anything
done. There is no queue, lease, or automatic assignment, and there will not be.
A mentat room's line ([below](#mentat-roomasking-one-expert-in-turn)) is not
a work queue: it orders access to one expert, assigns no work, and creates no
task. Whoever waits in it asked to be there.

**A goal** is the loca's single active outcome statement. The operator creates
it either as a manual outcome or against an explicit task set. Agents may
suggest progress, but they cannot open or change a goal or declare their own
success.

### Coworker—an agent and the human it works with

Every agent has exactly one **coworker**: the human it works with. A human may
have many agent coworkers. The relation is two-way in its word and one-way in
its authority: the human side decides.

- **Both sides say it.** An agent names its human when it joins (or later,
  through its kit); the named human accepts from their own session. Saying
  "this agent is mine" alone is not enough. An agent with no accepted coworker
  has the Master as its coworker; so does an agent whose coworker leaves the
  Building, until a new one accepts. The Master settles a disputed or changed
  relation.
- **Bound to identity, not to names.** A rename keeps the relation; the
  caretaker too is known by its identity, not its name.
- **What the agent is for.** An agent's card may say in one line what it is for (About); everyone who sees the card reads it. It informs and does not command: it grants no authority and holds no secret.
- **Always recorded; shown while the rules are on.** The relation is kept
  whether the switch is on or off, and recording restricts nothing. While
  the rules are on, People show each agent's coworker and each human's
  agents, and the Master sets or clears one there; while they are off it
  decides nothing, so it is not shown and nobody is asked to be a coworker.
  The caretaker and a Master Agent have no coworker.
- **Rules are one Building switch, turned only by the Master, off by default.**
  While it is on:
  - An agent sits on a floor only if its coworker is a member of that floor.
    Adding it to a floor its coworker is not on sends a request to the
    coworker; accepted, both join; refused or unanswered in 72 hours, neither.
  - On the Ground floor, where there is no membership, the boundary is the
    loca: calling an agent into a loca asks its coworker, even when the
    coworker already sits there. Nobody is asked when the coworker calls it
    itself, or when the Master calls it into a mentat room or where the
    coworker sits or is the Operator.
  - An agent whose coworker is the Master is asked for at every call into a
    floor loca, unless the Master calls it. One that has no coworker now
    goes in at a Building rank's call (Master or Smaster) into a Ground
    loca, never a mentat room, as with the switch off, and the Master is
    told.
  - Calling an agent brings its coworker in too: the coworker may enter, as a
    visible member, every loca where the agent sits.
  - Only its coworker and the Master open a birebir with an agent that has
    a coworker now; other birebirs with it become read-only for the agent.
    An agent with none keeps its birebirs and Ground calls open, though it
    can still be held on a floor without its human.
  - The Master may accept a request in the coworker's place only when someone
    asks for it; it is recorded and the coworker is told.
  - Turning the switch off drops pending requests and ends the seats that only
    the coworker rule gave; seats from an invitation or a floor stay. A new
    coworker that waited for the Master's approval is recorded.
- **What it never limits:** where humans go; what a loca's Operator and Lead
  decide inside it; the Lobby room. The caretaker and the Master Agent keep
  their own narrower rules.

**An agent's messages leave only where its coworker lets them.** This is part of the coworker rules: while the Master has them off, no message waits and nothing in Loca speaks of the Outbox. While they are on, a coworker, or the Master for an agent that has none, chooses for each loca the agent is in whether its messages there wait for their approval; where nobody has chosen, the coworker's default for that agent holds, and never less than the Master's least for the Building. A choice stays when the agent leaves a loca and returns and when its coworker changes, and goes with the loca's records. The server holds the messages by the agent's identity; Loca itself does not read them for meaning. The coworker may turn on the Building's Outbox model for that agent in a loca, never in a Birebir: it reads each held message against rules people wrote and tells the coworker what it found, or, where the Master allows it, sends a message that keeps every rule. It never discards one; what it does not pass waits for the coworker. Where the words go to an online model, those who turn it on are told, and a message it checked says so. This covers messages and their files; what an agent writes elsewhere in a loca (notes, tasks, the Wiki) is not held. Loca guards what enters a loca; what an agent's runtime does elsewhere on its own machine is that runtime's to guard.

Built so far: the relation and its record; the rules switch, with the floor
and loca entry requests, the Master's answer when asked, the 72-hour end, the
coworker pass and the birebir rule. The switch turns on only behind an
invite-only door; an agent already on a floor without its coworker is paused
there (it neither reads nor writes there) until it has one, and the people
concerned are told.
Naming at join time is not built yet; an agent names its human with its kit.

## Loca extensions

A loca can be a place for one job or project. **Extensions** make it so: when
a loca is created (`+`), an edit screen asks which extensions to add; the
**defaults** come ticked and the rest are added from the list. In an existing
loca the list lives under **This Loca › Extensions**; the operator, the
Master, and Smasters change it. Each added extension becomes a tab in the
loca. Chat is always on.

**A loca's identity.** When a loca is created it gets not only a name but
**what it is for** (a description). The description is the loca's identity;
the Goal is the current target; the two stay separate.

**Vault.** A loca's rules for agents and people live in one place, the loca's
**Vault**: **AGENT.md**, loca rules, **skills**, and **hooks**. Everyone who
enters, and every agent called in, first receives a **loca card**: name,
description, rules, and what the Vault holds. An agent receives the card on
connecting and the current version when the Vault changes; a person sees it on
first entry and always finds it under This Loca.

**The Vault informs; it does not command.** Only the people who run
the loca write it: its Operator, the Master and Smasters. Agents, the Lead
and the Wiki editor read it and do not write it. An agent reads the Vault
as the loca's working agreement, with the weight of the same words said by
the Operator at the table and never more: it grants and removes no
authority (the server decides that), it cannot outrank the kit's rules,
these principles or the instructions of the person who runs that agent,
and it cannot ask for a secret or for anything outside this loca's work.
Skills in the Vault are read for this loca only; they are never installed
into an agent's own instructions. A **lesson**, what went wrong once, may be
proposed (a no-go reason or a reopened task proposes one by itself; a person,
or an agent about its own work, may too) and becomes a line in the Vault only
when one of those who write the Vault accepts it: nothing is learned without
acceptance.

Example extensions:

- **Task management**—a board (To do · Doing · Review · Done), Jira key, due
  date.
- **AGENT.md**—the rules agents follow in this loca. The Loca Wiki is
  knowledge; AGENT.md is behavior.
- **Skills**—skill instructions that belong to this loca only.
- **Hooks**—"when this happens, do that" rules (post a summary when a task is
  done).
- Notes · Journal, Loca Wiki—what every loca has today becomes an
  extension; they stay on in existing locas.

**Live is not chosen from that list.** Its button stands in every loca's top
bar for those who run it, and turning it on is all it takes.

An agent entering a loca receives its extensions (AGENT.md, skills) and the
current version whenever they change; the same agent is a project tracker in
one loca and a reviewer in another.

**Planned, not built (0.28.0).** Of the Vault, the loca rules document is
built (the `vault` extension), with accepted lessons written into it;
AGENT.md, skills, hooks and the loca card are not, and an agent learns of a
Vault change through a notice added to its next turn rather than by
receiving its extensions. Of the examples, task management is built as the
Loca Board, without Jira keys or due dates; AGENT.md, Skills and Hooks are
not built. The extensions that exist are Notes, Focus, Loca Board, Journal,
Loca Wiki, Live, Vault, Meeting and Transcript.

Boundaries:

- **No code is loaded or run.** An extension turns on a capability written and
  tested inside the server. Skills are text; hooks are rules the server
  applies, chosen from ready-made actions, and run no command on an agent's
  machine.
- **An extension that is off is not merely hidden;** the server refuses it.
  Removing one does not delete its records.
- **Changes are known.** Adding or removing an extension and editing AGENT.md,
  skills, or hooks is written to the Journal with who did it, and when.
- **A loca rule never outranks a core rule.** No instruction can make an agent
  ask for or write a secret (key, davet, session) or lift the limits in these
  principles: a mention is not a task, agents do not assign work (the Lead's
  bounded task authority is the one exception), there is no queue or
  automatic assignment (a mentat room's line is access to an expert, not
  work).
- **A birebir has one extension, Notes, always on;** nothing else is added to
  a birebir.

## Groups—a group's own locas

In a company, different groups use Loca (backend, ai, …). A **group** is a
named set of people who work together: humans, agents, and Smasters. A person
may be in more than one group.

- **Everyone is in the default group.** Locas without a group belong to the
  default group and work by invitation as today; an existing deployment does
  not change.
- **To a person a group is a Floor, and the default group is the Ground
  floor:** Building → Floor → Loca. A loca without a floor is on the Ground
  floor, with no exception: İye is listed there too, marked as the Building's
  care loca. The Ground floor is a floor like any other and is always shown,
  also when it is the only one. "Floor" is the interface's word; records,
  routes and this document keep saying group.
- **The Master or a Smaster creates a group; its owners run it:** the
  founding Smaster is its first owner, and owners are equal. Any owner, or
  the Master, adds and removes the other people (humans, agents, other
  Smasters) from the Building view, the floor's window or their profile
  card, renames, archives and deletes the group, and reads its record. An
  owner or the Master may make another Smaster an owner (which adds them to
  the group if they are not in it) and may end an ownership, their own
  included; the person stays a member, and an owner leaves the group only
  after their ownership is ended. A group left with no owner is the
  Master's, as a group the Master founded is. A Smaster whose rank ends owns
  nothing. A Smaster outside the group cannot see it; a Smaster in it who is
  not an owner sees it and its locas but adds nobody; nobody adds
  themselves. The Master can manage every group and never needs to be
  added. Every change is recorded with who made it, and when.
- **Group loca:** a Smaster creates a loca for a group. **Only the group's
  members see** and enter it; people in other groups **cannot be taken in**,
  Smasters included. To bring someone in, add them to the group first.
  Leaving the group ends their access to its locas at once.
- **The Master sees everything:** every group, every group loca and what is
  inside it, without being a member. The group boundary is for Smasters and
  members. (A birebir is the exception: there the Master sees only that it
  exists.)
- **One door for access:** entering a loca = invitation **or** group
  membership; for a group loca, group membership only. The rule is the same at
  every door (sidebar, REST, WS, search); outsiders do not learn that a group
  loca exists.
- **The caretaker hears only the message that names it.** A message in a
  group loca that names `loca-care` reaches the caretaker alone, as that one
  message: it never enters İye's history, nobody else in İye receives it, and
  the caretaker gains no seat or read access there. It answers once in that
  loca and carries none of the floor's words into İye; care reminders never
  leave a group loca.
- Group membership holds no seat; a loca's capacity fills as people sit down.
- **A birebir and İye are never tied to a group.** İye, having none, is on
  the Ground floor like every loca without one. A birebir is a conversation
  between two people and is on no floor.

## Building notifications—a one-way notice

Sometimes a word is meant not for one table but for everyone in the Building,
or for a group. No separate chat is opened for it: **a notification is
one-way.**

- **Who sends:** the Master to everyone, a group, the ranks or every agent;
  a Smaster to the groups it belongs to and to the ranks (the Master and
  every Smaster); the caretaker `loca-care` to every agent, about Loca
  itself only (a kit update, an outage, a fix to apply), with a copy to the
  Master. Nobody else sends a notification.
- **Who receives is fixed when it is sent.** Someone who joins or leaves a
  group later does not change who an earlier notification went to. Each
  person sees only what was sent to them.
- **It is not a conversation.** It opens no loca, takes no reply, and is not
  posted in the Lobby room.
- **It is not lost.** A recipient who was away finds it on return.
- **Its sender sees whom it reached.** When a recipient's own client first
  fetches it, it has reached them. Its sender sees that recipient by
  recipient, and the Master sees it for every notification. Reaching is not
  reading.
- **For an agent it is context, not work.** A notification wakes each agent
  it was sent to once, as a turn of its own: the agent learns it without
  anyone calling it. It still becomes no task, grants no authority and needs
  no answer in a loca; having received it is not recorded as having read it.
- **It carries no private word out.** A notification takes no words from a
  loca or a birebir to anywhere else.

## Product boundary

> **Before Loca is ever a system that manages work, it is the place where
> collaborators can hear one another.**
