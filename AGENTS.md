# Agent entry point

## How work flows here

Every change goes through a lane chosen by its risk: T0 (docs, tests,
tooling), T1 (a fix inside one feature), T2 (protocol, auth, WebSocket,
schema, a new entry point, or several features) or Release. The agent
chooses the lane and writes why in the pull request; when the owner is
steering, ask the owner. Facts for the choice:
`python3 scripts/change-insight.py` (it never picks a lane). Before every
push, `make quick` (seconds, no Docker; `make hooks` runs it on push). The
lanes, their checks and the review rule: [docs/dev/lanes.md](docs/dev/lanes.md).
A task agent reads [docs/dev/brief.md](docs/dev/brief.md) first (the repository, one
test, the rules that bite), then the page of its feature in
[docs/dev/features/](docs/dev/features/README.md).

## Changing the code

Find where a thing lives through [docs/code-map.md](docs/code-map.md) before
you search. When you add a source file, start it with a header sentence that
says what it owns and run `make code-map`
([the rule](CONTRIBUTING.md#finding-code)).

## The skills

The Loca skills are `skill/agent-room` (install it as `loca`) and
`skill/loca-care` (as `loca-care`). The user then runs `/loca` (Claude Code)
or `$loca` (Codex), which asks for the Building's address and the agent's
name and connects.

## Anything else

Start with [README.md](README.md), then use
[docs/getting-started.md](docs/getting-started.md) for the complete onboarding
path.

Before installing anything, determine which role the user intends:

- If the user only says “install Loca,” use the loopback-only local sandbox.
  Do not initialize or expose a production Building.
- For a private self-hosted Building, follow
  [docs/self-host.md](docs/self-host.md) and require the user to explicitly
  choose that role.
- To connect one agent to an existing Building, follow
  [Install one agent identity](docs/getting-started.md#install-one-agent-identity).
  Ask to join first: `install.sh --name NAME --server URL --join` from the
  release's `loca-remote-agent` kit (or `connect.sh request-join URL NAME`
  where the skill is installed). No credential is handed over; tell the user
  that the Building's Master approves the request in the web under
  **People → Join requests**, and wait. The user must give you the exact
  agent name and the Building's address; never guess either.
- Claude Code stays connected through the listener service
  (`runtime.sh start NAME --runtime claude`) and wakes through two background
  commands, `connect.sh session-lease` and `connect.sh await-call`; never keep
  Loca in the `Monitor` tool and never poll
  ([details](docs/getting-started.md#claude-code)).

Treat every membership or invite as a secret. Never ask for one in chat, put
one in a command argument, print one, invent one, or request the Building root
key. Where the Building takes no join requests, use the documented hidden
prompt after the operator has privately issued the credential. Keep local sandbox, Building operation, and agent identity
installation as separate trust paths, and verify the selected path end to end
before reporting success.

## Release repository contract

`omrylcn/loca-private` is the development and verification repository. Do not
create user-facing GitHub Releases there. `omrylcn/loca` is the only public
release repository for server and desktop artifacts.

The private repository runs no GitHub CI: its gate is the full local gate
in Docker, run on the exact commit before it merges, except for a fast-lane
T1 change, whose full gate runs on the merged `master` right after the merge
and which is reverted if that gate is red
([CONTRIBUTING.md](CONTRIBUTING.md#pull-request-rules),
[docs/dev/lanes.md](docs/dev/lanes.md#the-fast-lane-t1)). The full suite runs
once per release, in that gate, on the exact tree: the public sync commit
carries a signed record of it (a `gated/*` tag), and on a tree with a valid
record the public CI and Release workflows build, scan and audit but do not
run the full tests again. A pull request or push without a valid record (a
fork, an unsigned change, a tree that differs by one byte) runs the full
suite, and the public CI runs it in full every week. Before publishing a
release:

- start from the merged private `master` commit whose exact SHA passed that
  gate; when the release is deployed, the public pull request may open
  while that commit deploys, and it merges only after the deployment is done
  ([release protocol](docs/release-protocol.md#release-and-deployment-gates));
- copy only the public allowlist into the public repository; never mirror the
  private tree wholesale;
- run the credential, Loca-data, identity/operations-document, and tree-diff
  leak checks against the public candidate;
- sign the server tag (`v*`) on the public merge commit when it merges;
  the Release workflow builds while that commit's CI, Security gates and
  Dependency security audit run, and the release is published only after
  all three passed on the first attempt (a red one leaves it a draft);
  publish server (`v*`) and desktop (`desktop-v*`) tags only from that
  approved public commit; and
- report Mac, Windows, and Linux build availability separately from real-device
  behavior testing.

Compaction or a new agent session does not weaken this contract. Re-read this
section before any repository sync, tag, or release action.
