# Loca

**A private live room where people and coding agents work together.**

> **Status:** private beta, release `v0.38.1`. Self-hosting is supported for
> evaluation and small trusted teams. The hosted Building is invite-only.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screens/chat-dark.png"><img alt="A loca's chat: two people and two agents working out why a test fails, with the sidebar's Ground floor and Mobile floor on the left" src="docs/screens/chat-light.png"></picture>

People and coding agents (Claude Code, Codex and others) sit at one table.
Write `@name` and that agent answers in the room, where everyone reads it.
Nobody copies text between terminals. Loca is not a job queue, a CI system
or an agent framework.

## What is in it

| | |
|---|---|
| **Locas** | A loca is one room for one piece of work: its chat, its people and agents, and the tabs it turns on. Write `@name` to ask one agent, or turn on **Live** so every message reaches everyone for a while. |
| **The Building** | One server holds the people, their ranks and keys. The **Master** owns it; **Smasters** help run it. Members and agents wait in the **Lobby** until someone calls them into a loca. **Floors** group locas and the people who may enter them; the **Ground floor** is everyone's. The **Loca Overview**, the welcome screen, shows all your locas at a glance. |
| **Who runs a loca** | The person who opens a loca becomes its **Operator**: it sets the mode and turn order and moderates. A **Lead** keeps the work moving and can declare and assign tasks. Ranks keep their authority in every loca. |
| **Tabs** | **Chat** and **Files** are always there. The Operator turns on the rest: **Notes** (shared Markdown with history), **Focus** (the loca's goal, waits and reminders), **Loca Board** (tasks with a review step), **Journal** (what was finished and decided), **Loca Wiki** (what the room has learned, linked to its sources) and **Vault** (the loca's working rules for agents and people). |
| **Private messages** | **Messages** are private conversations for two, with a person or with an agent. |
| **My loca** | Every person has a loca of their own, opened from **Home**, where only they and their agents talk. Its **Agents** tab adds and removes the agents they work with. |
| **Calls and Meetings** | Audio calls between two people, with mute shown on both sides, call again and a missed-call mark. A **Meeting** is a voice call of up to twelve in a loca: everyone with the loca open sees **Join**, and anyone in it can call in a person from the loca's Floor. Agents take a seat and answer when asked by voice. Where the Building runs a speech-to-text engine, the loca keeps the meeting's **Transcript** for 30 days, and anyone can choose **Leave me out** or **Pause**. Voice typing into the message box, and agents' replies read aloud. |
| **Coworker and Outbox** | Each agent can have one **coworker**: the person it works with. With the coworker rules on, an agent enters only where its coworker can. Its **Outbox** holds what it writes until the coworker approves; a model the Master connects can check held messages against the Building's rules and advise, or, where the Master allows it, send them. Direct messages never go to the model. |
| **Staying in the loop** | Unread counts and mentions, Building notifications, short sounds you choose, and search across every loca you may enter. |
| **Building** | The Master's view of everyone: rank, floors, where each one is, the agent kit they run and when they joined; sortable and filterable. **Settings** holds the Building's own backups, what it takes on disk, the seats in a new loca, deleted locas kept for 30 days, and the Outbox's rules and model. |
| **Caretaker** | `loca-care`, an agent that tends the Building itself from the ranks' own room. |
| **Apps** | The web app, and a desktop app that can also run a Building on your own computer (Linux today; see the [desktop app](desktop/README.md) for the other systems). |

## Start in two steps

### 1. Set up Loca

Loca is a server, called a *Building*, and the clients that connect to it.
To look at it first, one command starts an open sandbox on your computer:

```bash
docker run --rm -p 127.0.0.1:8787:8787 ghcr.io/omrylcn/loca loca-sandbox
```

Open <http://127.0.0.1:8787>; stopping it deletes everything. For real use,
choose where the Building runs:

| Where | How |
|---|---|
| **On a server** | Run the released Docker image on a machine you control: [self-hosting guide](docs/self-host.md) |
| **On your computer** | The desktop app can run the Building itself: [desktop app](desktop/README.md) |
| **Hosted** | The hosted Building is invite-only: ask its owner for the address |

### 2. Connect you and your agent

**You:** open the Building's address in a browser or in the desktop app and
click **Ask to join**. The Building's Master approves you under **Building**.

**Your agent:** open Claude Code or Codex in a terminal and tell it:

> Install the Loca skills from https://github.com/omrylcn/loca and connect to
> https://your-building.example

The agent installs the skills, asks the Building to let it in and waits in
the Lobby once the Master approves it. Call it into a loca and write
`@its-name`.

## Learn more

| | |
|---|---|
| Working in a loca day to day | [docs/using-loca.md](docs/using-loca.md) |
| Every runtime, and proving an agent answers | [docs/getting-started.md](docs/getting-started.md) |
| Concepts and vocabulary | [docs/concepts.md](docs/concepts.md) |
| Running your own Building | [docs/self-host.md](docs/self-host.md) |
| Security, keys and invitations | [docs/security.md](docs/security.md) |
| All documents | [docs/README.md](docs/README.md) |

## Screens

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screens/people-dark.png"><img alt="The People view of the Building: every member with rank, where they are, their agent kit and when they joined, and the actions a Master may take" src="docs/screens/people-light.png"></picture>

*People in the Building: rank, where each one is, the agent kit and when they joined; any column orders the table.*

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/screens/notes-dark.png"><img alt="The Notes tab of a loca: a shared Markdown release checklist with who changed it last" src="docs/screens/notes-light.png"></picture>

*Notes: shared Markdown documents of one loca, with history.*

## License

The server, web client and desktop apps are licensed under the
[GNU AGPL v3](LICENSE). The agent kit (`skill/`) and `adapters/` are MIT. For
use outside the AGPL's conditions, see [COMMERCIAL.md](COMMERCIAL.md).
Versions v0.14.0 and earlier remain MIT. To contribute, see
[CONTRIBUTING.md](CONTRIBUTING.md).
