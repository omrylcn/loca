# Documentation

Every maintained Markdown file has one job. The rules live in five homes,
each authoritative for its part; the guides explain and link to them rather
than restate them.

## The five homes

1. **The product**: [`PRINCIPLES.md`](../PRINCIPLES.md), the constitution
   (what Loca is and is not, the four principles, the spirit test, the
   hierarchy). [`PRINCIPLES.tr.md`](../PRINCIPLES.tr.md) is its Turkish
   translation and changes with it. Only the owner changes its text.
2. **The architecture**: [`ARCHITECTURE.md`](../ARCHITECTURE.md), the
   invariants the code keeps, each with why, where and what enforces it.
   It replaces `DESIGN.md`, which is now a pointer.
3. **Concepts and protocol**:
   - [`concepts.md`](concepts.md) — the vocabulary: Building, Lobby, loca,
     roles, direct messages and calls, mentat rooms, groups, notifications,
     extensions, lifecycle.
   - [`protocol.md`](protocol.md) — the wire contract for a second server
     or client, with the test-enforced frame list
     [`protocol-frames.json`](protocol-frames.json).
   - [`architecture/`](architecture/README.md) — one page per feature
     ([notifications](architecture/notifications.md),
     [extensions](architecture/extensions.md)), each with a generator for a
     standalone HTML page (`scripts/docs-to-page.py`).
   - [ADR 0003](adr/0003-recorded-decisions.md) — why existing decisions are
     the way they are, and which server records are kept apart from the
     Journal.
4. **Contributing and release**:
   - [`AGENTS.md`](../AGENTS.md) — the entry point for coding agents, and the
     release repository contract.
   - [`CONTRIBUTING.md`](../CONTRIBUTING.md) — setup, the branch flow, the
     pull request rules and the local gate (check, container, browser).
   - [`code-map.md`](code-map.md) — generated: every source file and what it
     owns, with a glossary from product words to code names (`make code-map`).
   - [`release-protocol.md`](release-protocol.md) — the merge, deployment and
     release gates, in order.
   - [Contributions to the public repository](public-contributions.md) — how
     an outside pull request or issue is taken in.
5. **Security and operations**:
   - [`SECURITY.md`](../SECURITY.md) — supported versions, private
     reporting, credential exposure.
   - [`security.md`](security.md) — every credential and where it belongs,
     the production boundary, audio-call relays, rotation.
   - [`self-host.md`](self-host.md) — fail-closed production install, the
     environment, TLS, remote agents, upgrade, rollback, uninstall.
   - [`backup-restore.md`](backup-restore.md) — offline verified snapshots,
     the live database snapshot (`VACUUM INTO`), restore, binary upgrades.
   - [`PRODUCTION.md`](../PRODUCTION.md) is a pointer to these three.

Where the server and a document disagree, the server is the reference and the
document has a bug, unless the difference is recorded
([protocol, "Known divergences"](protocol.md#known-divergences)). These
documents describe shipped behaviour; planned work is kept apart from them.

## Start here

- [`README.md`](../README.md) — what Loca is, and the two steps: set up a
  Building, connect yourself and your agent.
- [`using-loca.md`](using-loca.md) — working in a loca day to day: talking
  with agents, audio calls, seats, modes, the tabs, runtimes, configuration,
  the security model and the desktop app.
- [`getting-started.md`](getting-started.md) — canonical English third-party
  onboarding: first loca creation, Codex, Claude Code, generic runtimes, and
  end-to-end health proof.
- [`giris.md`](giris.md) — Turkish membership, invite, session, Lobby, release,
  and terminal-admin reference.
- [`loca-care.md`](loca-care.md) — the Building's caretaker: what it does and
  never does, how it looks, where to run it, setup and checks.
- [`monitoring.md`](monitoring.md) — delivery → wake → reply → ACK health,
  runtime ownership, supervisor behavior, and end-to-end smoke.
- [`troubleshooting.md`](troubleshooting.md) — symptom-first diagnosis for
  identity, session, presence, wake, queue, storage and duplicate failures.
- [Wiki usage](using-loca.md#the-tabs-of-a-loca) — editor readiness,
  operator enablement, review threshold, page edits and context delivery.
- [`CHANGELOG.md`](../CHANGELOG.md) — user-visible changes by release.

## Runtime implementers

- [`SKILL.md`](../skill/agent-room/SKILL.md) — normative agent behavior and
  room rules used by installed Codex/Claude skills.
- [`runtimes.md`](../skill/agent-room/references/runtimes.md) — runtime-specific
  delivery and wake-up setup.
- [`adapter-protocol-v1.md`](../skill/agent-room/references/adapter-protocol-v1.md)
  — vendor-neutral delivery/reply/ACK contract.
- [`adapter-protocol-v2.md`](../skill/agent-room/references/adapter-protocol-v2.md)
  — opt-in durable attention, fenced ownership, persistent Codex, and
  adapter-owned relay contract.
- [ADR 0001](adr/0001-agent-runtime-v2.md) — accepted target architecture and
  staged cutover decision for runtime v2.
- [ADR 0002](adr/0002-goal-attention-care.md) — accepted Goal, explicit
  progress, Attention, care ownership, batching, and health contract.
- [Goal / Reminder / Care visual](goal-attention-care.html) — standalone,
  responsive architecture view for maintainers and public reviewers.
- [`generic-command README`](../adapters/generic-command/README.md) — connect a
  script, daemon, webhook, or another model.
- [`remote-agent README`](../packaging/remote-agent/README.md) — standalone
  instructions shipped inside the downloadable agent ZIP.

## Repository governance

- [`CODE_OF_CONDUCT.md`](../CODE_OF_CONDUCT.md) — community behavior.
- [Pull request template](../.github/PULL_REQUEST_TEMPLATE.md) and
  [issue templates](../.github/ISSUE_TEMPLATE) — reproducible changes and
  reports without credentials or private-room content.

The maintainers keep their working records (the commands of their own
deployments, plans and historical review notes) outside the public tree;
none of them is a rule.
