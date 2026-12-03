# v0.29.4 upgrade fixture

A database written by the v0.29.4 server, the release before the e-mail
anchor (free keys, `principal_emails`, account checks), used to check that
the current code opens it without changing what it holds.
`crates/server/tests/ws/upgrade_v0_29_4.rs` starts the current `room-server`
on a copy and checks that every row of every table is still there as it was,
that no key became a free key, that the ranks' sessions v0.29.4 kept across a
restart still open their profiles, that every key signs in through a kit's exchange (no `email`, no
`by_hand`) as the same person, and that the Smaster key v0.29.4 generated
with no name (its placeholder account, `yeni-xxxx`) signs in as that account
and is asked for an e-mail by hand like any person's key.

## Files

| File | What it is |
|---|---|
| `v0.29.4.sql` | The database as Python's `sqlite3` `iterdump()` writes it, after `PRAGMA foreign_keys=OFF;` |
| `keys.json` | The keys and session tokens the generator was handed (the database keeps only their hashes), and the placeholder's name |
| `generate.py` | How both were made |

The database is a SQL dump so that it can be read in review and is seen by
the secret scan. The test builds a database file from it and moves the
sessions' expiry 30 days ahead (they were taken for hours); nothing else is
edited.

## Every key in it is synthetic

All keys and tokens were minted by a throwaway server started with the
synthetic `ADMIN_TOKEN` `fixture-v0294-root` on a loopback port, and none of
them opens anything anywhere else. `.gitleaks.toml` allows the
`generic-api-key` rule in `v0.29.4.sql` and `keys.json` only.

## Regenerating

Build `room-server` from the v0.29.4 release commit (`d6c1cf76`) and run:

```bash
python3 -I crates/server/tests/fixtures/upgrade-v0.29.4/generate.py /path/to/room-server
```

It starts the server in a new temporary directory on a free loopback port
with a new database, drives it only through its HTTP API, stops it and
overwrites the files here. Every key, id and time changes on each run; the
test reads them from the files.

## What is in it

- The Master's browser session from a pairing code.
- `fx-deputy`, a Smaster with a name, signed in once (a session).
- `fx-ada`, a member person, signed in once (a session).
- `fx-bot`, an agent, never signed in.
- A Smaster key generated with no name and never used, which v0.29.4 made
  the placeholder Smaster `yeni-xxxx` for.
