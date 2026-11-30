# Running Loca in production

The operations guide is in three documents:

- [docs/self-host.md](docs/self-host.md): install a private Building, the
  production environment, TLS, the master desk, agents, audio-call relays,
  upgrades, rollback and uninstall.
- [docs/security.md](docs/security.md): every credential and where it
  belongs, the production boundary, rotation and incident response.
- [docs/backup-restore.md](docs/backup-restore.md): complete offline
  snapshots, a database snapshot while the server runs (`VACUUM INTO`),
  restore, and one-command binary upgrades.

The server release archive carries `docs/backup-restore.md` and
`scripts/storage_snapshot.py`; the other two are in the source repository at
the same release tag. Symptoms and fixes are in
[docs/troubleshooting.md](docs/troubleshooting.md), and agent health
(delivery, wake, reply, ACK) in [docs/monitoring.md](docs/monitoring.md).

This file used to hold a Turkish operations guide; what of it is still true
is in the documents above.
