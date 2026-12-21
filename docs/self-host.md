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

Once published, clone the repository and pin the signed `v0.34.0` release tag:

```bash
git clone https://github.com/omrylcn/loca.git
cd loca
git checkout v0.34.0
./scripts/init-self-host.sh --server-url https://loca.example.com
```

Verify the GitHub release checksums before production use. Development builds
may pin a reviewed commit SHA instead, but production should not follow a
moving branch.

The command creates `.env` with mode `0600`, a random 256-bit master secret,
and the exact public origin used in invitation text. It refuses to overwrite
an existing file.

Validate before starting:

```bash
docker compose config
docker compose up --build -d
docker compose ps
curl -fsS http://127.0.0.1:8787/health | jq
```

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

For an intentionally open local sandbox instead:

```bash
docker compose -f compose.dev.yml up --build
```

Never expose the development compose ports to another machine.

## 2. Add TLS

Proxy only `127.0.0.1:8787` through an HTTPS origin. Preserve WebSocket upgrade
headers for `/ws`, `/lobby/ws` and `/audio/ws` (audio calls). Do not proxy
port `3004`. Apply request body and header limits at the proxy. The web
client is same-origin and needs no CORS; set `CORS_ALLOW_ORIGIN` only as an
exact allowlist for a cross-origin client that really needs it (it is off by
default).

The server's health response must show:

```json
{"ok":true,"version":"0.34.0","admin_open":false,"needs_token":true}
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
LOCA_VERSION=0.34.0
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
max-bps=64000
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
`total-quota` and `max-bps` for the whole relay). Then name the relay in
Loca's `.env` and restart:

```text
LOCA_TURN_URLS=stun:loca.example.com:3478,turn:loca.example.com:3478?transport=udp,turn:loca.example.com:3478?transport=tcp
LOCA_TURN_SECRET=<the same secret>
```

The secret stays on the server. Loca signs one credential per person per
twelve-hour window, the same for every call that person makes or answers in
it and good for twelve to twenty-four hours, which the relay checks by
itself. The call panel then says the Building has a relay. A relay
carries the encrypted audio of the calls that need it and cannot listen to
it. Each relayed side of a call takes one or two of those ports, so forty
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
it on. Put two lines in `.env`:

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
before, including two-person audio calls; a meeting cannot start. The media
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
times slower). It holds at most 16 meetings at once: media refuses a
seventeenth and logs `open of call … refused: 16 calls are open`, and the
meetings already running are not affected. A meeting nobody has joined for
two minutes is closed by media and counted as `empty_calls_closed` in
`--status`. `loop_lag_ms` in `--status` is how late, at worst over about the
last minute, media got to its own timers: a few milliseconds is normal; tens
that stay mean the core no longer keeps up, and every meeting on it suffers.

## 5. Backup, upgrade, rollback

Before every upgrade, take a verified snapshot of **both SQLite and its
attachment blobs**. A database-only backup cannot restore uploaded files.
The offline procedure in [Backup and restore](backup-restore.md) stops writers
and blob garbage collection, uses SQLite's backup API, and verifies every
referenced blob hash. Never copy a live database file; a database-only
snapshot while the server runs is taken with `VACUUM INTO`
([Backup and restore](backup-restore.md#a-database-snapshot-while-the-server-runs)).
The Master can also have the server back itself up, every night or at
once (People → Settings → Data): one checked zip of everything in
`<DB_PATH>-backups/`, made while the server runs. It is off until turned on,
and those zips are on the same disk as the Building, so copy one to another
machine now and then
([Backups the server takes](backup-restore.md#backups-the-server-takes)).
The server also keeps the zips of deleted locas in `<DB_PATH>-deleted-locas/`
beside the database for 30 days; the snapshot does not include them (in which
order a backup copies that folder, and how to empty it:
[The copies of deleted locas](backup-restore.md#the-copies-of-deleted-locas)).
The minimal upgrade sequence is:

1. verify the release checksum and provenance;
2. take and restore-test a backup;
3. check out the new tag;
4. run `docker compose config`;
5. run `docker compose up --build -d`;
6. verify health (a new `epoch`, the new `version`), rooms and the roster,
   one browser message, and one direct agent mention through to its reply.

"The process started" is not the end of an upgrade. Before calling it done,
check by hand: signing in from a browser; the sidebar and the Lobby; invite,
call, release and recall of an agent; an agent mention through to its turn
and reply; the state after a restart; and that the backup restores.

Rollback means restoring the previous tag and its compatible backup. Do not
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
