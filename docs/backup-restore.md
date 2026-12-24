# Backup and restore

A complete Loca snapshot contains SQLite **and** all attachment blobs indexed
by that database. SQLite's backup API alone does not copy uploaded files.
The server can take one itself, every night, while it runs
([Backups the server takes](#backups-the-server-takes)); the rest of this page
is the same by hand, on the host.

By hand, use Python 3.11+ and `scripts/storage_snapshot.py` from the same source checkout
as the server. This is an offline operation: stop every server instance and
blob sweeper that can write this data directory before confirming
`--server-stopped`. The flag is an operator confirmation, not a process detector.

## Backups the server takes

The Master turns these on in **Building → Settings → Data**: **Back up every
night**, the time, how many nights to keep (1 to 90, 14 to start with), and
**Back up now**. They are off until then. The server takes them itself
while it runs; nothing stops and people go on writing. Each one is a zip in
`<DB_PATH>-backups/` beside the database (`/data/agent-room.db-backups`
under the shipped compose; the folder is `0700`, each file `0600`), named
`loca-nightly-<YYYYMMDD-HHMMSS>-<id>.zip` or `loca-by-hand-…` in UTC. It
holds the snapshot described below (`loca.sqlite3`, `attachments/`,
`manifest.json`) and, in `deleted-locas/`, the copies kept of deleted locas.

A name the server gave that ends in `.zip` is whole: the copy of the database
passed its check, every file matched its hash, and the finished zip was read
back before it got that name. Anything that ends in `.part` is being written, or was
left by a server that stopped; the next start removes it.

- The time is kept as a time of day in UTC and shown in the viewer's own, so
  it moves by an hour when daylight saving time does.
- A server that was off at the set time takes that night's once, after it
  starts. A night that fails is tried twice more, an hour apart; if the third
  fails, the Master gets one notification that says why.
- The nights beyond the number go just before the next nightly backup is
  taken, and after it: the newest good ones, as many as the number, always
  stay. One counts only while its file is there with the size it was
  finished with. Nothing goes at the moment the number is changed, so on a full disk
  a smaller number makes room at the next night; to make room at once,
  delete a backup in the list. One taken with **Back up now** stays until the
  Master deletes it.
- It needs free space before it starts: twice the database, the files and 64 MB
  more, or it says that the disk is too full. The copy of the database is
  written straight into the backups' folder, on the database's own disk: a
  backup puts nothing in `/tmp` or `SQLITE_TMPDIR`.
- It does not hold up a server that is asked to stop. The backup ends with the
  server; the next start removes what was half written, says that the server
  stopped, and a nightly one is tried again an hour later.
- The zips are on the same disk as the Building. **They do not help if that
  disk or the server is lost:** copy one to another machine now and then (any
  `.zip` there may be copied at any time) and encrypt it. It holds
  credentials and every message, private ones too, which is why the app
  shows where a backup is and never sends one.

To go back to one, unzip it into a new folder, check it, and restore it like
any snapshot:

```bash
mkdir -m 700 /var/backups/loca-unzipped
unzip -q /var/lib/loca/loca.db-backups/loca-nightly-20261219-040000-0123456789abcdef.zip \
  -d /var/backups/loca-unzipped
python3 scripts/storage_snapshot.py verify /var/backups/loca-unzipped
python3 scripts/storage_snapshot.py restore /var/backups/loca-unzipped \
  /var/lib/loca-restored --server-stopped
```

`restore` copies the database and the attachments. To keep the copies of
deleted locas too, copy `deleted-locas/` beside the restored database under
its name: `/var/lib/loca-restored/loca.sqlite3-deleted-locas`. Then go on
as in [Restore into a separate empty location](#restore-into-a-separate-empty-location).
A restored database does not know the backups taken after it. Put back at
its old path, it lists every zip in its backups' folder again and removes
none. A zip you copy into that folder under such a name is listed too, at the
next start, by the time in its name. Such a zip is **found in the folder, not
checked by this server**: the server knows only its name and never reads it.
It is never shown as the last backup, it does not count as one of the nights
kept, and it is never removed by itself: only the Master's **Delete** in the
list does that, so after you put an older database back, delete the ones you
no longer want. To know whether one is whole, unzip it and run
`storage_snapshot.py verify` on it, as above.

### When a file keeps a backup from being whole

A backup that lacks a shared file is not kept, so one lost file stops every
backup until it is repaired. The page (and the notification after the third
try) says which file: its name, its loca, who sent it and when.

| It says | What it means |
|---------|---------------|
| is missing | nothing is at its place on the server |
| is damaged | its bytes are not the ones that were sent |
| cannot be read | it is there, and the server's user may not read it or the disk does not give it back; look at its permissions (`0600`, the server's user) and at the disk |
| a link or a folder is in its place | take that away first; the server follows no link |

**Sending the same file again repairs it**, in the same loca or in any other:
files are kept by their content, so the same bytes go back to the same place.
If nobody has the file any more, deleting the loca (or every loca that is
named) takes it out of the database, and the next backup is whole without
it. Whoever runs the server can also put it back from an older backup, from
`attachments/<first two characters>/<hash>`.

A file of a direct message, or of somebody's own loca, is told without its
name, its people or its conversation, because the Master has no path to
them: **a file in a private conversation**, the day it was sent, and its hash
for whoever runs the server. Whoever sent it can send it again. The server's
log names no file but by its hash. One limit stays: when nobody has such a
file any more, no backup is taken until whoever runs the server puts the
file back at its place.

## After a power cut

The database commits without waiting for the disk at every write, so that a
slow disk cannot stall the server. A crash or restart of the server loses
nothing. A power cut or a crash of the whole machine cannot corrupt the
database, but it can lose what was written in the last moments before it.
After one, look at what you did just before: a key you revoked, a member you
suspended or removed, a loca you closed. Do it again if it is not there.

## Create and check a snapshot

For a systemd deployment, stop its actual service first. For Compose, stop the
server container, then find the bind mount or volume's data directory with
`docker compose config` / `docker volume inspect`. Do not assume a host path or
run a second server against the production volume.

```bash
python3 scripts/storage_snapshot.py backup /var/lib/loca/loca.db \
  /var/backups/loca-verified-snapshot --server-stopped
python3 scripts/storage_snapshot.py verify /var/backups/loca-verified-snapshot
```

Choose a new destination for each snapshot. The tool refuses overwrite,
symlinked database/blob files, bad SQLite integrity, missing blobs, or hashes
that disagree with content IDs. Only a fully checked staging directory is
published. Pending uploads indexed in SQLite are included too. Unindexed
temporary files are not part of the snapshot. Restart the production service
after the snapshot finishes (also after a failed snapshot).

Snapshots contain identity/session credentials and private room history.
They have private file permissions; encrypt off-site copies and restrict who
can read them. Checksums detect corruption, not malicious modification by a
person who can replace both data and manifest.

## The copies of deleted locas

When the Master deletes a loca, the server keeps a zip of its records for
`DELETED_LOCA_KEEP_DAYS` days (30; `0` keeps none) in a folder named after
its database file, beside it: `<DB_PATH>-deleted-locas`, so
`/data/agent-room.db-deleted-locas` under the shipped compose. Each
database has its own folder; two servers whose databases share a directory
never touch each other's copies. The folder is `0700` and each file `0600`:
only the server's user reads them. Each zip is named
`<address>-<YYYYMMDD-HHMMSS>-<id>.zip` and has a row in the database; the
zips hold the deleted locas' words and files, so treat them as you treat the
database.

The snapshot above does not copy this folder (a backup the server takes
does). To keep the copies in a
backup, **take the snapshot first, then copy the folder** beside it (`cp -a`;
skip `*.part` files, which are writes in progress). A zip is never changed
after it is written, so a copy taken after the snapshot holds every zip the
snapshot's rows name. Copied the other way round, a loca deleted in between
has a row in the snapshot and no zip. Restored, the folder goes beside the
restored database under the database file's name with `-deleted-locas`
after it; rename or move the database, and its folder moves with it. At start the server removes every zip that no row names (a delete
the restored database never saw: it still holds that loca's records), and
only files with the names it writes. A row whose zip is gone stays: the
Master's list shows it as **file missing on the server**, and the log says
so at start, so a loss is seen, not hidden.

To empty the folder, the Master uses **Delete now** in Building → Settings →
Deleted locas. Removing files by hand leaves their rows, listed as missing,
until the Master deletes them or their time is up. Never move or rename a
zip: the row finds it by its name. A folder that is a link to somewhere
else is refused, never followed.

## A database snapshot while the server runs

When the server cannot be stopped (a deployment takes one right before the
new image starts), snapshot the database alone with SQLite's `VACUUM INTO`,
on a read-only connection, into a new file:

```bash
sqlite3 "file:/var/lib/loca/loca.db?mode=ro" "VACUUM INTO '/var/backups/loca-pre-upgrade.db'"
chmod 600 /var/backups/loca-pre-upgrade.db
sqlite3 /var/backups/loca-pre-upgrade.db "pragma integrity_check"   # ok
```

Under the shipped `docker-compose.yml` the database is `/data/agent-room.db`
inside the named volume (`DB_PATH`); run the command against that file,
found on the host with `docker volume inspect`, or inside a container that
mounts the volume. The output file must not already exist.

Never run the sqlite `.backup` command on a live database: it restarts each
time another connection changes a page, and on a server that is being
written it can run for many minutes. Never copy the database file with `cp`
while the server runs. This snapshot holds the database only, not the
attachment files; the complete, verified snapshot above is the backup to
keep, and the one to restore from.

## Restore into a separate empty location

```bash
python3 scripts/storage_snapshot.py restore /var/backups/loca-verified-snapshot \
  /var/lib/loca-restore-check --server-stopped
python3 scripts/storage_snapshot.py verify /var/lib/loca-restore-check
```

The destination must **not exist**. Restored SQLite is named `loca.sqlite3`;
its blobs are at `attachments/<first-two-hash-characters>/<sha256>` beside it.
Point a compatible server binary's `DB_PATH` to that file. Bind a restore-test
server to loopback and different ports, never expose copied credentials or
start it against the live store.

Verify `/health`, room/message/Notes/Journal history, and download a real
attachment and compare its SHA-256 to the original. Verify session and invite
policy too. Shut down the restore-test server before any production cutover.
For actual rollback, stop production, keep its current directory recoverable,
and select the verified restore directory plus the compatible old binary.
Never edit production SQLite by hand or assume newer schema works with an
older release. Database and blob directory must always move together.

## Rolling back is restoring a snapshot

Rolling back an upgrade means stopping the new release, restoring the
snapshot taken before the upgrade into a new location as above, verifying
it, and running the old binary on that copy. Everything written after the
upgrade is lost. Starting an older build on the database a newer one has
written is not a rollback, even when the older build starts:

- Once v0.14.0 has opened a database, neither v0.13.0 nor
  v0.12.10 starts on it: the open stops with `no such column: token`,
  because `smasters` no longer has that column (see the next section). No
  other earlier build starts on it either: `members` and `invites` no longer
  have that column.
- v0.12.10 starts on a database written by v0.13.0, but while it runs it
  does not do what v0.13.0 added. A direct message is open to the Master (v0.13.0
  answers 404) and, on a Building that sets neither `ROOM_TOKEN` nor
  `REQUIRE_INVITE`, to anyone, who can also write in it; once v0.13.0 runs
  again, both people see what was written there. Saving a loca's settings
  rewrites them without the loca's extension choice, so once v0.13.0 runs
  again the loca has the default extensions (a Wiki that was turned off is
  back).
- The first start of the release that adds the Master Agent rank rebuilds
  `principals` once, to let its role list hold `master_agent`; every row
  and column is copied unchanged. The previous release still starts on that
  database, but it does not know the Building's Master Agent switch: it
  reads a Master Agent as an ordinary profile, which signs in, sees its own
  profile and no loca, and can do nothing a rank does. Revoke every Master
  Agent (`DELETE /master-agents/:id`, as the Master) before starting the
  previous release on such a database; a revoked key is refused there too.

## Upgrading a binary deployment with one command

`scripts/upgrade-server.py` upgrades a server that runs the `room-server`
file from a release archive (`loca-<version>-linux-amd64.tar.gz`) under a
service manager such as systemd. It guesses nothing: every path and both
service commands are arguments, and `--health-url` must be the server's
loopback `/health`. It does not handle the Compose deployment, whose image is
built from a checkout and whose data sits in a named volume: upgrade that one
as [Self-host Loca](self-host.md#5-backup-upgrade-rollback) describes.

```bash
python3 scripts/upgrade-server.py \
  --archive /srv/loca-dl/loca-X.Y.Z-linux-amd64.tar.gz \
  --sums /srv/loca-dl/SHA256SUMS --version X.Y.Z \
  --binary /usr/local/bin/room-server --db-path /var/lib/loca/loca.db \
  --work-dir /var/backups/loca-upgrade-X.Y.Z \
  --health-url http://127.0.0.1:8787/health \
  --stop-command 'systemctl stop loca' --start-command 'systemctl start loca' \
  --dry-run
```

`--dry-run` runs the checks below and prints every step with its exact paths
and commands; it stops, writes and changes nothing. Run it first, then run
the same command without `--dry-run`. Before it stops anything, it states
that the upgrade is one way: once the new version has started on the
database, no earlier build opens it, so going back, then or later, means
restoring the snapshot this command takes and starting the old binary on
that copy, losing what was written after the upgrade started (see
[Rolling back is restoring a snapshot](#rolling-back-is-restoring-a-snapshot)).
In order, the command:

1. checks, changing nothing: the archive against the one `SHA256SUMS` line
   for its name, that it holds `loca-X.Y.Z-linux-amd64/room-server`, that the
   running server is healthy and older than X.Y.Z, that `--binary` and
   `--db-path` are regular files in writable directories, that the snapshot
   tool runs, that `--work-dir` does not exist yet, and the free space for
   the snapshot and for the first start (twice the database, see below);
2. extracts the new binary into `--work-dir`, keeps a copy of the current
   one there, and starts each of them once with no database on a random
   loopback port: the new one must report X.Y.Z and the current one the
   running version;
3. stops the service and waits until a plain TCP connection to the health
   address is refused (a connection that is accepted or times out means a
   process is still there, whatever it answers; no HTTP is spoken for this
   check, so an error status, a redirect or a proxy cannot pass for a
   stopped server);
4. takes a snapshot into `--work-dir/snapshot` with `storage_snapshot.py`
   and verifies it;
5. installs the new binary at `--binary` (atomic rename, same mode and
   owner), starts the service and waits for `/health` to report X.Y.Z.

It refuses, with nothing stopped or changed, when any check in 1 or 2 fails,
including whenever it cannot take a snapshot. If the stop or the snapshot
fails, it starts the unchanged old version again. If anything fails after
the snapshot, before the new version reports healthy with X.Y.Z, it rolls
back: it stops the service, and only when the stop command succeeded and
the health port refuses connections does it go on. If the server is not
known to have stopped it touches nothing (the database, its `-wal`/`-shm`,
`attachments/` and the new binary stay where they are) and ends with exit
`5`, naming the snapshot and the old binary to finish by hand. Otherwise it
restores the snapshot beside the database, moves the current database, its `-wal`/`-shm` and `attachments/` aside into
`.loca-failed-upgrade-<time>/` in the database's directory, puts the restored
copy in their place, puts the old binary back, starts it and requires the
old version. **Rolling back discards everything written after the upgrade
started**: it is kept in that directory, not merged back. Exit codes: `0`
upgraded, `1` refused, `3` stopped but unchanged and the old version is
running again, `4` rolled back, `5` the server is not back and the output
lists the snapshot, the old binary and the moved data to finish by hand.

Run it as the user that may stop the service and write the binary and the
database (usually root); restored files get the database's owner. By default
it uses the `storage_snapshot.py` beside it; `--snapshot-tool` selects
another, such as the one shipped in the running release's archive. Keep
`--work-dir` (the verified snapshot and the old binary) until you would no
longer go back; going back later is the manual rollback above.

## Upgrading past v0.13.0: a one-way migration

The first start of v0.14.0 rebuilds the tables that held
secrets in clear text: `smasters` keeps only the hashes of the Smaster codes
and the identifiers derived from them, `admin_sessions` keeps only the hashes
of the Master and Smaster browser session tokens, and `members`, `invites`
and `member_suspensions` keep only the hashes of the membership keys and
invites with the ids (`mbid_`, `ivid_`) derived from them. Everyone signed in
before the upgrade stays signed in, and every member and invite keeps working
with the key or invite it has. This cannot be undone in place: v0.13.0 reads
`smasters.token`, and every earlier build reads `members.token`, every time
it opens a database, so once the new release has opened a database, no
earlier build starts on it, an unreleased development build included.

1. Stop the server and take a snapshot, then verify it, exactly as above.
   Keep it until the new release has run long enough that you would not go
   back.
2. Start the new release. The migrations and one clean-up for all of them
   (`VACUUM` and a truncating WAL checkpoint) run once, before the server
   serves. `VACUUM` rewrites the whole database and can need **up to twice
   the database's size in additional free disk space** while it runs; leave
   room beyond that for the existing write-ahead log and for the snapshot
   from step 1. `VACUUM` also writes a temporary copy of the database to
   SQLite's temporary directory (`SQLITE_TMPDIR`, else `TMPDIR`, else
   `/var/tmp` or `/tmp`), so that directory needs room for one more copy;
   the migrations themselves keep their temporary data in memory. The
   shipped `docker-compose.yml` sets `SQLITE_TMPDIR=/data`, the data volume,
   because the container's `/tmp` is a 16 MB tmpfs. **If you run a compose
   file from before v0.14.0, or your own, set `SQLITE_TMPDIR` to a directory
   on the data volume before you start v0.14.0:** otherwise a database larger
   than that tmpfs stops the start with `database or disk is full` and the
   container restarts in a loop (seen on a 249 MB database; nothing was
   lost, and it started once the variable was set). Measured
   once on one machine: a database of 68 MB (2,000 members, 5,000 invites,
   200,000 messages) started in under 3 seconds, its files peaked at about
   twice its size and ended at 53 MB.
   If the disk fills, or another process has the database open, the start
   fails with that reason and the clean-up stays pending: the migrations
   themselves are already committed, so free the space or stop the other
   process and start again. Check the space before you start, not after.
3. To roll back, stop the new release, restore the snapshot from step 1 into
   a new location, verify it, and run the old binary on it. Everything
   written after the upgrade is lost.

Snapshots and backups taken before the upgrade still contain every Smaster
code, unexpired browser session token, membership key and invite in clear
text: protect them as before. After the upgrade the database holds a key or an
invite in clear text only in its bounded delivery copy (an approved join
request's key, a claimed key and an invite minted for delivery, each until it
is acknowledged or first used, and never past 24 hours); a snapshot taken
while such a copy exists contains it. Snapshots still hold private room
history and every identity's hashes and ids, so protect new snapshots too.
The clean-up removes the old secrets from the live database file and its
WAL; it cannot reach older copies, backups, or blocks the filesystem or disk
kept elsewhere.
