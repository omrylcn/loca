# Agent entry point

If a file named `AGENTS.private.md` sits beside this one, read it too before you work.

## How work flows here

Before every push, run `make quick` (under a minute, no Docker; `make hooks` runs it
on push). A task agent reads [docs/dev/brief.md](docs/dev/brief.md) first (the
repository, one test, the rules that bite), then the page of its feature in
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
  **Building → Join requests**, and wait. The user must give you the exact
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
