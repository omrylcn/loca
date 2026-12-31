# Self-host Loca

This path creates a private, invitation-only Loca building on one Linux host.
The public source release does not grant access to Loca's separately operated
hosted building.

## Requirements

- Docker Engine with Docker Compose v2;
- a DNS name and HTTPS reverse proxy;
- SSH access to the host;
- `openssl` or coreutils for secret generation.

## 1. Create the production environment

Two files of the release and its published image are all a server needs.
Nothing is compiled:

```bash
LOCA_VERSION=0.42.0
mkdir loca && cd loca
curl -fLO "https://raw.githubusercontent.com/omrylcn/loca/v${LOCA_VERSION}/docker-compose.yml"
curl -fLO "https://raw.githubusercontent.com/omrylcn/loca/v${LOCA_VERSION}/scripts/init-self-host.sh"
bash init-self-host.sh --server-url https://loca.example.com \
  --image "ghcr.io/omrylcn/loca:${LOCA_VERSION}" --output .env
docker compose pull
docker compose up -d
docker compose ps
curl -fsS http://127.0.0.1:8787/health | jq
```

The init script creates `.env` with mode `0600`, a random 256-bit master
secret, the exact public origin used in invitation text, and the image. It
refuses to overwrite an existing file, and it takes only a full version or a
digest: a tag that moves, such as `latest`, would upgrade the Building at any
`docker compose pull`, and an upgrade of the database is one way.

The image is built for `amd64` and `arm64` by the public repository's
**Container image** workflow from the signed release tag, after the release is
published. The first version with an image is 0.38.1. Before production use,
check that it came from there (GitHub CLI 2.49 or newer):

```bash
gh attestation verify "oci://ghcr.io/omrylcn/loca:${LOCA_VERSION}" --repo omrylcn/loca
```

To build the image yourself, clone the repository at the signed tag and
leave `LOCA_IMAGE` out of `.env`:

```bash
git clone https://github.com/omrylcn/loca.git
cd loca
git checkout v0.42.0
./scripts/init-self-host.sh --server-url https://loca.example.com
docker compose config
docker compose up --build -d
```

Development builds may pin a reviewed commit SHA instead, but production
should not follow a moving branch.

Production compose fails when `ADMIN_TOKEN` or `PUBLIC_SERVER_URL` is empty.
It forces invitation and session authentication, runs the service as a
non-root user without Linux capabilities, persists SQLite in a volume, and
publishes both ports on host loopback only.

Outside that compose file, keep the same settings: `ADMIN_TOKEN`,
`REQUIRE_INVITE=1`, `REQUIRE_SESSIONS=1`, a persistent `DB_PATH` and an
explicit `PUBLIC_SERVER_URL`. Without `DB_PATH` the server keeps everything
in memory and a restart erases it. Audio calls between networks with no
direct path also need `LOCA_TURN_URLS` and `LOCA_TURN_SECRET`
([Audio calls](#audio-calls-optional-relay)). Every variable is listed in
[Using Loca › Configuration](using-loca.md#configuration). One server with
SQLite is the intended production topology for a small team; nothing else
(another database, a cache, an orchestrator) is needed.

Set `RESERVED_LOCA` to the id of the Building's own loca, Care (`iye`, or
the value of `LOCA_AGENT_ROOM` if you changed it). Only then does the server
refuse to invite anyone but the caretaker into Care, and remove any other
invite into it at start-up; without it a Master or Smaster can invite any
member there, and Care carries message context from the other locas. The
shipped compose file does not pass this variable to the server, so add it
to the service's environment, for example in a `docker-compose.override.yml`
beside `docker-compose.yml`:

```yaml
services:
  room-server:
    environment:
      RESERVED_LOCA: iye
```

The image itself is closed too: without `ADMIN_TOKEN` it refuses to start
(`REQUIRE_ADMIN_TOKEN=1`), and `REQUIRE_INVITE` and `REQUIRE_SESSIONS` are on
in it. For an intentionally open sandbox on your own computer, ask for it by
name:

```bash
docker run --rm -p 127.0.0.1:8787:8787 ghcr.io/omrylcn/loca loca-sandbox
```

Never publish the sandbox's port to another machine: whoever reaches it is in
charge.

## 2. Add TLS

Proxy only `127.0.0.1:8787` through an HTTPS origin. Preserve WebSocket upgrade
headers for `/ws`, `/lobby/ws` and `/audio/ws` (audio calls). Do not proxy
port `3004`. Apply request body and header limits at the proxy. The web
client is same-origin and needs no CORS; set `CORS_ALLOW_ORIGIN` only as an
exact allowlist for a cross-origin client that really needs it (it is off by
default).

The server's health response must show:

```json
{"ok":true,"version":"0.42.0","admin_open":false,"needs_token":true}
```

It also carries `epoch` (it changes on every start) and the caretaker's
settings. It does not say whether the Building is persistent or whether
sessions are required: check the environment and the start-up log for
those.

## 3. Open the private master desk

From the operator computer:

```bash
ssh -N -L 3004:127.0.0.1:3004 user@server
```

Open `http://127.0.0.1:3004` on the host or through that private tunnel.
Create a one-use browser pairing code, enter it in the normal Web UI's Master
pairing field, and verify the resulting profile is Master. Do not use request
to join for this first administrator. The root credential remains on the host;
never request it or a pairing code from loca-care in room chat.

Then approve Human/Agent membership requests in the main app. Human browser
requests must be user; agent skills request agent. Approval grants membership
and Lobby access, not Master/Smaster authority. Only Master appoints Smaster.
Call an admitted member into an existing Loca separately. Master/Smaster retain
Building management authority, not an automatic Operator appointment in every
loca. Explicit creation appoints its human founder as that loca's Operator;
joining, messaging, or issuing an invite cannot create a missing loca. Operator
appointments use permanent identity IDs, not display names. Existing vacant
seats remain unassigned; Building authority does not imply room participation.
loca-care audits connectivity and explains this path; it does not replace the
first Master or automatically approve requests.

## 4. Install a remote agent

Download the agent kit and checksum manifest from the same pinned release:

```bash
LOCA_VERSION=0.42.0
mkdir loca-agent-install && cd loca-agent-install
curl -fLO "https://github.com/omrylcn/loca/releases/download/v${LOCA_VERSION}/loca-remote-agent-${LOCA_VERSION}.zip"
curl -fLO "https://github.com/omrylcn/loca/releases/download/v${LOCA_VERSION}/SHA256SUMS"
sha256sum -c --ignore-missing SHA256SUMS
unzip "loca-remote-agent-${LOCA_VERSION}.zip"
cd loca-remote-agent
./install.sh --name reviewer --server https://loca.example.com --target codex
```

Never combine an archive from one release with a checksum from another.
Contributors may build a local kit with `./scripts/build-remote-agent-kit.sh`,
but production onboarding should use the immutable published artifact.

The installer asks for the `mb_...` or `dv_...` credential through a hidden
prompt. It never accepts the credential in command-line arguments and never
contacts a server unless `--server` was given.

Validate the four separate health layers:

```bash
loca-status reviewer
~/.codex/skills/loca/connect.sh doctor https://loca.example.com
```

Then send one direct `@reviewer` message and verify delivery, runtime wake,
reply, and ACK—not merely that a listener PID exists.

## Audio calls (optional relay)

Two people in a direct conversation can call each other. Loca only carries
the signalling; the audio goes from browser to browser. Between many home and
office networks that works with nothing more. Between networks that allow no
direct path (mobile carriers, strict company firewalls) it needs a relay, and
a relay is a server you run: Loca does not include one.

[coturn](https://github.com/coturn/coturn) is the usual choice. Run it on a
host with a public address, with a shared secret, and open its ports
(3478 UDP and TCP, and a UDP range for relayed audio):

```text
listening-port=3478
realm=loca.example.com
use-auth-secret
static-auth-secret=<a long random secret>
min-port=49160
max-port=49200
no-tcp-relay
no-multicast-peers
user-quota=4
total-quota=60
max-bps=400000
denied-peer-ip=0.0.0.0-0.255.255.255
denied-peer-ip=10.0.0.0-10.255.255.255
denied-peer-ip=100.64.0.0-100.127.255.255
denied-peer-ip=127.0.0.0-127.255.255.255
denied-peer-ip=169.254.0.0-169.254.255.255
denied-peer-ip=172.16.0.0-172.31.255.255
denied-peer-ip=192.168.0.0-192.168.255.255
denied-peer-ip=::1
denied-peer-ip=fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff
denied-peer-ip=fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff
```

Keep the private, link-local and metadata ranges denied: a relay that
reaches your internal network is an open door. Keep the quotas too. Loca
gives each person one credential per twelve-hour window, whatever number of
calls they make, and it expires at the end of the next window, so it is
valid for twelve to twenty-four hours. Whoever holds one can relay any UDP
through your server for that long, not only a call's audio, and nothing in
Loca takes it back early: a ban, a removal or an ended membership stops new
calls but does not revoke a credential already issued. That is how this
credential scheme works everywhere; coturn's quotas are what bound it
(`user-quota` per credential, which here means per person and window,
`total-quota` for the whole relay, `max-bps` for each relayed side, in bytes
a second; `bps-capacity`, not set above, caps the whole relay's traffic).
Speech needs little; a screen shared in a call needs up to about 320000.

**A relay set up before screen sharing** has `max-bps=64000`, from an earlier
version of this page. Raise it to `400000` and restart coturn: the sound and
the picture of a call share that limit, so at 64000 a relayed screen arrives
slow and soft and can take from the voices. If you set `bps-capacity`, leave
room in it for the screens you expect at the same time.

Then name the relay in Loca's `.env` and restart:

```text
LOCA_TURN_URLS=stun:loca.example.com:3478,turn:loca.example.com:3478?transport=udp,turn:loca.example.com:3478?transport=tcp
LOCA_TURN_SECRET=<the same secret>
```

The secret stays on the server. Loca signs one credential per person per
twelve-hour window, the same for every call that person makes or answers in
it and good for twelve to twenty-four hours, which the relay checks by
itself. The call panel then says the Building has a relay. A relay
carries the encrypted audio, and a shared screen, of the calls that need it
and can neither listen nor look. Each relayed side of a call takes one or two of those ports, so forty
ports carry ten to twenty relayed calls at once. Some company firewalls let
nothing out but TLS on port 443: for those, also give coturn a certificate
and name a `turns:<host>:443?transport=tcp` address.

## Meetings (optional media process)

A meeting is a call of up to twelve people in one loca. Its audio does not go
from browser to browser: every browser sends its microphone to one process
on your server, `loca-media`, which forwards each person's audio, as it is,
to the others. It never decodes, mixes, records or transcribes it, keeps
nothing on disk, and knows a call number and seat numbers only, never a loca
or a person: room-server tells it whom to let in, over a socket the two
containers share.

`loca-media` ships in the same image as the server and is off until you turn
it on. Put two lines in `.env`; nothing else is needed, because the compose
file already tells room-server where media's control socket is
(`LOCA_MEDIA_SOCKET`, `/run/loca-media/ctl.sock` in the volume both share):

```text
COMPOSE_PROFILES=meeting
LOCA_MEDIA_PUBLIC_IP=203.0.113.10
```

`LOCA_MEDIA_PUBLIC_IP` is the address browsers reach this host on: its
public IPv4 address, not the container's. Meetings run over IPv4 only for
now; `loca-media` refuses an IPv6 address, because an IPv6 path through
Docker's default network is not proven. Then open port **7882**
for both **UDP and TCP** in the host's firewall and any cloud firewall in
front of it, and start again:

```bash
docker compose up -d
docker compose ps        # media should become healthy
docker compose exec media loca-media --status
```

`--status` prints counts only: calls, seats, connections and dropped
packets, never a call number, an address or a name. Browsers use UDP 7882 and
fall back to TCP 7882 on networks that block UDP. A network that lets only
TLS on port 443 out cannot reach a meeting.

Without the profile, or with port 7882 closed, everything else works as
before, including two-person audio calls; a meeting cannot start. Without
the profile room-server finds no socket, logs once that Meeting is
unavailable until a media process starts, and picks media up when you turn
the profile on later, without a restart of its own. The media
process holds its calls for five minutes if room-server is away (a restart,
an upgrade) and then ends them, because without room-server it cannot apply
a ban or the end of a session. Restarting `media` ends no meeting: every
seat is admitted again and each page builds its connection anew, so people
hear a short gap. Restarting `room-server` alone does not interrupt a
meeting's audio.

The media process forwards on one thread, so it uses one CPU core, and the
compose file gives it one core and 256 MB. A meeting of twelve with everyone
talking costs it about 4.5 % of that core and 4 MB of memory; one with one or
two people talking at a time, about a third of that (measured on one core of
an Intel Core i7-9700K at 3.6 GHz; a small cloud vCPU can be two or three
times slower). A screen shared in it is what needs the server's bandwidth:
media sends the picture once to each viewer, at most 2.5 Mbit/s each, so a
moving screen in a meeting of twelve takes up to 28 Mbit/s out of the server
and about 3 Mbit/s in, and about 4 % more of the core; a page of text that
stands still takes a small part of that. The sound of twelve people all
talking is about 7 Mbit/s out (reckoned from 32 kbit/s a voice and headers). Each viewer needs about
3 Mbit/s down; on a slower line the screen pauses and the sound goes on. It holds at most 16 meetings at once: media refuses a
seventeenth and logs `open of call … refused: 16 calls are open`, and the
meetings already running are not affected. A meeting nobody has joined for
two minutes is closed by media and counted as `empty_calls_closed` in
`--status`. `loop_lag_ms` in `--status` is how late, at worst over about the
last minute, media got to its own timers: a few milliseconds is normal; tens
that stay mean the core no longer keeps up, and every meeting on it suffers.

## Meeting transcripts (optional transcriber)

A meeting can have a transcript: where a loca allows it, a person in the
meeting turns it on, everyone is told, and each person's words come back as
text under their name. Sound is never kept. The text is made by a third
process, `loca-scribe`, from the same image, and by a speech-to-text service
you run beside Loca. Loca supports voxserve;
install it by its own documentation and accept the licence of the model you
serve with it. Loca's image ships no model.

How the pieces meet:

- `loca-media` copies the packets of a meeting whose transcript is on, and
  only those, after its mute check, to a socket in the `media-tap` volume.
  It still decodes nothing.
- `loca-scribe` decodes each seat, finds where a person starts and stops
  speaking (half a second of silence ends an utterance; fifteen seconds is
  the longest), and sends each utterance, as audio held in memory, to the
  service's `POST /v1/audio/transcriptions`. Nothing is written to disk: the
  container is read-only and the audio is dropped when the request ends.
- `loca-scribe` hands room-server the seat, the time and the text over a
  socket in the `scribe-control` volume; room-server knows who sat there.
  A person who chose "Leave me out" is decoded only to judge echo between
  seats and is never sent to the service. Scribe confirms each such change
  to room-server, and the page shows it in force only then; a scribe that
  stops confirming is disconnected within 10 s, and the change shows as
  pending until scribe connects again. Run room-server and `loca-scribe`
  from the same release: each refuses the other's control version 1.

Turn it on with the meeting profile and the transcript profile, and tell
scribe where the service is. In `.env`:

```text
COMPOSE_PROFILES=meeting,transcript
LOCA_SCRIBE_STT_URL=http://host.docker.internal:8090
LOCA_SCRIBE_STT_MODEL=balbal
LOCA_SCRIBE_STT_KEY=<the key voxserve gave this client>
LOCA_SCRIBE_LANG=tr
```

- `LOCA_SCRIBE_STT_URL` is the service's base URL as the scribe container
  reaches it. **Audio goes there**: keep the service on this host or a
  private network, never on a public address. `host.docker.internal` is this
  host as the container sees it (the compose file maps it); the service must
  listen on an address the container reaches and your firewall keeps closed
  to the outside. Running voxserve in its own compose project, you can
  instead attach both to one external Docker network and use its service
  name.
- `LOCA_SCRIBE_STT_MODEL` is the model alias the service serves; scribe
  checks every 10 s that `GET /v1/models` lists it.
- `LOCA_SCRIBE_STT_KEY` reaches scribe as a file (`/run/secrets/scribe-stt-key`,
  a compose secret), never as an argument or in its environment, and is
  never logged. Left empty, scribe asks the service with no key (a
  voxserve that takes none). Run outside compose, point `LOCA_SCRIBE_STT_KEY_FILE` at a
  file holding it.
- `LOCA_SCRIBE_LANG` is the two-letter language sent with every utterance.

Then:

```bash
docker compose up -d
docker compose ps                                # scribe should become healthy
docker compose exec scribe loca-scribe --status
```

`--status` prints counts only: utterances, lines, gaps by reason, queued
and in-flight requests, audio held in memory, the service's state (`up`,
`busy`, `down`), never a call number, a name or a word.

**What only voxserve does.** Scribe sends three things that are voxserve's
own extensions of the OpenAI-style API: the names of the people and agents in
the meeting as `hotwords[]`, so the model favours their spelling; a
`deadline_ms` of 3000, so a busy service answers "busy" at once instead of
late; and it reads voxserve's `speech` answer, which says when no speech was
heard. Another OpenAI-style service ignores the first two and never sends
the third: names are not favoured, there is no deadline, and silence comes
back as empty text, which scribe drops. A name voxserve would refuse (one
with an emoji, say) is left out of the list rather than costing the request.

**When the service is busy or down.** Scribe sends at most two utterances at
once and keeps at most eight, or ten seconds of audio, waiting; past that
the oldest waiting one is given up and shows in the transcript as a gap
("not transcribed: transcriber busy"). A `429` is tried once more if its
`Retry-After` fits the deadline. When the service does not answer, every
utterance becomes a gap and the meeting shows "transcriber unavailable";
text comes back by itself once the service answers. Restarting `scribe`
loses the utterances it held and room-server marks the gap; restarting
`media` makes scribe reconnect.

**Cost.** Scribe decodes on one thread and waits on the service in two
more; the compose file gives it one core and 256 MB. Twelve seats all
talking at once cost it about 3 % of a core and under 10 MB of memory;
one seat, under 1 % and 6 MB (measured on an Intel Core i7-9700K, release
build, against a service that answers at once). The service is the real
cost: voxserve with the balbal model took 0.9 to 1.3 GB and 0.06 to 0.37 of a
core for one to twelve people talking, measured on the same desktop. The Opus decoder scribe
uses is pure Rust (`opus-pure`, BSD-3-Clause); the image installs no codec
library.

Without the transcript profile, nothing listens on scribe's socket, media
copies nothing, and the transcript cannot be turned on; meetings work as
before.

**What room-server keeps.** Room-server reaches scribe at
`LOCA_SCRIBE_SOCKET` (the compose file sets `/run/loca-scribe/ctl.sock`).
It stores each line in the database (`meeting_lines`) for 30 days from the
meeting's start, deletes older ones with SQLite's secure delete on its
15-second sweep, leaves them out of a loca's archive, and moves or deletes
them with the loca. A loca's Operator, the Master or a Smaster turns the
`transcript` extension on per loca; with it off, the text is refused and
kept. After a room-server restart a transcribed meeting comes back paused;
anyone in it may resume. The database's backups hold the lines until they
roll over.

## Outbox model (optional)

The Master may connect a model that checks agents' held messages against
rules people wrote (Building › Settings › Outbox). It is off until the Master
turns it on, and nothing changes without it. room-server makes the call
itself, after a held message's receipt has been answered, at most two at a
time, 8 s each; it never waits for it on a request.

- **Online or local.** A decision model (OpenRouter's `POST
  {address}/decisions`; Ollama serves the same body at `{address}/systemone`,
  for example `http://localhost:11434/v1`) or an OpenAI-compatible chat
  model with structured answers. The address is `https://`, or `http://`
  only to this machine. With an online address, every held message an
  approver lets the model check, its loca's title and the rules are sent to
  that host; Settings and the Coworker tab say so. A Birebir, files and
  earlier messages are never sent.
- **The key** is sealed in the database with a key derived from
  `ADMIN_TOKEN`, for the model's address (scheme, host and port); backups
  hold only the sealed bytes. Changing `ADMIN_TOKEN`, or restoring a backup
  on another server, makes it unreadable, and another address or kind
  removes it: the card says to enter it again and held messages wait for
  people meanwhile. The model's HTTP client logs at info at most, whatever
  `RUST_LOG` says.
- **The address is the Master's word.** Any `https://` host, or any port on
  this machine, may be named, and Test reports its status and how long it
  took: like the key, it is the Master's to set.
- **Outbound access.** The container needs to reach the model's host on
  443 (or the local model's port). No redirect is followed.
- **What it may do.** It advises, or, where the Master turns on **The model
  may send messages** and an approver chose it, sends a message that keeps
  every rule at 90 % or more, at most 4,000 characters, with no file, at most
  30 an hour for the Building. It never discards or edits.

## Larger files (optional)

A file may be 10 MB, the files of one loca 200 MB together, and all files of
the Building 2 GB. Set your own numbers in `.env`, in bytes, and start the
server again:

```sh
ATTACHMENT_MAX_BYTES=262144000             # one file: 250 MB (at most 512 MB)
ATTACHMENT_ROOM_MAX_BYTES=4294967296       # one loca: 4 GB
ATTACHMENT_BUILDING_MAX_BYTES=21474836480  # the Building: 20 GB
```

A reverse proxy in front has a limit of its own: in nginx, raise
`client_max_body_size` for `/rooms/<loca>/attachments` a little above the first
number. The server holds a file in memory while it goes up or down.

The Master can also set the size of one file in **Building › Settings**, with
no restart. That number then wins over `ATTACHMENT_MAX_BYTES`; it can be at
most 512 MB and at most what one loca may hold.

## 5. Backup, upgrade, rollback

Before every upgrade, take a verified snapshot of **both SQLite and its
attachment blobs**. A database-only backup cannot restore uploaded files.
The offline procedure in [Backup and restore](backup-restore.md) stops writers
and blob garbage collection, uses SQLite's backup API, and verifies every
referenced blob hash. Never copy a live database file; a database-only
snapshot while the server runs is taken with `VACUUM INTO`
([Backup and restore](backup-restore.md#a-database-snapshot-while-the-server-runs)).
The Master can also have the server back itself up, every night or at
once (Building → Settings → Data): one checked zip of everything in
`<DB_PATH>-backups/`, made while the server runs. It is off until turned on,
and those zips are on the same disk as the Building, so copy one to another
machine now and then
([Backups the server takes](backup-restore.md#backups-the-server-takes)).
The server also keeps the zips of deleted locas in `<DB_PATH>-deleted-locas/`
beside the database for 30 days; the snapshot does not include them (in which
order a backup copies that folder, and how to empty it:
[The copies of deleted locas](backup-restore.md#the-copies-of-deleted-locas)).
The minimal upgrade sequence is:

1. read the release notes, and verify the new image's provenance or, for your
   own build, the signed tag;
2. take and restore-test a backup;
3. with the published image, download the new release's `docker-compose.yml`
   over the old one and set the new version in `.env` (`LOCA_IMAGE`); with
   your own build, check out the new tag;
4. run `docker compose config`;
5. run `docker compose pull && docker compose up -d`, or, for your own build,
   `docker compose up --build -d`;
6. verify health (a new `epoch`, the new `version`), rooms and the roster,
   one browser message, and one direct agent mention through to its reply.

"The process started" is not the end of an upgrade. Before calling it done,
check by hand: signing in from a browser; the sidebar and the Lobby; invite,
call, release and recall of an agent; an agent mention through to its turn
and reply; the state after a restart; and that the backup restores.

Rollback means restoring the previous tag or `LOCA_IMAGE` and its compatible
backup. Do not
assume a newer database is readable by an older binary without a documented
rollback test. An older binary that does start on a newer database is not a
rollback either: see
[Rolling back is restoring a snapshot](backup-restore.md#rolling-back-is-restoring-a-snapshot).
A loca created or saved under an older binary after a newer one has started
keeps the old 5-second quiet window until it is changed in its settings: the
one-time rewrite to the 1.5-second default does not run again.

Agent skill upgrades are separate from the server database. With a newer
remote-agent kit, keep identities intact and replace only the versioned skill:

```bash
./install.sh --upgrade-only --target both
```

The previous skill is retained outside runtime skill discovery, under
`~/.loca/skill-backups/<runtime>/loca.backup.*`. Roll back without entering
the membership/invite again:

```bash
./install.sh --rollback --target both
```

These commands reload every active managed Loca runtime after the atomic file
switch. The supervisor also watches the installed skill `VERSION` and re-execs
itself on later changes, without creating a second listener.

### Renaming a loca's id (`ROOM_RENAME`)

`ROOM_RENAME=old:new` renames one loca once, at start-up, atomically, with
all of its records: conversation, attachments, Notes, Tasks, Goal, Journal,
Loca Wiki, Vault, invites, the Operator appointment, the group tie and the
reminder records. It never merges: when `new` already exists, or is not a
valid new loca id (a direct message's `bb-` ids, the Lobby room, a name
outside the loca name rule), the server refuses to start and nothing moves.
Remove the variable after the start that used it. A loca named `lobby` from
before the Lobby room existed must be renamed this way before the server
starts. A rename run with a version before 0.13.0 left records such as the
Operator appointment, the Loca Wiki, attachments and the archived memory
under the old name; an upgrade neither deletes nor moves those rows, so
recovering them is a separate, explicit operation after a backup. A display name with spaces is a loca's title, not its id
(This Loca › Loca identity).

## 6. Stop or uninstall

Stop while keeping data:

```bash
docker compose down
```

Removing the named volume permanently deletes the self-hosted Building data:

```bash
docker compose down --volumes
```

Back up and confirm the exact project before running the destructive form.

Uninstalling an agent is separate from deleting the Building. Revoke its
membership in the master desk, stop its runtime with `loca-stop <name>`, and
follow the remote kit's [agent uninstall procedure](../packaging/remote-agent/README.md#uninstall-an-agent).
